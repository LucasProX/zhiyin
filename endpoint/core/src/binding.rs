//! Read-only endpoint authorization shared by the desktop app and universal APO.
//! Only the exact active MMDevice, physical KS interface, and jack may match.
use crate::wire::{capture_guid, valid_owner_sid};

const REG_SZ: u32 = 1;
const HKLM: isize = 0x80000002u32 as i32 as isize;
const KEY_QUERY_VALUE: u32 = 1;
const KEY_WOW64_64KEY: u32 = 0x100;

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(
        parent: isize,
        path: *const u16,
        options: u32,
        access: u32,
        key: *mut isize,
    ) -> i32;
    fn RegQueryValueExW(
        key: isize,
        name: *const u16,
        reserved: *mut u32,
        kind: *mut u32,
        data: *mut u8,
        bytes: *mut u32,
    ) -> i32;
    fn RegCloseKey(key: isize) -> i32;
}

struct MachineKey(isize);
impl Drop for MachineKey {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}
impl MachineKey {
    fn read(&self, name: &str) -> Option<String> {
        let name = name.encode_utf16().chain([0]).collect::<Vec<_>>();
        let mut buf = [0u16; 2048];
        let mut bytes = std::mem::size_of_val(&buf) as u32;
        let mut kind = 0;
        let rc = unsafe {
            RegQueryValueExW(
                self.0,
                name.as_ptr(),
                std::ptr::null_mut(),
                &mut kind,
                buf.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if rc != 0 {
            return None;
        }
        decode(&buf, bytes, kind)
    }
}

// Setup protects these keys from non-administrator writes. Open exactly one
// handle per lookup so the three values come from the same key instance.
fn read_machine(scope: &str, guid: &str) -> Option<(String, String, String)> {
    let key = machine_key(&format!(r"SOFTWARE\Lilt\{scope}\Bindings\{guid}"))?;
    let path = key.read("KsPath")?;
    let jack = key.read("Association")?;
    if hands_free(&path, &jack) {
        let fx = machine_key(&format!(
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Capture\{guid}\FxProperties"
        ))?;
        if !managed_proxy_for(&jack, &fx.read(FX_ASSOCIATION)?, &fx.read(FX_ENDPOINT)?) {
            return None;
        }
    }
    Some((key.read("OwnerSid")?, path, jack))
}
fn machine_key(path: &str) -> Option<MachineKey> {
    let path = path.encode_utf16().chain([0]).collect::<Vec<_>>();
    let mut key = 0;
    let rc = unsafe {
        RegOpenKeyExW(
            HKLM,
            path.as_ptr(),
            0,
            KEY_QUERY_VALUE | KEY_WOW64_64KEY,
            &mut key,
        )
    };
    if rc != 0 || key == 0 {
        return None;
    }
    Some(MachineKey(key))
}

fn decode(buf: &[u16], bytes: u32, kind: u32) -> Option<String> {
    if kind != REG_SZ || !bytes.is_multiple_of(2) {
        return None;
    }
    let data = buf.get(..bytes as usize / 2)?.strip_suffix(&[0])?;
    if data.is_empty() || data.contains(&0) {
        return None;
    }
    String::from_utf16(data).ok()
}

fn physical_path(ks: &str, hfp: bool) -> bool {
    // The prefix is the numeric external connector. Match the complete KS
    // instance below, never a friendly name, a VID/PID or only a bus type.
    if ks.encode_utf16().count() > 1024 || ks.bytes().any(|c| c < 0x20) {
        return false;
    }
    let Some((pin, path)) = ks.strip_prefix('{').and_then(|v| v.split_once(r"}.\\?\")) else {
        return false;
    };
    let mut fields = path.splitn(4, '#');
    let (Some(bus), Some(model), Some(instance), Some(tail)) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    else {
        return false;
    };
    let Some((category, reference)) = tail.split_once('\\') else {
        return false;
    };
    let component = |s: &str| !s.is_empty() && !s.contains('\\');
    !pin.is_empty()
        && pin.bytes().all(|c| c.is_ascii_digit())
        && pin.parse::<u32>().is_ok()
        && component(model)
        && component(instance)
        && component(reference)
        && category.eq_ignore_ascii_case("{6994ad04-93ef-11d0-a3cc-00a0c9223196}")
        && if hfp {
            // Classic HFP wave filter only. Never match the stereo A2DP
            // renderer, LE Audio, or a similarly named virtual device.
            bus.eq_ignore_ascii_case("bthhfenum")
                && model.eq_ignore_ascii_case("bthhfpaudio")
                && reference.eq_ignore_ascii_case("wave")
                && instance.bytes().all(|b| b.is_ascii_hexdigit() || b == b'&')
                && instance.split('&').all(|part| !part.is_empty())
                && instance.split('&').count() == 4
        } else {
            ["usb", "hdaudio", "intelaudio"]
                .iter()
                .any(|known| bus.eq_ignore_ascii_case(known))
        }
}

fn microphone(jack: &str) -> bool {
    // ksmedia.h: microphone, desktop, personal, omni, array, processing
    // array, headset. Direction is independently checked on IMMEndpoint.
    let Some((kind, tail)) = jack.split_once('-') else {
        return false;
    };
    tail.eq_ignore_ascii_case("F70F-11D0-B917-00A0C9223196}")
        && [
            "{DFF21BE1",
            "{DFF21BE2",
            "{DFF21BE3",
            "{DFF21BE4",
            "{DFF21BE5",
            "{DFF21BE6",
            "{DFF21DE2",
        ]
        .iter()
        .any(|allowed| kind.eq_ignore_ascii_case(allowed))
}

pub const HFP_PROXY: &str = "{889C03C8-ABAD-4004-BF0A-BC7BB825E166}";
const HFP_MIC: &str = "{DFF21BE3-F70F-11D0-B917-00A0C9223196}";
const HFP_HEADSET: &str = "{DFF21DE2-F70F-11D0-B917-00A0C9223196}";
pub const ANY_NODE: &str = "{00000000-0000-0000-0000-000000000000}";
pub const FX_ASSOCIATION: &str = "{D04E05A6-594B-4FB6-A80D-01AF5EED7D1D},0";
pub const FX_ENDPOINT: &str = "{D04E05A6-594B-4FB6-A80D-01AF5EED7D1D},7";

/// Classic hands-free microphones sharing the native Microsoft proxy.
pub fn hands_free(ks: &str, jack: &str) -> bool {
    (jack.eq_ignore_ascii_case(HFP_MIC) || jack.eq_ignore_ascii_case(HFP_HEADSET))
        && physical_path(ks, true)
}

/// A headset node may have the very same KS path and type on both sides.
/// Callers must still check the capture endpoint ID and data flow.
pub fn shared_headset(ks: &str, jack: &str) -> bool {
    jack.eq_ignore_ascii_case(HFP_HEADSET) && physical_path(ks, true)
}

pub fn proxy_matches(association: &str, endpoint: &str) -> bool {
    association.eq_ignore_ascii_case(ANY_NODE) && endpoint.eq_ignore_ascii_case(HFP_PROXY)
}

/// An interface-specific FX store must restrict itself to the HFP mic
/// pin. Windows can publish this association instead of KSNODETYPE_ANY.
/// The original Microsoft endpoint proxy is required in either case.
pub fn managed_proxy_matches(association: &str, endpoint: &str) -> bool {
    proxy_matches(association, endpoint)
        || (association.eq_ignore_ascii_case(HFP_MIC) && endpoint.eq_ignore_ascii_case(HFP_PROXY))
}

pub fn managed_proxy_for(jack: &str, association: &str, endpoint: &str) -> bool {
    if jack.eq_ignore_ascii_case(HFP_HEADSET) {
        proxy_matches(association, endpoint)
    } else {
        jack.eq_ignore_ascii_case(HFP_MIC) && managed_proxy_matches(association, endpoint)
    }
}

/// Quick bus and node-class screen only. This never grants device access.
pub fn valid_mic(ks: &str, jack: &str) -> bool {
    (physical_path(ks, false) && microphone(jack)) || hands_free(ks, jack)
}

/// Read the local administrator's binding for one capture endpoint. The
/// returned SID authorizes its IPC mapping, never a different input.
pub fn resolve(id: &str, ks: &str, jack: &str) -> Option<String> {
    resolve_with(id, ks, jack, |guid| read_machine("Capture", guid))
}

/// The standalone headset build must never inherit an older physical-input
/// registration. In particular, a sibling HFP input cannot claim its mapping.
pub fn resolve_headset(id: &str, ks: &str, jack: &str) -> Option<String> {
    if !shared_headset(ks, jack) {
        return None;
    }
    resolve_with(id, ks, jack, |guid| read_machine("Headset", guid))
}

/// Same metadata checks with a supplied, read-only policy source for isolated
/// tests. This function never opens a device, registry key, or IPC mapping.
#[doc(hidden)]
pub fn resolve_with(
    id: &str,
    ks: &str,
    jack: &str,
    lookup: impl FnOnce(&str) -> Option<(String, String, String)>,
) -> Option<String> {
    let guid = capture_guid(id)?.to_ascii_lowercase();
    if !valid_mic(ks, jack) {
        return None;
    }
    let (owner, path, association) = lookup(&guid)?;
    if !valid_owner_sid(&owner)
        || !ks.eq_ignore_ascii_case(&path)
        || !jack.eq_ignore_ascii_case(&association)
    {
        return None;
    }
    Some(owner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_hands_free_requires_the_precise_bus_filter_node_and_proxy() {
        let ks = r"{2}.\\?\bthhfenum#bthhfpaudio#8&7e4a4a12&0&ab#{6994ad04-93ef-11d0-a3cc-00a0c9223196}\wave";
        let jack = "{DFF21BE3-F70F-11D0-B917-00A0C9223196}";
        assert!(hands_free(ks, jack) && valid_mic(ks, jack));
        assert!(valid_mic(&ks.to_ascii_uppercase(), &jack.to_lowercase()));
        for wrong in [
            ks.replace("bthhfenum", "bthenum"),
            ks.replace("bthhfpaudio", "btha2dp"),
            ks.replace("bthhfpaudio", "usb"),
            ks.replace("wave", "topology"),
            ks.replace("8&7e4a4a12", "8&invalid"),
            ks.replace("8&7e4a4a12", "8&&7e4a4a12"),
            ks.replace("8&7e4a4a12", ""),
            ks.replace("wave", r"wave\extra"),
        ] {
            assert!(!valid_mic(&wrong, jack));
        }
        assert!(!valid_mic(ks, &jack.replace("BE3", "BE1")));
        assert!(proxy_matches(ANY_NODE, HFP_PROXY));
        assert!(!proxy_matches(jack, HFP_PROXY));
        assert!(managed_proxy_matches(jack, HFP_PROXY));
        assert!(managed_proxy_matches(ANY_NODE, HFP_PROXY));
        assert!(!managed_proxy_matches(jack, ANY_NODE));
        assert!(!managed_proxy_matches(
            &jack.replace("BE3", "BE1"),
            HFP_PROXY
        ));
        assert!(!proxy_matches(ANY_NODE, ANY_NODE));
    }

    #[test]
    fn duplex_headset_is_capture_only_and_keeps_the_unmodified_windows_proxy() {
        let ks = r"{2}.\\?\bthhfenum#bthhfpaudio#8&7e4a4a12&0&ab#{6994ad04-93ef-11d0-a3cc-00a0c9223196}\wave";
        assert!(hands_free(ks, HFP_HEADSET) && valid_mic(ks, HFP_HEADSET));
        assert!(shared_headset(
            &ks.to_uppercase(),
            &HFP_HEADSET.to_lowercase()
        ));
        assert!(!shared_headset(ks, HFP_MIC));
        assert!(!shared_headset(
            &ks.replace("wave", "topology"),
            HFP_HEADSET
        ));
        assert!(!valid_mic(
            &ks.replace("bthhfpaudio", "btha2dp"),
            HFP_HEADSET
        ));
        assert!(!valid_mic(&ks.replace("bthhfenum", "bthenum"), HFP_HEADSET));
        assert!(!valid_mic(ks, &HFP_HEADSET.replace("DE2", "CE6")));
        assert!(managed_proxy_for(HFP_HEADSET, ANY_NODE, HFP_PROXY));
        assert!(!managed_proxy_for(HFP_HEADSET, HFP_HEADSET, HFP_PROXY));
        assert!(!managed_proxy_for(HFP_HEADSET, HFP_MIC, HFP_PROXY));
        assert!(!managed_proxy_for(HFP_HEADSET, ANY_NODE, ANY_NODE));
        assert!(managed_proxy_for(HFP_MIC, HFP_MIC, HFP_PROXY));
        let capture = "{0.0.1.00000000}.{342deeea-0001-4cc4-ac4d-32191c01b76a}";
        let owner = "S-1-5-21-11-22-33-1001";
        let entry = |_: &str| Some((owner.to_string(), ks.to_string(), HFP_HEADSET.to_string()));
        assert_eq!(
            resolve_with(capture, ks, HFP_HEADSET, entry).as_deref(),
            Some(owner)
        );
        assert!(
            resolve_with(&capture.replace("0.0.1.", "0.0.0."), ks, HFP_HEADSET, entry).is_none()
        );
        assert!(resolve_with(capture, ks, HFP_MIC, entry).is_none());
    }

    #[test]
    fn only_one_terminated_reg_sz_is_accepted() {
        assert_eq!(decode(&[65, 0], 4, REG_SZ).as_deref(), Some("A"));
        assert!(decode(&[65, 0], 4, 2).is_none());
        assert!(decode(&[65, 0], 3, REG_SZ).is_none());
        assert!(decode(&[65, 0], 2, REG_SZ).is_none());
        assert!(decode(&[65, 0], 10, REG_SZ).is_none());
        assert!(decode(&[65, 0, 66, 0], 8, REG_SZ).is_none());
        assert!(decode(&[0xd800, 0], 4, REG_SZ).is_none());
        assert!(decode(&[0], 2, REG_SZ).is_none());
        assert!(decode(&[], 0, REG_SZ).is_none());
    }

    #[test]
    fn binding_requires_exact_physical_input_and_one_authorized_user() {
        let guid = "{342DEEEA-0001-4CC4-AC4D-32191C01B76A}";
        let id = format!("{{0.0.1.00000000}}.{guid}");
        let mic = "{DFF21BE1-F70F-11D0-B917-00A0C9223196}";
        let ks =
            r"{2}.\\?\usb#vid_09ac&pid_0081#unit_a#{6994ad04-93ef-11d0-a3cc-00a0c9223196}\global";
        let sid = "S-1-5-21-100-200-300-1001";
        let record = std::cell::RefCell::new(None);
        let set = |owner: &str, path: &str, jack: &str| {
            *record.borrow_mut() = Some((owner.to_string(), path.to_string(), jack.to_string()));
        };
        let resolve = |id: &str, path: &str, jack: &str| {
            resolve_with(id, path, jack, |requested| {
                assert_eq!(requested, guid.to_ascii_lowercase());
                record.borrow().clone()
            })
        };
        assert_eq!(resolve(&id, ks, mic), None);
        set(sid, &ks.to_ascii_uppercase(), &mic.to_ascii_lowercase());
        assert_eq!(resolve(&id, ks, mic).as_deref(), Some(sid));
        assert_eq!(resolve(&id.replace("1.0000", "0.0000"), ks, mic), None);
        assert_eq!(resolve(&format!(r"{id}\child"), ks, mic), None);
        assert_eq!(resolve(&id, &ks.replace("unit_a", "unit_b"), mic), None);
        assert_eq!(resolve(&id, ks, &mic.replace("BE1", "BE5")), None);
        for other in [
            ks.replace("usb#", "root#"),
            ks.replace("{2}.", ""),
            ks.replace("unit_a", ""),
            ks.replace("6994ad04", "6994ad05"),
            ks.replace("unit_a", "x\\y"),
            ks.replace("unit_a", "x\ny"),
            ks.replace("unit_a", &"z".repeat(1024)),
            String::new(),
        ] {
            set(sid, &other, mic);
            assert_eq!(resolve(&id, &other, mic), None);
        }
        for invalid in [
            "",
            "S-1-5-18",
            "S-1-5-21-1-2-3-0",
            "S-1-5-21-1-2-3-7)(A;;GA;;;WD",
        ] {
            set(invalid, ks, mic);
            assert_eq!(resolve(&id, ks, mic), None);
        }
        for kind in [
            "BE1", "BE2", "BE3", "BE4", "BE5", "BE6", "DE2", "CE1", "DE3", "BE7",
        ] {
            let jack = mic.replace("BE1", kind);
            set(sid, ks, &jack);
            assert_eq!(
                resolve(&id, ks, &jack).is_some(),
                !matches!(kind, "CE1" | "DE3" | "BE7")
            );
        }
    }
}
