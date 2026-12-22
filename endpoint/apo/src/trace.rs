//! Device trial only. The private ETW provider has no user payload. Stage
//! numbers distinguish factory, initialization and setup failures. Never
//! call this from APOProcess, frame-count methods or DLL entry/exit hooks.
#[cfg(all(
    not(feature = "lab-host"),
    any(not(feature = "universal"), feature = "trial-trace")
))]
pub(super) fn stage(id: u16) {
    use windows::Win32::System::Diagnostics::Etw::{
        EventRegister, EventUnregister, EventWrite, EVENT_DESCRIPTOR, REGHANDLE,
    };
    #[cfg(not(feature = "headset"))]
    const PROVIDER: windows_core::GUID =
        windows_core::GUID::from_u128(0xedafed91_4e9e_4c3e_9a6f_36777a737373);
    #[cfg(feature = "headset")]
    const PROVIDER: windows_core::GUID =
        windows_core::GUID::from_u128(0xec046554_2e71_452e_8bd1_a389164c7f9b);
    if !cfg!(feature = "trial-trace") && option_env!("LILT_CAPTURE_KS").is_none() {
        return;
    }
    let mut handle = REGHANDLE::default();
    let descriptor = EVENT_DESCRIPTOR {
        Id: id,
        Level: 4,
        Keyword: 1,
        ..Default::default()
    };
    unsafe {
        if EventRegister(&PROVIDER, None, None, &mut handle) == 0 {
            let _ = EventWrite(handle, &descriptor, None);
            let _ = EventUnregister(handle);
        }
    }
}
#[cfg(any(
    feature = "lab-host",
    all(feature = "universal", not(feature = "trial-trace"))
))]
pub(super) fn stage(_: u16) {}
