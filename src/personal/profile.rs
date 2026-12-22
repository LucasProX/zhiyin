//! One opt-in reference per Windows user. Keep the approved 16 kHz mono
//! samples encrypted with current-user DPAPI until needed by the renderer.
use std::{
    ffi::c_void,
    fs::{self, OpenOptions},
    io::{ErrorKind, Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};

const RATE: usize = 16_000;
const MIN: usize = RATE * 3;
const MAX: usize = RATE * 10;
const FRAME: usize = RATE / 50;
const MAGIC: &[u8; 8] = b"LILTVP01"; // v1: LE f32 mono, 16 kHz
const MAX_FILE: usize = 1_048_576;
const SHORT: &str = "录音太短，请自然朗读至少 3 秒";
const QUIET: &str = "人声太少或太轻，请靠近麦克风读完示例";
const CLIPPED: &str = "声音失真，请离麦克风稍远一点再录";
const INVALID: &str = "录音数据异常，请重新录制";
const UNREADABLE: &str = "无法读取已保存的音色，请重新录制或删除";
const UNSAVED: &str = "无法保存音色，请检查本机存储空间和文件权限";
const UNDELETED: &str = "音色未能删除，请检查文件权限后重试";

// Use 20 ms AC levels so a microphone's DC offset does not count as activity.
// This is a signal-quality gate, not speaker or speech recognition.
fn activity(samples: &[f32]) -> Result<Vec<bool>, String> {
    if samples.len() < MIN {
        return Err(SHORT.into());
    }
    if samples.len() > super::LIMIT || samples.iter().any(|x| !x.is_finite() || x.abs() > 4.) {
        return Err(INVALID.into());
    }
    let levels: Vec<f32> = samples
        .chunks(FRAME)
        .map(|block| {
            let mean = block.iter().sum::<f32>() / block.len() as f32;
            (block.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / block.len() as f32).sqrt()
        })
        .collect();
    let mut sorted = levels.clone();
    sorted.sort_unstable_by(f32::total_cmp);
    let threshold = (sorted[sorted.len() * 9 / 10] * 0.08).max(0.0025);
    Ok(levels.into_iter().map(|rms| rms >= threshold).collect())
}

fn check_signal(samples: &[f32], frames: &[bool]) -> Result<(), String> {
    let active = frames.iter().filter(|&&v| v).count();
    // Allow normal pauses and consonants while excluding mostly empty clips.
    if active < 60 || active * 5 < frames.len() {
        return Err(QUIET.into());
    }
    let clipped = samples.iter().filter(|x| x.abs() >= 0.995).count();
    if clipped * 100 > active * FRAME {
        return Err(CLIPPED.into());
    }
    Ok(())
}

/// Select a continuous excerpt, keeping natural pauses and a small lead-in.
/// The user previews and saves this exact buffer. Never re-trim it on load.
pub(crate) fn prepare(samples: &[f32]) -> Result<Vec<f32>, String> {
    let frames = activity(samples)?;
    let window = (MAX / FRAME).min(frames.len());
    let mut count = frames[..window].iter().filter(|&&v| v).count();
    let (mut best, mut start) = (count, 0);
    for i in window..frames.len() {
        count = count + usize::from(frames[i]) - usize::from(frames[i - window]);
        if count > best {
            (best, start) = (count, i + 1 - window);
        }
    }
    let selected = &frames[start..start + window];
    let first = selected.iter().position(|&v| v).ok_or(QUIET)?;
    let last = selected.iter().rposition(|&v| v).ok_or(QUIET)?;
    let mut begin = start + first.saturating_sub(6);
    let end = (start + last + 1 + 6)
        .max(begin + MIN / FRAME)
        .min(start + window);
    let stop = (end * FRAME).min(samples.len());
    begin = begin.min((stop - MIN) / FRAME);
    let clip = &samples[begin * FRAME..stop];
    // Recompute the threshold on just this excerpt, as save and load will do.
    check_signal(clip, &activity(clip)?)?;
    Ok(clip.to_vec())
}

#[repr(C)]
struct Blob {
    len: u32,
    data: *mut u8,
}

#[link(name = "crypt32")]
extern "system" {
    fn CryptProtectData(
        input: *const Blob,
        description: *const u16,
        entropy: *const Blob,
        reserved: *mut c_void,
        prompt: *const c_void,
        flags: u32,
        output: *mut Blob,
    ) -> i32;
    fn CryptUnprotectData(
        input: *const Blob,
        description: *mut *mut u16,
        entropy: *const Blob,
        reserved: *mut c_void,
        prompt: *const c_void,
        flags: u32,
        output: *mut Blob,
    ) -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    fn LocalFree(data: *mut u8) -> *mut u8;
}

fn wipe(bytes: &mut [u8]) {
    for byte in bytes {
        // SAFETY: each writable byte is exclusively borrowed for this call.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
}

fn dpapi(input: &mut [u8], protect: bool) -> Result<Vec<u8>, String> {
    const UI_FORBIDDEN: u32 = 1;
    let failure = if protect { UNSAVED } else { UNREADABLE };
    if input.is_empty() || input.len() > MAX_FILE {
        return Err(failure.into());
    }
    let data = Blob {
        len: input.len() as u32,
        data: input.as_mut_ptr(),
    };
    let mut output = Blob {
        len: 0,
        data: null_mut(),
    };
    // SAFETY: input stays live throughout this synchronous call. No machine-wide
    // flag, description, prompt, or secondary output allocation is requested.
    let ok = unsafe {
        if protect {
            CryptProtectData(
                &data,
                null(),
                null(),
                null_mut(),
                null(),
                UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &data,
                null_mut(),
                null(),
                null_mut(),
                null(),
                UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if ok == 0 || output.data.is_null() {
        return Err(failure.into());
    }
    // SAFETY: the successful DPAPI call allocated cbData bytes via LocalAlloc.
    let bytes = unsafe { std::slice::from_raw_parts_mut(output.data, output.len as usize) };
    let result = if (1..=MAX_FILE).contains(&bytes.len()) {
        Ok(bytes.to_vec())
    } else {
        Err(failure.into())
    };
    wipe(bytes);
    unsafe { LocalFree(output.data) };
    result
}

fn decode(bytes: &[u8]) -> Result<Vec<f32>, String> {
    let raw = bytes.strip_prefix(MAGIC).ok_or(UNREADABLE)?;
    let (words, extra) = raw.as_chunks::<4>();
    if !extra.is_empty() || !(MIN..=MAX).contains(&words.len()) {
        return Err(UNREADABLE.into());
    }
    let samples: Vec<f32> = words.iter().copied().map(f32::from_le_bytes).collect();
    let frames = activity(&samples).map_err(|_| UNREADABLE)?;
    check_signal(&samples, &frames).map_err(|_| UNREADABLE)?;
    Ok(samples)
}

fn path() -> Result<PathBuf, String> {
    let folder = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("找不到当前用户的本地音色目录")?
        .join("Lilt");
    Ok(folder.join("voice.dpapi"))
}

fn load_from(path: &Path) -> Result<Option<Vec<f32>>, String> {
    // Never follow a reparse point in place of the expected local data file.
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const REPARSE_POINT: u32 = 0x400;
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(OPEN_REPARSE_POINT)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(UNREADABLE.into()),
    };
    let meta = file.metadata().map_err(|_| UNREADABLE)?;
    if !meta.is_file()
        || meta.file_attributes() & REPARSE_POINT != 0
        || meta.len() > MAX_FILE as u64
    {
        return Err(UNREADABLE.into());
    }
    let mut cipher = Vec::new();
    file.take(MAX_FILE as u64 + 1)
        .read_to_end(&mut cipher)
        .map_err(|_| UNREADABLE)?;
    let mut plain = dpapi(&mut cipher, false)?;
    let result = decode(&plain).map(Some);
    wipe(&mut plain);
    result
}

fn remove_if_present(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(_) => Err(UNDELETED.into()),
    }
}

fn save_to(path: &Path, samples: &[f32]) -> Result<(), String> {
    if samples.len() > MAX {
        return Err(INVALID.into());
    }
    check_signal(samples, &activity(samples)?)?;
    let mut plain = Vec::with_capacity(MAGIC.len() + std::mem::size_of_val(samples));
    plain.extend_from_slice(MAGIC);
    for sample in samples {
        plain.extend_from_slice(&sample.to_le_bytes());
    }
    let encrypted = dpapi(&mut plain, true);
    wipe(&mut plain);
    let cipher = encrypted?;
    let dir = path.parent().ok_or(UNSAVED)?;
    fs::create_dir_all(dir).map_err(|_| UNSAVED)?;
    // The app has one writer. Recover an abandoned encrypted staging file
    // after a crash. No backup and no plaintext are written to the filesystem.
    let pending = path.with_extension("dpapi.pending");
    remove_if_present(&pending).map_err(|_| UNSAVED)?;
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .share_mode(0)
        .open(&pending)
        .map_err(|_| UNSAVED)?;
    let write = file.write_all(&cipher).and_then(|_| file.sync_all());
    drop(file);
    // Same-directory rename replaces the old reference in one operation.
    if write.and_then(|_| fs::rename(&pending, path)).is_err() {
        let _ = remove_if_present(&pending);
        return Err(UNSAVED.into());
    }
    Ok(())
}

fn delete_from(path: &Path) -> Result<(), String> {
    remove_if_present(&path.with_extension("dpapi.pending"))?;
    remove_if_present(path)
}

pub(crate) fn load() -> Result<Option<Vec<f32>>, String> {
    load_from(&path()?)
}
pub(crate) fn save(samples: &[f32]) -> Result<(), String> {
    save_to(&path()?, samples)
}
pub(crate) fn delete() -> Result<(), String> {
    delete_from(&path()?)
}

/// Exercise the same storage path with a generated fixture, never with the
/// user's profile. Only the isolated encrypted file is created on disk.
pub(super) fn synthetic_roundtrip() -> Result<Vec<f32>, String> {
    let reference = prepare(&crate::audio::demo()?)?;
    let dir = std::env::temp_dir().join(format!(
        "lilt-voice-check-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| UNSAVED)?
            .as_nanos()
    ));
    fs::create_dir(&dir).map_err(|_| UNSAVED)?;
    let file = dir.join("voice.dpapi");
    let result = (|| {
        save_to(&file, &reference)?;
        let loaded = load_from(&file)?.ok_or(UNREADABLE)?;
        if loaded != reference {
            return Err(UNREADABLE.to_string());
        }
        Ok(loaded)
    })();
    delete_from(&file)?;
    fs::remove_dir(dir).map_err(|_| UNDELETED)?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(len: usize) -> Vec<f32> {
        (0..len).map(|i| (i as f32 * 0.087).sin() * 0.15).collect()
    }

    #[test]
    fn insufficient_distorted_or_invalid_recordings_are_rejected() {
        assert_eq!(prepare(&tone(MIN - 1)).unwrap_err(), SHORT);
        assert_eq!(prepare(&vec![0.0; MIN]).unwrap_err(), QUIET);
        assert_eq!(prepare(&vec![0.1; MIN]).unwrap_err(), QUIET);
        assert_eq!(prepare(&vec![f32::NAN; MIN]).unwrap_err(), INVALID);
        let mut data = tone(MIN);
        data[..RATE / 5].fill(1.0);
        assert_eq!(prepare(&data).unwrap_err(), CLIPPED);
        data[RATE..].fill(0.0);
        assert_eq!(prepare(&data).unwrap_err(), QUIET);
    }

    #[test]
    fn preserves_pauses_and_selects_the_active_window() {
        let mut samples = vec![0.0; 5 * RATE];
        let mut voice = tone(9 * RATE);
        voice[3 * RATE..4 * RATE].fill(0.0);
        samples.extend_from_slice(&voice);
        samples.resize(super::super::LIMIT, 0.0);
        let selected = prepare(&samples).unwrap();
        assert!((9 * RATE..=MAX).contains(&selected.len()));
        let offset = selected.iter().position(|x| *x != 0.0).unwrap() - 1;
        assert_eq!(&selected[offset..offset + voice.len()], &voice);
        assert_eq!(prepare(&tone(MIN)).unwrap().len(), MIN);
        assert_eq!(prepare(&tone(MAX + 3)).unwrap().len(), MAX);
    }

    #[test]
    fn synthetic_mandarin_is_usable_as_a_reference() {
        let demo = crate::audio::demo().unwrap();
        let selected = prepare(&demo).unwrap();
        assert!((MIN..=MAX).contains(&selected.len()));
        assert!(super::super::check_reference(&selected).is_ok());
    }

    #[test]
    fn encrypted_reference_replaces_atomically_and_deletes_without_backup() {
        let dir = std::env::temp_dir().join(format!(
            "lilt-profile-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("voice.dpapi");
        assert!(load_from(&file).unwrap().is_none());
        let a = tone(MIN);
        let b = tone(MAX);
        save_to(&file, &a).unwrap();
        let encrypted = fs::read(&file).unwrap();
        assert!(!encrypted.windows(MAGIC.len()).any(|s| s == MAGIC));
        assert_eq!(load_from(&file).unwrap().unwrap(), a);
        let locked = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&file)
            .unwrap();
        assert!(save_to(&file, &b).is_err());
        drop(locked);
        assert_eq!(fs::read(&file).unwrap(), encrypted);
        save_to(&file, &b).unwrap();
        assert_eq!(load_from(&file).unwrap().unwrap(), b);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::write(&file, &encrypted[..50]).unwrap();
        assert!(load_from(&file).is_err());
        delete_from(&file).unwrap();
        delete_from(&file).unwrap();
        assert!(load_from(&file).unwrap().is_none());
        fs::remove_dir(&dir).unwrap();
    }
}
