//! The stub reads only its own overlay. The build script pins every relative
//! path, uncompressed size and digest inside the executable, never in the overlay.
use flate2::read::DeflateDecoder;
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Security::Cryptography::{
        BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash, BCryptHashData, BCRYPT_HASH_HANDLE,
        BCRYPT_SHA256_ALG_HANDLE,
    },
    Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, FILE_SHARE_READ},
};

struct Entry {
    name: &'static str,
    size: u64,
    packed: u64,
    hash: [u8; 32],
}
include!(concat!(env!("OUT_DIR"), "/package.rs"));

const HEADER: &[u8; 16] = b"Zhiyin.Package.1";
const MARKER: &str = ".ready";
const BLOCK: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Checking,
    Waiting,
    Extracting(u64),
    Opening,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Issue {
    Canceled,
    Disk,
    Damaged,
    Busy,
    Cache,
    MissingWeb,
    MissingVc,
    Launch(i32),
    Timeout,
    Io(i32),
}
pub type Result<T> = std::result::Result<T, Issue>;
impl From<io::Error> for Issue {
    fn from(e: io::Error) -> Self {
        match e.raw_os_error() {
            Some(112 | 39) => Self::Disk,
            Some(32 | 33) => Self::Busy,
            Some(code) => Self::Io(code),
            None => Self::Cache,
        }
    }
}

struct Sha256(BCRYPT_HASH_HANDLE);
impl Sha256 {
    fn new() -> Result<Self> {
        let mut h = null_mut();
        let status = unsafe {
            BCryptCreateHash(
                BCRYPT_SHA256_ALG_HANDLE,
                &mut h,
                null_mut(),
                0,
                null(),
                0,
                0,
            )
        };
        if status < 0 {
            return Err(Issue::Io(status));
        }
        Ok(Self(h))
    }
    fn update(&self, data: &[u8]) -> Result<()> {
        let status = unsafe { BCryptHashData(self.0, data.as_ptr(), data.len() as u32, 0) };
        if status < 0 {
            return Err(Issue::Io(status));
        }
        Ok(())
    }
    fn finish(self) -> Result<[u8; 32]> {
        let mut bytes = [0u8; 32];
        let status = unsafe { BCryptFinishHash(self.0, bytes.as_mut_ptr(), 32, 0) };
        if status < 0 {
            return Err(Issue::Io(status));
        }
        Ok(bytes)
    }
}
impl Drop for Sha256 {
    fn drop(&mut self) {
        unsafe {
            BCryptDestroyHash(self.0);
        }
    }
}

fn regular(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 => Err(Issue::Cache),
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn directory(path: &Path) -> Result<()> {
    if let Err(e) = fs::create_dir(path) {
        if e.kind() != io::ErrorKind::AlreadyExists {
            return Err(e.into());
        }
    }
    if !regular(path)?.is_some_and(|m| m.is_dir()) {
        return Err(Issue::Cache);
    }
    Ok(())
}
fn root() -> Result<PathBuf> {
    let local = env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
        .ok_or(Issue::Cache)?;
    let home = local.join("zhiyin");
    directory(&home)?;
    let path = home.join("Runtime");
    directory(&path)?;
    Ok(path)
}

fn check_tree(dir: &Path) -> Result<()> {
    // No links or junctions along a packaged path, including cached directories.
    for entry in FILES {
        let path = Path::new(entry.name);
        let mut current = dir.to_owned();
        for component in path.parent().unwrap().components() {
            current.push(component);
            if let Some(meta) = regular(&current)? {
                if !meta.is_dir() {
                    return Err(Issue::Cache);
                }
            } else {
                break;
            }
        }
    }
    Ok(())
}
fn stamp(
    dir: &Path,
    verify_code: bool,
    progress: &mut impl FnMut(Stage) -> Result<()>,
) -> Result<Option<Vec<u8>>> {
    if !regular(dir)?.is_some_and(|m| m.is_dir()) {
        return Ok(None);
    }
    check_tree(dir)?;
    let mut buf = vec![0u8; BLOCK];
    let mut data = KEY.as_bytes().to_vec();
    for entry in FILES {
        let path = dir.join(entry.name);
        let Some(m) = regular(&path)? else {
            return Ok(None);
        };
        if !m.is_file() || m.len() != entry.size {
            return Ok(None);
        }
        data.extend_from_slice(&m.last_write_time().to_le_bytes());
        // Never execute damaged binaries. Large model files use size and last-write
        // time on the warm path; all files are SHA-256 verified on extraction.
        if verify_code
            && matches!(
                path.extension().and_then(|x| x.to_str()),
                Some("exe" | "dll" | "pyd" | "py" | "zip" | "_pth")
            )
        {
            let mut f = File::open(&path)?;
            let hash = Sha256::new()?;
            loop {
                progress(Stage::Checking)?;
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hash.update(&buf[..n])?;
            }
            if hash.finish()? != entry.hash {
                return Ok(None);
            }
        }
    }
    Ok(Some(data))
}

fn valid(dir: &Path, progress: &mut impl FnMut(Stage) -> Result<()>) -> Result<bool> {
    if !regular(dir)?.is_some_and(|m| m.is_dir()) {
        return Ok(false);
    }
    let marker = dir.join(MARKER);
    let expected = KEY.len() + FILES.len() * 8;
    if !regular(&marker)?.is_some_and(|m| m.is_file() && m.len() == expected as u64) {
        return Ok(false);
    }
    let data = fs::read(marker)?;
    Ok(stamp(dir, true, progress)?.as_ref() == Some(&data))
}

fn discard(dir: &Path) -> Result<()> {
    // Only remove the private staging tree, and only paths in this bundle's
    // manifest. No recursive deletion of folders containing unknown files.
    if regular(dir)?.is_none() {
        return Ok(());
    }
    check_tree(dir)?;
    let mut dirs = std::collections::BTreeSet::new();
    for name in FILES.iter().map(|e| e.name).chain([MARKER]) {
        let p = dir.join(name);
        if let Some(m) = regular(&p)? {
            if !m.is_file() {
                return Err(Issue::Cache);
            }
            fs::remove_file(&p)?;
        }
        for parent in p.ancestors().skip(1).take_while(|q| *q != dir) {
            dirs.insert(parent.to_owned());
        }
    }
    for folder in dirs.iter().rev() {
        if regular(folder)?.is_some() {
            fs::remove_dir(folder)?;
        }
    }
    fs::remove_dir(dir)?;
    Ok(())
}

fn open_source() -> Result<File> {
    let mut source = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(env::current_exe()?)?;
    if source.metadata()?.len() <= PACKED + HEADER.len() as u64 {
        return Err(Issue::Damaged);
    }
    source.seek(SeekFrom::End(-((PACKED + HEADER.len() as u64) as i64)))?;
    let mut magic = [0u8; 16];
    source.read_exact(&mut magic).map_err(|_| Issue::Damaged)?;
    if &magic != HEADER {
        return Err(Issue::Damaged);
    }
    Ok(source)
}

fn extract(
    source: &mut File,
    dir: &Path,
    progress: &mut impl FnMut(Stage) -> Result<()>,
) -> Result<()> {
    let mut done = 0;
    let mut block = vec![0u8; BLOCK];
    progress(Stage::Extracting(0))?;
    for entry in FILES {
        let dst = dir.join(entry.name);
        fs::create_dir_all(dst.parent().unwrap())?;
        let mut out = OpenOptions::new().write(true).create_new(true).open(&dst)?;
        let mut z = DeflateDecoder::new((&mut *source).take(entry.packed));
        let mut written = 0;
        let hash = Sha256::new()?;
        loop {
            let n = z.read(&mut block).map_err(|_| Issue::Damaged)?;
            if n == 0 {
                break;
            }
            written += n as u64;
            if written > entry.size {
                return Err(Issue::Damaged);
            }
            hash.update(&block[..n])?;
            out.write_all(&block[..n])?;
            done += n as u64;
            progress(Stage::Extracting(done))?;
        }
        if written != entry.size || z.total_in() != entry.packed || hash.finish()? != entry.hash {
            return Err(Issue::Damaged);
        }
    }
    let data = stamp(dir, false, progress)?.ok_or(Issue::Cache)?;
    let mut mark = File::create_new(dir.join(MARKER))?;
    mark.write_all(&data)?;
    mark.sync_all()?;
    Ok(())
}

pub struct Prepared {
    pub app: PathBuf,
    pub reused: bool,
}

pub fn prepare(mut progress: impl FnMut(Stage) -> Result<()>) -> Result<Prepared> {
    progress(Stage::Checking)?;
    let mut source = open_source()?;
    let base = root()?;
    let destination = base.join(KEY);
    let staging = base.join(format!(".{KEY}.partial"));
    let previous = base.join(format!(".{KEY}.previous"));
    let lock_path = base.join(format!(".{KEY}.lock"));
    regular(&lock_path)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)?;
    let started = Instant::now();
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) if started.elapsed() < Duration::from_secs(120) => {
                progress(Stage::Waiting)?;
                thread::sleep(Duration::from_millis(100));
            }
            Err(fs::TryLockError::WouldBlock) => return Err(Issue::Busy),
            Err(fs::TryLockError::Error(e)) => return Err(e.into()),
        }
    }
    if regular(&destination)?.is_none() && regular(&previous)?.is_some() {
        fs::rename(&previous, &destination)?;
    }
    let app = destination.join("zhiyin.exe");
    if valid(&destination, &mut progress)? {
        return Ok(Prepared { app, reused: true });
    }
    discard(&staging)?;
    if crate::system::free_space(&base)? < EXPANDED + 32 * 1024 * 1024 {
        return Err(Issue::Disk);
    }
    fs::create_dir(&staging)?;
    let result = (|| {
        extract(&mut source, &staging, &mut progress)?;
        progress(Stage::Extracting(EXPANDED))?;
        if regular(&destination)?.is_some() {
            discard(&previous)?;
            fs::rename(&destination, &previous)?;
        }
        if let Err(e) = fs::rename(&staging, &destination) {
            let _ = fs::rename(&previous, &destination);
            return Err(e.into());
        }
        // Rollback completed or the new payload was activated atomically.
        let _ = discard(&previous);
        Ok(Prepared { app, reused: false })
    })();
    if result.is_err() {
        let _ = discard(&staging);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sha256_windows_provider() {
        let s = Sha256::new().unwrap();
        s.update(b"ab").unwrap();
        s.update(b"c").unwrap();
        let hex = s
            .finish()
            .unwrap()
            .iter()
            .map(|v| format!("{v:02x}"))
            .collect::<String>();
        assert_eq!(
            hex,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
    #[test]
    fn binary_sizes_are_pinned() {
        assert_eq!(FILES.iter().map(|e| e.packed).sum::<u64>(), PACKED);
        assert_eq!(FILES.iter().map(|e| e.size).sum::<u64>(), EXPANDED);
        assert_eq!(FILES[0].name, "zhiyin.exe");
    }
}
