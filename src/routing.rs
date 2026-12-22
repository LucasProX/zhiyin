//! Global Windows audio diagnostics. No foreground tests, no per-app selection,
//! no restriction on how many consumers can listen to the translated stream.
use std::{collections::BTreeSet, path::Path};
use windows::{
    core::{Interface, HRESULT, PWSTR},
    Win32::{
        Foundation::{CloseHandle, HANDLE, RPC_E_CHANGED_MODE},
        Media::Audio::{
            eCapture, AudioSessionStateActive, EDataFlow, IAudioSessionControl2,
            IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
            DEVICE_STATE_ACTIVE,
        },
        System::{
            Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL},
            Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
            WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
        },
    },
};

use windows::Win32::Media::Audio::eRender;
use windows::Win32::{
    Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
    System::Com::{
        StructuredStorage::{PropVariantClear, PropVariantToString},
        STGM_READ,
    },
};

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn image_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let h = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut path = vec![0u16; 32768];
        let mut len = path.len() as u32;
        QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len)
            .ok()?;
        String::from_utf16(&path[..len as usize]).ok()
    }
}

// A guard is local to one call. Never pass a COM interface across apartments.
struct Apartment(bool);
impl Apartment {
    fn init() -> Result<Self, String> {
        match unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
            Ok(()) => Ok(Self(true)),
            Err(e) if e.code() == RPC_E_CHANGED_MODE => Ok(Self(false)),
            Err(e) => Err(format!("无法初始化 Windows 音频服务 ({e})")),
        }
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { RoUninitialize() }
        }
    }
}

pub(crate) fn capture_devices() -> windows::core::Result<Vec<(IMMDevice, String)>> {
    endpoints(eCapture)
}

fn endpoints(flow: EDataFlow) -> windows::core::Result<Vec<(IMMDevice, String)>> {
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let inputs = devices.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
        let mut out = Vec::new();
        for i in 0..inputs.GetCount()? {
            let device = inputs.Item(i)?;
            let raw = device.GetId()?;
            let id = raw.to_string();
            CoTaskMemFree(Some(raw.0.cast()));
            out.push((device, id?));
        }
        Ok(out)
    }
}

pub(crate) fn device_name(device: &IMMDevice) -> windows::core::Result<String> {
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ)?;
        let mut prop = store.GetValue(&PKEY_Device_FriendlyName)?;
        let mut text = [0; 1024];
        let result = PropVariantToString(&prop, &mut text);
        PropVariantClear(&mut prop)?;
        result?;
        Ok(String::from_utf16_lossy(
            text.split(|c| *c == 0).next().unwrap_or_default(),
        ))
    }
}

fn cable_name(name: &str) -> bool {
    let compact = compact_name(name);
    !compact.contains("16ch")
        && (compact.contains("vb-audiovirtualcable") || compact == "cableoutput")
}
fn compact_name(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn cable_endpoint() -> Result<(String, String), String> {
    let mut found = None;
    for (dev, id) in capture_devices().map_err(|_| "无法读取 Windows 录音设备")? {
        let Ok(name) = device_name(&dev) else {
            continue;
        };
        if !cable_name(&name) {
            continue;
        }
        if found.is_some() {
            return Err("检测到多个同名虚拟麦克风，已暂停连接".into());
        }
        found = Some((id, name));
    }
    found.ok_or_else(|| "未检测到 VB-CABLE 虚拟麦克风".into())
}

pub fn cable_label() -> Result<String, String> {
    let _apt = Apartment::init()?;
    cable_endpoint().map(|x| x.1)
}

fn default_id(flow: EDataFlow, role: windows::Win32::Media::Audio::ERole) -> Option<String> {
    unsafe {
        let devices: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let input = devices.GetDefaultAudioEndpoint(flow, role).ok()?;
        let p = input.GetId().ok()?;
        let id = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        id
    }
}

// Respect the user's Windows default first. If an installer has made
// VB-CABLE itself the default, never feed it back into its own render pin.
fn select_source(
    choices: Vec<(String, String)>,
    preferred: &[Option<String>],
) -> Result<(String, String), String> {
    let mut real = choices
        .into_iter()
        .filter(|(_, name)| crate::bridge::acceptable_source(name))
        .collect::<Vec<_>>();
    for wanted in preferred.iter().flatten() {
        if let Some(index) = real
            .iter()
            .position(|(id, _)| wanted.eq_ignore_ascii_case(id))
        {
            return Ok(real.swap_remove(index));
        }
    }
    match real.len() {
        1 => Ok(real.pop().unwrap()),
        0 => Err("没有可用的麦克风，请连接麦克风后重试".into()),
        _ => Err("无法确定声音来源，请将常用麦克风设为 Windows 默认输入".into()),
    }
}
pub fn microphone() -> Result<(String, String), String> {
    use windows::Win32::Media::Audio::{eCommunications, eConsole, eMultimedia};
    let _apt = Apartment::init()?;
    let rows = capture_devices()
        .map_err(|_| "无法枚举录音设备")?
        .into_iter()
        .filter_map(|(d, id)| Some((id, device_name(&d).ok()?)))
        .collect();
    select_source(
        rows,
        &[
            default_id(eCapture, eConsole),
            default_id(eCapture, eMultimedia),
            default_id(eCapture, eCommunications),
        ],
    )
}

#[cfg(test)]
pub fn cable_available() -> bool {
    cable_label().is_ok()
}

fn active_sessions(device: &IMMDevice, device_role: EDataFlow) -> windows::core::Result<Vec<u32>> {
    unsafe {
        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
        let sessions = manager.GetSessionEnumerator()?;
        let mut pids = Vec::new();
        for i in 0..sessions.GetCount()? {
            let session = sessions.GetSession(i)?;
            if session.GetState()? == AudioSessionStateActive {
                let control = session.cast::<IAudioSessionControl2>()?;
                // S_FALSE is a successful HRESULT but does not indicate system audio.
                if device_role == eCapture && control.IsSystemSoundsSession() == HRESULT(0) {
                    continue;
                }
                pids.push(control.GetProcessId()?);
            }
        }
        Ok(pids)
    }
}

fn other_writer(owners: &[u32], own_pid: u32) -> Option<u32> {
    owners.iter().copied().find(|&pid| pid != own_pid)
}

fn bypass_name(pid: u32, own_pid: u32, path: Option<&str>) -> Option<String> {
    if pid == 0 || pid == 4 || pid == own_pid {
        return None;
    }
    let executable = path
        .and_then(|p| Path::new(p).file_stem())
        .and_then(|x| x.to_str())
        .unwrap_or_default();
    let label = match executable.to_ascii_lowercase().as_str() {
        "audiodg" | "system" | "svchost" | "services" | "sihost" => return None,
        "voicerecorder" | "soundrecorder" | "audiorecorder" => "录音机",
        "chrome" => "Chrome",
        "msedge" => "Edge",
        "firefox" => "Firefox",
        "discord" | "discordcanary" | "discordptb" => "Discord",
        "steam" | "steamwebhelper" => "Steam",
        "weixin" | "wechat" => "微信",
        "obs32" | "obs64" => "OBS",
        "kook" | "khl" => "KOOK",
        "" => return Some(format!("应用 {pid}")),
        _ => executable,
    };
    Some(label.to_owned())
}

/// Report active sessions outside the chosen capture endpoint. This is a
/// best-effort warning, not an assertion that all programs follow defaults:
/// unopened inputs, exclusive streams and third-party audio brokers may not be
/// visible through the shared Windows audio-session manager.
pub struct CaptureApps {
    pub connected: Vec<String>,
    pub bypass: Vec<String>,
}
pub fn capture_apps() -> Result<CaptureApps, String> {
    let _apt = Apartment::init()?;
    sessions_for(&[cable_endpoint()?.0])
}
pub fn endpoint_apps(ids: &[String]) -> Result<CaptureApps, String> {
    let _apt = Apartment::init()?;
    if ids.iter().any(String::is_empty) {
        return Err("无法确认麦克风的设备标识".into());
    }
    sessions_for(ids)
}

fn sessions_for(targets: &[String]) -> Result<CaptureApps, String> {
    let own_pid = std::process::id();
    let mut bypass = BTreeSet::new();
    let mut connected = BTreeSet::new();
    for (device, id) in capture_devices().map_err(|_| "无法检查正在使用的麦克风")? {
        let included = targets.iter().any(|target| id.eq_ignore_ascii_case(target));
        let apps = if included {
            &mut connected
        } else {
            &mut bypass
        };
        for pid in active_sessions(&device, eCapture).map_err(|error| {
            let input = if included {
                "当前麦克风"
            } else {
                "其他麦克风"
            };
            format!("无法确认{input}的使用状态（{}）", error.code())
        })? {
            if matches!(pid, 0 | 4) || pid == own_pid {
                continue;
            }
            if let Some(name) = bypass_name(pid, own_pid, image_path(pid).as_deref()) {
                apps.insert(name);
            }
        }
    }
    Ok(CaptureApps {
        connected: connected.into_iter().collect(),
        bypass: bypass.into_iter().collect(),
    })
}
// The standard and 16-channel render pins may share a capture stream. Only
// count the standard pin as a playback candidate, but guard BOTH for writers.
pub(crate) fn cable_render_pin(name: &str) -> Option<bool> {
    let n = compact_name(name);
    (n.contains("vb-audiovirtualcable")
        || n == "cableinput"
        || n == "cableinput16ch"
        || n == "cablein16ch")
        .then_some(!n.contains("16ch"))
}

/// Only a second *writer* would mix unrelated sounds into the microphone.
/// Multiple apps reading CABLE Output are the intended use case.
pub fn check_writer() -> Result<(), String> {
    let _apt = Apartment::init()?;
    let mut standard = 0;
    for (device, _) in endpoints(eRender).map_err(|e| format!("无法检查播放设备 ({e})"))? {
        let name = device_name(&device).map_err(|_| "无法确认音频播放端口")?;
        let Some(normal) = cable_render_pin(&name) else {
            continue;
        };
        if normal {
            standard += 1;
        }
        let owners = active_sessions(&device, eRender).map_err(|_| "无法确认虚拟线播放状态")?;
        if let Some(pid) = other_writer(&owners, std::process::id()) {
            let name = image_path(pid)
                .and_then(|s| {
                    Path::new(&s)
                        .file_stem()
                        .map(|n| n.to_string_lossy().into_owned())
                })
                .unwrap_or_else(|| "未知应用".to_owned());
            return Err(format!("其他程序占用虚拟线（{name}），释放后重试"));
        }
    }
    match standard {
        1 => Ok(()),
        0 => Err("虚拟麦克风的播放端口已断开".into()),
        _ => Err("发现多个虚拟播放端口，已暂停连接".into()),
    }
}

// The private, opt-in VB-CABLE test never changes a role. Check all six
// defaults and both pins before allowing a synthetic test signal.
#[cfg(test)]
pub(crate) fn test_inventory() -> Result<serde_json::Value, String> {
    use windows::Win32::Media::Audio::{eCommunications, eConsole, eMultimedia};
    let _apt = Apartment::init()?;
    let mut defaults = Vec::new();
    let mut devices = Vec::new();
    for (flow, side) in [(eCapture, "input"), (eRender, "output")] {
        let list = endpoints(flow).map_err(|e| e.to_string())?;
        let mut names = Vec::new();
        for (dev, id) in list {
            let name = device_name(&dev).map_err(|e| e.to_string())?;
            let is_cable = cable_name(&name) || cable_render_pin(&name).is_some();
            devices.push(serde_json::json!({"flow":side,"name":name,"cable":is_cable,"id":id}));
            names.push((id, is_cable));
        }
        for role in [eConsole, eMultimedia, eCommunications] {
            let id = default_id(flow, role).ok_or("No default endpoint")?;
            let cable = names
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(&id))
                .ok_or("Default endpoint is unavailable")?
                .1;
            defaults.push(serde_json::json!({"cable":cable}));
        }
    }
    Ok(serde_json::json!({"defaults":defaults,"devices":devices}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choose_default_without_cable_feedback() {
        let input = || {
            vec![
                ("vb".into(), "CABLE Output (VB-Audio Virtual Cable)".into()),
                ("usb".into(), "USB mic".into()),
                ("bt".into(), "Headset".into()),
            ]
        };
        assert_eq!(
            select_source(input(), &[Some("vb".into()), Some("bt".into())])
                .unwrap()
                .0,
            "bt"
        );
        assert_eq!(
            select_source(input(), &[Some("usb".into()), Some("bt".into())])
                .unwrap()
                .0,
            "usb"
        );
        assert!(select_source(input(), &[Some("vb".into())]).is_err());
        assert!(select_source(input()[..1].to_vec(), &[]).is_err());
        assert_eq!(select_source(input()[..2].to_vec(), &[]).unwrap().0, "usb");
    }
    #[test]
    fn recognize_only_the_standard_cable() {
        assert!(cable_name("CABLE Output (VB-Audio Virtual Cable)"));
        assert!(cable_name("CABLE Output"));
        assert!(!cable_name("CABLE-A Output (VB-Audio Cable A)"));
        assert!(!cable_name("CABLE Output 16ch (VB-Audio Virtual Cable)"));
        assert!(!cable_name("Microphone (USB Audio)"));
        assert_eq!(
            cable_render_pin("CABLE Input (VB-Audio Virtual Cable)"),
            Some(true)
        );
        assert_eq!(
            cable_render_pin("CABLE In 16ch (VB-Audio Virtual Cable)"),
            Some(false)
        );
        for spaced in [
            "CABLE In 16 Ch (VB-Audio Virtual Cable)",
            "CABLE In 16 Ch",
            "CABLE Input 16 CH",
            "CABLE In 16 Channels (VB-Audio Virtual Cable)",
        ] {
            assert_eq!(cable_render_pin(spaced), Some(false));
        }
        assert_eq!(
            cable_render_pin("扬声器 (VB-Audio Virtual Cable)"),
            Some(true)
        );
        assert_eq!(cable_render_pin("CABLE-A Input (VB-Audio Cable A)"), None);
        assert_eq!(cable_render_pin("Speakers (USB Audio)"), None);
    }

    #[test]
    fn recorder_and_unlisted_apps_are_visible_without_our_bridge() {
        assert_eq!(
            bypass_name(72, 33, Some("steamwebhelper.exe")).as_deref(),
            Some("Steam")
        );
        assert_eq!(
            bypass_name(
                220,
                33,
                Some(r"C:\Program Files\WindowsApps\VoiceRecorder.exe")
            )
            .as_deref(),
            Some("录音机")
        );
        assert_eq!(
            bypass_name(373, 33, Some("MyNewGame.EXE")).as_deref(),
            Some("MyNewGame")
        );
        assert!(bypass_name(33, 33, Some("Lilt.exe")).is_none());
        assert!(bypass_name(0, 33, None).is_none());
        assert!(bypass_name(4, 33, None).is_none());
        assert!(bypass_name(18, 33, Some("audiodg.exe")).is_none());
        assert_eq!(bypass_name(18, 33, None).as_deref(), Some("应用 18"));
    }
    #[test]
    fn conflict_is_limited_to_render_writers() {
        assert_eq!(other_writer(&[], 100), None);
        assert_eq!(other_writer(&[100, 100], 100), None);
        assert_eq!(other_writer(&[100, 31], 100), Some(31));
    }
    #[test]
    #[ignore = "read-only smoke test requiring a Windows 11 desktop"]
    fn windows_read_only_probe() {
        let _apt = Apartment::init().unwrap();
        for flow in [eCapture, eRender] {
            for (device, _) in endpoints(flow).unwrap() {
                let name = device_name(&device).unwrap();
                assert!(!name.is_empty());
                let owners = active_sessions(&device, flow).unwrap();
                if name.contains("Star Y360") {
                    let labels = owners
                        .iter()
                        .map(|pid| {
                            image_path(*pid)
                                .and_then(|s| {
                                    Path::new(&s)
                                        .file_name()
                                        .map(|s| s.to_string_lossy().into_owned())
                                })
                                .unwrap_or_else(|| "system session".to_string())
                        })
                        .collect::<Vec<_>>();
                    println!(
                        "Y360 {} active clients: {labels:?}",
                        if flow == eRender { "render" } else { "capture" }
                    );
                }
            }
        }
        if cable_available() {
            let clients = capture_apps().unwrap();
            println!(
                "Windows sessions: connected={:?}, bypass={:?}",
                clients.connected, clients.bypass
            );
            println!("Writers: {:?}", check_writer());
        }
    }
}
