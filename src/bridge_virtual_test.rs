// Included only by bridge::tests. All real streams use the standard virtual
// cable. Opening the cable requires an explicit opt-in in addition to --ignored.
use std::thread;
use windows::{
    core::{Interface, HSTRING, PCWSTR},
    Win32::{
        Media::Audio::{
            AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2,
            IMMDeviceEnumerator, MMDeviceEnumerator,
        },
        System::{
            Com::{CoCreateInstance, CLSCTX_ALL},
            WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
        },
    },
};

type ProbeResult<T> = Result<T, Box<dyn std::error::Error>>;
const BLOCK: usize = 480; // 10 ms at 48 kHz
const CAPTURE: &str = "CABLE Output (VB-Audio Virtual Cable)";
const RENDER: &str = "CABLE Input (VB-Audio Virtual Cable)";

struct Track {
    pcm: Vec<f32>,
    // Offsets in 10 ms blocks. The first and last sections carry live tones.
    held: usize,
    speech: usize,
    tail: usize,
}

fn track(
    demo: &[f32],
    translate: impl FnOnce(&[f32]) -> ProbeResult<Vec<f32>>,
) -> ProbeResult<Track> {
    fn push(m: &mut Mixer, pcm: &mut Vec<f32>, packet: &[f32], held: bool) {
        m.capture(packet, 1, held, 160);
        let mut frame = [0f32; BLOCK];
        m.render(&mut frame, 1, held);
        if held {
            assert!(frame.iter().all(|&x| x == 0.));
        }
        pcm.extend(frame);
    }
    fn live(m: &mut Mixer, pcm: &mut Vec<f32>, frequency: f32) {
        for n in 0..40 {
            let frame: [f32; 160] = std::array::from_fn(|i| {
                let t = (160 * n + i) as f32 / 16000.;
                (std::f32::consts::TAU * t * frequency).sin() * 0.1
            });
            push(m, pcm, &frame, false);
        }
    }

    let mut m = Mixer::new(16000, 48000);
    let mut pcm = vec![0.; 10 * BLOCK];
    live(&mut m, &mut pcm, 440.);
    let held = pcm.len() / BLOCK;
    for packet in demo.chunks(160) {
        push(&mut m, &mut pcm, packet, true);
    }
    push(&mut m, &mut pcm, &[0.; 160], false);
    assert!(matches!(m.poll(), Some(Event::Pressed)));
    let Some(Event::Released(clip)) = m.poll() else {
        return Err("missing held clip".into());
    };
    assert_eq!(&clip[..demo.len()], demo);
    let voice = translate(&clip)?;
    let speech = pcm.len() / BLOCK;
    m.queue(voice.clone())?;
    while m.playing() {
        push(&mut m, &mut pcm, &[0.; 160], false);
    }
    assert_eq!(&pcm[speech * BLOCK..speech * BLOCK + voice.len()], &voice);
    assert!(matches!(m.poll(), Some(Event::Finished)));
    let tail = pcm.len() / BLOCK;
    live(&mut m, &mut pcm, 880.);
    Ok(Track {
        pcm,
        held,
        speech,
        tail,
    })
}

fn english_track() -> ProbeResult<Track> {
    track(&audio::demo()?, |clip| {
        let english = crate::speech::translate(clip)?;
        let normalized = english.to_ascii_lowercase();
        assert!(
            normalized.contains("left") && normalized.contains("two"),
            "{english}"
        );
        let (audio, hz) = crate::voice::synthesize(&english)?;
        let pcm = audio::resample(&audio, hz, 48000);
        assert!(pcm.iter().any(|s| s.abs() > 0.1));
        eprintln!("{} / {} frames", english, pcm.len());
        Ok(pcm)
    })
}

fn envelope(pcm: &[f32]) -> Vec<f64> {
    pcm.chunks_exact(BLOCK)
        .map(|xs| (xs.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / BLOCK as f64).sqrt())
        .collect()
}

fn correlation(a: &[f64], b: &[f64]) -> f64 {
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    let (ma, mb) = (mean(a), mean(b));
    let (mut dot, mut x, mut y) = (0., 0., 0.);
    for (&u, &v) in a.iter().zip(b) {
        dot += (u - ma) * (v - mb);
        x += (u - ma).powi(2);
        y += (v - mb).powi(2);
    }
    dot / (x * y).sqrt().max(1e-12)
}

impl Track {
    fn verify(&self, captured: &[f32]) -> ProbeResult<()> {
        if captured.iter().any(|s| !s.is_finite()) {
            return Err("non-finite virtual microphone data".into());
        }
        let reference = envelope(&self.pcm);
        let measured = envelope(captured);
        let (offset, score) = measured
            .windows(reference.len())
            .enumerate()
            .map(|(i, x)| (i, correlation(x, &reference)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .ok_or("short virtual microphone capture")?;
        let aligned = &measured[offset..offset + reference.len()];
        let voice = self.speech..self.tail;
        let spoken = correlation(&aligned[voice.clone()], &reference[voice.clone()]);
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        let before = mean(&aligned[16..self.held - 5]);
        let after = mean(&aligned[self.tail + 6..aligned.len() - 5]);
        let leakage = aligned[self.held + 6..self.speech - 6]
            .iter()
            .copied()
            .fold(0f64, f64::max);
        eprintln!(
            "pre-roll {} ms, correlation {score:.4}, English {spoken:.4}, live RMS {before:.5}/{after:.5}, max held RMS {leakage:.7}",
            offset * 10
        );
        if score < 0.8 || spoken < 0.8 || mean(&aligned[voice]) < 0.001 {
            return Err("missing or incorrect translated signal".into());
        }
        if before < 0.002 || after < 0.002 {
            return Err("live signal missing before or after the press".into());
        }
        if leakage > 0.001 {
            return Err("raw signal detected while held".into());
        }
        Ok(())
    }
}

#[test]
fn virtual_client_analysis_detects_raw_leakage() -> ProbeResult<()> {
    // Keep this signal-analysis test independent of installed speech voices.
    let tone: Vec<_> = (0..16_000)
        .map(|i| {
            let envelope = (i / 160 % 11 + 1) as f32 * 0.01;
            (std::f32::consts::TAU * 440. * i as f32 / 16_000.).sin() * envelope
        })
        .collect();
    let reference = track(&tone, |clip| Ok(audio::resample(clip, 16000, 48000)))?;
    let mut captured = vec![0.; 30 * BLOCK + 47];
    captured.extend(reference.pcm.iter().map(|&x| x * 0.8));
    captured.extend([0.; BLOCK]);
    reference.verify(&captured)?;
    let start = (30 + reference.held + 8) * BLOCK;
    captured[start..start + BLOCK].fill(0.03);
    assert!(reference
        .verify(&captured)
        .unwrap_err()
        .to_string()
        .contains("while held"));
    captured.fill(0.);
    assert!(reference.verify(&captured).is_err());
    Ok(())
}

#[test]
#[ignore = "requires local speech engine and Windows SAPI, no device I/O"]
fn offline_fixture_through_live_mixer() -> ProbeResult<()> {
    let reference = english_track()?;
    reference.verify(&reference.pcm)
}

// This test is stricter than the app. No external reader OR writer is
// permitted, and none of the six Windows default roles may use the cable.
fn private_cable() -> ProbeResult<()> {
    let report = crate::defaults::report()?;
    let defaults = report["defaults"].as_array().ok_or("missing defaults")?;
    if defaults.len() != 6 || defaults.iter().any(|d| d["cable"] != false) {
        return Err("missing default device or VB-CABLE in use as a default".into());
    }
    let devices = report["devices"]
        .as_array()
        .ok_or("missing endpoint list")?;
    for (side, expected) in [("input", CAPTURE), ("output", RENDER)] {
        let mut found = devices
            .iter()
            .filter(|d| d["flow"] == side && d["name"] == expected);
        if !found.next().is_some_and(|d| d["cable"] == true) || found.next().is_some() {
            return Err(format!("missing or ambiguous private cable port {expected}").into());
        }
    }
    routing::check_writer()?;
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        for d in devices
            .iter()
            .filter(|d| d["flow"] == "input" && d["cable"] == true)
        {
            let id = HSTRING::from(d["id"].as_str().ok_or("missing cable ID")?);
            let device = e.GetDevice(PCWSTR(id.as_ptr()))?;
            let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
            let sessions = manager.GetSessionEnumerator()?;
            for i in 0..sessions.GetCount()? {
                let s = sessions.GetSession(i)?;
                if s.GetState()? == AudioSessionStateActive
                    && s.cast::<IAudioSessionControl2>()?.GetProcessId()? != std::process::id()
                {
                    return Err("another application is listening to VB-CABLE".into());
                }
            }
        }
    }
    Ok(())
}

struct Listener {
    stream: Stream,
    pcm: Arc<Mutex<Vec<f32>>>,
}

fn listen(failed: Arc<AtomicBool>) -> ProbeResult<Listener> {
    // Enumerate afresh to create a distinct WASAPI client for each reader.
    let input = cpal::default_host()
        .input_devices()?
        .find(|d| d.name().is_ok_and(|n| n == CAPTURE))
        .ok_or("no standard VB-CABLE microphone")?;
    let cfg = input.default_input_config()?;
    if cfg.sample_format() != SampleFormat::F32
        || cfg.sample_rate().0 != 48000
        || cfg.channels() == 0
    {
        return Err("test requires 48 kHz float virtual input".into());
    }
    let channels = cfg.channels() as usize;
    const CAP: usize = 48000 * 18;
    let pcm = Arc::new(Mutex::new(Vec::with_capacity(CAP)));
    let sink = pcm.clone();
    let stream = input.build_input_stream(
        &cfg.config(),
        move |data: &[f32], _| {
            if let Ok(mut dst) = sink.try_lock() {
                let remaining = CAP - dst.len();
                dst.extend(data.chunks_exact(channels).take(remaining).map(|p| p[0]));
            }
        },
        move |_| failed.store(true, Release),
        None,
    )?;
    stream.play()?;
    Ok(Listener { stream, pcm })
}

#[test]
#[ignore = "requires LILT_TEST_PRIVATE_CABLE=1 and a private, unused VB-CABLE"]
fn two_virtual_clients() -> ProbeResult<()> {
    if std::env::var("LILT_TEST_PRIVATE_CABLE").as_deref() != Ok("1") {
        eprintln!("No explicit cable opt-in. Skipped without opening any devices.");
        return Ok(());
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() }
        }
    }
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? }
    let _apt = Apartment;
    private_cable()?;
    if !routing::cable_available() {
        return Err("missing or ambiguous VB-CABLE input".into());
    }
    audio::check_cable_output()?;
    let reference = english_track()?;
    private_cable()?;
    let failed = Arc::new(AtomicBool::new(false));
    let listeners = [listen(failed.clone())?, listen(failed.clone())?];
    thread::sleep(Duration::from_millis(200));
    private_cable()?;
    let enabled = AtomicBool::new(true);
    let timeout = Duration::from_secs_f64(reference.pcm.len() as f64 / 48000. + 4.);
    let start = Instant::now();
    thread::scope(|scope| -> ProbeResult<()> {
        let play = scope
            .spawn(|| audio::play(reference.pcm.clone(), 48000, true, || enabled.load(Acquire)));
        let result = loop {
            if play.is_finished() {
                break Ok(());
            }
            if failed.load(Acquire) || start.elapsed() > timeout {
                break Err("virtual input failure or signal timeout".into());
            }
            if let Err(e) = private_cable() {
                break Err(e);
            }
            thread::sleep(Duration::from_millis(35));
        };
        enabled.store(false, Release);
        play.join().map_err(|_| "playback panicked")??;
        result
    })?;
    thread::sleep(Duration::from_millis(350));
    private_cable()?;
    for (i, Listener { stream, pcm }) in listeners.into_iter().enumerate() {
        drop(stream);
        eprint!("VB-CABLE client {}: ", i + 1);
        reference.verify(&pcm.lock().unwrap())?;
    }
    if failed.load(Acquire) {
        return Err("a virtual input stream disconnected".into());
    }
    private_cable()
}
