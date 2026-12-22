//! Opt-in Pocket TTS voices. A user-confirmed reference is protected by
//! Windows DPAPI. Disposable workers keep native inference outside the audio gate.
pub(crate) mod callouts;
#[path = "language_voice.rs"]
pub(crate) mod language_voice;
pub(crate) mod profile;
use std::{
    ffi::{c_char, c_void, CStr},
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(crate) const PINNED: &[(&str, u64, &str)] = &[
    (
        "decoder.int8.onnx",
        22693618,
        "12B0857402D31AEAD94DF19D6783B4350D1F740E811F3A3202C70AD89AE11EEA",
    ),
    (
        "encoder.onnx",
        72713165,
        "E8F2F6D301FFB96E398B138A7DC6D3038622D236044636B73D920BAB85890260",
    ),
    (
        "lm_flow.int8.onnx",
        9962530,
        "8D627D235C44A597DA908E1085EBE241CBBE358964C502C5A5063D18851A5529",
    ),
    (
        "lm_main.int8.onnx",
        76341079,
        "BFC0C7E7E3D72864FA3BB2EE499F62F21DDC1474B885F5F3CA570F8BE73E787E",
    ),
    (
        "onnxruntime_providers_shared.dll",
        10752,
        "0190137DEE4933261C065C5D030C3568A68C7AA43CAD942B4726A07011738BC2",
    ),
    (
        "onnxruntime.dll",
        17136128,
        "422D776AB0E3218260F7F628FCB84606AAA5C21116F720C8619A6DA5E0B2E0F9",
    ),
    (
        "sherpa-onnx-c-api.dll",
        4197376,
        "F86ED1570DE14B4750D29FB4F58CFAF5558F734040D73133DA79DD6457ED77FF",
    ),
    (
        "text_conditioner.onnx",
        16388343,
        "0B84E837D7BFAF2C896627B03E3F080320309F37F4FC7DF7698C644F7BA5E6B1",
    ),
    (
        "token_scores.json",
        123616,
        "5BE2F278CAF9B9800741F0FD82BFF677F4943EC764C356F907213434B622D958",
    ),
    (
        "vocab.json",
        69478,
        "6FB646346CF931016F70C4921AAB0900CE7A304B893CB02135C74E294ABFEA01",
    ),
];
include!("personal/spanish_pins.rs");
const UNAVAILABLE: &str = "本机音色模型不可用，请检查语音包";
const BAD: &str = "本机音色合成失败，本句未发送";
const SILENT_RENDER: &str = "合成音量过低";
const SILENT_EXIT: i32 = 5;
const STOP: &str = "已取消音色合成";
const TIMEOUT: &str = "本机音色合成超时";
pub(crate) const EXAMPLE: &str = "There are two people on the left. Let's go together.";
const SPANISH_EXAMPLE: &str = "Hay dos personas a la izquierda, vamos juntos.";
pub(crate) fn example(lang: &str) -> &'static str {
    match lang {
        "es" => SPANISH_EXAMPLE,
        "en" => EXAMPLE,
        _ => crate::catalog::find(lang).map_or("", |l| l.example),
    }
}
const LIMIT: usize = 16000 * 15;
const MAX_OUTPUT: usize = 24000 * 45;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fallback {
    Profile,
    TooShort,
    TooQuiet,
    InvalidAudio,
    Model,
    Synthesis,
    SilentRender,
    SlowSynthesis,
}
impl Fallback {
    fn label(self) -> &'static str {
        match self {
            Self::Profile => "样音不可用",
            Self::TooShort => "录音太短",
            Self::TooQuiet => "人声太轻",
            Self::InvalidAudio => "录音异常",
            Self::Model => "音色模型不可用",
            Self::Synthesis => "合成失败",
            Self::SilentRender => SILENT_RENDER,
            Self::SlowSynthesis => "合成超时",
        }
    }
}

/// The renderer that produced the selected samples, independent of the preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    System,
    Matched,
    Fallback(Fallback),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Stage {
    #[default]
    Idle,
    Matching,
    System,
    Switching(Fallback),
    Ready(Source),
}
impl Stage {
    pub(crate) fn report(self, demo: bool) -> serde_json::Value {
        let (stage, source, reason) = match self {
            Self::Idle => ("idle", "", ""),
            Self::Matching => ("matching", "", ""),
            Self::System => ("system", "", ""),
            Self::Switching(reason) => ("switching", "", reason.label()),
            Self::Ready(Source::System) => ("ready", "system", ""),
            Self::Ready(Source::Matched) => ("ready", "personal", ""),
            Self::Ready(Source::Fallback(reason)) => ("ready", "fallback", reason.label()),
        };
        serde_json::json!({"stage":stage, "source":source, "reason":reason, "demo":demo})
    }
}
fn directory() -> Option<PathBuf> {
    crate::speech::engine_dir().map(|p| p.join("personal"))
}
pub(crate) fn available_for(lang: &str) -> bool {
    crate::packs::Component::personal(lang).is_some_and(|model| model.path().is_some())
        && crate::packs::runtime_ready()
}

#[link(name = "bcrypt")]
extern "system" {
    fn BCryptHash(
        alg: usize,
        key: *const u8,
        key_len: u32,
        input: *const u8,
        n: u32,
        output: *mut u8,
        size: u32,
    ) -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(path: *const u16, file: usize, flags: u32) -> usize;
    fn GetProcAddress(handle: usize, name: *const c_char) -> *const c_void;
}
pub(crate) fn checked_files(path: &Path, pins: &[(&str, u64, &str)]) -> Result<Vec<File>, String> {
    let mut files = vec![];
    for (name, size, hash) in pins {
        let file = path.join(name);
        let mut lease = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&file)
            .map_err(|_| UNAVAILABLE)?;
        if lease.metadata().map_err(|_| UNAVAILABLE)?.len() != *size {
            return Err(UNAVAILABLE.into());
        }
        let mut data = vec![0; *size as usize];
        lease.read_exact(&mut data).map_err(|_| UNAVAILABLE)?;
        let mut digest = [0u8; 32];
        // The SDK SHA-256 pseudo handle is provided by Windows 10 and later.
        let rc = unsafe {
            BCryptHash(
                0x41,
                std::ptr::null(),
                0,
                data.as_ptr(),
                data.len() as u32,
                digest.as_mut_ptr(),
                32,
            )
        };
        let hex = digest
            .iter()
            .map(|v| format!("{v:02X}"))
            .collect::<String>();
        if rc != 0 || hex != *hash {
            return Err(UNAVAILABLE.into());
        }
        files.push(lease);
    }
    Ok(files)
}
// ABI of the pinned x64 sherpa-onnx C interface (v1.13.8). Unused model
// structures consist only of zeroed scalar/pointer fields and x64 padding.
#[repr(C)]
struct Config {
    vits: [u64; 7],
    threads: i32,
    debug: i32,
    provider: *const c_char,
    matcha: [u64; 7],
    kokoro: [u64; 8],
    kitten: [u64; 5],
    zipvoice: [u64; 8],
    pocket: [*const c_char; 7],
    cache_capacity: i32,
    supertonic: [u64; 7],
    rules: *const c_char,
    max_sentences: i32,
    fars: *const c_char,
    silence: f32,
}
#[repr(C)]
struct Generation {
    silence: f32,
    speed: f32,
    sid: i32,
    reference: *const f32,
    count: i32,
    rate: i32,
    text: *const c_char,
    steps: i32,
    extra: *const c_char,
}
#[repr(C)]
struct Audio {
    samples: *const f32,
    n: i32,
    rate: i32,
}
const _: () =
    assert!(std::mem::size_of::<Config>() == 448 && std::mem::size_of::<Generation>() == 56);
type Create = unsafe extern "C" fn(*const Config) -> *const c_void;
type Generate = unsafe extern "C" fn(
    *const c_void,
    *const c_char,
    *const Generation,
    *const c_void,
    *const c_void,
) -> *const Audio;
type DestroyAudio = unsafe extern "C" fn(*const Audio);
type Destroy = unsafe extern "C" fn(*const c_void);
fn symbol(h: usize, name: &CStr) -> Result<*const c_void, String> {
    let addr = unsafe { GetProcAddress(h, name.as_ptr()) };
    if addr.is_null() {
        Err(UNAVAILABLE.into())
    } else {
        Ok(addr)
    }
}

fn read_number(input: &mut impl Read) -> Result<usize, String> {
    let mut n = [0u8; 4];
    input.read_exact(&mut n).map_err(|_| BAD)?;
    Ok(u32::from_le_bytes(n) as usize)
}
fn check_reference(data: &[f32]) -> Result<(), Fallback> {
    if data.len() < 6400 {
        return Err(Fallback::TooShort);
    }
    if data.len() > LIMIT || data.iter().any(|x| !x.is_finite() || x.abs() > 4.) {
        return Err(Fallback::InvalidAudio);
    }
    if data.iter().filter(|v| v.abs() > 0.002).take(1200).count() < 1200 {
        return Err(Fallback::TooQuiet);
    }
    Ok(())
}
// Run only on the worker's validated, private 16 kHz copy. A quiet reference
// can pass the recording gate yet make the Spanish encoder end after a few
// nearly silent frames. Keep the dynamics and never amplify the output noise.
fn level_spanish_reference(data: &mut [f32]) {
    let peak = data.iter().fold(0.0f32, |p, x| p.max(x.abs()));
    if peak == 0.0 || peak >= 0.3 {
        return;
    }
    let rms = (data.iter().map(|x| x * x).sum::<f32>() / data.len() as f32).sqrt();
    let gain = (0.06 / rms).min(0.9 / peak).clamp(1.0, 10.0);
    if gain > 1.0 {
        for sample in data {
            *sample *= gain;
        }
    }
}
fn check_output(data: &[f32]) -> Result<(), &'static str> {
    if !(2400..=MAX_OUTPUT).contains(&data.len())
        || data.iter().any(|v| !v.is_finite() || v.abs() > 4.)
    {
        return Err(BAD);
    }
    if !data.iter().any(|v| v.abs() > 0.015) {
        return Err(SILENT_RENDER);
    }
    Ok(())
}
fn valid_output(data: &[f32]) -> bool {
    check_output(data).is_ok()
}
fn runtime(dir: &Path) -> Result<usize, String> {
    std::env::set_current_dir(dir).map_err(|_| UNAVAILABLE)?;
    let path = dir.join("sherpa-onnx-c-api.dll");
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let h = unsafe { LoadLibraryExW(wide.as_ptr(), 0, 0x100 | 0x800) };
    if h == 0 {
        return Err(UNAVAILABLE.into());
    }
    Ok(h)
}
fn worker(lang: &str) -> Result<(), String> {
    let model = crate::packs::Component::personal(lang).ok_or(UNAVAILABLE)?;
    let dir = directory().ok_or(UNAVAILABLE)?;
    let libs: Vec<_> = PINNED
        .iter()
        .copied()
        .filter(|(f, _, _)| f.ends_with(".dll"))
        .collect();
    let _libraries = checked_files(&dir, &libs)?;
    let model_dir = model.path().ok_or(UNAVAILABLE)?;
    let _models = checked_files(&model_dir, &model.pins())?;
    let h = runtime(&dir)?;
    std::env::set_current_dir(model_dir).map_err(|_| UNAVAILABLE)?;
    // Each function signature matches the pinned release's C ABI. The library
    // stays loaded and all files stay read-locked for the entire worker lifetime.
    let create = unsafe {
        std::mem::transmute::<*const c_void, Create>(symbol(h, c"SherpaOnnxCreateOfflineTts")?)
    };
    let generate = unsafe {
        std::mem::transmute::<*const c_void, Generate>(symbol(
            h,
            c"SherpaOnnxOfflineTtsGenerateWithConfig",
        )?)
    };
    let release = unsafe {
        std::mem::transmute::<*const c_void, DestroyAudio>(symbol(
            h,
            c"SherpaOnnxDestroyOfflineTtsGeneratedAudio",
        )?)
    };
    let destroy = unsafe {
        std::mem::transmute::<*const c_void, Destroy>(symbol(h, c"SherpaOnnxDestroyOfflineTts")?)
    };
    let mut config: Config = unsafe { std::mem::zeroed() };
    config.threads = thread::available_parallelism().map_or(3, |n| n.get().clamp(1, 4)) as i32;
    config.provider = c"cpu".as_ptr();
    config.pocket = [
        c"lm_flow.int8.onnx",
        c"lm_main.int8.onnx",
        c"encoder.onnx",
        c"decoder.int8.onnx",
        c"text_conditioner.onnx",
        c"vocab.json",
        c"token_scores.json",
    ]
    .map(CStr::as_ptr);
    config.max_sentences = 1;
    config.silence = 0.75;
    let tts = unsafe { create(&config) };
    if tts.is_null() {
        return Err(UNAVAILABLE.into());
    }
    let result = (|| {
        let mut pipe = std::io::stdin().lock();
        let size = read_number(&mut pipe)?;
        let len = read_number(&mut pipe)?;
        if !(1..=1400).contains(&size) || !(6400..=LIMIT).contains(&len) {
            return Err(BAD.into());
        }
        let mut text = vec![0; size];
        pipe.read_exact(&mut text).map_err(|_| BAD)?;
        let text =
            std::ffi::CString::new(String::from_utf8(text).map_err(|_| BAD)?).map_err(|_| BAD)?;
        let mut encoded = vec![0u8; len * 4];
        pipe.read_exact(&mut encoded).map_err(|_| BAD)?;
        let mut data: Vec<f32> = encoded
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        encoded.fill(0);
        if check_reference(&data).is_err() {
            return Err(BAD.into());
        }
        if lang != "en" {
            level_spanish_reference(&mut data);
        }
        let reference = crate::audio::resample(&data, 16000, 24000);
        data.fill(0.);
        let request = Generation {
            silence: 0.75,
            speed: 1.,
            sid: 0,
            reference: reference.as_ptr(),
            count: reference.len() as i32,
            rate: 24000,
            text: std::ptr::null(),
            steps: 4,
            extra: cr#"{"temperature":0.7,"seed":0}"#.as_ptr(),
        };
        let generated = unsafe {
            generate(
                tts,
                text.as_ptr(),
                &request,
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        if generated.is_null() {
            return Err(BAD.into());
        }
        let result = (|| {
            let audio = unsafe { &*generated };
            if audio.samples.is_null()
                || audio.rate != 24000
                || !(2400..=MAX_OUTPUT).contains(&(audio.n as usize))
            {
                return Err(BAD.into());
            }
            let pcm = unsafe { std::slice::from_raw_parts(audio.samples, audio.n as usize) };
            check_output(pcm)?;
            let mut pipe = std::io::stdout().lock();
            pipe.write_all(b"LILTPCM1").map_err(|_| BAD)?;
            pipe.write_all(&audio.n.to_le_bytes()).map_err(|_| BAD)?;
            let bytes =
                unsafe { std::slice::from_raw_parts(audio.samples.cast::<u8>(), pcm.len() * 4) };
            pipe.write_all(bytes).map_err(|_| BAD)?;
            pipe.flush().map_err(|_| BAD)?;
            Ok(())
        })();
        unsafe { release(generated) };
        result
    })();
    unsafe { destroy(tts) };
    result
}

pub(crate) struct Pending(Child);
impl Drop for Pending {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
impl Pending {
    pub(crate) fn prepare() -> Result<Self, String> {
        Self::prepare_for("en")
    }
    pub(crate) fn prepare_for(lang: &str) -> Result<Self, String> {
        if !available_for(lang) {
            return Err(UNAVAILABLE.into());
        }
        let child = Command::new(std::env::current_exe().map_err(|_| UNAVAILABLE)?)
            .args(["--voice-worker", lang])
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| UNAVAILABLE)?;
        Ok(Self(child))
    }
    pub(crate) fn render(
        mut self,
        text: &str,
        reference: &[f32],
        active: impl Fn() -> bool,
    ) -> Result<(Vec<f32>, u32), String> {
        if !active() {
            return Err(STOP.into());
        }
        if text.is_empty() || text.len() > 1400 {
            return Err(BAD.into());
        }
        check_reference(reference).map_err(Fallback::label)?;
        let mut input = self.0.stdin.take().ok_or(BAD)?;
        let output = self.0.stdout.take().ok_or(BAD)?;
        let until = Instant::now() + Duration::from_secs(20);
        thread::scope(|scope| {
            let writer = scope.spawn(move || -> std::io::Result<()> {
                input.write_all(&(text.len() as u32).to_le_bytes())?;
                input.write_all(&(reference.len() as u32).to_le_bytes())?;
                input.write_all(text.as_bytes())?;
                let bytes = unsafe {
                    std::slice::from_raw_parts(
                        reference.as_ptr().cast::<u8>(),
                        std::mem::size_of_val(reference),
                    )
                };
                input.write_all(bytes)
            });
            let reader = scope.spawn(move || {
                let mut bytes = Vec::new();
                output
                    .take((MAX_OUTPUT * 4 + 13) as u64)
                    .read_to_end(&mut bytes)
                    .map(|_| bytes)
            });
            loop {
                if !active() || Instant::now() > until {
                    let _ = self.0.kill();
                    return Err(if !active() {
                        STOP.into()
                    } else {
                        TIMEOUT.into()
                    });
                }
                match self.0.try_wait() {
                    Ok(Some(status)) if status.success() => break,
                    Ok(Some(status)) if status.code() == Some(4) => return Err(UNAVAILABLE.into()),
                    Ok(Some(status)) if status.code() == Some(SILENT_EXIT) => {
                        return Err(SILENT_RENDER.into());
                    }
                    Ok(Some(_)) => return Err(BAD.into()),
                    Err(_) => {
                        let _ = self.0.kill();
                        return Err(BAD.into());
                    }
                    Ok(None) => thread::sleep(Duration::from_millis(8)),
                }
            }
            writer.join().ok().and_then(Result::ok).ok_or(BAD)?;
            let bytes = reader.join().ok().and_then(Result::ok).ok_or(BAD)?;
            decode(&bytes)
        })
    }
}
// These transcript comparisons are for explicit offline diagnostic fixtures.
// Live speech uses the worker's audio directly after signal validation.
fn comparable(text: &str) -> Vec<String> {
    let mut out = vec![];
    let lower = text.to_ascii_lowercase().replace(['\'', '’'], "");
    for token in lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|x| !x.is_empty())
    {
        out.push(
            match token {
                "0" => "zero",
                "1" => "one",
                "2" => "two",
                "3" => "three",
                "4" => "four",
                "5" => "five",
                "6" => "six",
                "7" => "seven",
                "8" => "eight",
                "9" => "nine",
                "10" => "ten",
                "1st" => "first",
                "2nd" => "second",
                "3rd" => "third",
                "4th" => "fourth",
                "5th" => "fifth",
                other => other,
            }
            .to_owned(),
        );
    }
    out
}
fn agrees(wanted: &str, heard: &str) -> bool {
    let wanted = comparable(wanted);
    !wanted.is_empty() && wanted == comparable(heard)
}

fn agrees_in(lang: &str, wanted: &str, heard: &str) -> bool {
    if lang != "es" {
        return agrees(wanted, heard);
    }
    fn words(line: &str) -> Vec<String> {
        const NUMBERS: [&str; 11] = [
            "cero", "uno", "dos", "tres", "cuatro", "cinco", "seis", "siete", "ocho", "nueve",
            "diez",
        ];
        line.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|v| !v.is_empty())
            .map(|word| match word.parse::<usize>() {
                Ok(n) if n < NUMBERS.len() && n.to_string() == word => NUMBERS[n].to_owned(),
                _ => word.to_owned(),
            })
            .collect()
    }
    let expected = words(wanted);
    !expected.is_empty() && expected == words(heard)
}

/// Both live speech and example text use the same saved reference. This
/// boundary deliberately accepts no audio from the current utterance.
pub(crate) fn saved_voice(
    lang: &str,
    pending: Result<Pending, String>,
    text: &str,
    active: impl Fn() -> bool,
    progress: impl FnMut(Stage),
) -> Result<(Vec<f32>, u32, Source), String> {
    if !active() {
        return Err(STOP.into());
    }
    if !crate::catalog::supports_personal(lang) {
        let (audio, rate) = language_voice::synthesize_while(lang, text, active)?;
        return Ok((audio, rate, Source::System));
    }
    render_loaded(lang, pending, text, profile::load(), active, progress)
}

fn render_loaded(
    lang: &str,
    pending: Result<Pending, String>,
    text: &str,
    reference: Result<Option<Vec<f32>>, String>,
    active: impl Fn() -> bool,
    progress: impl FnMut(Stage),
) -> Result<(Vec<f32>, u32, Source), String> {
    let Ok(Some(mut sample)) = reference else {
        drop(pending);
        return system_fallback(lang, text, Fallback::Profile, active, progress);
    };
    let result = render_with_reference(lang, pending, text, &sample, active, progress);
    sample.fill(0.);
    result
}

pub(crate) fn render_with_reference(
    lang: &str,
    pending: Result<Pending, String>,
    text: &str,
    reference: &[f32],
    active: impl Fn() -> bool,
    mut progress: impl FnMut(Stage),
) -> Result<(Vec<f32>, u32, Source), String> {
    if !active() {
        return Err(STOP.into());
    }
    let matched = (|| {
        check_reference(reference)?;
        let renderer = pending.map_err(|_| Fallback::Model)?;
        progress(Stage::Matching);
        let (samples, rate) =
            renderer
                .render(text, reference, &active)
                .map_err(|error| match error.as_str() {
                    UNAVAILABLE => Fallback::Model,
                    TIMEOUT => Fallback::SlowSynthesis,
                    SILENT_RENDER => Fallback::SilentRender,
                    _ => Fallback::Synthesis,
                })?;
        // Pending::render validates the returned PCM. Neither voice selection
        // nor playback should need a second recognition of the translated audio.
        Ok((samples, rate, Source::Matched))
    })();
    if !active() {
        return Err(STOP.into());
    }
    let reason = match matched {
        Ok(audio) => return Ok(audio),
        Err(reason) => reason,
    };
    system_fallback(lang, text, reason, active, progress)
}

fn system_fallback(
    lang: &str,
    text: &str,
    reason: Fallback,
    active: impl Fn() -> bool,
    mut progress: impl FnMut(Stage),
) -> Result<(Vec<f32>, u32, Source), String> {
    if !active() {
        return Err(STOP.into());
    }
    progress(Stage::Switching(reason));
    if !active() {
        return Err(STOP.into());
    }
    let (samples, rate) = language_voice::synthesize_while(lang, text, &active)
        .map_err(|_| "本人音色和默认音色均未能生成，本句未发送".to_owned())?;
    if !active() {
        return Err(STOP.into());
    }
    Ok((samples, rate, Source::Fallback(reason)))
}

fn decode(bytes: &[u8]) -> Result<(Vec<f32>, u32), String> {
    if bytes.len() < 12 || bytes.get(..8) != Some(b"LILTPCM1") {
        return Err(BAD.into());
    }
    let n = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    if !(2400..=MAX_OUTPUT).contains(&n) || bytes.len() != 12 + n * 4 {
        return Err(BAD.into());
    }
    let mut data: Vec<f32> = bytes[12..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    if !valid_output(&data) {
        return Err(BAD.into());
    }
    let peak = data.iter().fold(0.0f32, |a, b| a.max(b.abs()));
    let gain = (0.78 / peak).clamp(0.1, 2.);
    for x in &mut data {
        *x = (*x * gain).clamp(-0.96, 0.96);
    }
    Ok((data, 24000))
}
pub(crate) fn cli(command: &str) -> bool {
    match command {
        "--check-voice-profile" => {
            let result = (|| -> Result<serde_json::Value, String> {
                let reference = profile::synthetic_roundtrip()?;
                let duration = reference.len() / 16;
                let (audition, hz) = Pending::prepare()?.render(EXAMPLE, &reference, || true)?;
                let heard = crate::speech::readback(&crate::audio::resample(&audition, hz, 16000))?;
                let translated = crate::speech::translate(&crate::audio::demo()?)?;
                let mut cases = Vec::new();
                for text in [translated.as_str(), "Two on the left."] {
                    let mut stages = vec![];
                    let (clip, rate, selected) = render_loaded(
                        "en",
                        Pending::prepare(),
                        text,
                        Ok(Some(reference.clone())),
                        || true,
                        |stage| stages.push(stage.report(false)["stage"].clone()),
                    )?;
                    cases.push(
                        serde_json::json!({"englishMs":clip.len()*1000/rate as usize,
                        "stages":stages,"selected":Stage::Ready(selected).report(false)}),
                    );
                }
                Ok(serde_json::json!({
                    "syntheticReference":true, "captureStarted":false, "playbackStarted":false,
                    "storageRoundtrip":true,"sampleMs":duration,
                    "auditionMs":audition.len()*1000/hz as usize, "auditionVerified":agrees(EXAMPLE, &heard),
                    "translated":translated, "auditionReadback":heard,
                    "cases":cases
                }))
            })();
            match result {
                Ok(v) => println!("{v}"),
                Err(e) => {
                    println!("{}", serde_json::json!({"error":e}));
                    std::process::exit(4)
                }
            }
            true
        }
        "--callout-worker" | "--check-game-voice" | "--check-game-phrases" => {
            callouts::cli(command)
        }
        "--voice-worker" | "--voice-worker-es" => {
            let lang = if command == "--voice-worker-es" {
                "es".to_owned()
            } else {
                std::env::args().nth(2).unwrap_or_else(|| "en".to_owned())
            };
            if let Err(error) = worker(&lang) {
                std::process::exit(match error.as_str() {
                    UNAVAILABLE => 4,
                    SILENT_RENDER => SILENT_EXIT,
                    _ => 3,
                });
            }
            true
        }
        "--check-spanish-profile" => {
            let result = (|| -> Result<serde_json::Value, String> {
                let reference = profile::synthetic_roundtrip()?;
                let started = Instant::now();
                let (pcm, hz) =
                    Pending::prepare_for("es")?.render(SPANISH_EXAMPLE, &reference, || true)?;
                let elapsed = started.elapsed().as_millis();
                let heard = crate::speech::verify_spoken(
                    &crate::audio::resample(&pcm, hz, 16000),
                    "es",
                    || true,
                )?;
                let verified = agrees_in("es", SPANISH_EXAMPLE, &heard);
                let mut stages = Vec::new();
                let (matched, rate, selected) = render_loaded(
                    "es",
                    Pending::prepare_for("es"),
                    SPANISH_EXAMPLE,
                    Ok(Some(reference)),
                    || true,
                    |stage| stages.push(stage.report(false)["stage"].clone()),
                )?;
                let (fixed, fixed_rate, fallback) = render_loaded(
                    "es",
                    Err(UNAVAILABLE.into()),
                    SPANISH_EXAMPLE,
                    Ok(None),
                    || true,
                    |_| {},
                )?;
                Ok(
                    serde_json::json!({"expected":SPANISH_EXAMPLE,"heard":heard,"verified":verified,
                    "stages":stages,"selected":Stage::Ready(selected).report(false),
                    "matchedMs":matched.len()*1000/rate as usize,"fallbackMs":fixed.len()*1000/fixed_rate as usize,
                    "fallback":Stage::Ready(fallback).report(false),
                    "syntheticReference":true,"captureStarted":false,"playbackStarted":false,
                    "synthesisMs":elapsed,"audioMs":pcm.len()*1000/hz as usize}),
                )
            })();
            match result {
                Ok(v) => println!("{v}"),
                Err(e) => {
                    println!("{}", serde_json::json!({"error":e}));
                    std::process::exit(4)
                }
            }
            true
        }
        "--check-personal-phrases" => {
            let result = (|| -> Result<serde_json::Value, String> {
                let reference = crate::audio::demo()?;
                let mut cases = Vec::new();
                for line in [
                    "There are two people on the left, let's go together.",
                    "Two on the left. Let's go together.",
                    "Sniper on the right. Watch out!",
                    "I need healing.",
                    "Don't defuse the bomb.",
                    "I'm out of ammo. Cover me!",
                    "Enemy on the second floor.",
                    "Three enemies up ahead.",
                ] {
                    let start = Instant::now();
                    let renderer = Pending::prepare()?;
                    let (audio, rate) = renderer.render(line, &reference, || true)?;
                    let millis = start.elapsed().as_millis();
                    let heard =
                        crate::speech::readback(&crate::audio::resample(&audio, rate, 16000))
                            .unwrap_or_default();
                    let matched = agrees(line, &heard);
                    cases.push(serde_json::json!({"expected":line,"recognized":heard,"synthesisMs":millis,
                        "selected":"personal","readbackMatched":matched,"checkedMs":start.elapsed().as_millis(),
                        "durationMs":audio.len()*1000/rate as usize}));
                }
                Ok(serde_json::json!({"cases":cases,"syntheticReference":true,"microphone":false}))
            })();
            match result {
                Ok(v) => println!("{v}"),
                Err(e) => {
                    println!("{}", serde_json::json!({"error":e}));
                    std::process::exit(4)
                }
            }
            true
        }
        "--check-personal-voice" => {
            let result = (|| -> Result<serde_json::Value, String> {
                let reference = crate::audio::demo()?;
                let start = Instant::now();
                let tts = Pending::prepare()?;
                let text = crate::speech::translate(&reference)?;
                let translation = start.elapsed().as_millis();
                let (audio, rate) = tts.render(&text, &reference, || true)?;
                let elapsed = start.elapsed().as_millis();
                let recognized =
                    crate::speech::readback(&crate::audio::resample(&audio, rate, 16000))?;
                let lower = recognized.to_ascii_lowercase();
                let content =
                    lower.contains("left") && (lower.contains("two") || lower.contains('2'));
                Ok(
                    serde_json::json!({"recognizedEnglish":recognized,"directionAndCountPreserved":content,"sentencePreserved":agrees(&text,&recognized),
                    "includingReadbackMs":start.elapsed().as_millis(),"syntheticReference":true,"microphone":false,"translationMs":translation,
                    "totalMs":elapsed,"durationMs":audio.len()*1000/rate as usize,
                    "rate":rate,"peak":audio.iter().fold(0.0_f32,|p,x|p.max(x.abs()))}),
                )
            })();
            match result {
                Ok(v) => println!("{v}"),
                Err(e) => {
                    println!("{}", serde_json::json!({"error":e}));
                    std::process::exit(4)
                }
            }
            true
        }
        _ => false,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quiet_spanish_prompt_gets_bounded_gain_and_strong_audio_is_unchanged() {
        let mut quiet = [0.006, -0.006].repeat(16000);
        quiet[0] = 0.06;
        let saved = quiet.clone();
        level_spanish_reference(&mut quiet);
        assert!((0.055..=0.061).contains(&quiet[2]));
        assert!(quiet[0] <= 0.61 && quiet[0] > 0.5);
        assert_eq!(quiet[1], -quiet[2]);
        assert_eq!(saved[0], 0.06);
        let mut transient = vec![0.003; 16000];
        transient[0] = 0.27;
        level_spanish_reference(&mut transient);
        assert!(transient[0] <= 0.90001);
        let mut loud = vec![0.33; 16000];
        level_spanish_reference(&mut loud);
        assert_eq!(loud, vec![0.33; 16000]);
    }
    #[test]
    fn quiet_render_has_a_distinct_reason_and_cannot_pass_audio_validation() {
        assert_eq!(check_output(&vec![0.001; 7584]), Err(SILENT_RENDER));
        assert_eq!(check_output(&vec![f32::NAN; 7584]), Err(BAD));
        assert_eq!(check_output(&[0.001; 20]), Err(BAD));
        assert!(check_output(&vec![0.1; 7584]).is_ok());
        let report = Stage::Ready(Source::Fallback(Fallback::SilentRender)).report(false);
        assert_eq!(report["source"], "fallback");
        assert_eq!(report["reason"], "合成音量过低");
    }
    #[test]
    fn only_rendered_personal_audio_is_labelled_personal_even_for_example_text() {
        for stage in [
            Stage::Idle,
            Stage::Matching,
            Stage::System,
            Stage::Switching(Fallback::Model),
        ] {
            assert_eq!(stage.report(false)["source"], "");
        }
        assert_eq!(
            Stage::Ready(Source::Matched).report(false)["source"],
            "personal"
        );
        assert_eq!(
            Stage::Ready(Source::Matched).report(true)["source"],
            "personal"
        );
        assert_eq!(
            Stage::Ready(Source::System).report(true)["source"],
            "system"
        );
        let fallback = Stage::Ready(Source::Fallback(Fallback::Synthesis)).report(false);
        assert_eq!(fallback["source"], "fallback");
        assert_eq!(fallback["reason"], "合成失败");
    }
    #[test]
    fn spanish_readback_keeps_directions_numbers_and_negation() {
        assert!(agrees_in("es", "¡Dos a la izquierda!", "2 a la izquierda."));
        assert!(!agrees_in("es", "Dos a la izquierda", "Dos a la derecha"));
        assert!(!agrees_in(
            "es",
            "Dos a la izquierda",
            "Tres a la izquierda"
        ));
        assert!(!agrees_in("es", "No dispares", "Dispares"));
        assert!(!agrees_in("es", "Sí", "Si"));
    }
    #[test]
    fn cancelling_before_system_synthesis_never_returns_a_voice() {
        let active = std::cell::Cell::new(true);
        let result = render_with_reference(
            "en",
            Err(UNAVAILABLE.into()),
            "Hello",
            &[0.1; 6400],
            || active.get(),
            |stage| {
                assert_eq!(stage, Stage::Switching(Fallback::Model));
                active.set(false);
            },
        );
        assert_eq!(result.unwrap_err(), STOP);
    }
    #[test]
    #[ignore = "requires English SAPI, uses synthetic samples in memory only"]
    fn fallback_reason_travels_with_actual_system_audio() {
        for (samples, expected) in [
            (vec![0.1; 6399], Fallback::TooShort),
            (vec![0.; 16000], Fallback::TooQuiet),
            (vec![0.1; 6400], Fallback::Model),
        ] {
            let mut stages = Vec::new();
            let (pcm, rate, source) = render_with_reference(
                "en",
                Err(UNAVAILABLE.into()),
                "Two on the left.",
                &samples,
                || true,
                |stage| stages.push(stage),
            )
            .unwrap();
            assert_eq!(stages, [Stage::Switching(expected)]);
            assert_eq!(source, Source::Fallback(expected));
            assert_eq!(rate, 22050);
            assert!(pcm.iter().any(|sample| sample.abs() > 0.01));
        }
    }
    #[test]
    fn diagnostic_compares_the_entire_expected_english_sentence() {
        assert!(agrees(
            "Two on the left. Let's go together.",
            "2 on the LEFT, let’s go together!"
        ));
        assert!(agrees(
            "Enemy on the 2nd floor",
            "Enemy on the second floor."
        ));
        assert!(!agrees("Don't defuse the bomb.", "Defuse the bomb."));
        assert!(!agrees("Turn left", "Turn right"));
        assert!(!agrees("Two on the left.", "Two on the laugh."));
        assert!(!agrees("Three enemies.", "Two enemies."));
        assert!(!agrees("", ""));
        assert!(render_with_reference(
            "en",
            Err("cancelled".into()),
            "Hello",
            &[],
            || false,
            |_| panic!()
        )
        .is_err());
    }
    #[test]
    fn voice_packets_are_bounded_and_trusted_only_after_validation() {
        assert_eq!(check_reference(&vec![0.; 16000]), Err(Fallback::TooQuiet));
        assert_eq!(check_reference(&vec![0.05; 4000]), Err(Fallback::TooShort));
        assert_eq!(
            check_reference(&vec![f32::INFINITY; 16000]),
            Err(Fallback::InvalidAudio)
        );
        assert!(check_reference(&vec![0.05; 16000]).is_ok());
        let mut packet = b"LILTPCM1".to_vec();
        packet.extend(2400u32.to_le_bytes());
        packet.extend([0.3f32.to_le_bytes(); 2400].concat());
        assert!(decode(&packet).is_ok());
        packet[12..16].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(decode(&packet).is_err());
        packet.pop();
        assert!(decode(&packet).is_err());
        assert!(decode(&[]).is_err());
    }
}
