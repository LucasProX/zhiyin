//! Fixed, versioned language components. The WebView can request a language,
//! never a URL, archive member, filesystem path, or arbitrary executable.
use crate::catalog_voices::VOICES;
use crate::{language_voice, pack_fetch, personal, speech};
use std::{
    fs, io,
    os::windows::{fs::MetadataExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

type Pin = (&'static str, u64, &'static str);
include!("catalog_text.rs");
include!("catalog_pocket.rs");
const RECOGNITION: &[Pin] = &[
    (
        "ggml-small-q5_1.bin",
        190_085_487,
        "AE85E4A935D7A567BD102FE55AFC16BB595BDB618E11B2FC7591BC08120411BB",
    ),
    (
        "ggml-silero-v6.2.0.bin",
        885_098,
        "2AA269B785EEB53A82983A20501DDF7C1D9C48E33AB63A41391AC6C9F7FB6987",
    ),
];
const WHISPER_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small-q5_1.bin";
const VAD_URL: &str = "https://huggingface.co/ggml-org/whisper-vad/resolve/9ffd54a1e1ee413ddf265af9913beaf518d1639b/ggml-silero-v6.2.0.bin";
const TRANSLATOR: &[Pin] = &[
    (
        "_ext.cp312-win_amd64.pyd",
        740864,
        "836188C38AD5AE850671AB6252B0173E166B3744997D4AF2AAF11A0C1672272B",
    ),
    (
        "ctranslate2.dll",
        60924928,
        "C2A933043B4DB2DE21E1DCBA94A5CFA8EF39E3DDFDFD14BE2B9BC2E1CD55BE2B",
    ),
    (
        "cudnn64_9.dll",
        438840,
        "C07CC47F2FA4A566593C7AF4AA7E57EDF09A985A0FDDD14CB8D6F456E252AF05",
    ),
    (
        "libiomp5md.dll",
        2030632,
        "0B63B72E3DB22583C64F21F4675738152ADF9674B3C47011A7ACB4744DC7D992",
    ),
];
const ES_TEXT: &[Pin] = &[
    (
        "sentencepiece.model",
        795667,
        "71790FD75854CE996BC9F7DA40FB72AF41B74296D53FEE64BCE141967E8E81B1",
    ),
    (
        "model/model.bin",
        94392546,
        "D5771F823C9DD7EEDCF9367C116AEDE65613A194F761A81826351E2BCCB194C4",
    ),
    (
        "model/shared_vocabulary.txt",
        301928,
        "E03CAF337F37B61D2E056B9CFBC5551A0C8AE7555541FBA14C067D4574DB1132",
    ),
];
const RU_TEXT: &[Pin] = &[
    (
        "sentencepiece.model",
        943491,
        "CDD7FD3F6B069CD1BAA90D95682EC6851119AE0D734438BA85D3678B2F1E2A66",
    ),
    (
        "model/config.json",
        188,
        "3F1A3CC20B961C1FE0E6007E8CA663730C4A8B82FA54073FDE03EDF1402C6726",
    ),
    (
        "model/model.bin",
        214346964,
        "C262CCE6A506447D4B3C7A899787694DF13783340BA67F0DF3ECBF046AE27924",
    ),
    (
        "model/shared_vocabulary.json",
        1207938,
        "5E39116C77F19B90841F9B0D0DBE4E38ECF6EADD43DFF40EA1415104F441C720",
    ),
];
const ZH_TEXT: &[Pin] = &[
    (
        "sentencepiece.model",
        806370,
        "872224B85A11EDC9D769A94949FD387B67EA85B50708DB9F91F32F5B497A9AF3",
    ),
    (
        "model/config.json",
        216,
        "3A8660F12559A223969532FF191E5E6F50D4FF24164517EDBD6A5090DC5144C6",
    ),
    (
        "model/model.bin",
        82713318,
        "1A039114D9456B6528FABB65B455B6F156319634A0F984B1F6018F7737D67598",
    ),
    (
        "model/shared_vocabulary.json",
        1367577,
        "C0B6E24705EC0489D5B810DE365959C1013AECD644CFECA161B54EA1DF6A7DC0",
    ),
];
const ES_ROOT: &str = "https://huggingface.co/haex-space/pocket-tts-sherpa-onnx/resolve/d8f5915ed8bd94e1aa3dbd5a219360b3bb966190/es/";
const CANCEL: &str = "下载已取消";
const IO_ERROR: &str = "无法安装语言包，请检查磁盘空间和文件权限";
const INVALID: &str = "文件校验失败，未启用该组件。请重新下载";
const REPARSE: u32 = 0x400;

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub(crate) enum Component {
    Recognition,
    Callouts,
    Translator,
    SpanishText,
    RussianText,
    ChineseText,
    SpanishVoice,
    RussianVoice,
    EnglishMatch,
    SpanishMatch,
    Text(&'static str),
    Piper(usize),
    Pocket(&'static str),
}
struct Archive {
    url: &'static str,
    bytes: u64,
    sha: &'static str,
    prefix: &'static str,
    notices: &'static [&'static str],
}
impl Component {
    pub(crate) fn personal(lang: &str) -> Option<Self> {
        match lang {
            "en" => Some(Self::EnglishMatch),
            "es" => Some(Self::SpanishMatch),
            _ => crate::catalog::find(lang)
                .filter(|l| pocket(l.code).is_some())
                .map(|l| Self::Pocket(l.code)),
        }
    }
    pub(crate) fn text(lang: &str) -> Option<Self> {
        match lang {
            "es" => Some(Self::SpanishText),
            "ru" => Some(Self::RussianText),
            "zh" => Some(Self::ChineseText),
            _ => TEXT_CODES
                .iter()
                .find(|code| **code == lang)
                .map(|&code| Self::Text(code)),
        }
    }
    pub(crate) fn voice(lang: &str) -> Option<Self> {
        match lang {
            "es" => Some(Self::SpanishVoice),
            "ru" => Some(Self::RussianVoice),
            _ => VOICES.iter().position(|v| v.code == lang).map(Self::Piper),
        }
    }
    pub(crate) fn rate(self) -> u32 {
        match self {
            Self::Piper(i) => VOICES[i].rate,
            Self::RussianVoice | Self::SpanishVoice => 22_050,
            _ => 0,
        }
    }
    pub(crate) fn pins(self) -> Vec<Pin> {
        match self {
            Self::Recognition => RECOGNITION,
            Self::Callouts => personal::callouts::MODEL,
            Self::Translator => return TRANSLATOR.to_vec(),
            Self::SpanishText => ES_TEXT,
            Self::RussianText => RU_TEXT,
            Self::ChineseText => ZH_TEXT,
            Self::SpanishVoice => language_voice::ES_FILES,
            Self::RussianVoice => language_voice::RU_FILES,
            Self::EnglishMatch => personal::PINNED,
            Self::SpanishMatch => personal::ES_PINNED,
            Self::Text(code) => extra_text(code).expect("catalogue text").2,
            Self::Piper(i) => VOICES[i].pins,
            Self::Pocket(code) => pocket(code).expect("catalogue voice").2,
        }
        .iter()
        .copied()
        .filter(|(name, _, _)| !name.ends_with(".dll"))
        .collect()
    }
    fn bundled(self) -> &'static str {
        match self {
            Self::Recognition => "",
            Self::Callouts => "personal/mandarin",
            Self::Translator => "languages/runtime",
            Self::SpanishText => "languages/translation/es",
            Self::RussianText => "languages/translation/ru",
            Self::ChineseText => "languages/translation/zh",
            Self::SpanishVoice => "languages/voices",
            Self::RussianVoice => "languages/voices-ru",
            Self::EnglishMatch => "personal",
            Self::SpanishMatch => "languages/pocket-es",
            Self::Text(_) | Self::Piper(_) | Self::Pocket(_) => self.id(),
        }
    }
    fn id(self) -> &'static str {
        match self {
            Self::Recognition => "whisper-small-q5_1-silero-6.2",
            Self::Callouts => "sensevoice-20240717",
            Self::Translator => "ctranslate2-4.6.0-cp312",
            Self::SpanishText => "en-es-1.0",
            Self::RussianText => "en-ru-1.9",
            Self::ChineseText => "en-zh-1.9",
            Self::SpanishVoice => "es-davefx-v1",
            Self::RussianVoice => "ru-dmitri-v1",
            Self::EnglishMatch => "en-pocket-20260126",
            Self::SpanishMatch => "es-pocket-d8f5915e",
            Self::Text(code) => extra_text(code).expect("catalogue text").0,
            Self::Piper(i) => VOICES[i].id,
            Self::Pocket(code) => pocket(code).expect("catalogue voice").0,
        }
    }
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Recognition => "通用语音识别",
            Self::Callouts => "中文游戏报点",
            Self::Translator => "翻译引擎",
            Self::SpanishText | Self::ChineseText | Self::RussianText | Self::Text(_) => "文字翻译",
            Self::SpanishVoice | Self::RussianVoice | Self::Piper(_) => "默认语音",
            _ => "本人音色",
        }
    }
    fn archive(self) -> Option<Archive> {
        let notices: &[&str] = &["README.md", "metadata.json"];
        Some(match self {
            Self::Recognition => return None,
            Self::Callouts=>Archive{
                url:"https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2024-07-17.tar.bz2",
                bytes:163_002_883,sha:"7D1EFA2138A65B0B488DF37F8B89E3D91A60676E416F515B952358D83DFD347E",
                prefix:"sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2024-07-17",notices:&["README.md","LICENSE"],
            },
            Self::Translator=>Archive{
                url:"https://files.pythonhosted.org/packages/ec/4c/0ecd260233290bee4b2facec4d8e755e57d8781d68f276e1248433993c9f/ctranslate2-4.6.0-cp312-cp312-win_amd64.whl",
                bytes:19_470_040,sha:"511CDF810A5BF6A2CEC735799E5CD47966E63F8F7688FDEE1B97FED621ABDA00",
                prefix:"ctranslate2",notices:&[],
            },
            Self::SpanishText=>Archive{
                url:"https://argos-net.com/v1/translate-en_es-1_0.argosmodel",bytes:87_503_191,
                sha:"D698D0EF87AD70D5D184B7FA6965905BF4368F09A2BB9FFB165A79BAC96AF0C4",
                prefix:"en_es",notices,
            },
            Self::RussianText=>Archive{
                url:"https://argos-net.com/v1/translate-en_ru-1_9.argosmodel",bytes:195_746_693,
                sha:"591D743AE103752B88FFC38785C50421320F4EFF93C8967E0D3D2E14D4E27811",
                prefix:"translate-en_ru-1_9",notices,
            },
            Self::ChineseText=>Archive{
                url:"https://argos-net.com/v1/translate-en_zh-1_9.argosmodel",bytes:70_743_021,
                sha:"433E7C4F034D87FBE2353161E05F18646D7999452F801A4E1F0378522B9850AB",
                prefix:"translate-en_zh-1_9",notices,
            },
            Self::SpanishVoice=>Archive{
                url:"https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/vits-piper-es_ES-davefx-medium-int8.tar.bz2",bytes:21_171_632,
                sha:"8BB8AC1CEFB727CAEC9BD9C6C3185C673C8B42C53BD29BB25D5A7715DAC37125",
                prefix:"vits-piper-es_ES-davefx-medium-int8",notices:&["MODEL_CARD","es_ES-davefx-medium.onnx.json"],
            },
            Self::RussianVoice=>Archive{
                url:"https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/vits-piper-ru_RU-dmitri-medium-int8.tar.bz2",bytes:21_129_441,
                sha:"7636793307F634CE54C6E65528A91A61683114F1A6635A08CAF64BA6C54E6A63",
                prefix:"vits-piper-ru_RU-dmitri-medium-int8",notices:&["MODEL_CARD","ru_RU-dmitri-medium.onnx.json"],
            },
            Self::EnglishMatch=>Archive{
                url:"https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/sherpa-onnx-pocket-tts-int8-2026-01-26.tar.bz2",bytes:98_337_865,
                sha:"F4DA7C7BD465F7B91E89191487FE90504396A51D6F0BCF94D0787633E2657293",
                prefix:"sherpa-onnx-pocket-tts-int8-2026-01-26",notices:&["LICENSE","README.md"],
            },
            Self::Text(code)=>extra_text(code)?.1,
            Self::Piper(i)=>{
                let v = &VOICES[i];
                Archive {url:v.url,bytes:v.bytes,sha:v.sha,prefix:v.prefix,notices:v.notices}
            }
            Self::SpanishMatch | Self::Pocket(_) =>return None,
        })
    }
    pub(crate) fn bytes(self) -> u64 {
        self.archive()
            .map_or_else(|| self.pins().iter().map(|p| p.1).sum(), |a| a.bytes)
    }
    fn present(self, dir: &Path) -> bool {
        self.pins().iter().all(|(name, len, _)| {
            dir.join(name)
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.file_attributes() & REPARSE == 0 && m.len() == *len)
        })
    }
    pub(crate) fn path(self) -> Option<PathBuf> {
        let engine = speech::engine_dir()?;
        let cached = cache_root().map(|root| root.join(self.id()));
        if let Some(path) = cached.filter(|p| self.present(p)) {
            return Some(path);
        }
        // Development builds may have local models. Distribution builds only
        // ship executable runtimes. Never resolve a native library from an
        // older application's directory.
        let bundled = engine.join(self.bundled());
        if self.present(&bundled) {
            return Some(bundled);
        }
        self.previous_model()
    }
    fn previous_model(self) -> Option<PathBuf> {
        if !matches!(
            self,
            Self::Recognition
                | Self::Callouts
                | Self::EnglishMatch
                | Self::SpanishMatch
                | Self::ChineseText
                | Self::SpanishText
        ) {
            return None;
        }
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
        if !local.is_absolute() {
            return None;
        }
        // Read-only compatibility with the published 1.0.0 MSI and EXE.
        // Only data files with the same pins can be reused.
        for dir in [
            "zhiyin/Runtime/1.0.0-9019C6EC39A7D03E7714/engine",
            "Programs/zhiyin/engine",
        ] {
            let path = local.join(dir).join(self.bundled());
            if self.present(&path) && verified_previous(self, &path) {
                return Some(path);
            }
        }
        None
    }
}

fn verified_previous(part: Component, path: &Path) -> bool {
    use std::sync::{Mutex, OnceLock};
    // Do not rehash hundreds of MB during every device/status refresh.
    type Verified = (PathBuf, Vec<SystemTime>, bool);
    static VERIFIED: OnceLock<Mutex<Vec<Verified>>> = OnceLock::new();
    let pins = part.pins();
    let Ok(stamps) = pins
        .iter()
        .map(|(name, _, _)| fs::metadata(path.join(name))?.modified())
        .collect::<io::Result<Vec<_>>>()
    else {
        return false;
    };
    let Ok(mut cache) = VERIFIED.get_or_init(Default::default).lock() else {
        return false;
    };
    if let Some((_, _, ok)) = cache.iter().find(|(p, s, _)| p == path && *s == stamps) {
        return *ok;
    }
    let ok = personal::checked_files(path, &pins).is_ok();
    cache.retain(|(p, _, _)| p != path);
    cache.push((path.to_owned(), stamps, ok));
    ok
}

fn cache_root() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join("Lilt").join("packs"))
}
pub(crate) fn translation(lang: &str) -> Option<PathBuf> {
    Component::text(lang)?.path()
}
pub(crate) fn runtime_ready() -> bool {
    let Some(root) = speech::engine_dir() else {
        return false;
    };
    let dir = root.join("personal");
    personal::PINNED
        .iter()
        .filter(|p| p.0.ends_with(".dll"))
        .all(|&(name, size, _)| dir.join(name).metadata().is_ok_and(|m| m.len() == size))
}
fn required(to: &str, personal: bool) -> impl Iterator<Item = Component> {
    [
        crate::catalog::output(to).then_some(Component::Recognition),
        Component::text(to).map(|_| Component::Translator),
        Component::text(to),
        Component::voice(to),
        Component::personal(to).filter(|_| personal),
    ]
    .into_iter()
    .flatten()
}
pub(crate) fn missing(to: &str, personal: bool) -> Vec<Component> {
    required(to, personal)
        .filter(|c| c.path().is_none())
        .collect()
}

fn ensure(active: &dyn Fn() -> bool) -> Result<(), String> {
    if active() {
        Ok(())
    } else {
        Err(CANCEL.into())
    }
}

struct Stage(PathBuf);
impl Stage {
    fn new(root: &Path) -> io::Result<Self> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = root.join(format!(".part-{}-{stamp}", std::process::id()));
        fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        // Only remove the directory this process successfully created.
        if self
            .0
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir() && m.file_attributes() & REPARSE == 0)
        {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
fn unpack(
    archive: &Archive,
    stage: &Path,
    pins: &[Pin],
    active: &dyn Fn() -> bool,
) -> Result<(), String> {
    let _lock = personal::checked_files(stage, &[("archive", archive.bytes, archive.sha)])
        .map_err(|_| INVALID)?;
    ensure(active)?;
    let tar = pack_fetch::system_tool("tar.exe")?;
    const FAILED: &str = "无法解压语言包，请检查 Windows 自带的 tar 工具和可用磁盘空间";
    // Hash the original archive before letting tar see it. Only explicitly
    // pinned data files and the associated notices are extracted.
    let mut cmd = Command::new(tar);
    cmd.current_dir(stage)
        .args(["-xf", "archive", "-C", "data", "--strip-components", "1"]);
    for name in pins
        .iter()
        .map(|p| p.0)
        .chain(archive.notices.iter().copied())
    {
        cmd.arg(format!("{}/{name}", archive.prefix));
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000)
        .spawn()
        .map_err(|_| FAILED)?;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return if status.success() {
                    Ok(())
                } else {
                    Err(FAILED.into())
                }
            }
            Ok(None) if active() => thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(if active() { FAILED } else { CANCEL }.into());
            }
        }
    }
}
fn publish(
    part: Component,
    stage: &Path,
    root: &Path,
    active: &dyn Fn() -> bool,
) -> Result<(), String> {
    let data = stage.join("data");
    if !part.present(&data) {
        return Err(INVALID.into());
    }
    drop(personal::checked_files(&data, &part.pins()).map_err(|_| INVALID)?);
    ensure(active)?;
    let dest = root.join(part.id());
    if part.present(&dest) {
        return Ok(());
    }
    // Keep incomplete data out of the search path. A failed replacement
    // never deletes or edits the bundled files.
    let previous = stage.join("incomplete");
    if dest.try_exists().map_err(|_| IO_ERROR)? {
        let meta = dest.symlink_metadata().map_err(|_| IO_ERROR)?;
        if !meta.is_dir() || meta.file_attributes() & REPARSE != 0 {
            return Err(IO_ERROR.into());
        }
        fs::rename(&dest, &previous).map_err(|_| IO_ERROR)?;
    }
    if fs::rename(&data, &dest).is_err() {
        if previous.exists() {
            let _ = fs::rename(&previous, &dest);
        }
        return Err(IO_ERROR.into());
    }
    Ok(())
}
fn install_at(
    parts: &[Component],
    root: &Path,
    active: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(u8),
) -> Result<(), String> {
    ensure(active)?;
    fs::create_dir_all(root).map_err(|_| IO_ERROR)?;
    let root = root.canonicalize().map_err(|_| IO_ERROR)?;
    let total = parts.iter().map(|x| x.bytes()).sum::<u64>().max(1);
    let mut completed = 0u64;
    let mut last = 0;
    for &part in parts {
        ensure(active)?;
        if part.present(&root.join(part.id())) {
            completed += part.bytes();
            continue;
        }
        let stage = Stage::new(&root).map_err(|_| IO_ERROR)?;
        let data = stage.0.join("data");
        fs::create_dir(&data).map_err(|_| IO_ERROR)?;
        let pins = part.pins();
        let mut download = |url: &str, path: &Path, len: u64| -> Result<(), String> {
            pack_fetch::fetch(url, path, len, active, &mut |n| {
                let pct = (((completed + n) * 100 / total).min(99)) as u8;
                if pct > last {
                    progress(pct);
                    last = pct;
                }
            })?;
            completed += len;
            Ok(())
        };
        if let Some(archive) = part.archive() {
            download(archive.url, &stage.0.join("archive"), archive.bytes)?;
            unpack(&archive, &stage.0, &pins, active)?;
        } else if part == Component::Recognition {
            for (&(name, len, _), url) in pins.iter().zip([WHISPER_URL, VAD_URL]) {
                download(url, &data.join(name), len)?;
            }
        } else {
            let source = match part {
                Component::SpanishMatch => ES_ROOT,
                Component::Pocket(code) => pocket(code).ok_or(INVALID)?.1,
                _ => return Err(INVALID.into()),
            };
            for &(name, len, _) in &pins {
                download(&format!("{source}{name}"), &data.join(name), len)?;
            }
        }
        publish(part, &stage.0, &root, active)?;
    }
    ensure(active)?;
    progress(100);
    Ok(())
}
pub(crate) fn install(
    parts: &[Component],
    active: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(u8),
) -> Result<(), String> {
    let root = cache_root().ok_or(IO_ERROR)?;
    install_at(parts, &root, active, progress)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_only_includes_models_used_for_the_target() {
        use Component::*;
        assert_eq!(
            required("es", true).collect::<Vec<_>>(),
            [
                Recognition,
                Translator,
                SpanishText,
                SpanishVoice,
                SpanishMatch
            ]
        );
        assert_eq!(
            required("es", false).collect::<Vec<_>>(),
            [Recognition, Translator, SpanishText, SpanishVoice]
        );
        assert_eq!(
            required("zh", true).collect::<Vec<_>>(),
            [Recognition, Translator, ChineseText]
        );
        assert_eq!(
            required("en", true).collect::<Vec<_>>(),
            [Recognition, EnglishMatch]
        );
        for personal in [false, true] {
            assert_eq!(
                required("ru", personal).collect::<Vec<_>>(),
                [Recognition, Translator, RussianText, RussianVoice]
            );
        }
        assert_eq!(Component::voice("ru"), Some(RussianVoice));
        assert_eq!(Component::personal("ru"), None);
        for entry in crate::catalog::ALL
            .iter()
            .filter(|l| crate::catalog::output(l.code))
        {
            let mut base = required(entry.code, false).collect::<Vec<_>>();
            base.extend(Component::personal(entry.code));
            assert_eq!(required(entry.code, true).collect::<Vec<_>>(), base);
        }
        assert_eq!(required("en", false).collect::<Vec<_>>(), [Recognition]);
        assert_eq!(Recognition.bytes(), 190_970_585);
        assert_eq!(Callouts.bytes(), 163_002_883);
        assert_eq!(required("unknown", true).count(), 0);
        assert_eq!(SpanishMatch.bytes(), 146_355_832);
        for part in [
            SpanishText,
            RussianText,
            RussianVoice,
            ChineseText,
            SpanishVoice,
            EnglishMatch,
            SpanishMatch,
        ] {
            assert!(part
                .pins()
                .iter()
                .all(|p| !p.0.ends_with(".dll") && p.2.len() == 64));
        }
    }
    #[test]
    fn cancelled_or_damaged_data_never_becomes_a_model() {
        let base = Stage::new(&std::env::temp_dir()).unwrap();
        let part = Component::SpanishText;
        assert_eq!(
            install_at(&[part], &base.0, &|| false, &mut |_| panic!()).unwrap_err(),
            CANCEL
        );
        let stage = Stage::new(&base.0).unwrap();
        fs::create_dir(stage.0.join("data")).unwrap();
        assert_eq!(
            publish(part, &stage.0, &base.0, &|| true).unwrap_err(),
            INVALID
        );
        assert!(!base.0.join(part.id()).exists());
    }
    #[test]
    #[ignore = "downloads the shared and optional callout models into an isolated store"]
    fn installs_shared_and_callout_models() {
        check_install(&[Component::Recognition, Component::Callouts]);
    }
    #[test]
    #[ignore = "online install into isolated staging, never the user's packs"]
    fn downloads_into_isolated_store() {
        check_install(&[Component::Translator, Component::SpanishVoice]);
    }
    #[test]
    #[ignore = "downloads the two Russian packs into an isolated staging directory"]
    fn installs_russian_archives() {
        check_install(&[Component::RussianText, Component::RussianVoice]);
    }
    #[test]
    #[ignore = "downloads the two Argos model archives into an isolated staging directory"]
    fn installs_translation_archives() {
        check_install(&[Component::SpanishText, Component::ChineseText]);
    }
    fn check_install(parts: &[Component]) {
        let base = Stage::new(&std::env::temp_dir()).unwrap();
        let mut pct = 0;
        install_at(parts, &base.0, &|| true, &mut |p| {
            assert!(p >= pct);
            pct = p
        })
        .unwrap();
        assert_eq!(pct, 100);
        assert!(parts.iter().all(|p| p.present(&base.0.join(p.id()))));
        install_at(parts, &base.0, &|| true, &mut |p| assert_eq!(p, 100)).unwrap();
    }
}
