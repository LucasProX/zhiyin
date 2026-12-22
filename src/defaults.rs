//! System sound defaults, installation repairs, and reversible global microphone routing.
//! Only guard.rs implements the temporary capture transaction.
use serde_json::{json, Value};
use std::{collections::BTreeMap, ffi::c_void, fs, path::PathBuf};
use windows::{
    core::{IUnknown, Interface, GUID, HRESULT, HSTRING, PCWSTR},
    Win32::{
        Devices::FunctionDiscovery::{PKEY_Device_FriendlyName, PKEY_Device_Service},
        Foundation::{PROPERTYKEY, RPC_E_CHANGED_MODE},
        Media::Audio::{
            eCapture, eCommunications, eConsole, eMultimedia, eRender, EDataFlow, ERole, IMMDevice,
            IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
            StructuredStorage::{PropVariantClear, PropVariantToString},
            CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
        },
    },
};

const FLOWS: [(EDataFlow, &str); 2] = [(eCapture, "input"), (eRender, "output")];
const ROLES: [(ERole, &str); 3] = [
    (eConsole, "console"),
    (eMultimedia, "media"),
    (eCommunications, "communications"),
];
type Saved = BTreeMap<String, String>;

struct Com(bool);
impl Com {
    fn open() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr == RPC_E_CHANGED_MODE {
            return Ok(Self(false));
        }
        hr.ok()
            .map(|_| Self(true))
            .map_err(|_| "无法连接系统音频服务".into())
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() }
        }
    }
}

// Use the endpoint's actual PnP parent, not a friendly-name substring. A
// second virtual driver or a renamed virtual line must never be a restore target.
#[link(name = "cfgmgr32")]
extern "system" {
    fn CM_Locate_DevNodeW(node: *mut u32, id: *mut u16, flags: u32) -> u32;
    fn CM_Get_Parent(parent: *mut u32, node: u32, flags: u32) -> u32;
    fn CM_Get_Device_IDW(node: u32, buf: *mut u16, len: u32, flags: u32) -> u32;
    fn CM_Get_DevNode_PropertyW(
        node: u32,
        key: *const PROPERTYKEY,
        ty: *mut u32,
        buf: *mut u8,
        len: *mut u32,
        flags: u32,
    ) -> u32;
}
fn nul_text(buf: &[u16]) -> String {
    String::from_utf16_lossy(buf.split(|u| *u == 0).next().unwrap_or_default())
}
fn physical_bus(bus: &str) -> bool {
    matches!(
        bus,
        "USB"
            | "HDAUDIO"
            | "BTHENUM"
            | "BTHHFENUM"
            | "BTHLEDEVICE"
            | "BTHLE"
            | "INTELAUDIO"
            | "PCI"
            | "ACPI"
            | "SOUNDWIRE"
    )
}
fn hardware(id: &str) -> (bool, bool) {
    let mut path = format!(r"SWD\MMDEVAPI\{id}")
        .encode_utf16()
        .chain([0])
        .collect::<Vec<_>>();
    let (mut node, mut parent, mut ty) = (0u32, 0, 0);
    let mut buf = [0u16; 512];
    let mut bytes = std::mem::size_of_val(&buf) as u32;
    // SAFETY: valid buffers; the three CM lengths are in characters, bytes
    // and UTF-16 code units as required by the corresponding cfgmgr32 calls.
    unsafe {
        if CM_Locate_DevNodeW(&mut node, path.as_mut_ptr(), 0) != 0
            || CM_Get_Parent(&mut parent, node, 0) != 0
            || CM_Get_Device_IDW(parent, buf.as_mut_ptr(), buf.len() as u32, 0) != 0
        {
            return (false, false);
        }
        let path = nul_text(&buf).to_ascii_uppercase();
        let bus = path.split('\\').next().unwrap_or_default();
        let cable = CM_Get_DevNode_PropertyW(
            parent,
            &PKEY_Device_Service,
            &mut ty,
            buf.as_mut_ptr().cast(),
            &mut bytes,
            0,
        ) == 0
            && ty == 18
            && nul_text(&buf).eq_ignore_ascii_case("VBAudioVACMME");
        (cable, !cable && physical_bus(bus))
    }
}
fn identifier(device: &IMMDevice) -> windows::core::Result<String> {
    unsafe {
        let ptr = device.GetId()?;
        let result = ptr.to_string();
        CoTaskMemFree(Some(ptr.0.cast()));
        Ok(result?)
    }
}
fn device_name(d: &IMMDevice) -> windows::core::Result<String> {
    unsafe {
        let store = d.OpenPropertyStore(STGM_READ)?;
        let mut value = store.GetValue(&PKEY_Device_FriendlyName)?;
        let mut buf = [0u16; 1024];
        let name = PropVariantToString(&value, &mut buf);
        PropVariantClear(&mut value)?;
        name?;
        Ok(nul_text(&buf))
    }
}
#[derive(Clone, Debug)]
struct Endpoint {
    id: String,
    name: String,
    flow: EDataFlow,
    cable: bool,
    physical: bool,
}
impl Endpoint {
    fn info(&self) -> Value {
        json!({"id":self.id,"name":self.name,"flow":if self.flow==eCapture{"input"}else{"output"},
            "cable":self.cable,"physical":self.physical})
    }
}
struct System {
    all: Vec<Endpoint>,
    devices: IMMDeviceEnumerator,
    _com: Com,
}
impl System {
    fn open() -> Result<Self, String> {
        let com = Com::open()?;
        let read = |e: windows::core::Error| format!("读取系统声音设备失败（{}）", e.code());
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(read)?;
            let mut all = Vec::new();
            for (flow, _) in FLOWS {
                let list = devices
                    .EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)
                    .map_err(read)?;
                for i in 0..list.GetCount().map_err(read)? {
                    let d = list.Item(i).map_err(read)?;
                    let id = identifier(&d).map_err(read)?;
                    let (cable, physical) = hardware(&id);
                    let name = device_name(&d).unwrap_or_else(|_| "未命名音频设备".to_owned());
                    all.push(Endpoint {
                        id,
                        name,
                        flow,
                        cable,
                        physical,
                    });
                }
            }
            Ok(Self {
                all,
                devices,
                _com: com,
            })
        }
    }
    fn find(&self, flow: EDataFlow, id: &str) -> Option<&Endpoint> {
        self.all
            .iter()
            .find(|e| e.flow == flow && e.id.eq_ignore_ascii_case(id))
    }
    fn default(&self, flow: EDataFlow, role: ERole) -> Option<&Endpoint> {
        let d = unsafe { self.devices.GetDefaultAudioEndpoint(flow, role) }.ok()?;
        self.find(flow, &identifier(&d).ok()?)
    }
    fn records(&self) -> impl Iterator<Item = (EDataFlow, ERole, String, &Endpoint)> {
        FLOWS.into_iter().flat_map(move |(flow, f)| {
            ROLES.into_iter().filter_map(move |(role, r)| {
                let d = self.default(flow, role)?;
                Some((flow, role, format!("{f}.{r}"), d))
            })
        })
    }
}

fn record_path() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("Lilt")
            .join("physical-defaults.json"),
    )
}
fn previous() -> Saved {
    record_path()
        .and_then(|p| fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Read only. The array of defaults has one entry per active role and direction.
pub fn report() -> Result<Value, String> {
    let sys = System::open()?;
    let saved = previous();
    let mut entries = vec![];
    for (flow, _, key, d) in sys.records() {
        let mut v = d.info();
        v["role"] = json!(key.split_once('.').unwrap().1);
        v["known"] = json!(saved
            .get(&key)
            .and_then(|id| sys.find(flow, id))
            .filter(|e| e.physical)
            .map(|e| &e.id));
        entries.push(v);
    }
    Ok(json!({"defaults":entries,"devices":sys.all.iter().map(Endpoint::info).collect::<Vec<_>>()}))
}

/// Store only active hardware IDs. Do not replace a known device with a
/// virtual driver or infer the communications device from another role.
pub fn remember() {
    let Some(path) = record_path() else { return };
    let Ok(sys) = System::open() else { return };
    let mut saved = previous();
    let before = saved.clone();
    for (_, _, key, d) in sys.records() {
        if d.physical {
            saved.insert(key, d.id.clone());
        }
    }
    if before == saved || fs::create_dir_all(path.parent().unwrap()).is_err() {
        return;
    }
    let tmp = path.with_extension("tmp");
    if let Ok(data) = serde_json::to_vec(&saved) {
        if fs::write(&tmp, data).is_ok() {
            let _ = fs::rename(&tmp, &path);
        }
    }
}

// Windows 11 IPolicyConfig, distinct from the per-app policy in routing.rs.
// ABI reference: github.com/LizardByte/Sunshine/blob/master/src/platform/windows/PolicyConfig.h
#[repr(C)]
struct PolicyTable {
    // IUnknown (3) + GetMixFormat through SetPropertyValue (10).
    prefix: [usize; 13],
    set_default: unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> HRESULT,
}
#[derive(Clone)]
#[repr(transparent)]
struct Policy(IUnknown);
unsafe impl Interface for Policy {
    type Vtable = PolicyTable;
    const IID: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
}

fn plans_for(original: &Endpoint, target: &Endpoint) -> bool {
    original.cable
        && !original.physical
        && target.physical
        && !target.cable
        && original.flow == target.flow
        && !original.id.eq_ignore_ascii_case(&target.id)
}
fn apply(sys: &System, ids: &Saved) -> Result<usize, String> {
    let mut plan = vec![];
    for (flow, role, key, current) in sys.records() {
        if !current.cable {
            continue;
        }
        let Some(id) = ids.get(&key) else { continue };
        let Some(target) = sys.find(flow, id) else {
            continue;
        };
        if plans_for(current, target) {
            plan.push((flow, role, current, target));
        }
    }
    if plan.is_empty() {
        return Ok(0);
    }
    let policy: Policy = unsafe {
        CoCreateInstance(
            &GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9),
            None,
            CLSCTX_ALL,
        )
    }
    .map_err(|_| "此 Windows 版本无法恢复默认声音设备")?;
    for &(flow, role, source, target) in &plan {
        // Re-read just before each write. On Windows Console and Multimedia
        // may be coupled, and the user can also change devices in Settings.
        let Some(now) = sys.default(flow, role) else {
            continue;
        };
        if !now.id.eq_ignore_ascii_case(&source.id) {
            continue;
        }
        if !hardware(&target.id).1 || !hardware(&source.id).0 {
            continue;
        }
        let id = HSTRING::from(target.id.as_str());
        unsafe { (policy.vtable().set_default)(policy.as_raw(), PCWSTR(id.as_ptr()), role) }
            .ok()
            .map_err(|e| format!("无法还原 {}（{}）", target.name, e.code()))?;
    }
    let mut n = 0;
    for (flow, role, source, target) in plan {
        let now = sys
            .default(flow, role)
            .ok_or("声音设备已更改，无法确认恢复情况")?;
        if now.id.eq_ignore_ascii_case(&target.id) {
            n += 1;
        } else if now.id.eq_ignore_ascii_case(&source.id) {
            return Err(format!("Windows 尚未启用 {}，请稍后重试", target.name));
        }
    }
    Ok(n)
}

/// Only restore roles with a previously observed, still-present hardware ID.
/// Invoke after the user starts setup or requests a repair. Never on a timer.
pub fn restore_known() -> Result<usize, String> {
    let saved = previous();
    if saved.is_empty() {
        return Ok(0);
    }
    apply(&System::open()?, &saved)
}
/// Resolve explicit user choices. None leaves that entire direction unchanged.
pub fn repair(input_id: Option<&str>, output_id: Option<&str>) -> Result<usize, String> {
    let sys = System::open()?;
    let mut choices = Saved::new();
    for ((flow, f), id) in FLOWS.into_iter().zip([input_id, output_id]) {
        let Some(id) = id else { continue };
        let target = sys
            .find(flow, id)
            .filter(|d| d.physical)
            .ok_or("所选物理设备已断开，请重新选择")?;
        for (_, r) in ROLES {
            choices.insert(format!("{f}.{r}"), target.id.clone());
        }
    }
    apply(&sys, &choices)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_guess_or_target_another_virtual_driver() {
        let cable = Endpoint {
            id: "line".into(),
            name: "line".into(),
            flow: eCapture,
            cable: true,
            physical: false,
        };
        let mic = Endpoint {
            id: "mic".into(),
            name: "mic".into(),
            flow: eCapture,
            cable: false,
            physical: true,
        };
        assert!(plans_for(&cable, &mic));
        assert!(!plans_for(&mic, &cable));
        assert!(!plans_for(&mic, &mic));
        assert!(!plans_for(
            &cable,
            &Endpoint {
                flow: eRender,
                ..mic.clone()
            }
        ));
        assert!(!plans_for(
            &cable,
            &Endpoint {
                physical: false,
                ..mic.clone()
            }
        ));
        assert!(!plans_for(
            &Endpoint {
                cable: false,
                ..cable.clone()
            },
            &mic
        ));
        assert!(!physical_bus("ROOT"));
        assert!(!physical_bus("SWD"));
    }
    #[test]
    #[ignore = "read-only audio device inventory on Windows 11"]
    fn read_only_inventory() {
        let status = report().unwrap();
        assert!(status["devices"].is_array());
        for item in status["devices"].as_array().unwrap() {
            assert!(!item["physical"].as_bool().unwrap() || !item["cable"].as_bool().unwrap())
        }
    }
}

#[path = "guard.rs"]
mod guard;
#[allow(unused_imports)]
pub use guard::{prepare_global, recover_global, watchdog_entry, GlobalPlan, GlobalRoute};
