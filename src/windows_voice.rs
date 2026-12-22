//! Installed Windows Runtime voices. No player, output device or SSML is involved.
use std::{io::Cursor, sync::mpsc, thread, time::Duration};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Media::SpeechSynthesis::{SpeechSynthesizer, VoiceInformation},
    Storage::Streams::{Buffer, DataReader, InputStreamOptions},
    Win32::{
        System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    },
};

const FAILED: &str = "Windows 语音合成失败，请检查已安装的朗读语音";
const MISSING: &str = "请在 Windows 语音设置中添加该语言的朗读语音，再返回重试";
const BAD: &str = "Windows 未生成有效的语音";

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: each guard follows a successful RoInitialize on this thread.
        unsafe { RoUninitialize() }
    }
}

// WinRT async results are awaited only in their own MTA. Don't change the
// caller's apartment, and bound its wait if a system voice stops responding.
fn in_mta<T: Send + 'static>(
    seconds: u64,
    run: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("zhiyin-windows-voice".into())
        .spawn(move || {
            // SAFETY: the new thread owns this apartment for its lifetime.
            let result = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
                .map_err(|_| FAILED.to_owned())
                .and_then(|()| {
                    let _apartment = Apartment;
                    run()
                });
            let _ = tx.send(result);
        })
        .map_err(|_| FAILED)?;
    rx.recv_timeout(Duration::from_secs(seconds))
        .map_err(|_| "Windows 语音服务响应超时，请重试")?
}

fn short_code(tag: &str) -> Option<String> {
    let primary = tag.split(['-', '_']).next()?.to_ascii_lowercase();
    if primary.len() != 2 || !primary.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    Some(match primary.as_str() {
        "nb" | "nn" => "no".to_owned(),
        "iw" => "he".to_owned(),
        _ => primary,
    })
}

fn voices() -> Result<Vec<(String, VoiceInformation)>, String> {
    let list = SpeechSynthesizer::AllVoices().map_err(|_| FAILED)?;
    let mut entries = Vec::new();
    for i in 0..list.Size().map_err(|_| FAILED)? {
        let Ok(voice) = list.GetAt(i) else { continue };
        let Ok(tag) = voice.Language() else { continue };
        if let Some(lang) = short_code(&tag.to_string_lossy()) {
            entries.push((lang, voice));
        }
    }
    Ok(entries)
}

pub(crate) fn installed() -> Vec<String> {
    in_mta(3, || {
        let mut codes: Vec<_> = voices()?.into_iter().map(|(code, _)| code).collect();
        codes.sort_unstable();
        codes.dedup();
        Ok(codes)
    })
    .unwrap_or_default()
}

pub(crate) fn synthesize(lang: &str, text: &str) -> Result<(Vec<f32>, u32), String> {
    let lang = short_code(lang).ok_or(MISSING)?;
    let text = text.trim();
    if text.is_empty() || text.len() > 1400 || text.contains('\0') {
        return Err("译文为空或过长，请分成短句".into());
    }
    let text = text.to_owned();
    in_mta(12, move || {
        let (_, voice) = voices()?
            .into_iter()
            .find(|(code, _)| code == &lang)
            .ok_or(MISSING)?;
        let synth = SpeechSynthesizer::new().map_err(|_| FAILED)?;
        synth.SetVoice(&voice).map_err(|_| FAILED)?;
        // This API treats the entire translation as plain text, not XML.
        let stream = synth
            .SynthesizeTextToStreamAsync(&HSTRING::from(text))
            .and_then(|operation| operation.join())
            .map_err(|_| FAILED)?;
        let size = stream.Size().map_err(|_| BAD)?;
        if !(44..=16 * 1024 * 1024).contains(&size) {
            return Err(BAD.into());
        }
        let size = size as u32;
        stream.Seek(0).map_err(|_| BAD)?;
        let buffer = Buffer::Create(size).map_err(|_| BAD)?;
        let data = stream
            .ReadAsync(&buffer, size, InputStreamOptions::None)
            .and_then(|operation| operation.join())
            .map_err(|_| BAD)?;
        if data.Length().map_err(|_| BAD)? != size {
            return Err(BAD.into());
        }
        let reader = DataReader::FromBuffer(&data).map_err(|_| BAD)?;
        let mut wav = vec![0u8; size as usize];
        reader.ReadBytes(&mut wav).map_err(|_| BAD)?;
        let _ = reader.Close();
        let _ = stream.Close();
        let _ = synth.Close();
        decode(&wav)
    })
}

fn decode(wav: &[u8]) -> Result<(Vec<f32>, u32), String> {
    let input = hound::WavReader::new(Cursor::new(wav)).map_err(|_| BAD)?;
    let spec = input.spec();
    let rate = spec.sample_rate;
    let channels = usize::from(spec.channels);
    if !(8_000..=48_000).contains(&rate)
        || !(1..=2).contains(&channels)
        || spec.sample_format != hound::SampleFormat::Int
        || spec.bits_per_sample != 16
        || input.duration() > rate * 60
    {
        return Err(BAD.into());
    }
    let mut samples = input.into_samples::<i16>();
    let mut pcm = Vec::new();
    while let Some(sample) = samples.next() {
        let left = f32::from(sample.map_err(|_| BAD)?);
        let mono = if channels == 2 {
            let right = f32::from(samples.next().ok_or(BAD)?.map_err(|_| BAD)?);
            (left + right) * 0.5
        } else {
            left
        };
        pcm.push(mono / 32768.);
    }
    if pcm.len() < rate as usize / 20 || !pcm.iter().any(|v| v.abs() > 0.002) {
        return Err(BAD.into());
    }
    Ok((pcm, rate))
}

pub(crate) fn settings() -> Result<(), String> {
    // SAFETY: only this fixed, NUL-terminated Windows Settings URI is opened.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("ms-settings:speech"),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as isize <= 32 {
        return Err("无法打开设置，请手动打开 Windows 设置中的「时间和语言 → 语音」".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_tags_are_normalized_and_invalid_input_rejected() {
        assert_eq!(short_code("nb-NO").as_deref(), Some("no"));
        assert_eq!(short_code("JA-JP").as_deref(), Some("ja"));
        assert_eq!(short_code("KO_kr").as_deref(), Some("ko"));
        assert_eq!(short_code(""), None);
        assert!(synthesize("invalid", "test").is_err());
        assert!(synthesize("en", " \0").is_err());
        assert!(decode(&[0; 44]).is_err());
    }
}
