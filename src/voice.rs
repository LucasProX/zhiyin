//! Offline Windows SAPI speech. All output stays in an in-memory PCM stream.
use windows::{
    core::{w, Error, GUID, HSTRING, PCWSTR},
    Win32::{
        Foundation::{HGLOBAL, RPC_E_CHANGED_MODE},
        Media::{
            Audio::WAVEFORMATEX,
            Speech::{
                ISpObjectTokenCategory, ISpStream, ISpVoice, SpObjectTokenCategory, SpStream,
                SpVoice, SPCAT_VOICES, SPF_IS_NOT_XML,
            },
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize,
            StructuredStorage::CreateStreamOnHGlobal, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
            STREAM_SEEK_END, STREAM_SEEK_SET,
        },
    },
};

const RATE: u32 = 22050;
// SPDFID_WaveFormatEx from the Windows SDK's sapi.idl.
const PCM_FORMAT: GUID = GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: only constructed for successful CoInitializeEx calls on this thread.
        unsafe { CoUninitialize() }
    }
}

/// Render plain English text without invoking the system playback device.
pub fn synthesize(text: &str) -> Result<(Vec<f32>, u32), String> {
    render(text, Voice::English).map(|pcm| (pcm, RATE))
}

/// Generate synthetic clips for optional offline regression tests.
#[allow(dead_code)]
pub fn synthesize_mandarin(text: &str) -> Result<Vec<f32>, String> {
    render(text, Voice::MandarinDemo)
}

#[derive(Clone, Copy)]
enum Voice {
    English,
    MandarinDemo,
}

fn render(text: &str, target: Voice) -> Result<Vec<f32>, String> {
    // SAPI voice attributes use hexadecimal LCIDs. Prefer US English for
    // output and a mainland Mandarin voice for the simplified Chinese demo.
    let (label, rate, languages, missing): (&str, u32, &[PCWSTR], &str) = match target {
        Voice::English => (
            "英语",
            RATE,
            &[
                w!("Language=409"),
                w!("Language=809"),
                w!("Language=C09"),
                w!("Language=1009"),
                w!("Language=4009"),
            ],
            "Windows 缺少英语朗读语音，请先安装英语语音包",
        ),
        Voice::MandarinDemo => (
            "中文示例",
            16_000,
            &[w!("Language=804"), w!("Language=1004")],
            "试听示例需要 Windows 中文（普通话）桌面语音。你仍可按住按钮说中文。",
        ),
    };
    let voice_error = |error: Error| format!("{label}语音合成失败（{}）", error.code());
    let text = text.trim();
    if text.is_empty() || text.contains('\0') {
        return Err(format!("没有可朗读的{label}内容"));
    }
    let phrase = HSTRING::from(text);

    // SAFETY: COM objects never cross threads. They drop before the apartment guard.
    // A host that already owns an STA can use the same synchronous SAPI calls.
    let samples = unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _com = if hr == RPC_E_CHANGED_MODE {
            None
        } else {
            hr.ok().map_err(voice_error)?;
            Some(Apartment)
        };
        let category: ISpObjectTokenCategory =
            CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_INPROC_SERVER)
                .map_err(voice_error)?;
        category.SetId(SPCAT_VOICES, false).map_err(voice_error)?;
        let mut token = None;
        for &language in languages {
            let available = category
                .EnumTokens(language, PCWSTR::null())
                .map_err(voice_error)?;
            available.Next(1, &mut token, None).map_err(voice_error)?;
            if token.is_some() {
                break;
            }
        }
        let token = token.ok_or(missing)?;
        let voice: ISpVoice =
            CoCreateInstance(&SpVoice, None, CLSCTX_INPROC_SERVER).map_err(voice_error)?;
        voice.SetVoice(&token).map_err(voice_error)?;
        if matches!(target, Voice::MandarinDemo) {
            voice.SetRate(0).map_err(voice_error)?;
        }

        let memory = CreateStreamOnHGlobal(HGLOBAL::default(), true).map_err(voice_error)?;
        let audio: ISpStream =
            CoCreateInstance(&SpStream, None, CLSCTX_INPROC_SERVER).map_err(voice_error)?;
        let format = WAVEFORMATEX {
            wFormatTag: 1,
            nChannels: 1,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * 2,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        audio
            .SetBaseStream(&memory, &PCM_FORMAT, &format)
            .map_err(voice_error)?;
        voice.SetOutput(&audio, false).map_err(voice_error)?;
        // Translations are untrusted text. Never interpret SSML, tags or file paths.
        voice
            .Speak(PCWSTR(phrase.as_ptr()), SPF_IS_NOT_XML.0 as u32, None)
            .map_err(voice_error)?;

        let mut size = 0;
        memory
            .Seek(0, STREAM_SEEK_END, Some(&mut size))
            .map_err(voice_error)?;
        if size == 0 || size % 2 != 0 || size > u64::from(rate) * 2 * 120 {
            return Err(format!("{label}语音数据长度异常"));
        }
        memory.Seek(0, STREAM_SEEK_SET, None).map_err(voice_error)?;
        let mut pcm = vec![0i16; size as usize / 2];
        let mut bytes_read = 0;
        // The buffer is exactly 'size' bytes, 16-bit signed PCM on Windows.
        memory
            .Read(pcm.as_mut_ptr().cast(), size as u32, Some(&mut bytes_read))
            .ok()
            .map_err(voice_error)?;
        if u64::from(bytes_read) != size {
            return Err(format!("{label}语音数据不完整"));
        }
        pcm
    };
    let first = samples
        .iter()
        .position(|x| x.unsigned_abs() > 32)
        .ok_or_else(|| format!("{label}语音未生成可听内容"))?;
    let pcm = match target {
        // Keep the demo's original lead-in and trailing silence for VAD.
        Voice::MandarinDemo => &samples[..],
        Voice::English => {
            // Keep consonants while shortening the stock SAPI pause.
            let end = samples
                .iter()
                .rposition(|x| x.unsigned_abs() > 32)
                .unwrap_or(first)
                + 1;
            let start = first.saturating_sub(rate as usize / 50);
            let end = (end + rate as usize / 20).min(samples.len());
            &samples[start..end]
        }
    };
    Ok(pcm.iter().map(|&s| f32::from(s) / 32768.0).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_embedded_nul_are_rejected() {
        assert!(synthesize("  ").is_err());
        assert!(synthesize("Stop\0Go").is_err());
        assert!(synthesize_mandarin("  ").is_err());
        assert!(synthesize_mandarin("左\0右").is_err());
    }

    #[test]
    #[ignore = "requires a Mandarin SAPI desktop voice, no sound is played"]
    fn windows_synthesizes_demo_in_memory() {
        let pcm = synthesize_mandarin("左边有两个人，我们一起过去。").unwrap();
        assert!((16_000..16_000 * 12).contains(&pcm.len()));
        assert!(pcm.iter().all(|v| (-1.0..=1.0).contains(v)));
        assert!(pcm.iter().any(|x| x.abs() > 0.01));
    }

    #[test]
    #[ignore = "requires an English SAPI desktop voice, no sound is played"]
    fn windows_synthesizes_english_in_memory() {
        let (pcm, rate) = synthesize("Watch the stairs. Two on the left!").unwrap();
        assert_eq!(rate, RATE);
        assert!((rate as usize / 2..rate as usize * 10).contains(&pcm.len()));
        assert!(pcm.iter().all(|v| (-1.0..=1.0).contains(v)));
        assert!(pcm.iter().any(|x| x.abs() > 0.01));
        println!("SAPI: {} mono frames at {} Hz", pcm.len(), rate);
    }
}
