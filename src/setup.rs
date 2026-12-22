//! VB-CABLE is never bundled or silently installed. This helper is only called
//! from the explicit setup action, not on startup or when resuming a session.
use std::{os::windows::process::CommandExt, path::PathBuf, process::Command};

const SCRIPT: &str = include_str!("../tools/setup-cable.ps1");
const CREATE_NO_WINDOW: u32 = 0x08000000;

/// Blocks until the vendor wizard exits. The caller must re-enumerate the
/// devices afterwards: dismissing the wizard can also produce exit code zero.
pub fn prepare_cable() -> Result<(), String> {
    run_setup(true)
}

fn run_setup(open_installer: bool) -> Result<(), String> {
    let root = std::env::var_os("SystemRoot").ok_or("找不到 Windows 系统目录")?;
    let shell = PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let option = if open_installer {
        " -OpenInstaller"
    } else {
        ""
    };
    // Keep both the script and its single optional switch application-owned.
    // No file or user-provided string is interpolated into the command.
    let result = Command::new(shell)
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command"])
        .arg(format!("& {{\n{SCRIPT}\n}}{option}\nexit $LASTEXITCODE"))
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|_| "无法启动安装助手，请检查 Windows PowerShell 是否可用")?;
    #[cfg(test)]
    if !result.status.success() {
        eprintln!("{}", String::from_utf8_lossy(&result.stderr));
    }
    match result.status.code() {
        Some(0) => Ok(()),
        Some(10) => Err("无法创建安装临时目录，请检查本机空间与权限".into()),
        Some(11) => Err("无法从 VB-Audio 下载虚拟麦克风，请检查网络后重试".into()),
        Some(12) => Err("官方安装包的文件校验或签名验证失败，已停止安装".into()),
        Some(13) => Err("已取消授权或无法打开官方安装程序".into()),
        Some(14) => Err("安装未完成，请按官方安装程序的提示重试".into()),
        _ => Err("安装助手运行失败，请稍后重试".into()),
    }
}

#[cfg(test)]
mod tests {
    // This test only downloads, verifies and cleans up. Do not run the wizard in tests.
    #[test]
    #[ignore = "requires HTTPS access to the VB-Audio download server"]
    fn verify_official_package_without_installing() {
        super::run_setup(false).unwrap();
    }
}
