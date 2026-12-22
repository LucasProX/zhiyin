//! Global Windows audio diagnostics. No foreground tests, no per-app selection,
//! no restriction on how many consumers can listen to the translated stream.
//! The isolated legacy module can only undo pending 0.1.x preferences.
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

#[cfg(any(not(feature = "star-pilot"), test))]
use windows::Win32::Media::Audio::eRender;
#[cfg(any(not(feature = "star-pilot"), feature = "universal", test))]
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

#[cfg(any(not(feature = "star-pilot"), feature = "universal", test))]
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

#[cfg(any(not(feature = "star-pilot"), test))]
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

#[cfg(any(not(feature = "star-pilot"), test))]
fn cable_id() -> Result<String, String> {
    let matches: Vec<_> = capture_devices()
        .map_err(|e| format!("无法读取输入设备 ({e})"))?
        .into_iter()
        .filter(|(device, _)| device_name(device).is_ok_and(|s| cable_name(&s)))
        .map(|(_, id)| id)
        .collect();
    match matches.as_slice() {
        [] => Err("未检测到 VB-CABLE 虚拟麦克风".into()),
        [id] => Ok(id.clone()),
        _ => Err("检测到多个同名虚拟麦克风，已暂停连接".into()),
    }
}

#[cfg(any(not(feature = "star-pilot"), test))]
pub fn cable_available() -> bool {
    let Ok(_apartment) = Apartment::init() else {
        return false;
    };
    cable_id().is_ok()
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

#[cfg(any(not(feature = "star-pilot"), test))]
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
#[cfg(any(not(feature = "star-pilot"), test))]
pub fn capture_apps() -> Result<CaptureApps, String> {
    let _apt = Apartment::init()?;
    sessions_for(&[cable_id()?])
}

/// These are device sessions, not confirmation that an individual stream
/// uses system effects. RAW, exclusive and brokered streams may bypass them.
#[cfg(feature = "star-pilot")]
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
#[cfg(any(not(feature = "star-pilot"), test))]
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

/// Roll back stale per-application journals from Lilt 0.1.x. There is no
/// path to create new journals or apply new per-app preferences at runtime.
#[cfg(not(feature = "star-pilot"))]
pub fn recover() -> Result<(), String> {
    legacy::recover()
}

#[cfg(not(feature = "star-pilot"))]
mod legacy {
    use super::*;
    #[cfg(test)]
    use std::io::Write;
    use std::{
        ffi::c_void,
        fs::{self, File, OpenOptions},
        path::PathBuf,
    };
    use windows::{
        core::{IUnknown, GUID, HSTRING},
        Win32::{
            Media::Audio::{eCommunications, eConsole, eMultimedia, ERole},
            System::{
                Diagnostics::ToolHelp::{
                    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                    TH32CS_SNAPPROCESS,
                },
                WinRT::RoGetActivationFactory,
            },
        },
    };

    // Only the exact executable names supported by 0.1.x could have a journal.
    // These are never consulted by live mic routing or by the bypass detector.
    fn legacy_executable(exe: &str) -> bool {
        matches!(
            exe.to_ascii_lowercase().as_str(),
            "discord.exe"
                | "discordcanary.exe"
                | "discordptb.exe"
                | "ts3client_win64.exe"
                | "teamspeak.exe"
                | "teamspeak3.exe"
                | "mumble.exe"
                | "kook.exe"
                | "khl.exe"
                | "cs2.exe"
                | "csgo.exe"
                | "valorant-win64-shipping.exe"
                | "tslgame.exe"
                | "r5apex.exe"
                | "r5apex_dx12.exe"
                | "deltaforceclient-win64-shipping.exe"
                | "deltaforceclient.exe"
                | "overwatch.exe"
                | "rainbowsix.exe"
                | "rainbowsix_dx11.exe"
                | "rainbowsix_vulkan.exe"
                | "fortniteclient-win64-shipping.exe"
                | "escapefromtarkov.exe"
                | "marvel-win64-shipping.exe"
                | "cod.exe"
                | "modernwarfare.exe"
                | "league of legends.exe"
                | "dota2.exe"
                | "deadlock.exe"
                | "vrchat.exe"
                | "helldivers2.exe"
                | "lethal company.exe"
                | "phasmophobia.exe"
                | "rustclient.exe"
                | "dayz_x64.exe"
                | "gta5.exe"
                | "gta5_enhanced.exe"
                | "rdr2.exe"
                | "robloxplayerbeta.exe"
                | "destiny2.exe"
                | "sotgame.exe"
                | "narakabladepoint.exe"
                | "narakabladepointclient.exe"
                | "bf6.exe"
                | "bf2042.exe"
                | "bfv.exe"
                | "bf1.exe"
        )
    }

    fn processes() -> Vec<(String, u32)> {
        let mut found = Vec::new();
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return vec![];
            };
            let handle = Handle(snap);
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut ok = Process32FirstW(handle.0, &mut entry);
            while ok.is_ok() {
                let exe = String::from_utf16_lossy(
                    entry
                        .szExeFile
                        .split(|c| *c == 0)
                        .next()
                        .unwrap_or_default(),
                );
                if legacy_executable(&exe) {
                    let pid = entry.th32ProcessID;
                    if let Some(path) = image_path(pid) {
                        found.push((path, pid));
                    }
                }
                ok = Process32NextW(handle.0, &mut entry);
            }
        }
        found
    }
    const ROLES: [ERole; 3] = [eConsole, eMultimedia, eCommunications];
    const PREFIX: &str = r"\\?\SWD#MMDEVAPI#";
    const SUFFIX: &str = "#{2eef81be-33fa-4800-9670-1cd474972c3f}";

    // Win11 21H2+ IAudioPolicyConfigFactory. The exact IID is mandatory.
    // The prefix is IInspectable (6 entries) and 19 unrelated methods.
    #[repr(C)]
    struct PolicyVtable {
        prefix: [usize; 25],
        set: unsafe extern "system" fn(*mut c_void, u32, EDataFlow, ERole, *mut c_void) -> HRESULT,
        get: unsafe extern "system" fn(*mut c_void, u32, EDataFlow, ERole, *mut HSTRING) -> HRESULT,
    }
    #[derive(Clone)]
    #[repr(transparent)]
    struct Policy(IUnknown);
    // SAFETY: the factory is obtained by IID, transparently wraps IUnknown and
    // exposes only the two methods whose signatures we know for this interface.
    unsafe impl Interface for Policy {
        type Vtable = PolicyVtable;
        const IID: GUID = GUID::from_u128(0xab3d4648_e242_459f_b02f_541c70306324);
    }

    impl Policy {
        fn open() -> Result<Self, String> {
            unsafe {
                RoGetActivationFactory(&HSTRING::from("Windows.Media.Internal.AudioPolicyConfig"))
            }
            .map_err(|_| "当前系统无法恢复旧版本的应用输入偏好".into())
        }
        fn read(&self, pid: u32, role: ERole) -> Result<String, String> {
            let mut endpoint = HSTRING::new();
            let hr =
                unsafe { (self.vtable().get)(self.as_raw(), pid, eCapture, role, &mut endpoint) };
            if hr.0 as u32 == 0x80070490 {
                return Ok(String::new());
            } // ERROR_NOT_FOUND, follow system
            if hr.0 as u32 == 0x80070057 {
                return Err("等待旧版本关联的应用重新使用音频".into());
            }
            hr.ok()
                .map_err(|e| format!("无法读取应用麦克风设置 ({e})"))?;
            String::from_utf16(&endpoint).map_err(|_| "应用的输入设备标识无效".into())
        }
        fn write(&self, pid: u32, role: ERole, id: &str) -> Result<(), String> {
            let endpoint = HSTRING::from(id);
            // HSTRING is a transparent handle, a null HSTRING clears one role.
            let raw = unsafe { std::mem::transmute_copy::<HSTRING, *mut c_void>(&endpoint) };
            let hr = unsafe { (self.vtable().set)(self.as_raw(), pid, eCapture, role, raw) };
            hr.ok().map_err(|e| format!("无法更新应用麦克风设置 ({e})"))
        }

        // Electron apps often run audio in a separate process. Windows accepts
        // only PIDs with an existing audio session (render or capture).
        fn audio_pid(&self, first: u32, image: &str) -> Result<u32, String> {
            if image_path(first).as_deref() == Some(image) && self.read(first, eConsole).is_ok() {
                return Ok(first);
            }
            for (path, pid) in processes() {
                if path == image && self.read(pid, eConsole).is_ok() {
                    return Ok(pid);
                }
            }
            Err("等待旧版本关联的应用重新使用音频".into())
        }
    }

    fn unchanged(current: &str, assigned: &str, previous: &str) -> bool {
        current.eq_ignore_ascii_case(assigned) && !current.eq_ignore_ascii_case(previous)
    }

    fn route_dir() -> Result<PathBuf, String> {
        let root = std::env::var_os("LOCALAPPDATA").ok_or("无法定位应用恢复目录")?;
        Ok(PathBuf::from(root).join("Lilt").join("routes"))
    }

    fn journal_path(image: &str) -> Result<PathBuf, String> {
        let dir = route_dir()?;
        // A stable filename only. The full path is checked again before replay.
        let key = image
            .to_ascii_lowercase()
            .bytes()
            .fold(0xcbf29ce484222325u64, |h, b| {
                (h ^ b as u64).wrapping_mul(0x100000001b3)
            });
        Ok(dir.join(format!("{key:016x}.json")))
    }

    fn lock_journal(path: &Path) -> Result<File, String> {
        fs::create_dir_all(path.parent().unwrap())
            .map_err(|e| format!("无法建立恢复目录 ({e})"))?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path.with_extension("lock"))
            .map_err(|e| format!("无法打开路由锁 ({e})"))?;
        file.try_lock()
            .map_err(|_| "其他 zhiyin 实例正在管理此应用的麦克风".to_string())?;
        Ok(file)
    }

    struct Snapshot {
        image: String,
        assigned: String,
        previous: [String; 3],
    }

    fn is_endpoint(id: &str) -> bool {
        let id = id.to_ascii_lowercase();
        id.len() <= 2048
            && id.starts_with(&PREFIX.to_ascii_lowercase())
            && id.ends_with(SUFFIX)
            && !id.contains('\0')
    }

    impl Snapshot {
        #[cfg(test)]
        fn save(&self, path: &Path) -> Result<(), String> {
            let temp = path.with_extension("tmp");
            let data = serde_json::json!({"image": self.image, "cable": self.assigned, "prior": self.previous});
            (|| {
                let mut file = File::create(&temp)?;
                file.write_all(data.to_string().as_bytes())?;
                file.sync_all()?;
                drop(file);
                fs::rename(&temp, path)
            })()
            .map_err(|e| format!("无法保存原麦克风设置，已取消切换 ({e})"))
        }

        fn load(path: &Path, image: &str) -> Result<Self, String> {
            const BAD: &str = "无法验证此应用的原麦克风记录，已保留当前设置";
            let data: serde_json::Value =
                serde_json::from_slice(&fs::read(path).map_err(|_| BAD)?).map_err(|_| BAD)?;
            let assigned = data["cable"].as_str().ok_or(BAD)?;
            let previous: [String; 3] =
                serde_json::from_value(data["prior"].clone()).map_err(|_| BAD)?;
            if data["image"].as_str() != Some(image)
                || !is_endpoint(assigned)
                || previous.iter().any(|s| !s.is_empty() && !is_endpoint(s))
            {
                return Err(BAD.into());
            }
            Ok(Self {
                image: image.into(),
                assigned: assigned.into(),
                previous,
            })
        }

        fn rollback(&self, policy: &Policy, first: u32, path: &Path) -> Result<(), String> {
            let pid = policy.audio_pid(first, &self.image)?;
            let mut failure = None;
            for (role, before) in ROLES.into_iter().zip(&self.previous) {
                let result = (|| {
                    let now = policy.read(pid, role)?;
                    if unchanged(&now, &self.assigned, before) {
                        policy.write(pid, role, before)?;
                        if !policy.read(pid, role)?.eq_ignore_ascii_case(before) {
                            return Err("未能确认麦克风已恢复，稍后将自动重试".to_string());
                        }
                    }
                    Ok(())
                })();
                if let Err(e) = result {
                    failure = Some(e);
                }
            }
            if let Some(e) = failure {
                return Err(e);
            }
            fs::remove_file(path).map_err(|e| format!("麦克风已恢复，无法清理恢复记录 ({e})"))
        }
    }

    /// Retry interrupted restores only when the exact application is back. An
    /// overlapping live Route holds an OS file lock and is never rolled back here.
    pub fn recover() -> Result<(), String> {
        let mut dir = match fs::read_dir(route_dir()?) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err("无法检查麦克风恢复记录".into()),
        };
        if !dir
            .any(|e| e.is_ok_and(|entry| entry.path().extension().is_some_and(|ext| ext == "json")))
        {
            return Ok(());
        }
        let mut failure = None;
        for (image, pid) in processes() {
            let path = journal_path(&image)?;
            if !path.is_file() {
                continue;
            }
            let Ok(_lock) = lock_journal(&path) else {
                continue;
            };
            if !path.is_file() {
                continue;
            }
            let _apt = Apartment::init()?;
            let policy = Policy::open()?;
            // A dormant target has no Windows audio identity yet. Keep its
            // journal for the next scan without blocking an unrelated game.
            let Ok(pid) = policy.audio_pid(pid, &image) else {
                continue;
            };
            if let Err(e) = Snapshot::load(&path, &image)?.rollback(&policy, pid, &path) {
                failure = Some(e);
            }
        }
        failure.map_or(Ok(()), Err)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        fn packed(id: &str) -> String {
            format!("{PREFIX}{id}{SUFFIX}")
        }
        #[test]
        fn only_old_targets_have_legacy_journals() {
            assert!(legacy_executable("CS2.EXE"));
            assert!(legacy_executable("discord.exe"));
            assert!(!legacy_executable("voicerecorder.exe"));
            assert!(!legacy_executable("cs2.exe.bak"));
        }

        #[test]
        fn preserve_external_changes_and_preexisting_routes() {
            assert!(unchanged("CABLE", "cable", ""));
            assert!(unchanged("cable", "cable", "prior"));
            assert!(!unchanged("cable", "cable", "CABLE"));
            assert!(!unchanged("changed", "cable", "prior"));
            assert!(!unchanged("", "cable", "prior"));
        }

        #[test]
        fn recovery_record_is_exclusive_and_tied_to_the_image() {
            let root = std::env::temp_dir().join(format!("lilt-route-test-{}", std::process::id()));
            let path = root.join("test.json");
            let lock = lock_journal(&path).unwrap();
            assert!(lock_journal(&path).is_err());
            let snapshot = Snapshot {
                image: r"C:\Games\CS2.exe".into(),
                assigned: packed("cable"),
                previous: [String::new(), packed("a"), packed("b")],
            };
            snapshot.save(&path).unwrap();
            assert_eq!(
                Snapshot::load(&path, &snapshot.image).unwrap().previous,
                snapshot.previous
            );
            assert!(Snapshot::load(&path, r"C:\Other\CS2.exe").is_err());
            fs::write(&path, b"{}").unwrap();
            assert!(Snapshot::load(&path, &snapshot.image).is_err());
            drop(lock);
            drop(lock_journal(&path).unwrap());
            fs::remove_file(&path).unwrap();
            fs::remove_file(path.with_extension("lock")).unwrap();
            fs::remove_dir(root).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
