//! A capture MFX, scoped to explicitly authorized inputs and non-RAW modes.
//! The lab build only attaches to a controller-created private local section.
//! The device build never accepts environment-based runtime configuration.
#![allow(non_snake_case)]

use lilt_endpoint_core::{wire::Reader, Processor};
use std::{
    cell::UnsafeCell,
    ffi::c_void,
    mem::size_of,
    ptr,
    sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::*},
};
use windows::Win32::{
    Foundation::{
        CLASS_E_CLASSNOTAVAILABLE, E_INVALIDARG, E_NOINTERFACE, E_OUTOFMEMORY, E_POINTER, S_FALSE,
        S_OK,
    },
    Media::Audio::Apo::*,
    System::Com::{CoTaskMemAlloc, IClassFactory, IClassFactory_Impl},
};
use windows_core::{implement, IUnknown, Interface, Ref, Result, BOOL, GUID, HRESULT};

#[cfg(any(feature = "lab-host", not(feature = "universal")))]
pub const CLSID_LILT_CAPTURE: GUID = GUID::from_u128(0xdc3b55cb_b040_45e3_8707_2bc829d7b1f4);
#[cfg(all(
    feature = "universal",
    not(feature = "lab-host"),
    not(feature = "headset")
))]
pub const CLSID_LILT_CAPTURE: GUID = GUID::from_u128(0x745aed33_0088_4a9e_ac43_521a4eb9b751);
#[cfg(all(feature = "headset", not(feature = "lab-host")))]
pub const CLSID_LILT_CAPTURE: GUID = GUID::from_u128(0x11c0744d_97ab_4cf1_8d5d_f83d2ca71c7f);
#[cfg(any(feature = "lab-host", not(feature = "universal")))]
const EFFECT_NAME: &str = "Lilt Star Y360 Capture MFX";
#[cfg(all(feature = "universal", not(feature = "lab-host")))]
const EFFECT_NAME: &str = "Lilt Capture MFX";
// The installer also verifies the signature and pinned hash. This marker only
// prevents a valid pilot or simulation build being mistaken for this ABI.
#[cfg(all(
    feature = "universal",
    not(feature = "lab-host"),
    not(feature = "headset")
))]
#[used]
#[no_mangle]
pub static LILT_UNIVERSAL_CAPTURE_MFX_V1: u8 = 1;
#[cfg(all(feature = "headset", not(feature = "lab-host")))]
#[used]
#[no_mangle]
pub static LILT_HEADSET_CAPTURE_MFX_V1: u8 = 1;
const IEEE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
const DESCRIPTOR: u32 = u32::from_be_bytes(*b"ACDS");
const PROPERTY: u32 = u32::from_be_bytes(*b"ACPS");
const PROPERTY_V2: u32 = u32::from_be_bytes(*b"ACP2");

mod aggregate;
#[cfg(all(feature = "universal", not(feature = "lab-host"), not(test)))]
use lilt_endpoint_core::binding;
#[cfg(all(feature = "universal", not(feature = "lab-host"), test))]
use tests::universal as binding;
mod trace;

static INSTANCES: AtomicU32 = AtomicU32::new(0);
static SERVER_LOCKS: AtomicU32 = AtomicU32::new(0);

struct Counted;
impl Counted {
    fn new() -> Self {
        INSTANCES.fetch_add(1, AcqRel);
        Self
    }
}
impl Drop for Counted {
    fn drop(&mut self) {
        INSTANCES.fetch_sub(1, AcqRel);
    }
}

#[implement(IClassFactory)]
struct Factory(Counted);

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        iid: *const GUID,
        out: *mut *mut c_void,
    ) -> Result<()> {
        if out.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe {
            *out = ptr::null_mut();
        }
        if iid.is_null() {
            return Err(E_POINTER.into());
        }
        if !outer.is_null() && unsafe { *iid } != IUnknown::IID {
            let requested = unsafe { *iid };
            trace::stage(if requested == IAudioProcessingObject::IID {
                4
            } else if requested == IAudioProcessingObjectRT::IID {
                5
            } else {
                6
            });
            return Err(E_NOINTERFACE.into());
        }
        trace::stage(if outer.is_null() { 2 } else { 3 });
        let effect: IAudioProcessingObject = Capture::new(Processor::default()).into();
        if let Some(owner) = outer.as_ref() {
            unsafe {
                *out = aggregate::create(owner, effect)?;
                trace::stage(7);
            }
            return Ok(());
        }
        unsafe { effect.query(iid, out).ok() }
    }
    fn LockServer(&self, lock: BOOL) -> Result<()> {
        SERVER_LOCKS
            .try_update(AcqRel, Acquire, |n| {
                if lock.as_bool() {
                    n.checked_add(1)
                } else {
                    n.checked_sub(1)
                }
            })
            .map_err(|_| E_INVALIDARG)?;
        Ok(())
    }
}

/// Obtain an in-process COM factory without registration.
///
/// # Safety
/// The two GUID pointers and the output slot follow DllGetClassObject's COM ABI.
#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    clsid: *const GUID,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = ptr::null_mut();
    if clsid.is_null() || iid.is_null() {
        return E_POINTER;
    }
    if *clsid != CLSID_LILT_CAPTURE {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    trace::stage(1);
    let factory: IClassFactory = Factory(Counted::new()).into();
    factory.query(iid, out)
}

#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if INSTANCES.load(Acquire) == 0 && SERVER_LOCKS.load(Acquire) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

#[implement(
    IAudioProcessingObject,
    IAudioProcessingObjectConfiguration,
    IAudioProcessingObjectRT,
    IAudioSystemEffects2
)]
struct Capture {
    initialized: AtomicBool,
    // One release/acquire pair publishes a coherent channel count and capacity.
    // 0 denotes an unlocked effect. Channels occupy the low 32 bits.
    format: AtomicU64,
    rendering: AtomicBool,
    processor: UnsafeCell<Processor>,
    route: std::sync::OnceLock<Route>,
    reader: UnsafeCell<Option<Reader>>,
    _instance: Counted,
}

impl Capture {
    fn new(processor: Processor) -> Self {
        Self {
            initialized: AtomicBool::new(false),
            format: AtomicU64::new(0),
            rendering: AtomicBool::new(false),
            processor: UnsafeCell::new(processor),
            route: std::sync::OnceLock::new(),
            reader: UnsafeCell::new(None),
            _instance: Counted::new(),
        }
    }
}

fn format_of(media: &IAudioMediaType) -> Result<UNCOMPRESSEDAUDIOFORMAT> {
    let mut fmt = UNCOMPRESSEDAUDIOFORMAT::default();
    unsafe { media.GetUncompressedAudioFormat(&mut fmt)? };
    if fmt.guidFormatType != IEEE_FLOAT
        || fmt.dwValidBitsPerSample != 32
        || fmt.dwBytesPerSampleContainer != 4
        || !(1..=32).contains(&fmt.dwSamplesPerFrame)
        || !(8000.0..=192000.0).contains(&fmt.fFramesPerSecond)
        || fmt.fFramesPerSecond.fract() != 0.0
    {
        return Err(APOERR_FORMAT_NOT_SUPPORTED.into());
    }
    Ok(fmt)
}

fn negotiate(
    other: Option<&IAudioMediaType>,
    requested: &IAudioMediaType,
) -> Result<IAudioMediaType> {
    let fmt = format_of(requested)?;
    if let Some(opposite) = other {
        if fmt != format_of(opposite)? {
            return Err(APOERR_FORMAT_NOT_SUPPORTED.into());
        }
    }
    Ok(requested.clone())
}

#[derive(Default, Debug, PartialEq)]
enum Route {
    #[default]
    Pass,
    #[cfg(feature = "lab-host")]
    Lab(String),
    #[cfg(not(feature = "lab-host"))]
    Capture(u32, String, String),
    #[cfg(not(feature = "lab-host"))]
    Discovery,
}

#[cfg(any(not(feature = "lab-host"), test))]
fn mode_bit(g: GUID) -> Option<u32> {
    match g.to_u128() {
        0xc18e2f7e_933d_4965_b7d1_1eef228d2af3 => Some(1),
        0x98951333_b9cd_48b1_a0a3_ff40682d73f7 => Some(2),
        0xfc1cfc9b_b9d6_4cfa_b5e0_4bb2166878b2 => Some(4),
        0x4780004e_7133_41d8_8c74_660dadd2c0ee => Some(8),
        _ => None,
    }
}
#[cfg(not(feature = "lab-host"))]
unsafe fn endpoint_binding(s: &APOInitSystemEffects2) -> Option<(String, String)> {
    use windows::Win32::{
        Foundation::PROPERTYKEY,
        Media::Audio::{eCapture, IMMEndpoint},
        System::{
            Com::{CoTaskMemFree, StructuredStorage::PropVariantClear, STGM_READ},
            Variant::VT_LPWSTR,
        },
        UI::Shell::PropertiesSystem::IPropertyStore,
    };
    unsafe fn read_text(store: &IPropertyStore, key: PROPERTYKEY) -> Option<String> {
        let mut value = store.GetValue(&key).ok()?;
        let p = &value.Anonymous.Anonymous;
        let text = if p.vt == VT_LPWSTR && !p.Anonymous.pwszVal.is_null() {
            p.Anonymous.pwszVal.to_string().ok()
        } else {
            None
        };
        PropVariantClear(&mut value).ok()?;
        text
    }
    let devs = s.pDeviceCollection.as_ref()?;
    let dev = devs.Item(devs.GetCount().ok()?.checked_sub(1)?).ok()?;
    let endpoint = dev.cast::<IMMEndpoint>().ok()?;
    if endpoint.GetDataFlow().ok()? != eCapture {
        return None;
    }
    // Read only at Initialize. The last IMMDevice identifies the endpoint,
    // even if Windows assigned a new GUID during extension installation.
    let store = dev.OpenPropertyStore(STGM_READ).ok()?;
    let ks = read_text(
        &store,
        PROPERTYKEY {
            fmtid: GUID::from_u128(0x233164c8_1b2c_4c7d_bc68_b671687a2567),
            pid: 1,
        },
    )?;
    let jack = read_text(
        &store,
        PROPERTYKEY {
            fmtid: GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e),
            pid: 8,
        },
    )?;
    let raw = dev.GetId().ok()?;
    if raw.is_null() {
        return None;
    }
    let id = raw.to_string().ok();
    CoTaskMemFree(Some(raw.0.cast()));
    let id = id?;
    #[cfg(all(feature = "universal", not(feature = "headset")))]
    let identity = binding::resolve(&id, &ks, &jack)?;
    #[cfg(feature = "headset")]
    let identity = binding::resolve_headset(&id, &ks, &jack)?;
    #[cfg(not(feature = "universal"))]
    let identity = {
        if !matches_mic(&ks, option_env!("LILT_CAPTURE_KS")?, &jack) {
            return None;
        }
        ks
    };
    Some((id, identity))
}
#[cfg(any(all(not(feature = "lab-host"), not(feature = "universal")), test))]
fn matches_mic(ks: &str, expected: &str, jack: &str) -> bool {
    !expected.is_empty()
        && ks.eq_ignore_ascii_case(expected)
        && jack.eq_ignore_ascii_case("{DFF21BE1-F70F-11D0-B917-00A0C9223196}")
}

impl Route {
    #[cfg(not(feature = "lab-host"))]
    unsafe fn from_header(size: u32, data: *const u8) -> Self {
        if size as usize != size_of::<APOInitSystemEffects2>()
            || !data.cast::<APOInitSystemEffects2>().is_aligned()
        {
            return Self::Pass;
        }
        trace::stage(11);
        let s = &*data.cast::<APOInitSystemEffects2>();
        let Some(mode) = mode_bit(s.AudioProcessingMode) else {
            return Self::Pass;
        };
        trace::stage(12);
        let Some((id, identity)) = endpoint_binding(s) else {
            return Self::Pass;
        };
        if s.InitializeForDiscoveryOnly.as_bool() {
            trace::stage(13);
            return Self::Discovery;
        }
        trace::stage(14);
        Self::Capture(mode, id, identity)
    }
    #[cfg(feature = "lab-host")]
    unsafe fn from_header(size: u32, _data: *const u8) -> Self {
        if size == 0 {
            if let Ok(token) = std::env::var("LILT_LAB_SECTION") {
                return Self::Lab(token);
            }
        }
        Self::Pass
    }
    fn connect(&self, rate: u32) -> Option<Reader> {
        match self {
            Self::Pass => None,
            #[cfg(not(feature = "lab-host"))]
            Self::Discovery => None,
            #[cfg(feature = "lab-host")]
            Self::Lab(token) => Reader::lab(token, rate).ok(),
            #[cfg(not(feature = "lab-host"))]
            Self::Capture(mode, id, identity) => {
                #[cfg(all(feature = "universal", not(test)))]
                let connection = Reader::universal(id, identity, rate, *mode);
                #[cfg(all(feature = "universal", test))]
                let connection = tests::universal::connect(id, identity, rate, *mode);
                #[cfg(not(feature = "universal"))]
                let connection = Reader::device(id, identity, rate, *mode);
                match connection {
                    Ok(reader) => {
                        trace::stage(24);
                        Some(reader)
                    }
                    Err(e) => {
                        trace::stage(match e.raw_os_error() {
                            Some(5) => 25,
                            Some(1453) => 26,
                            Some(1314) => 27,
                            _ if e.kind() == std::io::ErrorKind::PermissionDenied => 28,
                            _ => 29,
                        });
                        None
                    }
                }
            }
        }
    }
}
impl IAudioSystemEffects_Impl for Capture_Impl {}
impl IAudioSystemEffects2_Impl for Capture_Impl {
    fn GetEffectsList(
        &self,
        ids: *mut *mut GUID,
        n: *mut u32,
        _event: windows::Win32::Foundation::HANDLE,
    ) -> Result<()> {
        if ids.is_null() || n.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe {
            *ids = ptr::null_mut();
            *n = 0;
        }
        // The processing mode has one fixed effect for its lifetime, including
        // discovery. An idle gate, a closed controller or an unavailable IPC
        // connection selects unity gain inside that effect. The effect list
        // itself never changes, so no notification handle is retained.
        if matches!(self.route.get(), None | Some(Route::Pass)) {
            return Ok(());
        }
        let buf = unsafe { CoTaskMemAlloc(size_of::<GUID>()).cast::<GUID>() };
        if buf.is_null() {
            return Err(E_OUTOFMEMORY.into());
        }
        unsafe {
            buf.write(CLSID_LILT_CAPTURE);
            *ids = buf;
            *n = 1
        }
        Ok(())
    }
}

impl IAudioProcessingObject_Impl for Capture_Impl {
    fn Reset(&self) -> Result<()> {
        if !self.initialized.load(Acquire) {
            return Err(APOERR_NOT_INITIALIZED.into());
        }
        // No lookahead or delayed samples in the COM wrapper.
        Ok(())
    }
    fn GetLatency(&self) -> Result<i64> {
        Ok(0)
    }

    fn GetRegistrationProperties(&self) -> Result<*mut APO_REG_PROPERTIES> {
        let mut props = APO_REG_PROPERTIES {
            clsid: CLSID_LILT_CAPTURE,
            Flags: APO_FLAG(APO_FLAG_DEFAULT.0 | APO_FLAG_INPLACE.0),
            u32MajorVersion: 1,
            u32MinInputConnections: 1,
            u32MaxInputConnections: 1,
            u32MinOutputConnections: 1,
            u32MaxOutputConnections: 1,
            u32MaxInstances: u32::MAX,
            u32NumAPOInterfaces: 1,
            iidAPOInterfaceList: [IAudioProcessingObject::IID],
            ..Default::default()
        };
        for (dst, src) in props
            .szFriendlyName
            .iter_mut()
            .zip(EFFECT_NAME.encode_utf16())
        {
            *dst = src;
        }
        for (dst, src) in props.szCopyrightInfo.iter_mut().zip("Lilt".encode_utf16()) {
            *dst = src;
        }
        // Caller owns this according to the APO registration-properties ABI.
        let out =
            unsafe { CoTaskMemAlloc(size_of::<APO_REG_PROPERTIES>()) }.cast::<APO_REG_PROPERTIES>();
        if out.is_null() {
            return Err(E_OUTOFMEMORY.into());
        }
        unsafe {
            out.write(props);
        }
        Ok(out)
    }
    fn Initialize(&self, size: u32, data: *const u8) -> Result<()> {
        trace::stage(10);
        // Accept an empty blob in the isolated host or a matching APO init
        // header. Never keep a pointer or follow extension data after return.
        if size != 0 {
            if data.is_null() {
                return Err(E_POINTER.into());
            }
            if (size as usize) < size_of::<APOInitBaseStruct>() {
                return Err(E_INVALIDARG.into());
            }
            let header = unsafe { data.cast::<APOInitBaseStruct>().read_unaligned() };
            if header.cbSize != size {
                return Err(E_INVALIDARG.into());
            }
            if header.clsid != CLSID_LILT_CAPTURE {
                return Err(APOERR_INVALID_APO_CLSID.into());
            }
        }
        let route = unsafe { Route::from_header(size, data) };
        self.route
            .set(route)
            .map_err(|_| APOERR_ALREADY_INITIALIZED)?;
        self.initialized.store(true, Release);
        Ok(())
    }
    fn IsInputFormatSupported(
        &self,
        opposite: Ref<IAudioMediaType>,
        requested: Ref<IAudioMediaType>,
    ) -> Result<IAudioMediaType> {
        negotiate(opposite.as_ref(), requested.ok()?)
    }
    fn IsOutputFormatSupported(
        &self,
        opposite: Ref<IAudioMediaType>,
        requested: Ref<IAudioMediaType>,
    ) -> Result<IAudioMediaType> {
        negotiate(opposite.as_ref(), requested.ok()?)
    }
    fn GetInputChannelCount(&self) -> Result<u32> {
        let n = self.format.load(Acquire) as u32;
        if n == 0 {
            return Err(APOERR_NOT_INITIALIZED.into());
        }
        Ok(n)
    }
}

impl IAudioProcessingObjectConfiguration_Impl for Capture_Impl {
    fn LockForProcess(
        &self,
        nin: u32,
        ins: *const *const APO_CONNECTION_DESCRIPTOR,
        nout: u32,
        outs: *const *const APO_CONNECTION_DESCRIPTOR,
    ) -> Result<()> {
        if !self.initialized.load(Acquire) {
            return Err(APOERR_NOT_INITIALIZED.into());
        }
        trace::stage(20);
        if nin != 1 || nout != 1 {
            return Err(APOERR_NUM_CONNECTIONS_INVALID.into());
        }
        if ins.is_null() || outs.is_null() {
            return Err(E_POINTER.into());
        }
        let (input, output) = unsafe {
            (
                ins.read().as_ref().ok_or(E_POINTER)?,
                outs.read().as_ref().ok_or(E_POINTER)?,
            )
        };
        if input.u32Signature != DESCRIPTOR || output.u32Signature != DESCRIPTOR {
            return Err(E_INVALIDARG.into());
        }
        let max = input.u32MaxFrameCount;
        if max == 0 || max > 192000 || max > output.u32MaxFrameCount {
            return Err(APOERR_INVALID_OUTPUT_MAXFRAMECOUNT.into());
        }
        let fmt = format_of(input.pFormat.as_ref().ok_or(E_POINTER)?)?;
        if fmt != format_of(output.pFormat.as_ref().ok_or(E_POINTER)?)? {
            return Err(APOERR_INVALID_CONNECTION_FORMAT.into());
        }
        trace::stage(21);
        let packed = ((max as u64) << 32) | u64::from(fmt.dwSamplesPerFrame);
        self.rendering
            .compare_exchange(false, true, AcqRel, Acquire)
            .map_err(|_| APOERR_APO_LOCKED)?;
        if self.format.load(Acquire) != 0 {
            self.rendering.store(false, Release);
            return Err(APOERR_APO_LOCKED.into());
        }
        // Section creation, validation and VirtualLock must finish before
        // publishing the format. Failure always keeps the original sound.
        let link = self
            .route
            .get()
            .and_then(|r| r.connect(fmt.fFramesPerSecond as u32));
        unsafe {
            *self.reader.get() = link;
        }
        self.format.store(packed, Release);
        self.rendering.store(false, Release);
        Ok(())
    }
    fn UnlockForProcess(&self) -> Result<()> {
        self.rendering
            .compare_exchange(false, true, AcqRel, Acquire)
            .map_err(|_| APOERR_APO_LOCKED)?;
        let old = self.format.swap(0, AcqRel);
        unsafe {
            *self.reader.get() = None;
        }
        self.rendering.store(false, Release);
        if old == 0 {
            return Err(APOERR_ALREADY_UNLOCKED.into());
        }
        Ok(())
    }
}

impl IAudioProcessingObjectRT_Impl for Capture_Impl {
    fn CalcInputFrames(&self, frames: u32) -> u32 {
        frames
    }
    fn CalcOutputFrames(&self, frames: u32) -> u32 {
        frames
    }

    fn APOProcess(
        &self,
        nin: u32,
        ins: *const *const APO_CONNECTION_PROPERTY,
        nout: u32,
        outs: *mut *mut APO_CONNECTION_PROPERTY,
    ) {
        if nout != 1 || outs.is_null() {
            return;
        }
        // Read input by value before invalidating output. In-place connections
        // can legally supply identical buffers, or even identical descriptors.
        let src = if nin == 1 && !ins.is_null() {
            unsafe { ins.read().as_ref().copied() }
        } else {
            None
        };
        let Some(out) = (unsafe { outs.read().as_mut() }) else {
            return;
        };
        out.u32ValidFrameCount = 0;
        out.u32BufferFlags = BUFFER_INVALID;
        let Some(src) = src else { return };
        let fmt = self.format.load(Acquire);
        let channels = (fmt as u32) as usize;
        if channels == 0
            || src.u32ValidFrameCount > (fmt >> 32) as u32
            || !matches!(src.u32Signature, PROPERTY | PROPERTY_V2)
            || !matches!(out.u32Signature, PROPERTY | PROPERTY_V2)
            || !matches!(src.u32BufferFlags, BUFFER_VALID | BUFFER_SILENT)
        {
            return;
        }
        let count = src.u32ValidFrameCount as usize * channels;
        let dest = out.pBuffer as *mut f32;
        let origin = src.pBuffer as *const f32;
        if count == 0 || dest.is_null() || !dest.is_aligned() {
            return;
        }
        // SAFETY: The host guarantees readable input (when valid) and writable
        // output memory up to the locked frame count. Copy handles aliasing.
        if src.u32BufferFlags == BUFFER_SILENT {
            unsafe {
                dest.write_bytes(0, count);
            }
        } else {
            if origin.is_null() || !origin.is_aligned() {
                return;
            }
            if !ptr::eq(origin, dest) {
                unsafe {
                    ptr::copy(origin, dest, count);
                }
            }
        }
        let pcm = unsafe { std::slice::from_raw_parts_mut(dest, count) };
        // The engine serializes processing per object. This non-waiting guard
        // also prevents two callers ever aliasing mutable processor state.
        if self
            .rendering
            .compare_exchange(false, true, Acquire, Relaxed)
            .is_ok()
        {
            unsafe {
                if self.format.load(Acquire) == fmt {
                    if let Some(link) = (&mut *self.reader.get()).as_mut() {
                        link.process(pcm, channels);
                    } else {
                        (&mut *self.processor.get()).process(pcm, channels);
                    }
                }
            }
            self.rendering.store(false, Release);
        }
        out.u32ValidFrameCount = src.u32ValidFrameCount;
        out.u32BufferFlags = if pcm.iter().all(|&v| v == 0.) {
            BUFFER_SILENT
        } else {
            BUFFER_VALID
        };
    }
}

#[cfg(test)]
mod tests;
