//! In-memory MMDevice and binding fixtures. Everything past lookup and
//! mapping selection goes through the COM and duplex transport code.
use super::*;
use lilt_endpoint_core::{binding::resolve_with, wire::Controller};
use windows::Win32::{
    Foundation::{E_NOTIMPL, PROPERTYKEY},
    Media::Audio::*,
    System::{
        Com::{StructuredStorage::PROPVARIANT, CLSCTX, STGM, STGM_READ},
        Variant::VT_LPWSTR,
    },
    UI::Shell::PropertiesSystem::{IPropertyStore, IPropertyStore_Impl},
};
use windows_core::{IUnknownImpl, PWSTR};

#[derive(Clone, Copy)]
struct Mic {
    guid: &'static str,
    ks: &'static str,
    jack: &'static str,
    sid: &'static str,
    flow: EDataFlow,
}

const USB: Mic = Mic {
    guid: "{5ed4a791-967c-4a02-b58d-c5a0b197a892}",
    ks: r"{2}.\\?\usb#vid_0011&pid_0022#example#{6994ad04-93ef-11d0-a3cc-00a0c9223196}\global",
    jack: "{DFF21BE1-F70F-11D0-B917-00A0C9223196}",
    sid: "S-1-5-21-10-20-30-1001",
    flow: eCapture,
};
const ARRAY: Mic = Mic {
    guid: "{1489f33d-145d-4232-9ad9-8ff84a26f50d}",
    ks: r"{0}.\\?\intelaudio#func_01&ven_1111#other#{6994ad04-93ef-11d0-a3cc-00a0c9223196}\wave",
    jack: "{DFF21BE5-F70F-11D0-B917-00A0C9223196}",
    sid: "S-1-5-21-11-22-33-1200",
    flow: eCapture,
};

const HFP: Mic = Mic {
    guid: "{df286b58-fef9-4302-8699-b5f7f64da7c9}",
    ks: r"{2}.\\?\bthhfenum#bthhfpaudio#7&1234abcd&0&02#{6994ad04-93ef-11d0-a3cc-00a0c9223196}\wave",
    jack: "{DFF21BE3-F70F-11D0-B917-00A0C9223196}",
    sid: "S-1-5-21-11-22-33-1200",
    flow: eCapture,
};

const SHARED_HEADSET: Mic = Mic {
    guid: "{d4bb8ac6-5e3c-44ad-8eb6-47f79656ed59}",
    ks: r"{2}.\\?\bthhfenum#bthhfpaudio#7&5678abdc&0&03#{6994ad04-93ef-11d0-a3cc-00a0c9223196}\wave",
    jack: "{DFF21DE2-F70F-11D0-B917-00A0C9223196}",
    ..HFP
};
const INPUTS: [Mic; 4] = [USB, ARRAY, HFP, SHARED_HEADSET];

#[cfg(feature = "headset")]
pub(crate) fn resolve_headset(id: &str, ks: &str, jack: &str) -> Option<String> {
    if !lilt_endpoint_core::binding::shared_headset(ks, jack) {
        return None;
    }
    resolve(id, ks, jack)
}

pub(crate) fn resolve(id: &str, ks: &str, jack: &str) -> Option<String> {
    resolve_with(id, ks, jack, |guid| {
        let mic = INPUTS.into_iter().find(|m| m.guid == guid)?;
        Some((mic.sid.into(), mic.ks.into(), mic.jack.into()))
    })
}

fn token(mic: Mic) -> String {
    format!(
        "{:08x}{}",
        std::process::id(),
        &mic.guid[1..].replace('-', "")[..24]
    )
}

pub(crate) fn connect(id: &str, owner: &str, rate: u32, mode: u32) -> std::io::Result<Reader> {
    let mic = INPUTS
        .into_iter()
        .find(|m| owner == m.sid && id == format!("{{0.0.1.00000000}}.{}", m.guid))
        .ok_or(std::io::ErrorKind::PermissionDenied)?;
    Reader::lab_universal(&token(mic), rate, mode)
        .inspect_err(|error| eprintln!("Lab reader for {id} failed: {error:?}"))
}

fn copy_wide(s: &str) -> Result<PWSTR> {
    let words: Vec<u16> = s.encode_utf16().chain([0]).collect();
    unsafe {
        let p = CoTaskMemAlloc(std::mem::size_of_val(&words[..])).cast::<u16>();
        if p.is_null() {
            return Err(E_OUTOFMEMORY.into());
        }
        p.copy_from_nonoverlapping(words.as_ptr(), words.len());
        Ok(PWSTR(p))
    }
}

#[implement(IMMDeviceCollection, IMMDevice, IMMEndpoint, IPropertyStore)]
struct TestDevice(Mic);

impl IMMDeviceCollection_Impl for TestDevice_Impl {
    fn GetCount(&self) -> Result<u32> {
        Ok(1)
    }
    fn Item(&self, index: u32) -> Result<IMMDevice> {
        if index != 0 {
            return Err(E_INVALIDARG.into());
        }
        Ok(self.to_interface())
    }
}
impl IMMEndpoint_Impl for TestDevice_Impl {
    fn GetDataFlow(&self) -> Result<EDataFlow> {
        Ok(self.0.flow)
    }
}
impl IMMDevice_Impl for TestDevice_Impl {
    fn Activate(
        &self,
        _: *const GUID,
        _: CLSCTX,
        _: *const PROPVARIANT,
        _: *mut *mut c_void,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn OpenPropertyStore(&self, access: STGM) -> Result<IPropertyStore> {
        if access != STGM_READ {
            return Err(E_INVALIDARG.into());
        }
        Ok(self.to_interface())
    }
    fn GetId(&self) -> Result<PWSTR> {
        copy_wide(&format!("{{0.0.1.00000000}}.{}", self.0.guid))
    }
    fn GetState(&self) -> Result<DEVICE_STATE> {
        Ok(DEVICE_STATE_ACTIVE)
    }
}
impl IPropertyStore_Impl for TestDevice_Impl {
    fn GetCount(&self) -> Result<u32> {
        Ok(2)
    }
    fn GetAt(&self, _: u32, _: *mut PROPERTYKEY) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetValue(&self, key: *const PROPERTYKEY) -> Result<PROPVARIANT> {
        unsafe {
            let key = key.as_ref().ok_or(E_POINTER)?;
            let value = match (key.fmtid.to_u128(), key.pid) {
                (0x233164c8_1b2c_4c7d_bc68_b671687a2567, 1) => self.0.ks,
                (0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e, 8) => self.0.jack,
                _ => return Err(E_INVALIDARG.into()),
            };
            let mut prop = PROPVARIANT::default();
            let inner = &mut *prop.Anonymous.Anonymous;
            inner.vt = VT_LPWSTR;
            inner.Anonymous.pwszVal = copy_wide(value)?;
            Ok(prop)
        }
    }
    fn SetValue(&self, _: *const PROPERTYKEY, _: *const PROPVARIANT) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Commit(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

const NORMAL: u128 = 0xc18e2f7e_933d_4965_b7d1_1eef228d2af3;
const VOIP: u128 = 0x98951333_b9cd_48b1_a0a3_ff40682d73f7;
const RAW: u128 = 0x9e90ea20_b493_4fd1_a1a8_7e1361a956cf;

fn init(mic: Mic, mode: u128, discovery: bool, accepted: bool) -> Result<IAudioProcessingObject> {
    let mut header = APOInitSystemEffects2 {
        APOInit: APOInitBaseStruct {
            cbSize: size_of::<APOInitSystemEffects2>() as u32,
            clsid: CLSID_LILT_CAPTURE,
        },
        pDeviceCollection: ManuallyDrop::new(Some(TestDevice(mic).into())),
        AudioProcessingMode: GUID::from_u128(mode),
        InitializeForDiscoveryOnly: discovery.into(),
        ..Default::default()
    };
    unsafe {
        let mut factory = ptr::null_mut();
        DllGetClassObject(&CLSID_LILT_CAPTURE, &IClassFactory::IID, &mut factory).ok()?;
        let factory = IClassFactory::from_raw(factory);
        let obj: IAudioProcessingObject = factory.CreateInstance(None)?;
        let hr = (obj.vtable().Initialize)(
            obj.as_raw(),
            header.APOInit.cbSize,
            ptr::from_ref(&header).cast(),
        );
        ManuallyDrop::drop(&mut header.pDeviceCollection);
        hr.ok()?;
        let fx: IAudioSystemEffects2 = obj.cast()?;
        let mut list = ptr::null_mut();
        let mut n = u32::MAX;
        fx.GetEffectsList(&mut list, &mut n, Default::default())?;
        assert_eq!(n, u32::from(accepted));
        if accepted {
            assert!(!list.is_null());
            assert_eq!(*list, CLSID_LILT_CAPTURE);
            CoTaskMemFree(Some(list.cast()));
        } else {
            assert!(list.is_null());
        }
        Ok(obj)
    }
}

#[test]
fn wired_and_bluetooth_one_factory_only_matching_non_raw_effects_advertised() -> Result<()> {
    let _guard = EXCLUSIVE.lock().unwrap();
    for discovery in [false, true] {
        for mic in INPUTS {
            for mode in [NORMAL, VOIP, RAW, 0] {
                let in_scope = !cfg!(feature = "headset") || mic.guid == SHARED_HEADSET.guid;
                init(
                    mic,
                    mode,
                    discovery,
                    in_scope && matches!(mode, NORMAL | VOIP),
                )?;
            }
        }
        for mic in [
            Mic {
                flow: eRender,
                ..SHARED_HEADSET
            },
            Mic {
                jack: HFP.jack,
                ..SHARED_HEADSET
            },
            Mic {
                flow: eRender,
                ..HFP
            },
            Mic {
                jack: USB.jack,
                ..HFP
            },
            Mic {
                flow: eRender,
                ..USB
            },
            Mic {
                ks: ARRAY.ks,
                ..USB
            },
            Mic {
                jack: ARRAY.jack,
                ..USB
            },
            Mic {
                guid: "{11111111-2222-3333-4444-555555555555}",
                ..ARRAY
            },
        ] {
            init(mic, NORMAL, discovery, false)?;
        }
    }
    assert_eq!(DllCanUnloadNow(), S_OK);
    Ok(())
}

#[cfg(not(feature = "headset"))]
#[test]
fn com_mute_returns_pre_gate_input_and_never_touches_other_device_or_raw() -> Result<()> {
    let _guard = EXCLUSIVE.lock().unwrap();
    let mut source = Controller::lab_universal(&token(USB)).unwrap();
    let mut other = Controller::lab_universal(&token(ARRAY)).unwrap();
    let devices = [
        init(USB, NORMAL, false, true)?,
        init(USB, RAW, false, false)?,
        init(ARRAY, VOIP, false, true)?,
    ];
    let mut streams = Vec::new();
    for apo in &devices {
        streams.push((lock(apo)?, apo.cast::<IAudioProcessingObjectRT>()?));
    }
    let mut block = [0.375; 960];
    for (_, rt) in &streams {
        assert_eq!(inplace(rt, &mut block, BUFFER_VALID), BUFFER_VALID);
        assert_eq!(block, [0.375; 960]);
    }
    assert_eq!(source.mode_mask(), 1);
    assert_eq!(other.mode_mask(), 2);
    assert!(source.set_source(true) && source.hold(true));
    for i in 0..8 {
        for (j, (_, rt)) in streams.iter().enumerate() {
            let level = (i + 1) as f32 / 10.0;
            block.fill(level);
            let flags = inplace(rt, &mut block, BUFFER_VALID);
            if j == 0 {
                assert_eq!(flags, BUFFER_SILENT);
                assert_eq!(block, [0.0; 960]);
            } else {
                assert_eq!(flags, BUFFER_VALID);
                assert_eq!(block, [level; 960]);
            }
        }
        assert!(source.tick() && other.tick());
    }
    assert_eq!(source.held_modes(), 1);
    assert_eq!(other.held_modes(), 0);
    assert!(source.stop_source() && source.hold(false));
    let (clip, rate) = source.take_source().unwrap().unwrap();
    assert_eq!(rate, 48_000);
    assert_eq!(clip.len(), 8 * 480);
    for (i, frames) in clip.as_chunks::<480>().0.iter().enumerate() {
        assert!(frames
            .iter()
            .all(|x| (*x - (i + 1) as f32 / 10.0).abs() < 0.00001));
    }
    assert!(source.voice(source.ticket(), vec![0.5; 4800]));
    for (i, (_, rt)) in streams.iter().enumerate() {
        block.fill(0.0);
        inplace(rt, &mut block, BUFFER_SILENT);
        assert_eq!(block, [if i == 0 { 0.5 } else { 0. }; 960]);
    }

    // Another press interrupts the old translation. When both controllers
    // mute, still take only the selected source, then fan out one utterance.
    assert!(source.hold(true) && other.hold(true));
    for (i, (_, rt)) in streams.iter().enumerate() {
        let level = (i + 1) as f32 / 4.;
        block.fill(level);
        inplace(rt, &mut block, BUFFER_VALID);
        assert_eq!(block, [if i == 1 { level } else { 0. }; 960]);
    }
    assert_eq!((source.held_modes(), other.held_modes()), (1, 2));
    assert!(source.hold(false) && other.hold(false));
    assert_eq!(source.take_source().unwrap().unwrap().0, vec![0.25; 480]);
    assert!(other.take_source().unwrap().is_none());
    for controller in [&mut source, &mut other] {
        assert!(controller.voice(controller.ticket(), vec![-0.5; 4800]));
    }
    for (i, (_, rt)) in streams.iter().enumerate() {
        block.fill(0.0);
        inplace(rt, &mut block, BUFFER_SILENT);
        assert_eq!(block, [if i == 1 { 0. } else { -0.5 }; 960]);
    }
    other.off();
    source.off();
    for (cfg, rt) in streams {
        block.fill(0.25);
        assert_eq!(inplace(&rt, &mut block, BUFFER_VALID), BUFFER_VALID);
        assert_eq!(block, [0.25; 960]);
        unsafe {
            cfg.UnlockForProcess()?;
        }
    }
    Ok(())
}

#[test]
fn bluetooth_phone_rates_return_clean_mono_and_play_translated_audio() -> Result<()> {
    let _guard = EXCLUSIVE.lock().unwrap();
    for mic in [HFP, SHARED_HEADSET] {
        if cfg!(feature = "headset") && mic.guid != SHARED_HEADSET.guid {
            continue;
        }
        for rate in [8000, 16000, 24000, 32000, 48000] {
            for mode in [NORMAL, VOIP] {
                let mut source = Controller::lab_universal(&token(mic)).unwrap();
                let apo = init(mic, mode, false, true)?;
                let cfg: IAudioProcessingObjectConfiguration = apo.cast()?;
                let mut d = APO_CONNECTION_DESCRIPTOR {
                    pFormat: ManuallyDrop::new(Some(media(1, rate))),
                    u32MaxFrameCount: rate / 100,
                    u32Signature: DESCRIPTOR,
                    Type: APO_CONNECTION_BUFFER_TYPE_EXTERNAL,
                    ..Default::default()
                };
                unsafe {
                    let result = cfg.LockForProcess(&[&d], &[&d]);
                    ManuallyDrop::drop(&mut d.pFormat);
                    result?;
                }
                let rt: IAudioProcessingObjectRT = apo.cast()?;
                let process = |pcm: &mut [f32], flags| {
                    let mut cp = frame(pcm);
                    cp.u32ValidFrameCount = pcm.len() as u32;
                    cp.u32BufferFlags = flags;
                    let dest = ptr::from_mut(&mut cp);
                    let mut out = dest;
                    unsafe { rt.APOProcess(1, &dest.cast_const(), 1, &mut out) }
                    assert_eq!(cp.u32ValidFrameCount as usize, pcm.len());
                    cp.u32BufferFlags
                };
                let n = rate as usize / 100;
                let mut pcm = vec![0.125; n];
                assert_eq!(process(&mut pcm, BUFFER_VALID), BUFFER_VALID);
                assert_eq!(pcm, vec![0.125; n]);
                assert!(source.set_source(true) && source.hold(true));
                assert_eq!(process(&mut pcm, BUFFER_VALID), BUFFER_SILENT);
                assert_eq!(pcm, vec![0.; n]);
                assert_eq!(source.held_modes(), if mode == NORMAL { 1 } else { 2 });
                assert!(source.stop_source() && source.hold(false));
                assert_eq!(source.take_source().unwrap(), Some((vec![0.125; n], rate)));
                assert!(source.voice(source.ticket(), vec![-0.375; 960]));
                assert_eq!(process(&mut pcm, BUFFER_SILENT), BUFFER_VALID);
                assert_eq!(pcm, vec![-0.375; n]);
                source.off();
                pcm.fill(0.25);
                assert_eq!(process(&mut pcm, BUFFER_VALID), BUFFER_VALID);
                assert_eq!(pcm, vec![0.25; n]);
                unsafe {
                    cfg.UnlockForProcess()?;
                }
            }
        }
    }
    Ok(())
}
