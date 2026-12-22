//! Standard COM aggregation for the Windows audio engine.
//!
//! The outer object owns one non-delegating IUnknown. Every public APO
//! interface delegates its identity and lifetime to the outer unknown. The
//! controlling pointer is borrowed; AddRef at construction would form a cycle.
//! The implementation interfaces are kept private, and point to one Capture.
//! No allocation, QueryInterface, or reference counting in the RT thunks.
use super::*;
use windows::Win32::Foundation::{E_NOINTERFACE, HANDLE};
use windows_core::IUnknown_Vtbl;

type Raw = *mut c_void;

#[repr(C)]
struct Header {
    vtable: *const c_void,
    outer: Raw,
}

#[repr(C)]
struct Port<I> {
    header: Header,
    implementation: I,
}

impl<I: Interface> Port<I> {
    fn new(outer: Raw, vtable: &'static I::Vtable, implementation: I) -> Self {
        Self {
            header: Header {
                vtable: ptr::from_ref(vtable).cast(),
                outer,
            },
            implementation,
        }
    }
    fn address(&self) -> Raw {
        ptr::from_ref(self).cast_mut().cast()
    }
}

#[repr(C)]
struct Inner {
    vtable: &'static IUnknown_Vtbl,
    refs: AtomicU32,
    apo: Port<IAudioProcessingObject>,
    config: Port<IAudioProcessingObjectConfiguration>,
    rt: Port<IAudioProcessingObjectRT>,
    effects: Port<IAudioSystemEffects2>,
}

pub(super) fn create(outer: &IUnknown, effect: IAudioProcessingObject) -> Result<Raw> {
    let owner = outer.as_raw();
    let inner = Inner {
        vtable: &INNER,
        refs: AtomicU32::new(1),
        config: Port::new(owner, &CONFIG, effect.cast()?),
        rt: Port::new(owner, &RT, effect.cast()?),
        effects: Port::new(owner, &EFFECTS, effect.cast()?),
        apo: Port::new(owner, &APO, effect),
    };
    Ok(Box::into_raw(Box::new(inner)).cast())
}

static INNER: IUnknown_Vtbl = IUnknown_Vtbl {
    QueryInterface: inner_query,
    AddRef: inner_add,
    Release: inner_release,
};

unsafe extern "system" fn inner_query(this: Raw, iid: *const GUID, out: *mut Raw) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = ptr::null_mut();
    let Some(iid) = iid.as_ref() else {
        return E_POINTER;
    };
    let v = &*this.cast::<Inner>();
    if *iid == IUnknown::IID {
        inner_add(this);
        *out = this;
        return S_OK;
    }
    let port = if *iid == IAudioProcessingObject::IID {
        v.apo.address()
    } else if *iid == IAudioProcessingObjectConfiguration::IID {
        v.config.address()
    } else if *iid == IAudioProcessingObjectRT::IID {
        v.rt.address()
    } else if *iid == IAudioSystemEffects::IID || *iid == IAudioSystemEffects2::IID {
        v.effects.address()
    } else {
        return E_NOINTERFACE;
    };
    delegate_add(port);
    *out = port;
    S_OK
}

unsafe extern "system" fn inner_add(this: Raw) -> u32 {
    (*this.cast::<Inner>()).refs.fetch_add(1, Relaxed) + 1
}
unsafe extern "system" fn inner_release(this: Raw) -> u32 {
    let inner = this.cast::<Inner>();
    let left = (*inner).refs.fetch_sub(1, AcqRel) - 1;
    if left == 0 {
        drop(Box::from_raw(inner));
    }
    left
}

// Copy the pointer before calling the controlling unknown. Its last Release
// may destroy both the outer and this entire Inner before returning.
unsafe extern "system" fn delegate_query(this: Raw, iid: *const GUID, out: *mut Raw) -> HRESULT {
    let outer = (*this.cast::<Header>()).outer;
    let table = *outer.cast::<*const IUnknown_Vtbl>();
    ((*table).QueryInterface)(outer, iid, out)
}
unsafe extern "system" fn delegate_add(this: Raw) -> u32 {
    let outer = (*this.cast::<Header>()).outer;
    let table = *outer.cast::<*const IUnknown_Vtbl>();
    ((*table).AddRef)(outer)
}
unsafe extern "system" fn delegate_release(this: Raw) -> u32 {
    let outer = (*this.cast::<Header>()).outer;
    let table = *outer.cast::<*const IUnknown_Vtbl>();
    ((*table).Release)(outer)
}
const DELEGATE: IUnknown_Vtbl = IUnknown_Vtbl {
    QueryInterface: delegate_query,
    AddRef: delegate_add,
    Release: delegate_release,
};

// The generated windows-rs ABI definitions check every thunk at compile
// time. Pass the native pointers and HRESULT unchanged, including S_FALSE.
macro_rules! forward {
    ($interface:ty, $method:ident($($name:ident : $ty:ty),*) -> $ret:ty) => {{
        unsafe extern "system" fn invoke(this: Raw, $($name: $ty),*) -> $ret {
            let inner = &(*this.cast::<Port<$interface>>()).implementation;
            (inner.vtable().$method)(inner.as_raw(), $($name),*)
        }
        invoke
    }};
}

static APO: IAudioProcessingObject_Vtbl = IAudioProcessingObject_Vtbl {
    base__: DELEGATE,
    Reset: forward!(IAudioProcessingObject, Reset() -> HRESULT),
    GetLatency: forward!(IAudioProcessingObject, GetLatency(p: *mut i64) -> HRESULT),
    GetRegistrationProperties: forward!(IAudioProcessingObject, GetRegistrationProperties(p: *mut *mut APO_REG_PROPERTIES) -> HRESULT),
    Initialize: forward!(IAudioProcessingObject, Initialize(size: u32, data: *const u8) -> HRESULT),
    IsInputFormatSupported: forward!(IAudioProcessingObject, IsInputFormatSupported(other: Raw, requested: Raw, format: *mut Raw) -> HRESULT),
    IsOutputFormatSupported: forward!(IAudioProcessingObject, IsOutputFormatSupported(other: Raw, requested: Raw, format: *mut Raw) -> HRESULT),
    GetInputChannelCount: forward!(IAudioProcessingObject, GetInputChannelCount(n: *mut u32) -> HRESULT),
};
static CONFIG: IAudioProcessingObjectConfiguration_Vtbl =
    IAudioProcessingObjectConfiguration_Vtbl {
        base__: DELEGATE,
        LockForProcess: forward!(IAudioProcessingObjectConfiguration, LockForProcess(nin: u32, ins: *const *const APO_CONNECTION_DESCRIPTOR, nout: u32, outs: *const *const APO_CONNECTION_DESCRIPTOR) -> HRESULT),
        UnlockForProcess: forward!(IAudioProcessingObjectConfiguration, UnlockForProcess() -> HRESULT),
    };
static RT: IAudioProcessingObjectRT_Vtbl = IAudioProcessingObjectRT_Vtbl {
    base__: DELEGATE,
    APOProcess: forward!(IAudioProcessingObjectRT, APOProcess(nin: u32, ins: *const *const APO_CONNECTION_PROPERTY, nout: u32, outs: *mut *mut APO_CONNECTION_PROPERTY) -> ()),
    CalcInputFrames: forward!(IAudioProcessingObjectRT, CalcInputFrames(n: u32) -> u32),
    CalcOutputFrames: forward!(IAudioProcessingObjectRT, CalcOutputFrames(n: u32) -> u32),
};
static EFFECTS: IAudioSystemEffects2_Vtbl = IAudioSystemEffects2_Vtbl {
    base__: IAudioSystemEffects_Vtbl { base__: DELEGATE },
    GetEffectsList: forward!(IAudioSystemEffects2, GetEffectsList(ids: *mut *mut GUID, n: *mut u32, event: HANDLE) -> HRESULT),
};
