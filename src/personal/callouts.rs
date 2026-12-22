//! Local, optional whole-utterance game callouts. The child sees only the current clip.
//! On any failure the parent retains its normal Mandarin-to-English translator.
use super::*;
const MODEL: &[(&str, u64, &str)] = &[
    (
        "mandarin/model.int8.onnx",
        239233841,
        "C71F0CE00BEC95B07744E116345E33D8CBBE08CEF896382CF907BF4B51A2CD51",
    ),
    (
        "mandarin/tokens.txt",
        315894,
        "F449EB28DC567533D7FA59BE34E2ABCA8784F771850C78A47FB731A31429A1DC",
    ),
];
pub(crate) fn available() -> bool {
    directory().is_some_and(|dir| {
        MODEL
            .iter()
            .chain(PINNED.iter().filter(|(n, _, _)| n.ends_with(".dll")))
            .all(|(name, size, _)| dir.join(name).metadata().is_ok_and(|m| m.len() == *size))
    })
}

// sherpa-onnx v1.13.8 C API, x64 MS ABI. Leave every unused submodel zeroed.
#[repr(C)]
struct Recognizer {
    sample_rate: i32,
    dimensions: i32,
    unused_before_tokens: [u64; 12],
    tokens: *const c_char,
    threads: i32,
    debug: i32,
    provider: *const c_char,
    before_sense: [u64; 4],
    model: *const c_char,
    language: *const c_char,
    use_itn: i32,
    pad: i32,
    after_sense: [u64; 41],
    language_model: [u64; 2],
    decoding_method: *const c_char,
    unused: [u64; 9],
}
const _: () = assert!(
    std::mem::size_of::<Recognizer>() == 608
        && std::mem::offset_of!(Recognizer, tokens) == 104
        && std::mem::offset_of!(Recognizer, model) == 160
        && std::mem::offset_of!(Recognizer, decoding_method) == 528
);
type Handle = *const c_void;
type Make = unsafe extern "C" fn(*const Recognizer) -> Handle;
type NewStream = unsafe extern "C" fn(Handle) -> Handle;
type Accept = unsafe extern "C" fn(Handle, i32, *const f32, i32);
type Decode = unsafe extern "C" fn(Handle, Handle);
type ResultOf = unsafe extern "C" fn(Handle) -> *const *const c_char;
type Release = unsafe extern "C" fn(Handle);
fn worker() -> Result<(), String> {
    let dir = directory().ok_or(UNAVAILABLE)?;
    let native = PINNED
        .iter()
        .copied()
        .filter(|(n, _, _)| n.ends_with(".dll"))
        .collect::<Vec<_>>();
    let _dll = checked_files(&dir, &native)?;
    let _model = checked_files(&dir, MODEL)?;
    let h = runtime(&dir)?;
    macro_rules! api {
        ($ty:ty,$name:expr) => {
            unsafe { std::mem::transmute::<*const c_void, $ty>(symbol(h, $name)?) }
        };
    }
    let make = api!(Make, c"SherpaOnnxCreateOfflineRecognizer");
    let create = api!(NewStream, c"SherpaOnnxCreateOfflineStream");
    let accept = api!(Accept, c"SherpaOnnxAcceptWaveformOffline");
    let decode = api!(Decode, c"SherpaOnnxDecodeOfflineStream");
    let read = api!(ResultOf, c"SherpaOnnxGetOfflineStreamResult");
    let release = api!(Release, c"SherpaOnnxDestroyOfflineRecognizerResult");
    let free_stream = api!(Release, c"SherpaOnnxDestroyOfflineStream");
    let free = api!(Release, c"SherpaOnnxDestroyOfflineRecognizer");
    let mut config: Recognizer = unsafe { std::mem::zeroed() };
    config.sample_rate = 16000;
    config.dimensions = 80;
    config.tokens = c"mandarin/tokens.txt".as_ptr();
    config.threads = 2;
    config.provider = c"cpu".as_ptr();
    config.model = c"mandarin/model.int8.onnx".as_ptr();
    config.language = c"zh".as_ptr();
    config.use_itn = 1;
    config.decoding_method = c"greedy_search".as_ptr();
    let recognizer = unsafe { make(&config) };
    if recognizer.is_null() {
        return Err(UNAVAILABLE.into());
    }
    // The one-byte handshake marks when the model can accept a clip. It also
    // lets diagnostics measure startup and post-release recognition separately.
    std::io::stdout()
        .lock()
        .write_all(b"R")
        .and_then(|_| std::io::stdout().flush())
        .map_err(|_| BAD)?;
    let answer = (|| -> Result<String, String> {
        let mut pipe = std::io::stdin().lock();
        let n = read_number(&mut pipe)?;
        if !(6400..=LIMIT).contains(&n) {
            return Err(BAD.into());
        }
        let mut bytes = vec![0u8; n * 4];
        pipe.read_exact(&mut bytes).map_err(|_| BAD)?;
        let mut samples = vec![0.0f32; 3200];
        samples.extend(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b)),
        );
        samples.resize(n + 6400, 0.);
        bytes.fill(0);
        if check_reference(&samples).is_err() {
            return Err(BAD.into());
        }
        let recognize = |samples: &[f32]| -> Result<String, String> {
            let stream = unsafe { create(recognizer) };
            if stream.is_null() {
                return Err(BAD.into());
            }
            // Text is the first field of SherpaOnnxOfflineRecognizerResult.
            let text = unsafe {
                accept(stream, 16000, samples.as_ptr(), samples.len() as i32);
                decode(recognizer, stream);
                let result = read(stream);
                let text = if result.is_null() || (*result).is_null() {
                    None
                } else {
                    CStr::from_ptr(*result).to_str().ok().map(str::to_owned)
                };
                if !result.is_null() {
                    release(result.cast())
                }
                free_stream(stream);
                text
            };
            text.filter(|x| x.len() <= 768).ok_or_else(|| BAD.into())
        };
        let original = recognize(&samples)?;
        // A second bounded decode is useful for clipped consonants. Never take
        // a partial phrase or an alternative with a conflicting direction or negation.
        let selected = if n <= 72000 && crate::callout_text::match_phrase(&original).is_none() {
            let mut adjusted = crate::audio::resample(&samples, 16000, 15200);
            let alternate = recognize(&adjusted);
            adjusted.fill(0.);
            alternate
                .ok()
                .filter(|t| crate::callout_text::compatible_retry(&original, t))
                .unwrap_or(original)
        } else {
            original
        };
        samples.fill(0.);
        Ok(selected)
    })();
    unsafe { free(recognizer) };
    let text = answer?;
    let mut output = std::io::stdout().lock();
    output
        .write_all(b"LILTZH1:")
        .and_then(|_| output.write_all(text.as_bytes()))
        .map_err(|_| BAD)?;
    Ok(())
}

pub(crate) struct Callout {
    process: Pending,
    ready: std::sync::mpsc::Receiver<std::process::ChildStdout>,
}
impl Callout {
    pub(crate) fn prepare() -> Option<Self> {
        if !available() {
            return None;
        }
        let child = Command::new(std::env::current_exe().ok()?)
            .arg("--callout-worker")
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut process = Pending(child);
        let mut output = process.0.stdout.take()?;
        let (tx, ready) = std::sync::mpsc::channel();
        thread::Builder::new()
            .name("Lilt callout startup".into())
            .spawn(move || {
                let mut signal = [0];
                if output.read_exact(&mut signal).is_ok() && signal == *b"R" {
                    let _ = tx.send(output);
                }
            })
            .ok()?;
        Some(Self { process, ready })
    }
    pub(crate) fn translate(self, samples: &[f32], active: impl Fn() -> bool) -> Option<String> {
        if !active() || samples.len() > 16000 * 7 {
            return None;
        }
        let out = self.ready.recv_timeout(Duration::from_millis(50)).ok()?;
        let recognized = self.recognize(out, samples, active, Duration::from_millis(430))?;
        crate::callout_text::match_phrase(&recognized)
    }
    fn recognize(
        mut self,
        output: std::process::ChildStdout,
        samples: &[f32],
        active: impl Fn() -> bool,
        limit: Duration,
    ) -> Option<String> {
        if !active() || check_reference(samples).is_err() {
            return None;
        }
        let child = &mut self.process.0;
        let mut input = child.stdin.take()?;
        let deadline = Instant::now() + limit;
        thread::scope(|scope| {
            let writer = scope.spawn(move || -> std::io::Result<()> {
                input.write_all(&(samples.len() as u32).to_le_bytes())?;
                let bytes = unsafe {
                    std::slice::from_raw_parts(
                        samples.as_ptr().cast::<u8>(),
                        std::mem::size_of_val(samples),
                    )
                };
                input.write_all(bytes)
            });
            let reader = scope.spawn(move || {
                let mut bytes = Vec::new();
                output.take(777).read_to_end(&mut bytes).map(|_| bytes)
            });
            loop {
                if !active() || Instant::now() >= deadline {
                    let _ = child.kill();
                    return None;
                }
                match child.try_wait() {
                    Ok(Some(status)) if status.success() => break,
                    Ok(Some(_)) => return None,
                    Ok(None) => thread::sleep(Duration::from_millis(4)),
                    Err(_) => {
                        let _ = child.kill();
                        return None;
                    }
                }
            }
            writer.join().ok()?.ok()?;
            let packet = reader.join().ok()?.ok()?;
            if packet.len() > 776 {
                return None;
            }
            let text = std::str::from_utf8(packet.strip_prefix(b"LILTZH1:")?).ok()?;
            Some(text.trim().to_owned())
        })
    }
}

const CASES: &[&str] = &[
    "左边有两个人，我们一起过去。",
    "小心右边，右边有一个狙击手。",
    "我没子弹了，掩护我。",
    "别冲，先撤退。",
    "敌人在二楼。",
    "我需要治疗。",
    "他们在拆包。",
    "我倒了，快来救我。",
    "有脚步声。",
    "我去扔个烟雾弹。",
    "守住这里，等队友。",
    "走吧，我们去下一个地方。",
    "快来救我。",
    "别拆包。",
    "脚步声在右边。",
    "左边没人。",
    "右边两个人。",
    "敌人在三楼。",
    "没事，我听错了。",
    "我去下包。",
    "别打，是队友。",
    "前面有三个敌人。",
    "我听到脚步声了。",
    "我没倒，还有血。",
];
pub(super) fn cli(command: &str) -> bool {
    if command == "--callout-worker" {
        if worker().is_err() {
            std::process::exit(5);
        }
        return true;
    }
    let mut reports = vec![];
    let batch = command == "--check-game-phrases";
    let result = (|| -> Result<(), String> {
        for clip in &CASES[..if batch { CASES.len() } else { 1 }] {
            let pcm = if batch {
                crate::voice::synthesize_mandarin(clip)?
            } else {
                crate::audio::demo()?
            };
            let start = Instant::now();
            let model = Callout::prepare().ok_or("未找到游戏术语模型")?;
            let output = model
                .ready
                .recv_timeout(Duration::from_secs(9))
                .map_err(|_| "中文报点模型加载失败")?;
            let load = start.elapsed().as_millis();
            let after = Instant::now();
            let asr = model
                .recognize(output, &pcm, || true, Duration::from_millis(430))
                .ok_or("中文报点识别未完成")?;
            let elapsed = after.elapsed().as_millis();
            let specific = crate::callout_text::match_phrase(&asr);
            let known = specific.is_some();
            let english = match specific {
                Some(t) => t,
                None => crate::speech::translate(&pcm)?,
            };
            let audio = crate::voice::synthesize(&english)?;
            if !valid_output(&audio.0) {
                return Err("系统英语语音不可用".into());
            }
            reports.push(serde_json::json!({"source":clip,"heard":asr,"english":english,"matched":known,
                "startupMs":load,"recognitionMs":elapsed,"afterReadyMs":after.elapsed().as_millis()}));
        }
        Ok(())
    })();
    println!(
        "{}",
        serde_json::json!({"synthetic":true,"captureStarted":false,"cases":reports,"error":result.as_ref().err()})
    );
    if result.is_err() {
        std::process::exit(5);
    }
    true
}
