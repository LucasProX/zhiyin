//! Download one manifest entry into a private staging directory. The caller
//! verifies the pinned digest before unpacking or publishing the file.
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{Read, Write},
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU64, Ordering::Relaxed},
    thread,
    time::Duration,
};

const CANCEL: &str = "下载已取消";
const TOO_LARGE: &str = "下载文件超出预期大小，请重试";
const DISK: &str = "无法写入语音包，请检查磁盘空间和文件权限";
const NETWORK: &str = "下载失败，请检查网络后重试";
const MISSING: &str = "无法启动 Windows 自带的下载工具";

#[link(name = "kernel32")]
extern "system" {
    fn GetSystemDirectoryW(buffer: *mut u16, capacity: u32) -> u32;
}

pub(crate) fn system_tool(name: &str) -> Result<PathBuf, &'static str> {
    let mut path = [0u16; 1024];
    // SAFETY: path is writable for capacity UTF-16 units for the entire call.
    let n = unsafe { GetSystemDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
    if n == 0 || n >= path.len() {
        return Err(MISSING);
    }
    Ok(PathBuf::from(OsString::from_wide(&path[..n])).join(name))
}

struct Transfer(Child);
impl Drop for Transfer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

// Older versions of curl only enforce --max-filesize for a known Content-Length.
// Bound the body independently, including chunked responses.
fn copy_body(
    mut input: impl Read,
    mut output: impl Write,
    limit: u64,
    received: &AtomicU64,
) -> Result<(), &'static str> {
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0;
    loop {
        let n = input.read(&mut buf).map_err(|_| NETWORK)?;
        if n == 0 {
            return output.flush().map_err(|_| DISK);
        }
        if n as u64 > limit - total {
            return Err(TOO_LARGE);
        }
        output.write_all(&buf[..n]).map_err(|_| DISK)?;
        total += n as u64;
        received.store(total, Relaxed);
    }
}

pub(crate) fn fetch(
    url: &str,
    dest: &Path,
    max_bytes: u64,
    active: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(u64),
) -> Result<(), String> {
    if !active() {
        return Err(CANCEL.into());
    }
    if !url.starts_with("https://") || url.chars().any(char::is_control) || max_bytes == 0 {
        return Err("语音包下载配置无效".into());
    }
    let curl = system_tool("curl.exe")?;
    let file = File::create_new(dest).map_err(|_| DISK)?;
    let received = AtomicU64::new(0);
    let result = thread::scope(|scope| -> Result<(), &'static str> {
        // Keep this guard inside the scope. Cancellation closes the pipe by
        // terminating curl before the scope waits for the blocked reader.
        let mut worker = Transfer(
            Command::new(curl)
                .args(["--disable", "--silent", "--fail", "--globoff", "--location"])
                .args([
                    "--proto",
                    "=https",
                    "--proto-redir",
                    "=https",
                    "--max-redirs",
                    "8",
                ])
                .args(["--connect-timeout", "15", "--max-time", "900"])
                .args(["--speed-limit", "1024", "--speed-time", "40"])
                .arg("--max-filesize")
                .arg(max_bytes.to_string())
                .args(["--url", url])
                .creation_flags(0x0800_0000)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| MISSING)?,
        );
        let body = worker.0.stdout.take().ok_or(NETWORK)?;
        let count = &received;
        let reader = scope.spawn(move || copy_body(body, file, max_bytes, count));
        let mut last = 0;
        while !reader.is_finished() {
            if !active() {
                return Err(CANCEL);
            }
            let now = received.load(Relaxed);
            if now != last {
                progress(now);
                last = now;
            }
            thread::sleep(Duration::from_millis(75));
        }
        reader.join().map_err(|_| NETWORK)??;
        loop {
            if !active() {
                return Err(CANCEL);
            }
            if let Some(status) = worker.0.try_wait().map_err(|_| NETWORK)? {
                let n = received.load(Relaxed);
                return match status.code() {
                    Some(0) if n != 0 => {
                        if n != last {
                            progress(n);
                        }
                        Ok(())
                    }
                    Some(63) => Err(TOO_LARGE),
                    Some(28) => Err("语音包下载超时，请检查网络后重试"),
                    Some(22) => Err("下载地址暂时不可用，请稍后重试"),
                    Some(60) => Err("无法验证下载服务器的证书"),
                    _ => Err(NETWORK),
                };
            }
            thread::sleep(Duration::from_millis(25));
        }
    });
    if result.is_err() {
        let _ = fs::remove_file(dest);
    }
    result.map_err(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streamed_body_never_exceeds_cap() {
        let bytes = vec![7; 65537];
        let mut output = Vec::new();
        let count = AtomicU64::new(0);
        assert_eq!(
            copy_body(&bytes[..], &mut output, 65536, &count),
            Err(TOO_LARGE)
        );
        assert_eq!(count.load(Relaxed), 65536);
        assert_eq!(output.len(), 65536);
        output.clear();
        copy_body(&bytes[..], &mut output, bytes.len() as u64, &count).unwrap();
        assert_eq!(output, bytes);
        assert_eq!(count.load(Relaxed), output.len() as u64);
    }

    #[test]
    fn refuses_cancelled_insecure_and_existing_destinations_before_network() {
        let path = std::env::current_exe().unwrap();
        let mut cb = |_| panic!("no progress expected");
        let url = "https://example.invalid/file";
        assert_eq!(
            fetch(url, &path, 1, &|| false, &mut cb).unwrap_err(),
            CANCEL
        );
        assert!(fetch("http://example.invalid", &path, 1, &|| true, &mut cb).is_err());
        assert_eq!(fetch(url, &path, 1, &|| true, &mut cb).unwrap_err(), DISK);
        assert!(path.is_file());
    }
}
