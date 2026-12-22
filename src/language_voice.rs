//! Piper speech runs out of process with the same pinned sherpa-onnx ABI
//! as Pocket TTS. Only plain UTF-8 text and PCM are exchanged over pipes.
use super::{
    checked_files, decode, directory, read_number, runtime, symbol, valid_output, Config, Create,
    Destroy, DestroyAudio, Generate, Generation, Pending, MAX_OUTPUT, PINNED,
};
use crate::packs::Component;
use std::{
    ffi::{c_char, c_void, CString},
    io::{Read, Write},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const UNAVAILABLE: &str = "语音包缺失或不完整，请修复安装";
const BAD: &str = "合成失败，本句未发送";
const CANCEL: &str = "已取消语音合成";
type Pin = (&'static str, u64, &'static str);
pub(crate) const ES_FILES: &[Pin] = &piper_files(
    (
        "es_ES-davefx-medium.onnx",
        18579718,
        "5BCC8B713ACA175A262C793454B46082D457054A1CBDC3D18590E0A7CB5CCA5A",
    ),
    (
        "espeak-ng-data/es_dict",
        49252,
        "3FA93E251EAB80838A2D6207EE58C9C847270A65FE3FAE98850E0185B5A2186C",
    ),
    (
        "espeak-ng-data/lang/roa/es",
        63,
        "966AA015EA5646D79F0CA4807CF5DA7339AABD3782B55CFA5EB0D8C3FC8FC588",
    ),
);
pub(crate) const RU_FILES: &[Pin] = &piper_files(
    (
        "ru_RU-dmitri-medium.onnx",
        18_579_710,
        "E8B5EB00ABA2B96497361C1AC11AD7F6C19E4F92FB25099AFD589F1D4AC5CCC6",
    ),
    (
        "espeak-ng-data/ru_dict",
        8_532_392,
        "F0F6181BBBF9E53CD1E8F9D26BDE8FC62119C4F78181948F961CB29866E5E585",
    ),
    (
        "espeak-ng-data/lang/zle/ru",
        57,
        "9F52D00A279AAEAA45A786B4FD3A98B34E95FEDBF823F8CDB9FECC1339751D3A",
    ),
);

// Both upstream archives use byte-identical phoneme tables and English data.
// Keep a separate, independently verifiable directory for each installed voice.
const fn piper_files(model: Pin, dictionary: Pin, language: Pin) -> [Pin; 11] {
    [
        model,
        dictionary,
        language,
        (
            "tokens.txt",
            907,
            "2619C1A9DE1BCF928162F40C583CAF39368CFD6B2340C7BCAD51DC634411EC36",
        ),
        (
            "espeak-ng-data/en_dict",
            166944,
            "71BD330BA8A2E3E8076E631508208EF49449D6147C17B7BD2B4B1E1468292E35",
        ),
        (
            "espeak-ng-data/intonations",
            2040,
            "3F8AF65FD3EDA9759A10F021D61361C120871F463515229C925995C7F90918CC",
        ),
        (
            "espeak-ng-data/phondata",
            550424,
            "4E0288957874029A8C3C9F41A8F517AD4BF18127046DECBDD4B9D1D6807CE3A3",
        ),
        (
            "espeak-ng-data/phonindex",
            39074,
            "3CA7B8FA3B42624E4B0F152707E7A39245FCE569AA99EA47C055D9E622FCF0C4",
        ),
        (
            "espeak-ng-data/phontab",
            55796,
            "886F3FA402CB0BA73D483AA8AD000AF47A6B7CC06293C75A97913FBA68A530F6",
        ),
        (
            "espeak-ng-data/lang/gmw/en",
            140,
            "4605D5330801DE3641C6E366D15F129EA1F5FFBCE8722642ABA01ACE07AB9C83",
        ),
        (
            "espeak-ng-data/lang/gmw/en-US",
            257,
            "41534C2A22DF5DD4F1052FF9E1A33A3EA7BFF5A26B5C02BDAD5BA8DDB7524704",
        ),
    ]
}

struct Piper {
    code: [u8; 2],
    label: &'static str,
    component: Component,
}
impl Piper {
    fn from_code(code: &[u8]) -> Option<Self> {
        let lang = std::str::from_utf8(code).ok()?;
        let component = Component::voice(lang)?;
        let label = crate::catalog::name(lang);
        Some(Self {
            code: code.try_into().ok()?,
            label,
            component,
        })
    }
    fn ready(&self) -> bool {
        self.component.path().is_some() && crate::packs::runtime_ready()
    }
}

fn libraries() -> impl Iterator<Item = &'static (&'static str, u64, &'static str)> {
    PINNED.iter().filter(|(name, _, _)| name.ends_with(".dll"))
}

pub(crate) fn ready(lang: &str) -> bool {
    match lang {
        "zh" | "en" => true, // Windows desktop voice selection is checked by SAPI at render time.
        _ if crate::catalog::system(lang) => {
            crate::windows_voice::installed().iter().any(|v| v == lang)
        }
        _ => Piper::from_code(lang.as_bytes()).is_some_and(|voice| voice.ready()),
    }
}

#[allow(dead_code)]
pub(crate) fn synthesize(lang: &str, text: &str) -> Result<(Vec<f32>, u32), String> {
    synthesize_while(lang, text, || true)
}

pub(crate) fn synthesize_while(
    lang: &str,
    text: &str,
    active: impl Fn() -> bool,
) -> Result<(Vec<f32>, u32), String> {
    if !active() {
        return Err(CANCEL.into());
    }
    let text = text.trim();
    if text.is_empty() || text.len() > 1400 || text.contains('\0') {
        return Err("译文为空或过长，请分成短句".into());
    }
    let result = match lang {
        "zh" => crate::voice::synthesize_mandarin(text)
            .map(|pcm| (pcm, 16_000))
            .map_err(|_| "中文合成失败，请检查 Windows 普通话桌面语音".to_owned()),
        "en" => crate::voice::synthesize(text),
        _ if crate::catalog::system(lang) => crate::windows_voice::synthesize(lang, text),
        _ => {
            let voice = Piper::from_code(lang.as_bytes()).ok_or("没有该语言的本地语音包")?;
            piper(&voice, text, &active).map_err(|why| {
                if why == CANCEL {
                    why
                } else {
                    format!("{}{why}", voice.label)
                }
            })
        }
    };
    if !active() {
        return Err(CANCEL.into());
    }
    result
}

fn piper(voice: &Piper, text: &str, active: &impl Fn() -> bool) -> Result<(Vec<f32>, u32), String> {
    if !voice.ready() {
        return Err(UNAVAILABLE.into());
    }
    let child = Command::new(std::env::current_exe().map_err(|_| UNAVAILABLE)?)
        .arg("--piper-voice-worker")
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| UNAVAILABLE)?;
    let mut child = Pending(child);
    // The bounded input fits in the Windows anonymous pipe before ORT loads.
    let mut input = child.0.stdin.take().ok_or(BAD)?;
    input
        .write_all(&voice.code)
        .and_then(|_| input.write_all(&(text.len() as u32).to_le_bytes()))
        .and_then(|_| input.write_all(text.as_bytes()))
        .map_err(|_| BAD)?;
    drop(input);
    let output = child.0.stdout.take().ok_or(BAD)?;
    let deadline = Instant::now() + Duration::from_secs(12);
    thread::scope(|scope| {
        let reader = scope.spawn(move || {
            let mut bytes = Vec::new();
            output
                .take((MAX_OUTPUT * 4 + 13) as u64)
                .read_to_end(&mut bytes)
                .map(|_| bytes)
        });
        loop {
            if !active() || Instant::now() > deadline {
                let _ = child.0.kill();
                return Err(if active() {
                    "合成超时".into()
                } else {
                    CANCEL.into()
                });
            }
            match child.0.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(Some(_)) => return Err(BAD.into()),
                Ok(None) => thread::sleep(Duration::from_millis(6)),
                Err(_) => {
                    let _ = child.0.kill();
                    return Err(BAD.into());
                }
            }
        }
        let bytes = reader.join().ok().and_then(Result::ok).ok_or(BAD)?;
        // Same framed float payload and peak limits as the English worker,
        // with the sample rate verified against the Piper model below.
        let (pcm, _) = decode(&bytes).map_err(|_| BAD)?;
        Ok((pcm, voice.component.rate()))
    })
}

#[repr(C)]
struct Vits {
    model: *const c_char,
    lexicon: *const c_char,
    tokens: *const c_char,
    data_dir: *const c_char,
    noise: f32,
    duration_noise: f32,
    length_scale: f32,
    padding: u32,
    dictionary: *const c_char,
}

pub(crate) fn worker() -> Result<(), String> {
    let mut pipe = std::io::stdin().lock();
    let mut code = [0; 2];
    pipe.read_exact(&mut code).map_err(|_| BAD)?;
    let voice = Piper::from_code(&code).ok_or(UNAVAILABLE)?;
    let n = read_number(&mut pipe)?;
    if !(1..=1400).contains(&n) {
        return Err(BAD.into());
    }
    let mut text = vec![0; n];
    pipe.read_exact(&mut text).map_err(|_| BAD)?;
    let text = CString::new(String::from_utf8(text).map_err(|_| BAD)?).map_err(|_| BAD)?;
    let root = voice.component.path().ok_or(UNAVAILABLE)?;
    let dll = directory().ok_or(UNAVAILABLE)?;
    let files = voice.component.pins();
    let _assets = checked_files(&root, &files)?;
    let name = files
        .iter()
        .find(|f| f.0.ends_with(".onnx"))
        .ok_or(UNAVAILABLE)?
        .0;
    let model = CString::new(name).map_err(|_| UNAVAILABLE)?;
    let pins: Vec<_> = libraries().copied().collect();
    let _runtime = checked_files(&dll, &pins)?;
    let h = runtime(&dll)?;
    // The worker is disposable. Relative model paths also work under a
    // non-ASCII Windows profile, without changing the main process's cwd.
    std::env::set_current_dir(&root).map_err(|_| UNAVAILABLE)?;
    // SAFETY: identical C ABI to the hash-pinned x64 API loaded by personal.
    let (create, generate, release, destroy) = unsafe {
        (
            std::mem::transmute::<*const c_void, Create>(symbol(h, c"SherpaOnnxCreateOfflineTts")?),
            std::mem::transmute::<*const c_void, Generate>(symbol(
                h,
                c"SherpaOnnxOfflineTtsGenerateWithConfig",
            )?),
            std::mem::transmute::<*const c_void, DestroyAudio>(symbol(
                h,
                c"SherpaOnnxDestroyOfflineTtsGeneratedAudio",
            )?),
            std::mem::transmute::<*const c_void, Destroy>(symbol(
                h,
                c"SherpaOnnxDestroyOfflineTts",
            )?),
        )
    };
    let vits = Vits {
        model: model.as_ptr(),
        lexicon: c"".as_ptr(),
        tokens: c"tokens.txt".as_ptr(),
        data_dir: if files.iter().any(|p| p.0.starts_with("espeak-ng-data/")) {
            c"espeak-ng-data".as_ptr()
        } else {
            c"".as_ptr()
        },
        noise: 0.667,
        duration_noise: 0.8,
        length_scale: 1.0,
        padding: 0,
        dictionary: std::ptr::null(),
    };
    // All fields, including x64 padding, are explicitly initialized.
    let mut config: Config = unsafe { std::mem::zeroed() };
    config.vits = unsafe { std::mem::transmute::<Vits, [u64; 7]>(vits) };
    config.threads = thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 4)) as i32;
    config.provider = c"cpu".as_ptr();
    config.max_sentences = 1;
    config.silence = 0.7;
    let tts = unsafe { create(&config) };
    if tts.is_null() {
        return Err(UNAVAILABLE.into());
    }
    let mut request: Generation = unsafe { std::mem::zeroed() };
    request.silence = 0.7;
    request.speed = 1.0;
    let generated = unsafe {
        generate(
            tts,
            text.as_ptr(),
            &request,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    let result = (|| {
        let audio = unsafe { generated.as_ref() }.ok_or(BAD)?;
        if audio.samples.is_null()
            || audio.rate != voice.component.rate() as i32
            || !(2400..=MAX_OUTPUT).contains(&(audio.n as usize))
        {
            return Err(BAD.to_owned());
        }
        let pcm = unsafe { std::slice::from_raw_parts(audio.samples, audio.n as usize) };
        if !valid_output(pcm) {
            return Err(BAD.into());
        }
        let bytes = unsafe {
            std::slice::from_raw_parts(audio.samples.cast::<u8>(), std::mem::size_of_val(pcm))
        };
        let mut out = std::io::stdout().lock();
        out.write_all(b"LILTPCM1")
            .and_then(|_| out.write_all(&audio.n.to_le_bytes()))
            .and_then(|_| out.write_all(bytes))
            .and_then(|_| out.flush())
            .map_err(|_| BAD.to_owned())
    })();
    unsafe {
        if !generated.is_null() {
            release(generated);
        }
        destroy(tts);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn piper_routes_only_explicit_languages_to_matching_assets() {
        for (code, model, dictionary) in [
            (b"ru", "ru_RU-dmitri-medium.onnx", "espeak-ng-data/ru_dict"),
            (b"es", "es_ES-davefx-medium.onnx", "espeak-ng-data/es_dict"),
        ] {
            let voice = Piper::from_code(code).unwrap();
            assert_eq!(&voice.code, code);
            let files = voice.component.pins();
            assert_eq!(
                files
                    .iter()
                    .map(|p| p.0)
                    .filter(|name| name.ends_with(".onnx"))
                    .collect::<Vec<_>>(),
                [model]
            );
            assert!(files.iter().any(|p| p.0 == dictionary));
        }
        assert!(Piper::from_code(b"zh").is_none());
        assert!(Piper::from_code(b"ru-RU").is_none());
        assert_eq!(
            synthesize_while("ru", "Привет", || false).unwrap_err(),
            CANCEL
        );
    }
}
