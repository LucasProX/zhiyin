//! Lilt VB-CABLE acceptance probe. Read-only by default.
//! No physical input/output is ever opened. The opt-in test requires a
//! completely private, idle cable and refuses if any system default uses it.
#![allow(dead_code)]
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::Interface,
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Media::Audio::{
            eCapture, eCommunications, eConsole, eMultimedia, eRender, AudioSessionStateActive,
            IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
            MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
        },
        System::{
            Com::{
                CoCreateInstance,
                StructuredStorage::{PropVariantClear, PropVariantToString},
                CLSCTX_ALL, STGM_READ,
            },
            WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
        },
    },
};
#[path = "../src/audio.rs"]
mod audio;
#[path = "../src/routing.rs"]
mod routing;
#[path = "../src/speech.rs"]
mod speech;
#[path = "../src/voice.rs"]
mod voice;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
fn label(dev: &IMMDevice) -> Result<String> {
    unsafe {
        let store = dev.OpenPropertyStore(STGM_READ)?;
        let mut prop = store.GetValue(&PKEY_Device_FriendlyName)?;
        let mut buf = [0; 1024];
        let r = PropVariantToString(&prop, &mut buf);
        PropVariantClear(&mut prop)?;
        r?;
        Ok(String::from_utf16_lossy(
            buf.split(|c| *c == 0).next().unwrap_or(&[]),
        ))
    }
}
fn cable(s: &str) -> bool {
    s.to_ascii_lowercase().contains("vb-audio virtual cable")
}
fn normal(s: &str) -> bool {
    cable(s)
        && !s
            .to_ascii_lowercase()
            .replace([' ', '-', '_'], "")
            .contains("16ch")
}
struct Com;
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}
fn inspect(verbose: bool, validate: bool) -> Result<()> {
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let mut issues = vec![];
        for (flow, side) in [(eCapture, "capture"), (eRender, "render")] {
            if validate {
                for role in [eConsole, eMultimedia, eCommunications] {
                    let n = label(&e.GetDefaultAudioEndpoint(flow, role)?)?;
                    if verbose {
                        println!("Default {side} role {}: {}", role.0, n);
                    }
                    if cable(&n) {
                        issues.push(format!("{side} role {} still uses VB-CABLE", role.0));
                    }
                }
            }
            let ds = e.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
            let mut found = 0;
            for n in 0..ds.GetCount()? {
                let d = ds.Item(n)?;
                let name = label(&d)?;
                if !cable(&name) {
                    continue;
                }
                if normal(&name) {
                    found += 1
                }
                let mgr: IAudioSessionManager2 = d.Activate(CLSCTX_ALL, None)?;
                let sessions = mgr.GetSessionEnumerator()?;
                let mut others = 0;
                for i in 0..sessions.GetCount()? {
                    let sess = sessions.GetSession(i)?;
                    if sess.GetState()? == AudioSessionStateActive
                        && sess.cast::<IAudioSessionControl2>()?.GetProcessId()?
                            != std::process::id()
                    {
                        if verbose {
                            let pid = sess.cast::<IAudioSessionControl2>()?.GetProcessId()?;
                            println!("Active {side} process ID {pid}");
                            if std::env::args().any(|s| s == "--meter") {
                                session_probe(pid, &sess, &d)?;
                            }
                        }
                        others += 1
                    }
                }
                if verbose {
                    println!(
                        "{side}: {name}; standard={}, active external sessions={others}",
                        normal(&name)
                    );
                }
                if others != 0 {
                    issues.push(format!("foreign sessions active on {name}"));
                }
            }
            if found != 1 {
                issues.push(format!("found {found} standard {side} pins"));
            }
        }
        if !issues.is_empty() {
            return Err(issues.join(", ").into());
        }
        Ok(())
    }
}
fn main() -> Result<()> {
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED)?;
    }
    let _apt = Com;
    let running = std::env::args().nth(1).as_deref() == Some("--signal");
    let state = inspect(true, true);
    println!(
        "Lilt standard ports: render={}, capture={}",
        audio::check_cable_output().is_ok(),
        routing::cable_available()
    );
    if !running {
        println!(
            "Diagnostic only. No stream opened. {}",
            state.map_or_else(|e| format!("Blocked: {e}"), |_| "Line is idle.".into())
        );
        return Ok(());
    }
    state?;
    if audio::check_cable_output().is_err() || !routing::cable_available() {
        return Err("Lilt has not selected the standard cable pair".into());
    }
    signal()?;
    inspect(false, true)?;
    Ok(())
}
fn envelope(x: &[f32], rate: usize) -> Vec<f64> {
    (0..x.len() * 100 / rate)
        .map(|i| {
            let chunk = &x[i * rate / 100..(i + 1) * rate / 100];
            (chunk.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / chunk.len() as f64).sqrt()
        })
        .collect()
}
fn similarity(a: &[f64], b: &[f64]) -> f64 {
    let m = |x: &[f64]| x.iter().sum::<f64>() / x.len() as f64;
    let (ma, mb) = (m(a), m(b));
    let (mut dot, mut x, mut y) = (0., 0., 0.);
    for (&u, &v) in a.iter().zip(b) {
        dot += (u - ma) * (v - mb);
        x += (u - ma).powi(2);
        y += (v - mb).powi(2)
    }
    dot / (x * y).sqrt().max(1e-12)
}
fn signal() -> Result<()> {
    let text = speech::translate(&audio::demo()?)?;
    let words = text.to_ascii_lowercase();
    if !words.contains("left") || !words.contains("two") {
        return Err("unexpected translation".into());
    }
    println!("Mandarin fixture -> {text}");
    let (speech, rate) = voice::synthesize(&text)?;
    let reference = envelope(&speech, rate as usize);
    let host = cpal::default_host();
    let mut inputs = host.input_devices()?.filter(|d| {
        d.name()
            .is_ok_and(|s| normal(&s) && s.to_ascii_lowercase().starts_with("cable output"))
    });
    let input = inputs
        .next()
        .ok_or("no exact VB-CABLE Output capture endpoint")?;
    if inputs.next().is_some() {
        return Err("duplicate VB-CABLE capture endpoint".into());
    }
    let config = input.default_input_config()?;
    let channels = config.channels() as usize;
    let hz = config.sample_rate().0 as usize;
    println!(
        "Virtual input: {}, {hz} Hz, {channels} channels, {:?}",
        input.name()?,
        config.sample_format()
    );
    let cap = hz * 8;
    let samples = Arc::new(Mutex::new(Vec::with_capacity(cap)));
    let failed = Arc::new(AtomicBool::new(false));
    let sink = samples.clone();
    let bad = failed.clone();
    if config.sample_format() != cpal::SampleFormat::F32 {
        return Err("unexpected capture format".into());
    }
    inspect(false, true)?;
    let stream = input.build_input_stream(
        &config.into(),
        move |data: &[f32], _| {
            if let Ok(mut dst) = sink.try_lock() {
                let remaining = cap - dst.len();
                dst.extend(data.chunks_exact(channels).take(remaining).map(|p| p[0]));
            }
        },
        move |_| bad.store(true, Ordering::Release),
        None,
    )?;
    stream.play()?;
    thread::sleep(Duration::from_millis(200));
    inspect(false, true)?;
    let enabled = AtomicBool::new(true);
    let done = AtomicBool::new(false);
    let started = Instant::now();
    thread::scope(|scope| -> Result<()> {
        let render = scope.spawn(|| {
            let r = audio::play(speech, rate, true, || enabled.load(Ordering::Acquire));
            done.store(true, Ordering::Release);
            r
        });
        let guard = loop {
            if done.load(Ordering::Acquire) {
                break Ok(());
            }
            if failed.load(Ordering::Acquire) || started.elapsed() > Duration::from_secs(7) {
                break Err("capture error or timeout".into());
            }
            if let Err(e) = inspect(false, true) {
                break Err(e);
            }
            thread::sleep(Duration::from_millis(35));
        };
        enabled.store(false, Ordering::Release);
        render.join().map_err(|_| "playback panicked")??;
        guard
    })?;
    thread::sleep(Duration::from_millis(280));
    drop(stream);
    if failed.load(Ordering::Acquire) {
        return Err("capture failed".into());
    }
    let data = samples.lock().unwrap();
    let observed = envelope(&data, hz);
    let (offset, score) = observed
        .windows(reference.len())
        .enumerate()
        .map(|(i, a)| (i, similarity(a, &reference)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .ok_or("not enough virtual input samples")?;
    let peak = data.iter().copied().fold(0.0_f32, |a, v| a.max(v.abs()));
    println!("Captured {} frames. Reference {:.2}s. Peak {:.4}. Best aligned 10 ms envelope correlation {:.4} (window starts at {} ms, includes pre-roll).",data.len(),reference.len() as f64*0.01,peak,score,offset*10);
    if !score.is_finite() || score < 0.80 || peak < 0.002 {
        return Err("unexpected or silent return signal".into());
    }
    println!("PASS: Lilt synthesized English and the standard virtual capture endpoint received the matching signal.");
    Ok(())
}
// These diagnostics can only READ the app's preferences. The vtable prefix
// intentionally has no callable method for updating a role.
#[repr(C)]
struct ReadPolicyVtable {
    prefix: [usize; 26],
    get: unsafe extern "system" fn(
        *mut std::ffi::c_void,
        u32,
        windows::Win32::Media::Audio::EDataFlow,
        windows::Win32::Media::Audio::ERole,
        *mut windows::core::HSTRING,
    ) -> windows::core::HRESULT,
}
#[derive(Clone)]
#[repr(transparent)]
struct ReadPolicy(windows::core::IUnknown);
unsafe impl Interface for ReadPolicy {
    type Vtable = ReadPolicyVtable;
    const IID: windows::core::GUID =
        windows::core::GUID::from_u128(0xab3d4648_e242_459f_b02f_541c70306324);
}
fn session_probe(
    pid: u32,
    sess: &windows::Win32::Media::Audio::IAudioSessionControl,
    dev: &IMMDevice,
) -> Result<()> {
    use windows::core::HSTRING;
    use windows::Win32::Media::Audio::{Endpoints::IAudioMeterInformation, ISimpleAudioVolume};
    use windows::Win32::System::WinRT::RoGetActivationFactory;
    unsafe {
        let policy: ReadPolicy =
            RoGetActivationFactory(&HSTRING::from("Windows.Media.Internal.AudioPolicyConfig"))?;
        let id = dev.GetId()?;
        let endpoint = id.to_string();
        windows::Win32::System::Com::CoTaskMemFree(Some(id.0.cast()));
        let endpoint = endpoint?;
        for (side, flow) in [("render", eRender), ("capture", eCapture)] {
            for role in [eConsole, eMultimedia, eCommunications] {
                let mut out = HSTRING::new();
                let hr = (policy.vtable().get)(policy.as_raw(), pid, flow, role, &mut out);
                let label = if hr.0 as u32 == 0x80070490 || (hr.is_ok() && out.is_empty()) {
                    "follow system".to_string()
                } else if !hr.is_ok() {
                    format!("error {hr:?}")
                } else if out.to_string_lossy().contains(&endpoint) {
                    "explicit on this cable".into()
                } else {
                    "explicit on another endpoint".into()
                };
                println!("PID {pid} preference {side} role {}: {label}", role.0);
            }
        }
        if let Ok(vol) = sess.cast::<ISimpleAudioVolume>() {
            println!(
                "Session volume {} mute {}",
                vol.GetMasterVolume()?,
                vol.GetMute()?.as_bool()
            );
        }
        let meter = sess.cast::<IAudioMeterInformation>();
        let mix: IAudioMeterInformation = dev.Activate(CLSCTX_ALL, None)?;
        let (mut peak, mut full) = (0f32, 0f32);
        for _ in 0..125 {
            if let Ok(ref m) = meter {
                peak = peak.max(m.GetPeakValue()?)
            }
            full = full.max(mix.GetPeakValue()?);
            thread::sleep(Duration::from_millis(24));
        }
        println!(
            "Read-only 3s meter, session available={} peak={:.8}, endpoint peak={:.8}",
            meter.is_ok(),
            peak,
            full
        );
    }
    Ok(())
}
