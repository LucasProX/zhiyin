//! End-to-end lab exercise. Two independently loaded DLL instances receive
//! identical frames. The only input ever placed on disk is the shipped fixture.
//! The translation runs in the controller, without a cable, mic or registration.
use crate::{audio, speech, voice};
use lilt_endpoint_core::wire::Controller;
use std::os::windows::process::CommandExt;
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};
type R<T> = Result<T, Box<dyn std::error::Error>>;
struct Host {
    child: Child,
    rx: Receiver<String>,
}
impl Host {
    fn spawn(dir: &Path, token: &str, mode: &str) -> R<Self> {
        let exe = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(".local/efx-target/release/examples/stream_host.exe");
        let mut cmd = Command::new(exe);
        if !mode.is_empty() {
            cmd.arg(mode);
        }
        if mode != "--expire" {
            cmd.arg(dir);
        }
        let mut child = cmd
            .creation_flags(0x08000000)
            .env("LILT_LAB_SECTION", token)
            .stdout(Stdio::piped())
            .stdin(Stdio::piped())
            .spawn()?;
        let mut input = BufReader::new(child.stdout.take().unwrap());
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || loop {
            let mut s = String::new();
            if !matches!(input.read_line(&mut s), Ok(1..))
                || tx.send(s.trim_end().to_owned()).is_err()
            {
                break;
            }
        });
        Ok(Self { child, rx })
    }
    fn wait(&self, line: &str, mut ctrl: Option<&mut Controller>) -> R<()> {
        let deadline = Instant::now() + Duration::from_secs(16);
        loop {
            if let Some(c) = &mut ctrl {
                if !c.tick() {
                    return Err("heartbeat stopped".into());
                }
            }
            match self.rx.recv_timeout(Duration::from_millis(5)) {
                Ok(s) if s == line => return Ok(()),
                Ok(other) => return Err(format!("expected {line}, got {other}").into()),
                Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => {}
                _ => return Err(format!("host exited or timed out before {line}").into()),
            }
        }
    }
    fn send(&mut self, msg: &str) -> R<()> {
        let w = self.child.stdin.as_mut().unwrap();
        writeln!(w, "{msg}")?;
        w.flush()?;
        Ok(())
    }
    fn finish(&mut self) -> R<()> {
        let end = Instant::now() + Duration::from_secs(3);
        while Instant::now() < end {
            if let Some(status) = self.child.try_wait()? {
                return if status.success() {
                    Ok(())
                } else {
                    Err(format!("exit {status}").into())
                };
            }
            thread::sleep(Duration::from_millis(10));
        }
        Err("host did not unload".into())
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn id() -> String {
    format!(
        "{:032x}",
        unsafe { windows::Win32::System::Com::CoCreateGuid().unwrap() }.to_u128()
    )
}
fn base() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(".local/endpoint-qa")
}
fn f32le(xs: &[f32]) -> Vec<u8> {
    xs.iter().flat_map(|x| x.to_le_bytes()).collect()
}
#[test]
#[ignore = "only the lab build; launch using tools/test-endpoint.ps1"]
fn two_hosts_and_offline_engine() -> R<()> {
    if std::env::var("LILT_RUN_DSP_LAB").as_deref() != Ok("1") {
        return Ok(());
    }
    let token = id();
    let demo = audio::resample(&audio::demo()?, 16000, 48000);
    let path = base().join(&token);
    fs::create_dir_all(&path)?;
    fs::write(path.join("demo.f32"), f32le(&demo))?;
    let mut ctl = Controller::lab(&token)?;
    eprintln!(
        "SAPI demo input: {} frames @ 48 kHz, one mono and one stereo DLL host",
        demo.len()
    );
    let mut hosts = [
        Host::spawn(&path, &token, "")?,
        Host::spawn(&path, &token, "--observer")?,
    ];
    for h in &mut hosts {
        h.wait("READY", Some(&mut ctl))?;
        h.send("GO")?;
    }
    for h in &hosts {
        h.wait("PRESS", Some(&mut ctl))?;
    }
    if ctl.callbacks() < 2 {
        return Err("missing pre-roll from DLLs".into());
    }
    assert!(ctl.hold(true));
    let seq = ctl.ticket();
    for h in &mut hosts {
        h.send("OK")?;
    }
    for h in &hosts {
        h.wait("RELEASE", Some(&mut ctl))?;
    }
    assert!(ctl.hold(false));
    for h in &mut hosts {
        h.send("OK")?;
    }
    for h in &hosts {
        h.wait("WAIT", Some(&mut ctl))?;
    }
    let t = Instant::now();
    let job = thread::spawn(move || -> Result<(String, Vec<f32>), String> {
        // Same synthetic input as the two non-RAW clients, on the independent
        // source path. Exactly one call to the translator and speech engine.
        #[cfg(feature = "star-pilot")]
        let data = crate::endpoint_raw::fixture_phrase(&demo)?;
        #[cfg(not(feature = "star-pilot"))]
        let data = audio::resample(&demo, 48000, 16000);
        let en = speech::translate(&data)?;
        let (pcm, rate) = voice::synthesize(&en)?;
        Ok((en, audio::resample(&pcm, rate, 48000)))
    });
    while !job.is_finished() {
        assert!(ctl.tick());
        thread::sleep(Duration::from_millis(5));
    }
    let (en, pcm) = job.join().unwrap()?;
    let inference = t.elapsed();
    let normalized = en.to_ascii_lowercase();
    assert!(normalized.contains("left") && normalized.contains("two"));
    let expected = f32le(&pcm);
    let frames = pcm.len();
    assert!(ctl.voice(seq, pcm));
    for h in &mut hosts {
        h.send(&format!("PLAY {frames}"))?;
    }
    for h in &hosts {
        h.wait("DONE", Some(&mut ctl))?;
    }
    for h in &mut hosts {
        h.finish()?;
    }
    for file in ["return.f32", "return2.f32"] {
        let observed = fs::read(path.join(file))?;
        if expected != observed {
            let first = expected
                .iter()
                .zip(&observed)
                .position(|(a, b)| a != b)
                .unwrap_or(expected.len().min(observed.len()));
            return Err(format!("sample mismatch in {file} at frame {}", first / 4).into());
        }
    }
    assert_eq!(ctl.overruns(), 0);
    let out = base().join("verified-english.wav");
    let mut wav = hound::WavWriter::create(
        out,
        hound::WavSpec {
            channels: 1,
            sample_rate: 48000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    for x in fs::read(path.join("return.f32"))?.as_chunks::<4>().0 {
        wav.write_sample((f32::from_le_bytes(*x).clamp(-1., 1.) * 32767.).round() as i16)?;
    }
    wav.finalize()?;
    for file in ["demo.f32", "return.f32", "return2.f32"] {
        fs::remove_file(path.join(file))?;
    }
    fs::remove_dir(path)?;
    eprintln!("Verified both DLL hosts. 1 translation in {inference:?}: {en} | {frames} identical output frames per client | {} callbacks, 0 overruns",ctl.callbacks());
    Ok(())
}
#[test]
#[ignore = "only the lab build; no OS audio I/O"]
fn missed_heartbeat_restores_original_audio() -> R<()> {
    if std::env::var("LILT_RUN_DSP_LAB").as_deref() != Ok("1") {
        return Ok(());
    }
    let token = id();
    let mut ctl = Controller::lab(&token)?;
    let mut host = Host::spawn(&base(), &token, "--expire")?;
    host.wait("READY", Some(&mut ctl))?;
    host.send("GO")?;
    host.wait("PRESS", Some(&mut ctl))?;
    assert!(ctl.hold(true));
    host.send("OK")?;
    host.wait("DONE", None)?;
    assert!(!ctl.tick());
    host.finish()
}
