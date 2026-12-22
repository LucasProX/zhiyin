//! Open only microphones explicitly provisioned for this user. The endpoint
//! name is for display only. Matching always uses current device metadata.
use super::{endpoint_raw, Device, RegGetValueW, COMPONENT};
use crate::routing;
use lilt_endpoint_core::{binding, wire};
use windows::{
    core::{Interface, GUID},
    Win32::{
        Foundation::PROPERTYKEY,
        Media::Audio::*,
        System::Com::{
            CoCreateInstance, CoTaskMemFree, StructuredStorage::PropVariantClear, CLSCTX_ALL,
            STGM_READ,
        },
        System::Variant::VT_LPWSTR,
    },
};

const UNIVERSAL: &str = "{745AED33-0088-4A9E-AC43-521A4EB9B751}";
const HEADSET: &str = "{11C0744D-97AB-4CF1-8D5D-F83D2CA71C7F}";
const FX_MFX: &str = "{D04E05A6-594B-4FB6-A80D-01AF5EED7D1D},6";
const FX_MODES: &str = "{D3993A3F-99C2-4402-B5EC-A92A0367664B},6";
const MODES: [&str; 4] = [
    "{C18E2F7E-933D-4965-B7D1-1EEF228D2AF3}",
    "{98951333-B9CD-48B1-A0A3-FF40682D73F7}",
    "{FC1CFC9B-B9D6-4CFA-B5E0-4BB2166878B2}",
    "{4780004E-7133-41D8-8C74-660DADD2C0EE}",
];
// An ordinary anchor can be healthy even if communications mode has been
// removed by a driver update. Require all four distinct entries on disk too.
fn complete_modes(data: &[u16]) -> bool {
    let Some(entries) = data.strip_suffix(&[0, 0]) else {
        return false;
    };
    let mut mask = 0u8;
    for entry in entries.split(|c| *c == 0) {
        let Ok(value) = String::from_utf16(entry) else {
            return false;
        };
        let Some(index) = MODES.iter().position(|m| m.eq_ignore_ascii_case(&value)) else {
            return false;
        };
        let bit = 1 << index;
        if mask & bit != 0 {
            return false;
        }
        mask |= bit;
    }
    mask == 15
}
const DISABLED: &str = "{1DA5D803-D492-4EDD-8C23-E0C0FFEE7F0E},5";

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum State {
    Bound,
    Bluetooth,
    BluetoothReady,
    HeadsetReady,
    BluetoothConflict,
    Pilot,
    Unbound,
    Disabled,
    Conflict,
    Incomplete,
    NotForUser,
    Unsupported,
}
impl State {
    fn label(self) -> &'static str {
        match self {
            Self::Bluetooth => "蓝牙待命 · 跟随录音应用",
            Self::BluetoothReady => "蓝牙免提 · 尚未安装音效",
            Self::HeadsetReady => "已识别蓝牙耳麦 · 尚未接入，仍传原声",
            Self::BluetoothConflict => "蓝牙音效配置不兼容，保持原样",
            Self::Bound => "已关联通用组件",
            Self::Pilot => "已关联 Y360 兼容组件",
            Self::Unbound => "未接入，需检查音效兼容性",
            Self::Disabled => "设备音效已关闭或状态未知",
            Self::Incomplete => "音效模式不完整，可能漏传原声",
            Self::Conflict => "已有其他模式音效",
            Self::NotForUser => "用户或设备绑定不匹配",
            Self::Unsupported => "暂不支持此输入，保留原声",
        }
    }
    fn enabled(self) -> bool {
        matches!(self, Self::Bound | Self::Pilot | Self::Bluetooth)
    }
}
#[derive(Debug, Clone)]
struct Input {
    id: String,
    name: String,
    state: State,
    communications: bool,
    multimedia: bool,
}

fn device_id(d: &IMMDevice) -> Option<String> {
    unsafe {
        let raw = d.GetId().ok()?;
        let id = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0.cast()));
        id
    }
}

fn property(d: &IMMDevice, fmtid: u128, pid: u32) -> Option<String> {
    unsafe {
        let p = d.OpenPropertyStore(STGM_READ).ok()?;
        let mut value = p
            .GetValue(&PROPERTYKEY {
                fmtid: GUID::from_u128(fmtid),
                pid,
            })
            .ok()?;
        let prop = &value.Anonymous.Anonymous;
        let text = if prop.vt == VT_LPWSTR && !prop.Anonymous.pwszVal.is_null() {
            prop.Anonymous.pwszVal.to_string().ok()
        } else {
            None
        };
        PropVariantClear(&mut value).ok()?;
        text
    }
}

fn classify(dev: &IMMDevice, id: &str, user: &str) -> State {
    let Some(guid) = wire::capture_guid(id) else {
        return State::Unsupported;
    };
    let (Some(ks), Some(jack)) = (
        property(dev, 0x233164c8_1b2c_4c7d_bc68_b671687a2567, 1),
        property(dev, 0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e, 8),
    ) else {
        return State::Unsupported;
    };
    if !binding::valid_mic(&ks, &jack) {
        return State::Unsupported;
    }
    let path: Vec<_> = format!(
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Capture\{guid}\FxProperties"
    )
    .encode_utf16()
    .chain([0])
    .collect();
    let read = |name: &str, ty: u32, data: &mut [u16]| {
        let mut len = std::mem::size_of_val(data) as u32;
        let key = name.encode_utf16().chain([0]).collect::<Vec<_>>();
        let rc = unsafe {
            RegGetValueW(
                0x80000002u32 as i32 as isize,
                path.as_ptr(),
                key.as_ptr(),
                ty | 0x00010000,
                std::ptr::null_mut(),
                data.as_mut_ptr().cast(),
                &mut len,
            )
        };
        (rc, len)
    };
    let mut disabled = [0u16; 2];
    match read(DISABLED, 0x10, &mut disabled) {
        (2, _) => {}
        (0, 4) if disabled == [0, 0] => {}
        _ => return State::Disabled,
    }
    let bluetooth = binding::hands_free(&ks, &jack);
    let mut native_proxy = false;
    if bluetooth {
        let guid_value = |key: &str| {
            let mut value = [0u16; 39];
            if read(key, 2, &mut value) != (0, 78) || value[38] != 0 {
                return None;
            }
            String::from_utf16(&value[..38]).ok()
        };
        let (Some(association), Some(endpoint)) = (
            guid_value(binding::FX_ASSOCIATION),
            guid_value(binding::FX_ENDPOINT),
        ) else {
            return State::BluetoothConflict;
        };
        native_proxy = binding::proxy_matches(&association, &endpoint);
        if !binding::managed_proxy_for(&jack, &association, &endpoint) {
            return State::BluetoothConflict;
        }
    }
    let mut effect = [0u16; 39];
    match read(FX_MFX, 2, &mut effect) {
        (2, _) if bluetooth && native_proxy && binding::shared_headset(&ks, &jack) => {
            return State::HeadsetReady
        }
        (2, _) if bluetooth && native_proxy => return State::BluetoothReady,
        (2, _) if bluetooth => return State::BluetoothConflict,
        (2, _) => return State::Unbound,
        (0, 78) if effect[38] == 0 => {}
        _ => return State::Conflict,
    }
    let clsid = String::from_utf16_lossy(&effect[..38]);
    if ![UNIVERSAL, COMPONENT, HEADSET]
        .iter()
        .any(|id| clsid.eq_ignore_ascii_case(id))
    {
        return State::Conflict;
    }
    let mut modes = [0u16; 256];
    let (rc, n) = read(FX_MODES, 0x20, &mut modes);
    if rc != 0 || !n.is_multiple_of(2) || !modes.get(..n as usize / 2).is_some_and(complete_modes) {
        return State::Incomplete;
    }
    if clsid.eq_ignore_ascii_case(HEADSET) {
        if binding::resolve_headset(id, &ks, &jack).as_deref() == Some(user) {
            State::Bluetooth
        } else {
            State::NotForUser
        }
    } else if clsid.eq_ignore_ascii_case(UNIVERSAL) {
        if binding::resolve(id, &ks, &jack).as_deref() == Some(user) {
            if bluetooth {
                State::Bluetooth
            } else {
                State::Bound
            }
        } else {
            State::NotForUser
        }
    } else if clsid.eq_ignore_ascii_case(COMPONENT)
        && endpoint_raw::y360(id)
        && endpoint_raw::supported(dev).unwrap_or(false)
    {
        State::Pilot
    } else {
        State::Conflict
    }
}

fn inventory() -> Result<Vec<Input>, String> {
    let _apt = endpoint_raw::Apartment::open()?;
    let sid = wire::current_user_sid().map_err(|_| "无法核实当前 Windows 用户")?;
    let e: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
        .map_err(|_| "无法读取 Windows 录音设备")?;
    let default = |role| {
        unsafe { e.GetDefaultAudioEndpoint(eCapture, role) }
            .ok()
            .and_then(|d| device_id(&d))
    };
    let comm = default(eCommunications);
    let media = default(eMultimedia);
    let mut inputs: Vec<_> = routing::capture_devices()
        .map_err(|_| "无法列出录音设备")?
        .into_iter()
        .map(|(dev, id)| Input {
            communications: comm.as_ref().is_some_and(|s| s.eq_ignore_ascii_case(&id)),
            multimedia: media.as_ref().is_some_and(|s| s.eq_ignore_ascii_case(&id)),
            name: routing::device_name(&dev).unwrap_or_else(|_| "未命名麦克风".into()),
            state: classify(&dev, &id, &sid),
            id,
        })
        .collect();
    inputs.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(inputs)
}

// One physical source for the utterance. Other explicitly attached capture
// endpoints only receive the mute command and the same translated audio.
fn choose(inputs: &[Input]) -> Result<Vec<Device>, String> {
    let mut wired: Vec<_> = inputs
        .iter()
        .filter(|d| matches!(d.state, State::Bound | State::Pilot))
        .collect();
    let mut passive: Vec<_> = inputs
        .iter()
        .filter(|d| d.state == State::Bluetooth)
        .collect();
    passive.sort_by_key(|d| (!d.communications, !d.multimedia));
    // Do not create an active capture stream on HFP, even when it is the
    // system default. A live HFP client can join the wired baseline later.
    if wired.is_empty() && passive.is_empty() {
        if inputs
            .iter()
            .any(|d| matches!(d.state, State::BluetoothReady | State::HeadsetReady))
        {
            return Err("蓝牙麦克风尚未安装音效，系统输入未更改".into());
        }
        return Err("没有已接入的实体麦克风，系统输入未更改".into());
    }
    if wired.len() > 1 {
        let primary = wired
            .iter()
            .position(|d| d.communications)
            .or_else(|| wired.iter().position(|d| d.multimedia))
            .ok_or("多个有线麦克风均非默认输入，无法确定翻译来源")?;
        let first = wired.remove(primary);
        wired.insert(0, first);
    }
    let enabled = wired.into_iter().chain(passive);
    Ok(enabled
        .map(|d| Device {
            id: d.id.clone(),
            name: d.name.clone(),
            duplex: matches!(d.state, State::Bound | State::Bluetooth),
            passive: d.state == State::Bluetooth,
        })
        .collect())
}
pub(super) fn plan() -> Result<Vec<Device>, String> {
    choose(&inventory()?)
}
pub(super) fn refresh_plan(before: &[Device]) -> Result<Vec<Device>, String> {
    refresh_from(before, &inventory()?)
}
fn refresh_from(before: &[Device], inputs: &[Input]) -> Result<Vec<Device>, String> {
    // An unplugged, passive-only set has no active stream to protect. Keep
    // waiting for its return. Never hide an explicit revocation or conflict.
    if !before.is_empty()
        && before.iter().all(|d| d.passive)
        && !inputs.iter().any(|d| {
            d.state.enabled() || before.iter().any(|old| old.id.eq_ignore_ascii_case(&d.id))
        })
    {
        return Ok(Vec::new());
    }
    let current = choose(inputs)?;
    check_plan(before, &current)?;
    Ok(current)
}
// Pin source and recipients for this session. A replug or change of the
// selected source must never redirect an in-flight sentence to another mic.
pub(super) fn check_plan(before: &[Device], now: &[Device]) -> Result<(), String> {
    let wired_before = before.iter().filter(|d| !d.passive);
    let wired_now = now.iter().filter(|d| !d.passive);
    if before.is_empty()
        || !wired_before
            .map(|d| (d.id.to_ascii_lowercase(), d.duplex))
            .eq(wired_now.map(|d| (d.id.to_ascii_lowercase(), d.duplex)))
    {
        return Err("麦克风连接已变化，请重新开启翻译".into());
    }
    Ok(())
}
pub(crate) fn label() -> String {
    inventory()
        .ok()
        .and_then(|inputs| {
            choose(&inputs)
                .ok()
                .map(|v| v[0].name.clone())
                .or_else(|| preview_target(&inputs).ok().map(|d| d.name.clone()))
        })
        .unwrap_or_else(|| "暂无可用麦克风".into())
}
fn preview_target(inputs: &[Input]) -> Result<&Input, String> {
    if let Ok(bound) = choose(inputs) {
        return inputs
            .iter()
            .find(|d| d.id == bound[0].id)
            .ok_or_else(|| "录音设备已变化".into());
    }
    inputs
        .iter()
        .filter(|d| d.state != State::Unsupported)
        .min_by_key(|d| (!d.communications, !d.multimedia))
        .filter(|d| d.communications || d.multimedia)
        .ok_or_else(|| "未找到可试听的默认麦克风".into())
}
pub(crate) fn preview_id() -> Result<String, String> {
    Ok(preview_target(&inventory()?)?.id.clone())
}
pub(crate) fn preview_source() -> Result<(String, String), String> {
    let inputs = inventory()?;
    let input = preview_target(&inputs)?;
    Ok((input.id.clone(), input.name.clone()))
}

/// Caller holds the capture thread's COM apartment. Resolve again on the
/// owning thread to reject a replug between inventory and WASAPI activation.
pub(crate) fn reopen(id: &str, trial: bool) -> Result<IMMDevice, String> {
    let user = wire::current_user_sid().map_err(|_| "无法核实当前 Windows 用户")?;
    let (dev, actual) = routing::capture_devices()
        .map_err(|_| "无法查询麦克风")?
        .into_iter()
        .find(|(_, x)| id.eq_ignore_ascii_case(x))
        .ok_or("麦克风已断开")?;
    let endpoint: IMMEndpoint = dev.cast().map_err(|_| "无法识别设备方向")?;
    if unsafe { endpoint.GetDataFlow() }.ok() != Some(eCapture) {
        return Err("设备不是录音端".into());
    }
    let state = classify(&dev, &actual, &user);
    if trial {
        if state == State::Unsupported || !preview_id()?.eq_ignore_ascii_case(id) {
            return Err("试听设备已变化，请重试".into());
        }
    } else if state == State::Bluetooth {
        return Err("蓝牙免提只跟随其他应用，无法常驻打开".into());
    } else if !state.enabled() {
        return Err(state.label().into());
    }
    Ok(dev)
}

pub(crate) fn paired_headset_render(
    input: &IMMDevice,
    expected: &str,
) -> Result<IMMDevice, String> {
    let ks = |dev: &IMMDevice| property(dev, 0x233164c8_1b2c_4c7d_bc68_b671687a2567, 1);
    let jack = |dev: &IMMDevice| property(dev, 0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e, 8);
    let path = ks(input).ok_or("Missing capture path")?;
    let kind = jack(input).ok_or("Missing capture jack")?;
    if !binding::shared_headset(&path, &kind) || !super::duplex::valid_render_id(expected) {
        return Err("Expected the paired shared HFP interface".into());
    }
    let e: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
        .map_err(|_| "No audio enumerator")?;
    // Windows 11 can hide the paired HFP output from ordinary enumeration.
    // Resolve only the exact healthy render child checked against the same
    // PnP device and container by the trial controller.
    let wide = expected.encode_utf16().chain([0]).collect::<Vec<_>>();
    let dev = unsafe { e.GetDevice(windows::core::PCWSTR(wide.as_ptr())) }
        .map_err(|_| "Missing exact phone render")?;
    let ep: IMMEndpoint = dev.cast().map_err(|_| "No render endpoint")?;
    if unsafe { ep.GetDataFlow() }.ok() != Some(eRender)
        || unsafe { dev.GetState() }.ok() != Some(DEVICE_STATE_ACTIVE)
        || !device_id(&dev).is_some_and(|s| s.eq_ignore_ascii_case(expected))
        || !ks(&dev).is_some_and(|s| s.eq_ignore_ascii_case(&path))
        || !jack(&dev).is_some_and(|s| s.eq_ignore_ascii_case(&kind))
    {
        return Err("Unexpected or disconnected hands-free render".into());
    }
    Ok(dev)
}

pub(crate) fn bound_headset(id: &str) -> Result<IMMDevice, String> {
    let (dev, v2, hfp, _) = audit_target(id)?;
    let sid = wire::current_user_sid().map_err(|_| "无法核实蓝牙耳麦用户")?;
    let ks = property(&dev, 0x233164c8_1b2c_4c7d_bc68_b671687a2567, 1).ok_or("无法读取耳麦路径")?;
    let jack =
        property(&dev, 0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e, 8).ok_or("无法核实耳麦接口")?;
    if !v2 || !hfp || binding::resolve_headset(id, &ks, &jack).as_deref() != Some(&sid) {
        return Err("蓝牙录音端与本机已验证的耳麦不匹配".into());
    }
    Ok(dev)
}

#[cfg(test)]
pub(crate) fn unbound_headset_for_clock(id: &str) -> Result<IMMDevice, String> {
    let sid = wire::current_user_sid().map_err(|_| "Cannot verify owner")?;
    let (dev, actual) = routing::capture_devices()
        .map_err(|_| "Cannot enumerate capture devices")?
        .into_iter()
        .find(|(_, x)| x.eq_ignore_ascii_case(id))
        .ok_or("No active trial endpoint")?;
    let name = routing::device_name(&dev).map_err(|_| "Cannot read microphone name")?;
    if classify(&dev, &actual, &sid) != State::HeadsetReady
        || !name.contains("AirPods Pro - Find My")
    {
        return Err("Expected the exact, unbound headset capture endpoint".into());
    }
    Ok(dev)
}

#[cfg(test)]
pub(crate) fn trial_halo(id: &str, bound: bool) -> Result<IMMDevice, String> {
    // This check never selects a provider by display name alone. Require
    // the precise endpoint and the Bluetooth proxy configuration as well.
    let sid = wire::current_user_sid().map_err(|_| "Not a supported local user")?;
    let (dev, actual) = routing::capture_devices()
        .map_err(|_| "Cannot enumerate capture devices")?
        .into_iter()
        .find(|(_, x)| id.eq_ignore_ascii_case(x))
        .ok_or("The trial endpoint is missing")?;
    let state = classify(&dev, &actual, &sid);
    let name = routing::device_name(&dev).map_err(|_| "Cannot read microphone name")?;
    if !name.contains("花再 Halo Soundbar")
        || state
            != if bound {
                State::Bluetooth
            } else {
                State::BluetoothReady
            }
    {
        return Err(format!("Unexpected Halo trial state: {}", state.label()));
    }
    Ok(dev)
}
// Re-enumerate instead of trusting a label or a list index sent by the UI.
pub(crate) fn audit_target(id: &str) -> Result<(IMMDevice, bool, bool, String), String> {
    let sid = wire::current_user_sid().map_err(|_| "无法核实当前 Windows 用户")?;
    let (dev, actual) = routing::capture_devices()
        .map_err(|_| "无法读取录音设备")?
        .into_iter()
        .find(|(_, x)| x.eq_ignore_ascii_case(id))
        .ok_or("麦克风已断开")?;
    let state = classify(&dev, &actual, &sid);
    if !state.enabled() {
        return Err(state.label().into());
    }
    let name = routing::device_name(&dev).unwrap_or_else(|_| "麦克风".into());
    Ok((dev, state != State::Pilot, state == State::Bluetooth, name))
}

pub(crate) fn audit_ids() -> Result<Vec<String>, String> {
    Ok(inventory()?
        .into_iter()
        .filter(|d| d.state.enabled())
        .map(|d| d.id)
        .collect())
}

// Read the exact endpoint's current state. Never unmute or adjust gain
// automatically. A working post-effect tone can coexist with muted input.
pub(crate) fn muted(id: &str) -> Option<bool> {
    wire::capture_guid(id)?;
    let _apt = endpoint_raw::Apartment::open().ok()?;
    let e: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok()?;
    let wide: Vec<_> = id.encode_utf16().chain([0]).collect();
    let dev = unsafe { e.GetDevice(windows::core::PCWSTR(wide.as_ptr())) }.ok()?;
    let ep: IMMEndpoint = dev.cast().ok()?;
    if unsafe { ep.GetDataFlow() }.ok() != Some(eCapture)
        || unsafe { dev.GetState() }.ok() != Some(DEVICE_STATE_ACTIVE)
        || !device_id(&dev).is_some_and(|v| v.eq_ignore_ascii_case(id))
    {
        return None;
    }
    let level: Endpoints::IAudioEndpointVolume = unsafe { dev.Activate(CLSCTX_ALL, None) }.ok()?;
    let mute = unsafe { level.GetMute() }.ok()?.as_bool();
    if mute {
        return Some(true);
    }
    let gain = unsafe { level.GetMasterVolumeLevelScalar() }.ok()?;
    (0.0..=1.0).contains(&gain).then_some(gain == 0.)
}

pub(crate) fn overview(active: &[String]) -> serde_json::Value {
    overview_with_output(active, 0)
}
pub(crate) fn overview_with_output(active: &[String], output: u32) -> serde_json::Value {
    match inventory() {
        Ok(inputs) => {
            let plan = choose(&inputs);
            let pair = super::duplex::Pair::read();
            serde_json::json!({
                "inputs": inputs.iter().map(|d|serde_json::json!({
                    "name":d.name,"status":d.state.label(),"communications":d.communications,
                    "multimedia":d.multimedia,"attached":d.state.enabled(),
                    "handsFree":matches!(d.state,State::Bluetooth|State::BluetoothReady|State::HeadsetReady|State::BluetoothConflict),
                    "passive":d.state==State::Bluetooth,
                    "inputMuted":d.state.enabled().then(||muted(&d.id)).flatten(),
                    "pairedSupport":if d.state==State::Bluetooth && pair.as_ref().is_some_and(|p|p.output_for(&d.id).is_some()) {
                        match output {1=>"active",2=>"unavailable",_=>"standby"}
                    } else { "off" },
                    "live":d.state.enabled() && active.iter().any(|id|id.eq_ignore_ascii_case(&d.id)),
                    "primary":d.state.enabled() && active.first().is_some_and(|id|id.eq_ignore_ascii_case(&d.id)),
                })).collect::<Vec<_>>(),
                "source":active.first().and_then(|id|inputs.iter().find(|d|d.id.eq_ignore_ascii_case(id)).map(|d|&d.name))
                    .or_else(||plan.as_ref().ok().and_then(|list|list.iter().find(|d|!d.passive).map(|d|&d.name))),
                "waitingForApplication":plan.as_ref().is_ok_and(|list|list.iter().all(|d|d.passive)) && active.is_empty(),
                "error":plan.err(),
            })
        }
        Err(e) => serde_json::json!({"error":e}),
    }
}
pub(crate) fn report() {
    let result = overview(&[]);
    println!(
        "{}",
        serde_json::json!({"captureStarted":false,"graphVerified":false,
        "defaultsChanged":false,"enginePresent":crate::speech::ready(),"inventory":result,
        "adapter":crate::adaptive::scan().summary})
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    fn device(id: &str, s: State, comm: bool, media: bool) -> Input {
        Input {
            id: id.into(),
            name: "同名麦克风".into(),
            communications: comm,
            multimedia: media,
            state: s,
        }
    }
    #[test]
    fn incomplete_duplicate_and_unknown_effect_modes_are_not_accepted() {
        let encode = |v: &[&str]| {
            v.iter()
                .flat_map(|s| s.encode_utf16().chain([0]))
                .chain([0])
                .collect::<Vec<_>>()
        };
        assert!(complete_modes(&encode(&MODES)));
        let mut reversed = MODES;
        reversed.reverse();
        assert!(complete_modes(&encode(&reversed)));
        assert!(!complete_modes(&encode(&MODES[..3])));
        let mut wrong = MODES;
        wrong[1] = MODES[0];
        assert!(!complete_modes(&encode(&wrong)));
        wrong[1] = "unknown";
        assert!(!complete_modes(&encode(&wrong)));
        let mut malformed = encode(&MODES);
        malformed.pop();
        assert!(!complete_modes(&malformed));
    }
    #[test]
    fn one_default_source_identical_names_and_filtered_outputs() {
        let inputs = [
            device("ignored", State::Unsupported, false, false),
            device("blocked", State::NotForUser, false, false),
            device("disabled", State::Disabled, false, false),
            device("B", State::Pilot, false, true),
            device("A", State::Bound, true, false),
        ];
        let plan = choose(&inputs).unwrap();
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].id, "A");
        assert!(plan[0].duplex);
        assert_eq!(plan[1].id, "B");
        assert!(!plan[1].duplex);
        assert_eq!(preview_target(&inputs).unwrap().id, "A");
    }
    #[test]
    fn a_source_change_detach_or_changed_binding_requires_a_fresh_session() {
        let a = device("A", State::Bound, true, false);
        let b = device("B", State::Bound, false, true);
        let start = choose(&[a.clone(), b.clone()]).unwrap();
        let mut next = start.clone();
        next[0].name = "新名称".into();
        assert!(check_plan(&start, &next).is_ok());
        next.swap(0, 1);
        assert!(check_plan(&start, &next).is_err());
        assert!(check_plan(&start, &next[0..1]).is_err());
        next.swap(0, 1);
        next[0].duplex = false;
        assert!(check_plan(&start, &next).is_err());
        next[0].duplex = true;
        next[1].id = "C".into();
        assert!(check_plan(&start, &next).is_err());
    }
    #[test]
    fn discovered_headset_is_not_an_attached_source_or_an_audit_target() {
        let h = device("headset", State::HeadsetReady, true, true);
        assert!(!h.state.enabled());
        assert!(h.state.label().contains("仍传原声"));
        assert!(choose(std::slice::from_ref(&h)).is_err());
        let w = device("existing", State::Pilot, false, false);
        let plan = choose(&[h, w]).unwrap();
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].id, "existing");
    }

    #[test]
    fn hfp_stays_passive_even_as_default_and_is_independent_of_wired_identity() {
        let p = device("B", State::Bluetooth, true, true);
        let wired = device("W", State::Pilot, false, false);
        let plan = choose(&[p.clone(), wired.clone()]).unwrap();
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].id, "W");
        assert!(!plan[0].passive && plan[1].passive && plan[1].duplex);
        assert!(check_plan(&plan, &choose(&[wired]).unwrap()).is_ok());
        assert!(choose(&[p]).unwrap().iter().all(|d| d.passive));
        assert!(choose(&[device("B", State::BluetoothReady, true, true)]).is_err());
        assert!(choose(&[device("B", State::BluetoothConflict, true, true)]).is_err());
    }
    #[test]
    fn unplugged_hfp_waits_for_reconnect_but_not_revocation_or_wired_loss() {
        let mic = device("HFP", State::Bluetooth, true, true);
        let old = choose(std::slice::from_ref(&mic)).unwrap();
        assert!(refresh_from(&old, &[]).unwrap().is_empty());
        assert!(
            refresh_from(&old, &[device("x", State::Unsupported, false, false)])
                .unwrap()
                .is_empty()
        );
        assert_eq!(refresh_from(&old, &[mic]).unwrap().len(), 1);
        assert!(refresh_from(&old, &[device("HFP", State::Disabled, true, true)]).is_err());
        let wired = choose(&[device("W", State::Bound, true, true)]).unwrap();
        assert!(refresh_from(&wired, &[]).is_err());
    }
    #[test]
    fn no_guessing_between_mics_and_no_autobind_for_preview() {
        let a = device("A", State::Bound, false, false);
        let b = device("B", State::Bound, false, false);
        let default = device("C", State::Unbound, true, true);
        assert!(choose(&[a, b, default.clone()]).is_err());
        assert!(choose(std::slice::from_ref(&default)).is_err());
        assert_eq!(preview_target(&[default]).unwrap().id, "C");
        assert!(preview_target(&[device("virtual", State::Unsupported, true, true)]).is_err());
    }
}
