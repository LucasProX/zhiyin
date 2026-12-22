//! Registration-free test host. Both fixture modes use the controller's
//! synthetic demo.f32, on the Star Y360 mono layout and a stereo observer.
//! --expire uses a generated stereo signal. No audio devices.
//! stdout is a strict line protocol. Diagnostics go to stderr.
use std::{
    ffi::c_void,
    fs,
    io::{self, BufRead, Read, Write},
    mem::ManuallyDrop,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr, thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{E_POINTER, S_FALSE, S_OK},
    Media::Audio::{Apo::*, WAVEFORMATEX},
    System::Com::{
        CoInitializeEx, CoTaskMemFree, CoUninitialize, IClassFactory, COINIT_MULTITHREADED,
    },
};
use windows_core::{implement, Interface, Ref, Result as ComResult, BOOL, GUID, HRESULT};

type HostResult<T> = Result<T, Box<dyn std::error::Error>>;
const CLSID: GUID = GUID::from_u128(0xdc3b55cb_b040_45e3_8707_2bc829d7b1f4);
const FLOAT32: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
const RATE: usize = 48_000;
const FRAMES: usize = 480;
const MONO: usize = 1;
const STEREO: usize = 2;
const MAX_CLIP: usize = RATE * 15;
const MAX_VOICE: usize = RATE * 45;
const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x800;
type ClassObject = unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT;
type CanUnload = unsafe extern "system" fn() -> HRESULT;
#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(path: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    fn FreeLibrary(module: *mut c_void) -> i32;
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

#[implement(IAudioMediaType)]
struct FloatPcm(UNCOMPRESSEDAUDIOFORMAT);

impl IAudioMediaType_Impl for FloatPcm_Impl {
    fn IsCompressedFormat(&self) -> ComResult<BOOL> {
        Ok(false.into())
    }
    fn IsEqual(&self, other: Ref<IAudioMediaType>) -> ComResult<u32> {
        let mut other_fmt = UNCOMPRESSEDAUDIOFORMAT::default();
        unsafe { other.ok()?.GetUncompressedAudioFormat(&mut other_fmt)? };
        Ok(if other_fmt == self.0 {
            AUDIOMEDIATYPE_EQUAL_FORMAT_DATA | AUDIOMEDIATYPE_EQUAL_FORMAT_TYPES
        } else {
            0
        })
    }
    fn GetAudioFormat(&self) -> *mut WAVEFORMATEX {
        ptr::null_mut()
    }
    fn GetUncompressedAudioFormat(&self, out: *mut UNCOMPRESSEDAUDIOFORMAT) -> ComResult<()> {
        if out.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { out.write(self.0) };
        Ok(())
    }
}

fn open_format(
    apo: &IAudioProcessingObject,
    channels: usize,
) -> ComResult<IAudioProcessingObjectConfiguration> {
    let media: IAudioMediaType = FloatPcm(UNCOMPRESSEDAUDIOFORMAT {
        guidFormatType: FLOAT32,
        dwSamplesPerFrame: channels as u32,
        dwBytesPerSampleContainer: 4,
        dwValidBitsPerSample: 32,
        fFramesPerSecond: RATE as f32,
        // SPEAKER_FRONT_CENTER or SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT.
        dwChannelMask: if channels == MONO { 0x4 } else { 0x3 },
    })
    .into();
    let cfg: IAudioProcessingObjectConfiguration = apo.cast()?;
    unsafe {
        let input = apo.IsInputFormatSupported(None, &media)?;
        apo.IsOutputFormatSupported(&input, &media)?;
    }
    let mut desc = APO_CONNECTION_DESCRIPTOR {
        pFormat: ManuallyDrop::new(Some(media)),
        u32MaxFrameCount: FRAMES as u32,
        u32Signature: u32::from_be_bytes(*b"ACDS"),
        Type: APO_CONNECTION_BUFFER_TYPE_EXTERNAL,
        ..Default::default()
    };
    let result = unsafe { cfg.LockForProcess(&[&desc], &[&desc]) };
    unsafe { ManuallyDrop::drop(&mut desc.pFormat) };
    result.map(|_| cfg)
}

// Exercise the mixed input/output pointer path. For silent packets, supply
// garbage rather than zeros, so ignoring BUFFER_SILENT will not go unnoticed.
fn process(
    rt: &IAudioProcessingObjectRT,
    data: &mut [f32],
    channels: usize,
    flags: APO_BUFFER_FLAGS,
) -> HostResult<()> {
    let n = data.len() / channels;
    if n == 0 || n > FRAMES || data.len() != n * channels {
        return Err("host constructed an invalid packet".into());
    }
    let mut packet = APO_CONNECTION_PROPERTY {
        pBuffer: data.as_mut_ptr() as usize,
        u32ValidFrameCount: n as u32,
        u32BufferFlags: flags,
        u32Signature: u32::from_be_bytes(*b"ACPS"),
    };
    let address = ptr::from_mut(&mut packet);
    let mut out = address;
    // SAFETY: both descriptors point at the same live allocation. Its size
    // matches the negotiated format, and we check count and pointer on return.
    unsafe { rt.APOProcess(1, &address.cast_const(), 1, &mut out) };
    if out != address
        || packet.pBuffer != data.as_mut_ptr() as usize
        || packet.u32ValidFrameCount != n as u32
    {
        return Err("APO changed the in-place descriptor or frame count".into());
    }
    let silence = data.iter().all(|x| *x == 0.);
    if packet.u32BufferFlags != if silence { BUFFER_SILENT } else { BUFFER_VALID } {
        return Err("APO returned a flag that disagrees with the packet".into());
    }
    Ok(())
}

fn canary() -> [f32; FRAMES * STEREO] {
    // Asymmetric stereo canaries catch channel mixing and stale playback.
    std::array::from_fn(|i| {
        if i % 2 == 0 {
            (i as f32 + 1.) / 2048.
        } else {
            -(i as f32 + 1.) / 1024.
        }
    })
}

fn check_live(rt: &IAudioProcessingObjectRT, channels: usize) -> HostResult<()> {
    let mut pcm = canary();
    let original = pcm;
    process(rt, &mut pcm[..FRAMES * channels], channels, BUFFER_VALID)?;
    // Comparing the unused half in mono also checks for writes past the packet.
    if pcm != original {
        return Err(format!("unheld {channels}-channel path changed the samples").into());
    }
    Ok(())
}

fn send(line: &str) -> HostResult<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{line}")?;
    out.flush()?;
    Ok(())
}
fn receive() -> HostResult<String> {
    let mut line = String::new();
    let n = io::stdin().lock().take(128).read_line(&mut line)?;
    if n == 0 || !line.ends_with('\n') {
        return Err("closed or malformed control pipe".into());
    }
    Ok(line.trim_end().to_owned())
}
fn handshake(event: &str, expected: &str) -> HostResult<()> {
    send(event)?;
    if receive()? != expected {
        return Err(format!("expected {expected} after {event}").into());
    }
    Ok(())
}
fn read_fixture(dir: &Path) -> HostResult<Vec<f32>> {
    let mut bytes = Vec::new();
    fs::File::open(dir.join("demo.f32"))?
        .take((MAX_CLIP * 4 + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.is_empty() || bytes.len() > MAX_CLIP * 4 || bytes.len() % 4 != 0 {
        return Err("expected between 1 and 720000 mono f32 samples".into());
    }
    let samples: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(f32::from_le_bytes)
        .collect();
    if samples.iter().any(|x| !x.is_finite() || x.abs() > 1.) || samples.iter().all(|x| *x == 0.) {
        return Err("invalid or silent demo fixture".into());
    }
    Ok(samples)
}
fn pace(start: Instant, frames: usize) {
    // Match the callback cadence so a live controller can renew its lease.
    let due = Duration::from_secs_f64(frames as f64 / RATE as f64);
    if let Some(wait) = due.checked_sub(start.elapsed()) {
        thread::sleep(wait);
    }
}

enum Mode {
    Check,
    Expire,
    Phrase { dir: PathBuf, observer: bool },
}

fn expire(rt: &IAudioProcessingObjectRT) -> HostResult<()> {
    // The controller keeps its key held and deliberately stops renewing the
    // lease. Check every channel on every packet, including the grace period.
    let start = Instant::now();
    let mut resumed = None;
    for tick in 0..110 {
        let original = canary().map(|x| x * ((tick + 1) as f32 / 128.));
        let mut block = original;
        process(rt, &mut block, STEREO, BUFFER_VALID)?;
        let silence = block.iter().all(|x| *x == 0.);
        if block == original {
            if tick < 15 {
                return Err(format!("raw audio leaked before 150 ms at block {tick}").into());
            }
            resumed.get_or_insert(tick);
        } else if !silence {
            return Err(format!("mixed or damaged stereo upon timeout at block {tick}").into());
        } else if resumed.is_some() || tick >= 80 {
            return Err(
                format!("silence persisted or returned after timeout at block {tick}").into(),
            );
        }
        pace(start, (tick + 1) * FRAMES);
    }
    let ms = resumed.ok_or("controller expired, but stereo never returned")? * 10;
    eprintln!("DLL verified initial silence followed by continuous stereo after {ms} ms without heartbeat.");
    Ok(())
}

fn exchange(
    rt: &IAudioProcessingObjectRT,
    dir: &Path,
    channels: usize,
    fixture: &[f32],
) -> HostResult<()> {
    let mut block = [0.; FRAMES * STEREO];
    let mut frames = 0;
    let start = Instant::now();
    for chunk in fixture.chunks(FRAMES) {
        let pcm = &mut block[..chunk.len() * channels];
        for (frame, x) in pcm.chunks_exact_mut(channels).zip(chunk) {
            frame.fill(*x);
        }
        process(rt, pcm, channels, BUFFER_VALID)?;
        if pcm.iter().any(|v| *v != 0.) {
            return Err(format!("held audio escaped at or after frame {frames}").into());
        }
        frames += chunk.len();
        pace(start, frames);
    }
    handshake("RELEASE", "OK")?;
    check_live(rt, channels)?;
    send("WAIT")?;
    let play = receive()?;
    let expected: usize = play
        .strip_prefix("PLAY ")
        .ok_or("expected PLAY <frames>")?
        .parse()?;
    if !(1..=MAX_VOICE).contains(&expected) {
        return Err("invalid PLAY size".into());
    }
    let mut bytes = Vec::with_capacity(expected * 4);
    let mut peak = 0f32;
    let start = Instant::now();
    while bytes.len() < expected * 4 {
        let n = FRAMES.min(expected - bytes.len() / 4);
        let pcm = &mut block[..n * channels];
        pcm.fill(f32::NAN);
        process(rt, pcm, channels, BUFFER_SILENT)?;
        for frame in pcm.chunks_exact(channels) {
            let sample = frame[0];
            if !sample.is_finite() || sample.abs() > 1. || frame.iter().any(|x| *x != sample) {
                return Err("translated samples are invalid or differ between channels".into());
            }
            peak = peak.max(sample.abs());
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        pace(start, bytes.len() / 4);
    }
    if peak < 0.001 {
        return Err("translated stream was silent".into());
    }
    check_live(rt, channels)?;
    let result = if channels == MONO {
        "return.f32"
    } else {
        "return2.f32"
    };
    fs::write(dir.join(result), bytes)?;
    eprintln!("DLL verified {frames} muted frames and {expected} translated frames, peak {peak:.5}. Unheld 48 kHz, {channels} channel(s) unchanged.");
    Ok(())
}

fn run_dll(get: ClassObject, can: CanUnload, mode: &Mode, fixture: &[f32]) -> HostResult<()> {
    let mut obj = ptr::null_mut();
    // SAFETY: the loaded module's factory exports use the Windows COM ABI.
    unsafe { get(&CLSID, &IClassFactory::IID, &mut obj).ok()? };
    if obj.is_null() {
        return Err("null COM factory".into());
    }
    let factory = unsafe { IClassFactory::from_raw(obj) };
    let apo: IAudioProcessingObject = unsafe { factory.CreateInstance(None)? };
    let _effects: IAudioSystemEffects = apo.cast()?;
    let rt: IAudioProcessingObjectRT = apo.cast()?;
    unsafe {
        apo.Initialize(&[])?;
        let props = apo.GetRegistrationProperties()?;
        if props.is_null() {
            return Err("missing registration properties".into());
        }
        let clsid = (*props).clsid;
        CoTaskMemFree(Some(props.cast()));
        if clsid != CLSID
            || can() != S_FALSE
            || apo.GetLatency()? != 0
            || rt.CalcInputFrames(FRAMES as u32) != FRAMES as u32
            || rt.CalcOutputFrames(FRAMES as u32) != FRAMES as u32
        {
            return Err("unexpected effect identity, delay or frame capacity".into());
        }
    }
    let channels = match mode {
        Mode::Phrase {
            observer: false, ..
        } => MONO,
        Mode::Phrase { observer: true, .. } | Mode::Expire | Mode::Check => STEREO,
    };
    let cfg = open_format(&apo, channels)?;
    let result = (|| -> HostResult<()> {
        if unsafe { apo.GetInputChannelCount()? } != channels as u32 {
            return Err("unexpected input channels".into());
        }
        if matches!(mode, Mode::Check) {
            return check_live(&rt, channels);
        }
        handshake("READY", "GO")?;
        check_live(&rt, channels)?;
        handshake("PRESS", "OK")?;
        match mode {
            Mode::Expire => expire(&rt),
            Mode::Phrase { dir, .. } => exchange(&rt, dir, channels, fixture),
            Mode::Check => unreachable!(),
        }
    })();
    unsafe { cfg.UnlockForProcess()? };
    result
}

fn main() -> HostResult<()> {
    let mut args = std::env::args_os().skip(1);
    let arg = args
        .next()
        .ok_or("usage: stream_host [--observer] <fixture-directory> | --check | --expire")?;
    let mode = if arg == "--check" {
        Mode::Check
    } else if arg == "--expire" {
        Mode::Expire
    } else if arg == "--observer" {
        Mode::Phrase {
            dir: args
                .next()
                .ok_or("missing observer fixture directory")?
                .into(),
            observer: true,
        }
    } else {
        Mode::Phrase {
            dir: arg.into(),
            observer: false,
        }
    };
    if args.next().is_some() {
        return Err("too many arguments".into());
    }
    let fixture = match &mode {
        Mode::Phrase { dir, .. } => read_fixture(dir)?,
        _ => Vec::new(),
    };
    let file = std::env::current_exe()?
        .parent()
        .and_then(Path::parent)
        .ok_or("no target profile directory")?
        .join("lilt_capture_apo.dll");
    let path: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let _apartment = Apartment;
    // Always resolve the sibling build artifact. Never search the fixture
    // directory or PATH. No registration is needed, even for --check.
    let module =
        unsafe { LoadLibraryExW(path.as_ptr(), ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if module.is_null() {
        return Err(io::Error::last_os_error().into());
    }
    let (get, can) = unsafe {
        (
            GetProcAddress(module, c"DllGetClassObject".as_ptr().cast()),
            GetProcAddress(module, c"DllCanUnloadNow".as_ptr().cast()),
        )
    };
    if get.is_null() || can.is_null() {
        unsafe { FreeLibrary(module) };
        return Err("missing COM exports".into());
    }
    let get = unsafe { std::mem::transmute::<*mut c_void, ClassObject>(get) };
    let can = unsafe { std::mem::transmute::<*mut c_void, CanUnload>(can) };
    let result = run_dll(get, can, &mode, &fixture);
    // run_dll drops all four COM interfaces and the factory before unloading.
    if unsafe { can() } != S_OK {
        return Err("APO did not release all COM references".into());
    }
    if unsafe { FreeLibrary(module) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    result?;
    if !matches!(mode, Mode::Check) {
        send("DONE")?;
    } else {
        eprintln!("DLL loaded, 48 kHz stereo untouched, all COM references released.");
    }
    Ok(())
}
