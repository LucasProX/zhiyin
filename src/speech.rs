//! Local speech recognition and translation into English for short clips.
//! PCM, transcripts and diagnostics never pass through an on-disk recording.
use std::{
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const RATE: usize = 16_000;
const CLI: &str = "whisper-cli.exe";
const MODEL: &str = "ggml-small-q5_1.bin";
const VAD: &str = "ggml-silero-v6.2.0.bin";
const SILENT: &str = "没听清这句话，请再说一次";
const STOPPED: &str = "翻译已取消";

fn has_engine(path: &Path) -> bool {
    [
        CLI,
        "whisper.dll",
        "ggml.dll",
        "ggml-base.dll",
        "ggml-cpu-x64.dll",
    ]
    .iter()
    .all(|name| path.join(name).is_file())
}

pub(crate) fn engine_dir() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        let path = exe.parent()?.join("engine");
        if has_engine(&path) {
            return Some(path);
        }
    }
    // Never embed a local build directory or resolve tools outside the
    // installation in a distributed binary.
    #[cfg(not(feature = "distribution"))]
    {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"));
        if cfg!(any(test, debug_assertions))
            || std::env::current_exe().is_ok_and(|p| p.starts_with(workspace.join("target")))
        {
            let path = workspace.join("engine");
            if has_engine(&path) {
                return Some(path);
            }
        }
    }
    None
}

pub fn ready() -> bool {
    engine_dir().is_some()
}

fn encode_wav(samples: &[f32]) -> Result<Vec<u8>, String> {
    if samples.len() < RATE / 5 || samples.iter().any(|v| !v.is_finite()) {
        return Err(SILENT.into());
    }
    if samples.len() > 30 * RATE {
        return Err("这句话超过 30 秒，请分成两句说".into());
    }
    let peak = samples.iter().fold(0.0_f32, |p, s| p.max(s.abs()));
    if peak < 0.002 {
        return Err(SILENT.into());
    }
    // Bring up quiet mics gently. Leave a healthy input unchanged.
    let gain = (0.2 / peak).clamp(1.0, 8.0);
    let mut data = Cursor::new(Vec::with_capacity(samples.len() * 2 + 44));
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: RATE as u32,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let error = |_: hound::Error| "无法编码这段语音".to_string();
    let mut writer = hound::WavWriter::new(&mut data, spec).map_err(error)?;
    for &sample in samples {
        writer
            .write_sample(((sample * gain).clamp(-1.0, 1.0) * 32767.0).round() as i16)
            .map_err(error)?;
    }
    writer.finalize().map_err(error)?;
    Ok(data.into_inner())
}

fn clean_output(raw: &[u8], frames: usize) -> Result<String, String> {
    let decoded = String::from_utf8_lossy(raw);
    let text = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
    // Ignore non-speech tokens and unbounded decoder repetitions on noisy clips.
    if !text.chars().any(|c| c.is_ascii_alphabetic())
        || text.starts_with(['[', '(', '<'])
        || text.contains(['<', '>'])
        || text.chars().any(|c| ('\u{3400}'..='\u{9fff}').contains(&c))
        || text.split_whitespace().count() > frames * 6 / RATE + 8
    {
        return Err(SILENT.into());
    }
    // Collapse an exact duplicate sentence, not intentional calls like “go, go!”.
    if let Some((i, _)) = text.match_indices(". ").next() {
        let (one, rest) = text.split_at(i + 1);
        if one == rest.trim() && one.split_whitespace().count() >= 3 {
            return Ok(one.to_owned());
        }
    }
    Ok(text)
}

/// Converts 16 kHz mono f32 PCM. Call on a worker thread.
#[allow(dead_code)]
pub fn translate(samples: &[f32]) -> Result<String, String> {
    translate_while(samples, || true)
}

/// A false callback aborts an in-flight request, including model loading.
pub fn translate_while(samples: &[f32], active: impl Fn() -> bool) -> Result<String, String> {
    infer(samples, active, "zh", true)
}

pub(crate) fn english_pivot(
    samples: &[f32],
    language: &str,
    active: impl Fn() -> bool,
) -> Result<String, String> {
    match language {
        "zh" => translate_while(samples, active),
        code if crate::catalog::input(code) => infer(samples, active, code, true),
        _ => Err("不支持这种输入语言".into()),
    }
}

pub(crate) fn readback(samples: &[f32]) -> Result<String, String> {
    verify_english(samples, || true)
}
pub(crate) fn verify_english(samples: &[f32], active: impl Fn() -> bool) -> Result<String, String> {
    verify_spoken(samples, "en", active)
}
pub(crate) fn verify_spoken(
    samples: &[f32],
    lang: &str,
    active: impl Fn() -> bool,
) -> Result<String, String> {
    if !matches!(lang, "en" | "es") {
        return Err("无法核对该语种".into());
    }
    let mut padded = vec![0.0; RATE / 4];
    padded.extend_from_slice(samples);
    padded.resize((padded.len() + RATE / 3).max(RATE * 3), 0.);
    infer(&padded, active, lang, false)
}

// whisper-cli reads argv through the Windows ANSI code page. Keep the
// executable's directory as the working directory and omit the common
// (often non-ASCII) user profile prefix from both model arguments.
fn model_arguments<'a>(engine: &'a Path, model: &'a Path) -> (&'a Path, PathBuf) {
    for (depth, parent) in engine.ancestors().enumerate() {
        if let Ok(suffix) = model.strip_prefix(parent) {
            if suffix.as_os_str().is_ascii() {
                let mut relative = PathBuf::new();
                for _ in 0..depth {
                    relative.push("..");
                }
                return (engine, relative.join(suffix));
            }
            break;
        }
    }
    // A developer build may reside on a separate drive. Windows passes
    // the working directory as UTF-16 so file names alone remain portable.
    (model, PathBuf::new())
}

fn infer(
    samples: &[f32],
    active: impl Fn() -> bool,
    language: &str,
    use_vad: bool,
) -> Result<String, String> {
    if !active() {
        return Err(STOPPED.into());
    }
    let wav = encode_wav(samples)?;
    let dir = engine_dir().ok_or("语音引擎缺失，请重新打开知音")?;
    let model_dir = crate::packs::Component::Recognition
        .path()
        .ok_or("请先下载通用语音识别组件")?;
    let (working_dir, model_path) = model_arguments(&dir, &model_dir);
    // Whisper uses one audio context position per 20 ms. A short clip plus
    // a little padding avoids re-encoding 30 s of silence on each release.
    let ctx = (samples.len().div_ceil(320) + 108)
        .next_multiple_of(16)
        .min(1500);
    // Very short Russian calls otherwise lose initial words or repeat a
    // sentence. Keep the larger window local to that input language.
    let ctx = if language == "ru" { ctx.max(512) } else { ctx };
    let threads = thread::available_parallelism().map_or(4, |n| n.get().clamp(1, 6));
    let mut command = Command::new(dir.join(CLI));
    // The verification pass must transcribe in the actual output language.
    if use_vad && language != "en" {
        command.arg("--translate");
    }
    command
        .current_dir(working_dir)
        .arg("-m")
        .arg(model_path.join(MODEL))
        .args(["-l", language, "--no-gpu"])
        .args(["-t", &threads.to_string(), "-ac", &ctx.to_string()])
        .args(["-bs", "1", "-bo", "1", "--no-fallback", "-nt", "-np"]);
    if use_vad {
        command
            .args(["--vad", "-vm"])
            .arg(model_path.join(VAD))
            .args(["-vp", "350", "-vsd", "450", "-vspd", "180"]);
    }
    command
        .args(["-otxt", "-f", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let mut child = command.spawn().map_err(|_| "无法启动离线翻译引擎")?;
    let mut input = child.stdin.take().expect("piped stdin");
    let mut output = child.stdout.take().expect("piped stdout");
    let deadline = Instant::now() + Duration::from_secs(25);
    // Read and write concurrently. Either pipe can block during model startup,
    // so the parent remains able to cancel while waiting for the child.
    thread::scope(|scope| {
        let write = scope.spawn(move || input.write_all(&wav));
        let read = scope.spawn(move || {
            let mut result = Vec::new();
            output.read_to_end(&mut result).map(|_| result)
        });
        loop {
            let error = if !active() {
                Some(STOPPED)
            } else if Instant::now() > deadline {
                Some("翻译超时，请尝试更短的句子")
            } else {
                match child.try_wait() {
                    Ok(Some(status)) if status.success() => break,
                    Ok(Some(_)) => return Err("离线翻译引擎运行失败".to_owned()),
                    Ok(None) => None,
                    Err(_) => Some("无法读取翻译引擎状态"),
                }
            };
            if let Some(message) = error {
                let _ = child.kill();
                let _ = child.wait();
                return Err(message.to_owned());
            }
            thread::sleep(Duration::from_millis(12));
        }
        write
            .join()
            .ok()
            .and_then(Result::ok)
            .ok_or("未能传入语音")?;
        let bytes = read
            .join()
            .ok()
            .and_then(Result::ok)
            .ok_or("未能读取译文")?;
        if !active() {
            return Err(STOPPED.into());
        }
        clean_output(&bytes, samples.len())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_arguments_avoid_lossy_windows_usernames() {
        let profile = Path::new(r"C:\Users\小钱 01\AppData\Local");
        let engine = profile.join(r"zhiyin\Runtime\1.1.0-key\engine");
        let models = profile.join(r"Lilt\packs\whisper");
        let (cwd, args) = model_arguments(&engine, &models);
        assert_eq!(cwd, engine);
        assert_eq!(args, Path::new(r"..\..\..\..\Lilt\packs\whisper"));
        assert_eq!(
            model_arguments(&engine, &engine),
            (engine.as_path(), PathBuf::new())
        );
        let portable = Path::new(r"D:\程序\engine");
        assert_eq!(
            model_arguments(portable, &models),
            (models.as_path(), PathBuf::new())
        );
    }

    #[test]
    fn silence_and_invalid_audio_are_not_sent() {
        assert_eq!(translate(&vec![0.0; RATE]).unwrap_err(), SILENT);
        assert_eq!(translate(&vec![f32::NAN; RATE]).unwrap_err(), SILENT);
        assert!(translate(&[1.0; 100]).is_err());
        assert_eq!(translate_while(&[], || false).unwrap_err(), STOPPED);
    }

    #[test]
    fn cleans_junk_and_repeated_output() {
        assert!(clean_output(b" [BLANK_AUDIO]\n", RATE).is_err());
        assert!(clean_output(&b"Help! ".repeat(32), RATE).is_err());
        assert_eq!(
            clean_output(b"  Hello  there! \n", RATE).unwrap(),
            "Hello there!"
        );
        assert_eq!(
            clean_output(b"I need help. I need help.", RATE).unwrap(),
            "I need help."
        );
        assert_eq!(clean_output(b"Go, go!", RATE).unwrap(), "Go, go!");
    }

    #[test]
    #[ignore = "requires the offline engine"]
    fn smoke_translate_and_cancel() {
        let samples = crate::audio::demo().unwrap();
        let start = Instant::now();
        let result = translate(&samples).unwrap();
        eprintln!("Translated in {:?}: {}", start.elapsed(), result);
        let lower = result.to_ascii_lowercase();
        assert!(lower.contains("left") && lower.contains("two"));
        let start = Instant::now();
        assert_eq!(
            translate_while(&samples, || start.elapsed() < Duration::from_millis(30)).unwrap_err(),
            STOPPED
        );
    }
}
