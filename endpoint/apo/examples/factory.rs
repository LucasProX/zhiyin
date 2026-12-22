//! Isolated dynamic loader for the release DLL. No COM registration, external
//! writes or audio streams. A device-specific build additionally checks
//! discovery via read-only MMDevice metadata and the DLL entry points.
use std::{ffi::c_void, os::windows::ffi::OsStrExt, ptr};
use windows::Win32::{
    Foundation::{S_FALSE, S_OK},
    Media::Audio::Apo::*,
    System::Com::{CoTaskMemFree, IClassFactory},
};
use windows_core::{Interface, GUID, HRESULT};

#[cfg(any(feature = "lab-host", not(feature = "universal")))]
const CLSID: GUID = GUID::from_u128(0xdc3b55cb_b040_45e3_8707_2bc829d7b1f4);
#[cfg(all(
    feature = "universal",
    not(feature = "lab-host"),
    not(feature = "headset")
))]
const CLSID: GUID = GUID::from_u128(0x745aed33_0088_4a9e_ac43_521a4eb9b751);
#[cfg(all(feature = "headset", not(feature = "lab-host")))]
const CLSID: GUID = GUID::from_u128(0x11c0744d_97ab_4cf1_8d5d_f83d2ca71c7f);
const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x800;
type ClassObject = unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT;
type CanUnload = unsafe extern "system" fn() -> HRESULT;
#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(path: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    fn FreeLibrary(module: *mut c_void) -> i32;
}

// A registration-free controlling unknown for the aggregation contract.
// The test owns the outer storage and the non-delegating inner reference.
// Keep both alive until all delegating references have been released.
mod aggregation {
    use super::*;
    use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering::SeqCst};
    use windows::Win32::Foundation::{CLASS_E_NOAGGREGATION, E_NOINTERFACE, E_POINTER};
    use windows_core::{IUnknown, IUnknown_Vtbl};

    #[repr(C)]
    struct Outer {
        vtable: &'static IUnknown_Vtbl,
        refs: AtomicU32,
        inner: AtomicPtr<c_void>,
        forwarded: AtomicU32,
    }
    static VTABLE: IUnknown_Vtbl = IUnknown_Vtbl {
        QueryInterface: query,
        AddRef: add_ref,
        Release: release,
    };
    unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
        (*this.cast::<Outer>())
            .refs
            .fetch_add(1, SeqCst)
            .wrapping_add(1)
    }
    unsafe extern "system" fn release(this: *mut c_void) -> u32 {
        (*this.cast::<Outer>())
            .refs
            .fetch_sub(1, SeqCst)
            .wrapping_sub(1)
    }
    unsafe extern "system" fn query(
        this: *mut c_void,
        iid: *const GUID,
        out: *mut *mut c_void,
    ) -> HRESULT {
        if out.is_null() {
            return E_POINTER;
        }
        *out = ptr::null_mut();
        if iid.is_null() {
            return E_POINTER;
        }
        if *iid == IUnknown::IID {
            *out = this;
            add_ref(this);
            return S_OK;
        }
        let outer = &*this.cast::<Outer>();
        let inner = outer.inner.load(SeqCst);
        if inner.is_null() {
            return E_NOINTERFACE;
        }
        outer.forwarded.fetch_add(1, SeqCst);
        let vtable = *inner.cast::<*const IUnknown_Vtbl>();
        ((*vtable).QueryInterface)(inner, iid, out)
    }

    fn check_interface<T: Interface>(inner: &IUnknown, outer: &Outer) -> windows_core::Result<()> {
        let expected = ptr::from_ref(outer).cast_mut().cast::<c_void>();
        let interface = inner.cast::<T>()?;
        assert_eq!(
            outer.refs.load(SeqCst),
            2,
            "inner QI did not AddRef the outer"
        );
        {
            let identity = interface.cast::<IUnknown>()?;
            assert_eq!(identity.as_raw(), expected, "delegating IUnknown identity");
            assert_eq!(outer.refs.load(SeqCst), 3);
        }
        assert_eq!(outer.refs.load(SeqCst), 2);
        let duplicate = interface.clone();
        assert_eq!(outer.refs.load(SeqCst), 3);
        drop(duplicate);
        drop(interface);
        assert_eq!(
            outer.refs.load(SeqCst),
            1,
            "unbalanced delegating references"
        );
        Ok(())
    }

    pub unsafe fn check(get: ClassObject, can: CanUnload) -> windows_core::Result<()> {
        assert_eq!(can(), S_OK);
        let mut object = ptr::null_mut();
        get(&CLSID, &IClassFactory::IID, &mut object).ok()?;
        let factory = IClassFactory::from_raw(object);
        let owner = Outer {
            vtable: &VTABLE,
            refs: AtomicU32::new(1),
            inner: AtomicPtr::new(ptr::null_mut()),
            forwarded: AtomicU32::new(0),
        };
        let outer = IUnknown::from_raw(ptr::from_ref(&owner).cast_mut().cast());
        for iid in [
            IAudioProcessingObject::IID,
            IAudioProcessingObjectConfiguration::IID,
            IAudioProcessingObjectRT::IID,
            IAudioSystemEffects::IID,
            IAudioSystemEffects2::IID,
        ] {
            // Use a non-null sentinel so a failure that forgot to clear ppv is visible.
            let mut result = outer.as_raw();
            let hr = (factory.vtable().CreateInstance)(
                factory.as_raw(),
                outer.as_raw(),
                &iid,
                &mut result,
            );
            assert!(
                hr == CLASS_E_NOAGGREGATION || hr == E_NOINTERFACE,
                "unexpected aggregation HRESULT: {hr:?}"
            );
            assert!(
                result.is_null(),
                "failed creation left a non-null interface"
            );
            assert_eq!(owner.refs.load(SeqCst), 1);
        }

        let inner: IUnknown = factory.CreateInstance(&outer)?;
        assert_ne!(inner.as_raw(), outer.as_raw());
        owner.inner.store(inner.as_raw(), SeqCst);
        drop(factory);
        assert_eq!(can(), S_FALSE, "the inner object must pin the DLL");
        assert_eq!(
            owner.refs.load(SeqCst),
            1,
            "the inner must not retain the outer"
        );
        let another_inner = inner.cast::<IUnknown>()?;
        assert_eq!(
            another_inner.as_raw(),
            inner.as_raw(),
            "non-delegating IUnknown identity"
        );
        assert_eq!(owner.refs.load(SeqCst), 1);
        check_interface::<IAudioProcessingObject>(&inner, &owner)?;
        check_interface::<IAudioProcessingObjectConfiguration>(&inner, &owner)?;
        check_interface::<IAudioProcessingObjectRT>(&inner, &owner)?;
        check_interface::<IAudioSystemEffects>(&inner, &owner)?;
        check_interface::<IAudioSystemEffects2>(&inner, &owner)?;

        // An ordinary interface-to-interface query must visit the outer, which
        // routes it back to the inner. Exercise real methods on both vtables.
        {
            let effect: IAudioProcessingObject = inner.cast()?;
            let before = owner.forwarded.load(SeqCst);
            let rt: IAudioProcessingObjectRT = effect.cast()?;
            assert_eq!(owner.forwarded.load(SeqCst), before + 1);
            effect.Initialize(&[])?;
            assert_eq!(effect.GetLatency()?, 0);
            assert_eq!(rt.CalcInputFrames(480), 480);
            assert_eq!(rt.CalcOutputFrames(480), 480);
        }
        assert_eq!(owner.refs.load(SeqCst), 1);
        drop(another_inner);
        assert_eq!(can(), S_FALSE);
        owner.inner.store(ptr::null_mut(), SeqCst);
        drop(inner);
        assert_eq!(can(), S_OK, "aggregated DLL retained a reference");
        drop(outer);
        assert_eq!(owner.refs.load(SeqCst), 0);
        println!("Aggregated DLL verified inner/outer identity, five interfaces, delegation, rejection and unload.");
        Ok(())
    }
}

#[cfg(not(feature = "lab-host"))]
mod device_check {
    use super::*;
    use std::mem::{size_of, ManuallyDrop};
    use windows::Win32::{Foundation::E_INVALIDARG, Media::Audio::*, System::Com::*};
    use windows_core::{implement, HSTRING};

    #[implement(IMMDeviceCollection)]
    struct Devices(Vec<IMMDevice>);
    impl IMMDeviceCollection_Impl for Devices_Impl {
        fn GetCount(&self) -> windows_core::Result<u32> {
            Ok(self.0.len() as u32)
        }
        fn Item(&self, n: u32) -> windows_core::Result<IMMDevice> {
            self.0
                .get(n as usize)
                .cloned()
                .ok_or_else(|| E_INVALIDARG.into())
        }
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    pub unsafe fn check(factory: &IClassFactory, id: &str) -> windows_core::Result<()> {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let _apt = Apartment;
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let output = e
            .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?
            .Item(0)?;
        if cfg!(feature = "universal") && id == "--expect-unbound" {
            let inputs = e.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
            let count = inputs.GetCount()?;
            if count == 0 {
                return Err(E_INVALIDARG.into());
            }
            for i in 0..count {
                exercise(factory, inputs.Item(i)?, output.clone(), false)?;
            }
            println!(
                "Universal DLL declined {} unbound inputs in {} cases. No audio started.",
                count,
                count * 24
            );
            return Ok(());
        }
        let capture = e.GetDevice(&HSTRING::from(id))?;
        exercise(factory, capture, output, true)?;
        println!("Device DLL verified 24 mode/endpoint/discovery combinations with real MMDevice metadata. No audio started.");
        Ok(())
    }
    unsafe fn exercise(
        factory: &IClassFactory,
        capture: IMMDevice,
        output: IMMDevice,
        bound: bool,
    ) -> windows_core::Result<()> {
        let good: IMMDeviceCollection = Devices(vec![output.clone(), capture.clone()]).into();
        let wrong: IMMDeviceCollection = Devices(vec![capture, output]).into();
        for (mode, allowed) in [
            (0xc18e2f7e_933d_4965_b7d1_1eef228d2af3u128, true),
            (0x98951333_b9cd_48b1_a0a3_ff40682d73f7, true),
            (0xfc1cfc9b_b9d6_4cfa_b5e0_4bb2166878b2, true),
            (0x4780004e_7133_41d8_8c74_660dadd2c0ee, true),
            (0x9e90ea20_b493_4fd1_a1a8_7e1361a956cf, false), // RAW
            (0, false),
        ] {
            for (collection, target) in [(&good, true), (&wrong, false)] {
                for discover in [true, false] {
                    let mut init = APOInitSystemEffects2 {
                        APOInit: APOInitBaseStruct {
                            cbSize: size_of::<APOInitSystemEffects2>() as u32,
                            clsid: CLSID,
                        },
                        pDeviceCollection: ManuallyDrop::new(Some(collection.clone())),
                        AudioProcessingMode: GUID::from_u128(mode),
                        InitializeForDiscoveryOnly: discover.into(),
                        ..Default::default()
                    };
                    let obj: IAudioProcessingObject = factory.CreateInstance(None)?;
                    let hr = (obj.vtable().Initialize)(
                        obj.as_raw(),
                        init.APOInit.cbSize,
                        ptr::from_ref(&init).cast::<u8>(),
                    );
                    ManuallyDrop::drop(&mut init.pDeviceCollection);
                    hr.ok()?;
                    let sys: IAudioSystemEffects2 = obj.cast()?;
                    let mut ids = ptr::null_mut();
                    let mut n = u32::MAX;
                    sys.GetEffectsList(&mut ids, &mut n, Default::default())?;
                    if allowed && target && bound {
                        assert_eq!(n, 1);
                        assert!(!ids.is_null());
                        assert_eq!(*ids, CLSID);
                        CoTaskMemFree(Some(ids.cast()));
                    } else {
                        assert_eq!(n, 0);
                        assert!(ids.is_null());
                    }
                }
            }
        }
        Ok(())
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let file = std::env::current_exe()?
        .parent()
        .ok_or("no examples directory")?
        .parent()
        .ok_or("no release directory")?
        .join("lilt_capture_apo.dll");
    let path: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: The target is the fixed sibling build artifact. The two
    // signatures match its COM exports. Every interface is released before
    // FreeLibrary, and the module is never looked up by unqualified name.
    unsafe {
        let module = LoadLibraryExW(path.as_ptr(), ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if module.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        let get = GetProcAddress(module, c"DllGetClassObject".as_ptr().cast());
        let can = GetProcAddress(module, c"DllCanUnloadNow".as_ptr().cast());
        assert!(!get.is_null() && !can.is_null());
        assert!(GetProcAddress(module, c"DllRegisterServer".as_ptr().cast()).is_null());
        let marker = GetProcAddress(module, c"LILT_UNIVERSAL_CAPTURE_MFX_V1".as_ptr().cast());
        let headset = GetProcAddress(module, c"LILT_HEADSET_CAPTURE_MFX_V1".as_ptr().cast());
        #[cfg(all(
            feature = "universal",
            not(feature = "lab-host"),
            not(feature = "headset")
        ))]
        assert!(!marker.is_null() && marker.cast::<u8>().read() == 1);
        #[cfg(any(feature = "lab-host", not(feature = "universal"), feature = "headset"))]
        assert!(marker.is_null());
        #[cfg(all(feature = "headset", not(feature = "lab-host")))]
        assert!(!headset.is_null() && headset.cast::<u8>().read() == 1);
        #[cfg(any(feature = "lab-host", not(feature = "headset")))]
        assert!(headset.is_null());
        let get = std::mem::transmute::<*mut c_void, ClassObject>(get);
        let can = std::mem::transmute::<*mut c_void, CanUnload>(can);
        assert_eq!(can(), S_OK);
        {
            let mut obj = ptr::null_mut();
            get(&CLSID, &IClassFactory::IID, &mut obj).ok()?;
            let factory = IClassFactory::from_raw(obj);
            #[cfg(not(any(feature = "lab-host", feature = "universal")))]
            if option_env!("LILT_CAPTURE_KS").is_some() {
                let id = std::env::args()
                    .nth(1)
                    .ok_or("missing live capture endpoint")?;
                device_check::check(&factory, &id)?;
            }
            #[cfg(all(feature = "universal", not(feature = "lab-host")))]
            for id in std::env::args().skip(1) {
                device_check::check(&factory, &id)?;
            }
            let effect: IAudioProcessingObject = factory.CreateInstance(None)?;
            let _cfg: IAudioProcessingObjectConfiguration = effect.cast()?;
            let _mark: IAudioSystemEffects = effect.cast()?;
            let rt: IAudioProcessingObjectRT = effect.cast()?;
            effect.Initialize(&[])?;
            assert_eq!(effect.GetLatency()?, 0);
            assert_eq!(rt.CalcInputFrames(480), 480);
            assert_eq!(rt.CalcOutputFrames(480), 480);
            let props = effect.GetRegistrationProperties()?;
            assert_eq!((*props).clsid, CLSID);
            CoTaskMemFree(Some(props.cast()));
            assert_eq!(can(), S_FALSE);
        }
        assert_eq!(can(), S_OK);
        aggregation::check(get, can)?;
        assert_ne!(FreeLibrary(module), 0);
    }
    println!("DLL factory, four APO interfaces and unload passed. No registration.");
    Ok(())
}
