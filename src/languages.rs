//! The selected direction is fixed for each utterance. Whisper produces
//! English text, optionally followed by a local CTranslate2 translation.
use crate::{audio, language_voice, speech};
use std::{
    io::{Read, Write},
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
const RUNNER: &str = include_str!("translate_local.py");
const MISSING: &str = "本地翻译包不完整，请使用完整的离线版";
const FAILED: &str = "离线翻译未完成，请换个短句重试";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pair {
    pub from: &'static str,
    pub to: &'static str,
}
impl Default for Pair {
    fn default() -> Self {
        Self {
            from: "zh",
            to: "en",
        }
    }
}
impl Pair {
    pub fn parse(from: &str, to: &str) -> Option<Self> {
        let code = |s: &str| ["zh", "es", "en"].into_iter().find(|v| *v == s);
        let pair = Self {
            from: code(from)?,
            to: code(to)?,
        };
        (pair.from != pair.to).then_some(pair)
    }
    pub fn ready(self) -> bool {
        if !language_voice::ready(self.to) {
            return false;
        }
        if self.to == "en" {
            return true;
        }
        let Some(base) = speech::engine_dir().map(|d| d.join("languages")) else {
            return false;
        };
        base.join("runtime/python.exe").is_file()
            && crate::packs::Component::Translator.path().is_some()
            && crate::packs::translation(self.to).is_some()
    }
    pub fn demo(self, active: impl Fn() -> bool) -> Result<Vec<f32>, String> {
        let text = match self.from {
            "zh" => return audio::demo(),
            "es" => "Hay dos personas a la izquierda. Necesito ayuda.",
            _ => "There are two people on the left. Let's go together.",
        };
        let (pcm, rate) = language_voice::synthesize_while(self.from, text, active)?;
        let mut data = vec![0.; 4000];
        data.extend(audio::resample(&pcm, rate, 16_000));
        data.extend([0.; 6000]);
        Ok(data)
    }
    pub fn translate(self, samples: &[f32], active: impl Fn() -> bool) -> Result<String, String> {
        if !active() {
            return Err("翻译已取消".into());
        }
        // Load the text model in parallel with Whisper. No utterance is passed
        // on the command line or written to a temporary file.
        let mut worker = if self.to != "en" {
            Some(Worker::start(self.to)?)
        } else {
            None
        };
        let english = speech::english_pivot(samples, self.from, &active)?;
        match worker.as_mut() {
            Some(w) => w.translate(&english, active),
            None => Ok(english),
        }
    }
}

// Keep verified runtime files open without write/delete sharing for the
// lifetime of the isolated child, including the load of its native modules.
struct Worker {
    child: Child,
    _leases: Vec<std::fs::File>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
impl Worker {
    fn start(target: &str) -> Result<Self, String> {
        let root = speech::engine_dir().ok_or(MISSING)?.join("languages");
        let model = crate::packs::translation(target).ok_or(MISSING)?;
        let component = crate::packs::Component::Translator;
        let runtime = component.path().ok_or(MISSING)?;
        let leases = crate::personal::checked_files(&runtime, &component.pins())
            .map_err(|_| "翻译引擎校验失败，请修复语言包")?;
        let child = Command::new(root.join("runtime/python.exe"))
            .current_dir(&root)
            .args(["-I", "-S", "-B", "-X", "utf8", "-c", RUNNER, target])
            .arg(model)
            .arg(runtime.join("_ext.cp312-win_amd64.pyd"))
            .env("OMP_NUM_THREADS", "4")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000)
            .spawn()
            .map_err(|_| MISSING)?;
        Ok(Self {
            child,
            _leases: leases,
        })
    }
    fn translate(&mut self, text: &str, active: impl Fn() -> bool) -> Result<String, String> {
        if text.len() > 2048 {
            return Err(FAILED.into());
        }
        // Both input and output are capped below the Windows pipe capacity.
        self.child
            .stdin
            .take()
            .ok_or(FAILED)?
            .write_all(text.as_bytes())
            .map_err(|_| FAILED)?;
        let since = Instant::now();
        loop {
            if !active() {
                return Err("翻译已取消".into());
            }
            if since.elapsed() > Duration::from_secs(12) {
                return Err("本地翻译超时，请分成短句".into());
            }
            if let Some(status) = self.child.try_wait().map_err(|_| FAILED)? {
                if !status.success() {
                    return Err(FAILED.into());
                }
                break;
            }
            thread::sleep(Duration::from_millis(8));
        }
        let mut out = String::new();
        self.child
            .stdout
            .take()
            .ok_or(FAILED)?
            .take(1401)
            .read_to_string(&mut out)
            .map_err(|_| FAILED)?;
        let out = out.trim();
        if out.len() > 1400
            || out.contains(['<', '>', '\0'])
            || !out.chars().any(char::is_alphabetic)
        {
            return Err(FAILED.into());
        }
        Ok(out.to_owned())
    }
}
pub(crate) fn check() -> Result<serde_json::Value, String> {
    let mut cases = Vec::new();
    for (from, to) in [("zh", "es"), ("es", "zh")] {
        let pair = Pair::parse(from, to).ok_or(FAILED)?;
        if !pair.ready() {
            return Err(MISSING.into());
        }
        let data = pair.demo(|| true)?;
        let text = pair.translate(&data, || true)?;
        let (samples, rate) = language_voice::synthesize(to, &text)?;
        if samples.len() < rate as usize / 3 || !samples.iter().any(|x| x.abs() > 0.005) {
            return Err("未生成有效的译音".into());
        }
        cases.push(serde_json::json!({"from":from,"to":to,"text":text,"audioMs":samples.len()*1000/rate as usize}));
    }
    Ok(
        serde_json::json!({"offline":true,"captureStarted":false,"playbackStarted":false,"cases":cases}),
    )
}
