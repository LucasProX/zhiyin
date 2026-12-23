use crate::bundle::{Issue, Result, Stage};
use std::{
    env, io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    process::Command,
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::HWND,
        Storage::FileSystem::GetDiskFreeSpaceExW,
        System::{Registry::*, SystemInformation::GetSystemDirectoryW},
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::*},
    },
};

pub fn free_space(path: &Path) -> Result<u64> {
    let path = path
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    let mut n = 0;
    if unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut n, null_mut(), null_mut()) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(n)
}

fn has_webview() -> bool {
    // Both keys are documented by Microsoft for 64-bit Windows. Ignore
    // empty registrations left behind by an uninstalled Evergreen runtime.
    const PATH: *const u16 =
        w!("SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}");
    for (root, view) in [
        (HKEY_CURRENT_USER, 0),
        (HKEY_LOCAL_MACHINE, RRF_SUBKEY_WOW6432KEY),
    ] {
        let mut version = [0u16; 128];
        let mut size = std::mem::size_of_val(&version) as u32;
        if unsafe {
            RegGetValueW(
                root,
                PATH,
                w!("pv"),
                RRF_RT_REG_SZ | view,
                null_mut(),
                version.as_mut_ptr().cast(),
                &mut size,
            )
        } == 0
        {
            let end = version
                .iter()
                .position(|v| *v == 0)
                .unwrap_or(version.len());
            if String::from_utf16_lossy(&version[..end])
                .split('.')
                .any(|part| part.parse::<u32>().is_ok_and(|v| v > 0))
            {
                return true;
            }
        }
    }
    false
}

fn has_visual_cpp() -> bool {
    // Inspect only the 64-bit system directory, not the download folder or PATH.
    let mut buf = [0u16; 32768];
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return false;
    }
    let dir = PathBuf::from(std::ffi::OsString::from_wide(&buf[..n]));
    [
        "vcruntime140.dll",
        "vcruntime140_1.dll",
        "msvcp140.dll",
        "msvcp140_1.dll",
        "vcomp140.dll",
    ]
    .iter()
    .all(|name| {
        dir.join(name)
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() > 0)
    })
}

pub fn prerequisites() -> Result<()> {
    if !has_webview() {
        return Err(Issue::MissingWeb);
    }
    if !has_visual_cpp() {
        return Err(Issue::MissingVc);
    }
    Ok(())
}

pub fn download(hwnd: HWND, issue: Issue) -> bool {
    // The button opens Microsoft's official download in the user's browser.
    // Nothing is downloaded or installed by the launcher itself.
    let url = match issue {
        Issue::MissingWeb => w!("https://go.microsoft.com/fwlink/p/?LinkId=2124703"),
        Issue::MissingVc => w!("https://aka.ms/vc14/vc_redist.x64.exe"),
        Issue::Damaged => w!("https://github.com/LucasProX/zhiyin/releases/latest"),
        _ => return false,
    };
    unsafe { ShellExecuteW(hwnd, w!("open"), url, null(), null(), SW_SHOWNORMAL) as isize > 32 }
}

pub fn show_existing() -> bool {
    unsafe {
        let app = FindWindowW(w!("Lilt.Window.3e6e1b"), null());
        if app.is_null() {
            return false;
        }
        ShowWindowAsync(app, SW_RESTORE);
        SetForegroundWindow(app);
        true
    }
}

pub fn launch(app: &Path, mut progress: impl FnMut(Stage) -> Result<()>) -> Result<()> {
    progress(Stage::Opening)?;
    if show_existing() {
        return Ok(());
    }
    let mut child = Command::new(app)
        .current_dir(app.parent().unwrap())
        .spawn()?;
    let started = Instant::now();
    loop {
        let window = unsafe { FindWindowW(w!("Lilt.Window.3e6e1b"), null()) };
        if !window.is_null() && unsafe { IsWindowVisible(window) } != 0 {
            unsafe {
                SetForegroundWindow(window);
            }
            return Ok(());
        }
        if let Some(status) = child.try_wait()? {
            if show_existing() {
                return Ok(());
            }
            return Err(Issue::Launch(status.code().unwrap_or(-1)));
        }
        if started.elapsed() > Duration::from_secs(45) {
            return Err(Issue::Timeout);
        }
        // Closing the splash never kills a user session.
        progress(Stage::Opening)?;
        thread::sleep(Duration::from_millis(65));
    }
}

pub fn cli() -> Option<i32> {
    let mut args = env::args_os().skip(1);
    let arg = args.next()?;
    let cmd = arg.to_str().unwrap_or_default();
    if args.next().is_some()
        || !matches!(
            cmd,
            "--prepare-only" | "--check-virtual" | "--check-catalog" | "--check-runtime"
        )
    {
        eprintln!("Unsupported option. Use --check-runtime, --prepare-only, --check-virtual or --check-catalog.");
        return Some(2);
    }
    if cmd == "--check-runtime" {
        let web = has_webview();
        let vc = has_visual_cpp();
        println!("{{\"webview2\":{web},\"visualCppX64\":{vc},\"captureStarted\":false}}");
        return Some(if web && vc { 0 } else { 2 });
    }
    let ready = match crate::bundle::prepare(|_| Ok(())) {
        Ok(value) => value,
        Err(issue) => {
            eprintln!("zhiyin: {issue:?}");
            return Some(2);
        }
    };
    if cmd == "--prepare-only" {
        println!("{{\"version\":\"{}\",\"cache\":\"{}\",\"reused\":{},\"bytes\":{},\"captureStarted\":false}}",
            crate::bundle::VERSION,crate::bundle::KEY,ready.reused,crate::bundle::EXPANDED);
        return Some(0);
    }
    let status = Command::new(&ready.app)
        .current_dir(ready.app.parent().unwrap())
        .arg(arg)
        .output();
    match status {
        Ok(out) => {
            use std::io::Write;
            let _ = io::stdout().write_all(&out.stdout);
            let _ = io::stderr().write_all(&out.stderr);
            Some(out.status.code().unwrap_or(2))
        }
        Err(e) => {
            eprintln!("zhiyin: {e}");
            Some(2)
        }
    }
}
