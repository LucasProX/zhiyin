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
const MISSING: &str = "翻译组件不完整，请重新选择目标语言并下载缺少的组件";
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
        let code = |s: &str| crate::catalog::find(s).map(|item| item.code);
        let pair = Self {
            from: code(from)?,
            to: code(to)?,
        };
        (pair.from != pair.to
            && crate::catalog::input(pair.from)
            && crate::catalog::output(pair.to))
        .then_some(pair)
    }
    pub fn ready(self) -> bool {
        if crate::packs::Component::Recognition.path().is_none() || !language_voice::ready(self.to)
        {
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
        if self.from == "zh" {
            return audio::demo();
        }
        let text = crate::catalog::find(self.from)
            .filter(|item| crate::catalog::output(item.code) && !item.example.is_empty())
            .ok_or("此输入语言暂无示例，请按住说话")?
            .example;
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
        let mut english = speech::english_pivot(samples, self.from, &active)?;
        if self.from == "ru" {
            english = clarify_direction(english);
        }
        match worker.as_mut() {
            Some(w) => w.translate(&english, active),
            None => Ok(english),
        }
    }
}

// Whisper can render a Russian location-first callout as "Left 2 players".
// Expand only that complete clause. "2 players left" is a remaining count.
fn clarify_direction(text: String) -> String {
    let clause = text.split([',', '.', '!', '?', ';']).next().unwrap_or("");
    let mut words = clause.split_whitespace();
    let (Some(side), Some(count), Some(unit), None) =
        (words.next(), words.next(), words.next(), words.next())
    else {
        return text;
    };
    let direction = match side.to_ascii_lowercase().as_str() {
        "left" => "left",
        "right" => "right",
        _ => return text,
    };
    let numeric = matches!(count.parse::<u8>(), Ok(1..=99))
        || matches!(
            count.to_ascii_lowercase().as_str(),
            "one" | "two" | "three" | "four" | "five" | "six" | "seven" | "eight" | "nine" | "ten"
        );
    if numeric
        && matches!(
            unit.to_ascii_lowercase().as_str(),
            "person"
                | "people"
                | "player"
                | "players"
                | "enemy"
                | "enemies"
                | "man"
                | "men"
                | "opponent"
                | "opponents"
        )
    {
        return format!("On the {direction}, {}", text[side.len()..].trim_start());
    }
    text
}

#[cfg(test)]
#[test]
fn russian_directions_keep_counts_and_punctuation() {
    for (input, expected) in [
        (
            "Left 2 people, I need help.",
            "On the left, 2 people, I need help.",
        ),
        ("Right three enemies!", "On the right, three enemies!"),
        ("Two people left.", "Two people left."),
        ("Left two people behind.", "Left two people behind."),
        ("I left 2 players.", "I left 2 players."),
        ("Left 2 bullets.", "Left 2 bullets."),
    ] {
        assert_eq!(clarify_direction(input.into()), expected);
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
/// A local diagnostic. Never decrypt the user's sample, play audio, install
/// packs or capture input. Each installed output goes through its own worker.
pub(crate) fn check_voices() -> Result<serde_json::Value, String> {
    let mut cases = Vec::new();
    let reference = audio::demo()?;
    for lang in crate::catalog::ALL
        .iter()
        .filter(|lang| crate::catalog::output(lang.code))
    {
        let code = lang.code;
        let personal = crate::catalog::supports_personal(code);
        let mut row = serde_json::json!({"code":code, "personal":personal});
        if language_voice::ready(code) {
            match language_voice::synthesize(code, lang.example) {
                Ok((pcm, rate)) => {
                    row["defaultMs"] = serde_json::json!(pcm.len() * 1000 / rate as usize)
                }
                Err(e) => row["error"] = serde_json::json!(e),
            }
        }
        if personal && crate::personal::available_for(code) {
            let result = crate::personal::Pending::prepare_for(code)
                .and_then(|w| w.render(crate::personal::example(code), &reference, || true));
            match result {
                Ok((pcm, rate)) => {
                    row["personalMs"] = serde_json::json!(pcm.len() * 1000 / rate as usize)
                }
                Err(e) => row["personalError"] = serde_json::json!(e),
            }
        }
        cases.push(row);
    }
    Ok(
        serde_json::json!({"captureStarted":false,"playbackStarted":false,"synthetic":true,"cases":cases}),
    )
}

pub(crate) fn check(russian: bool) -> Result<serde_json::Value, String> {
    let mut cases = Vec::new();
    let mut russian_sample = None;
    let directions: &[(&str, &str)] = if russian {
        &[
            ("zh", "ru"),
            ("ru", "zh"),
            ("en", "ru"),
            ("ru", "en"),
            ("es", "ru"),
            ("ru", "es"),
        ]
    } else {
        &[("zh", "es"), ("es", "zh")]
    };
    for &(from, to) in directions {
        let pair = Pair::parse(from, to).ok_or(FAILED)?;
        if !pair.ready() {
            return Err(MISSING.into());
        }
        // Compare all three Russian directions against the same utterance.
        // Piper varies pronunciation slightly on successive renders.
        let data = if from == "ru" {
            if russian_sample.is_none() {
                russian_sample = Some(pair.demo(|| true)?);
            }
            russian_sample.clone().ok_or(FAILED)?
        } else {
            pair.demo(|| true)?
        };
        let text = pair.translate(&data, || true)?;
        if to == "ru" && !text.chars().any(|c| ('\u{0400}'..='\u{04ff}').contains(&c)) {
            return Err("示例没有生成俄语译文".into());
        }
        if from == "ru" && to == "zh" && !(text.contains('左') && text.contains('帮')) {
            return Err(format!("俄语示例的方向或求助信息缺失（{text}）"));
        }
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
