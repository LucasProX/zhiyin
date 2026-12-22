//! Synthetic capture through the actual COM ABI. No enumeration of hardware,
//! registration, driver changes or use of the machine's audio devices.
use super::*;
use lilt_endpoint_core::Shared;
use std::{
    mem::ManuallyDrop,
    sync::{Arc, Mutex},
};
use windows::Win32::System::Com::CoTaskMemFree;

#[cfg(all(feature = "universal", not(feature = "lab-host")))]
pub(super) mod universal;

// Minimal, owned test media type. This keeps the test independent of ATL and
// exercises the format query through a real, reference-counted COM vtable.
#[implement(IAudioMediaType)]
struct TestMedia(UNCOMPRESSEDAUDIOFORMAT);
impl IAudioMediaType_Impl for TestMedia_Impl {
    fn IsCompressedFormat(&self) -> Result<BOOL> {
        Ok(false.into())
    }
    fn IsEqual(&self, other: Ref<IAudioMediaType>) -> Result<u32> {
        Ok(if format_of(other.ok()?)? == self.0 {
            AUDIOMEDIATYPE_EQUAL_FORMAT_DATA | AUDIOMEDIATYPE_EQUAL_FORMAT_TYPES
        } else {
            0
        })
    }
    fn GetAudioFormat(&self) -> *mut windows::Win32::Media::Audio::WAVEFORMATEX {
        ptr::null_mut()
    }
    fn GetUncompressedAudioFormat(&self, out: *mut UNCOMPRESSEDAUDIOFORMAT) -> Result<()> {
        if out.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe {
            out.write(self.0);
        }
        Ok(())
    }
}

static EXCLUSIVE: Mutex<()> = Mutex::new(());

fn media(channels: u32, rate: u32) -> IAudioMediaType {
    let format = UNCOMPRESSEDAUDIOFORMAT {
        guidFormatType: IEEE_FLOAT,
        dwSamplesPerFrame: channels,
        dwBytesPerSampleContainer: 4,
        dwValidBitsPerSample: 32,
        fFramesPerSecond: rate as f32,
        dwChannelMask: if channels == 1 { 4 } else { 3 },
    };
    TestMedia(format).into()
}

fn lock(apo: &IAudioProcessingObject) -> Result<IAudioProcessingObjectConfiguration> {
    let mut d = APO_CONNECTION_DESCRIPTOR {
        pFormat: ManuallyDrop::new(Some(media(2, 48000))),
        u32MaxFrameCount: 480,
        u32Signature: DESCRIPTOR,
        Type: APO_CONNECTION_BUFFER_TYPE_EXTERNAL,
        ..Default::default()
    };
    let cfg: IAudioProcessingObjectConfiguration = apo.cast()?;
    let r = unsafe { cfg.LockForProcess(&[&d], &[&d]) };
    unsafe {
        ManuallyDrop::drop(&mut d.pFormat);
    }
    r.map(|_| cfg)
}

fn frame(pcm: &mut [f32]) -> APO_CONNECTION_PROPERTY {
    APO_CONNECTION_PROPERTY {
        pBuffer: pcm.as_mut_ptr() as usize,
        u32ValidFrameCount: (pcm.len() / 2) as u32,
        u32BufferFlags: BUFFER_VALID,
        u32Signature: PROPERTY,
    }
}

fn inplace(
    rt: &IAudioProcessingObjectRT,
    pcm: &mut [f32],
    flags: APO_BUFFER_FLAGS,
) -> APO_BUFFER_FLAGS {
    let mut cp = frame(pcm);
    cp.u32BufferFlags = flags;
    let dest = &mut cp as *mut APO_CONNECTION_PROPERTY;
    let mut out = dest;
    unsafe {
        rt.APOProcess(1, &dest.cast_const(), 1, &mut out);
    }
    assert_eq!(cp.u32ValidFrameCount as usize * 2, pcm.len());
    cp.u32BufferFlags
}

#[test]
fn factory_exports_produce_only_transparent_instances() -> Result<()> {
    let _guard = EXCLUSIVE.lock().unwrap();
    assert_eq!(DllCanUnloadNow(), S_OK);
    let mut p = ptr::null_mut();
    unsafe {
        assert_eq!(
            DllGetClassObject(&GUID::zeroed(), &IClassFactory::IID, &mut p),
            CLASS_E_CLASSNOTAVAILABLE
        );
        assert!(p.is_null());
        DllGetClassObject(&CLSID_LILT_CAPTURE, &IClassFactory::IID, &mut p).ok()?;
        let factory = IClassFactory::from_raw(p);
        assert_eq!(DllCanUnloadNow(), S_FALSE);
        factory.LockServer(true)?;
        let apo: IAudioProcessingObject = factory.CreateInstance(None)?;
        let _: IAudioSystemEffects = apo.cast()?;
        let reg = apo.GetRegistrationProperties()?;
        assert_eq!((*reg).clsid, CLSID_LILT_CAPTURE);
        CoTaskMemFree(Some(reg.cast()));
        factory.LockServer(false)?;
        drop(factory);
        assert_eq!(DllCanUnloadNow(), S_FALSE);
        assert_eq!(lock(&apo).unwrap_err().code(), APOERR_NOT_INITIALIZED);
        apo.Initialize(&[])?;
        assert_eq!(
            apo.Initialize(&[]).unwrap_err().code(),
            APOERR_ALREADY_INITIALIZED
        );
        let fmt = media(2, 48000);
        let wrong_rate = media(2, 44100);
        assert_eq!(apo.IsInputFormatSupported(None, &fmt)?, fmt);
        assert_eq!(
            apo.IsOutputFormatSupported(&fmt, &wrong_rate)
                .unwrap_err()
                .code(),
            APOERR_FORMAT_NOT_SUPPORTED
        );
        let guard = lock(&apo)?;
        assert_eq!(lock(&apo).unwrap_err().code(), APOERR_APO_LOCKED);
        assert_eq!(apo.GetInputChannelCount()?, 2);
        let rt: IAudioProcessingObjectRT = apo.cast()?;
        assert_eq!(rt.CalcInputFrames(64), 64);
        assert_eq!(rt.CalcOutputFrames(64), 64);
        let mut input = [-0.5, 0.5, 0.125, -0.25];
        let mut output = [0.; 4];
        let i = frame(&mut input);
        let mut o = frame(&mut output);
        rt.APOProcess(1, &ptr::from_ref(&i), 1, &mut ptr::from_mut(&mut o));
        assert_eq!(input, output);
        assert_eq!(o.u32BufferFlags, BUFFER_VALID);
        assert_eq!(inplace(&rt, &mut input, BUFFER_VALID), BUFFER_VALID);
        assert_eq!(input, output);
        guard.UnlockForProcess()?;
        assert_eq!(
            guard.UnlockForProcess().unwrap_err().code(),
            APOERR_ALREADY_UNLOCKED
        );
    }
    assert_eq!(DllCanUnloadNow(), S_OK);
    Ok(())
}

#[test]
fn aggregated_configuration_and_rt_share_the_same_callback_state() -> Result<()> {
    let _guard = EXCLUSIVE.lock().unwrap();
    let link = Arc::new(Shared::new(48000));
    let mut processor = Processor::default();
    processor.attach(link.clone());
    let owner: IUnknown = media(2, 48000).cast()?;
    let inner =
        unsafe { IUnknown::from_raw(aggregate::create(&owner, Capture::new(processor).into())?) };
    let apo: IAudioProcessingObject = inner.cast()?;
    let cfg: IAudioProcessingObjectConfiguration = inner.cast()?;
    let rt: IAudioProcessingObjectRT = inner.cast()?;
    let mut descriptor = APO_CONNECTION_DESCRIPTOR {
        pFormat: ManuallyDrop::new(Some(media(2, 48000))),
        u32MaxFrameCount: 480,
        u32Signature: DESCRIPTOR,
        Type: APO_CONNECTION_BUFFER_TYPE_EXTERNAL,
        ..Default::default()
    };
    unsafe {
        apo.Initialize(&[])?;
        let locked = cfg.LockForProcess(&[&descriptor], &[&descriptor]);
        ManuallyDrop::drop(&mut descriptor.pFormat);
        locked?;
        assert_eq!(apo.GetInputChannelCount()?, 2);
        assert_eq!(rt.cast::<IUnknown>()?.as_raw(), owner.as_raw());
        let original = [0.25, -0.5, 0.5, 0.75];
        let mut pcm = original;
        assert_eq!(inplace(&rt, &mut pcm, BUFFER_VALID), BUFFER_VALID);
        assert_eq!(pcm, original);
        link.hold(true);
        assert_eq!(inplace(&rt, &mut pcm, BUFFER_VALID), BUFFER_SILENT);
        assert_eq!(pcm, [0.; 4]);
        cfg.UnlockForProcess()?;
    }
    drop((apo, cfg, rt, inner));
    assert_eq!(DllCanUnloadNow(), S_OK);
    Ok(())
}

#[test]
fn capture_before_fanout_and_replace_through_com() -> Result<()> {
    let _guard = EXCLUSIVE.lock().unwrap();
    let link = Arc::new(Shared::new(48000));
    let mut processor = Processor::default();
    processor.attach(link.clone());
    let apo: IAudioProcessingObject = Capture::new(processor).into();
    unsafe {
        apo.Initialize(&[])?;
    }
    let guard = lock(&apo)?;
    let rt: IAudioProcessingObjectRT = apo.cast()?;
    let mut data = [0.25, 0.5, -0.25, -0.125];
    let original = data;
    assert_eq!(inplace(&rt, &mut data, BUFFER_VALID), BUFFER_VALID);
    assert_eq!(data, original);
    link.hold(true);
    assert_eq!(inplace(&rt, &mut data, BUFFER_VALID), BUFFER_SILENT);
    assert_eq!(data, [0.; 4]);
    link.hold(false);
    data = original;
    assert_eq!(inplace(&rt, &mut data, BUFFER_VALID), BUFFER_VALID);
    assert_eq!(data, original);
    let (ticket, held) = link.take().expect("captured");
    assert_eq!(held, [0.375, -0.1875]);
    assert_eq!(link.queue_for(ticket, &[0.5, -0.25]), 2);
    // A silent device buffer may contain garbage. The returned voice must
    // still be emitted and the output reclassified as valid by this APO.
    data.fill(999.);
    assert_eq!(inplace(&rt, &mut data, BUFFER_SILENT), BUFFER_VALID);
    assert_eq!(data, [0.5, 0.5, -0.25, -0.25]);
    assert_eq!(inplace(&rt, &mut data, BUFFER_SILENT), BUFFER_SILENT);
    assert_eq!(data, [0.; 4]);
    unsafe {
        guard.UnlockForProcess()?;
    }
    Ok(())
}

#[test]
fn malformed_packet_rejected_before_touching_buffers() -> Result<()> {
    let _guard = EXCLUSIVE.lock().unwrap();
    let apo: IAudioProcessingObject = Capture::new(Processor::default()).into();
    unsafe {
        apo.Initialize(&[])?;
    }
    let _cfg = lock(&apo)?;
    let rt: IAudioProcessingObjectRT = apo.cast()?;
    let mut input = [0.5; 4];
    let mut output = [-0.75; 4];
    let mut i = frame(&mut input);
    i.u32ValidFrameCount = 481;
    let mut o = frame(&mut output);
    unsafe {
        rt.APOProcess(1, &ptr::from_ref(&i), 1, &mut ptr::from_mut(&mut o));
    }
    assert_eq!(o.u32BufferFlags, BUFFER_INVALID);
    assert_eq!(o.u32ValidFrameCount, 0);
    assert_eq!(output, [-0.75; 4]);
    Ok(())
}

#[cfg(not(feature = "lab-host"))]
#[test]
fn discovery_reports_the_same_effect_without_opening_audio() -> Result<()> {
    let _guard = EXCLUSIVE.lock().unwrap();
    assert!(Route::Discovery.connect(48000).is_none());
    for (route, count) in [
        (Route::Pass, 0),
        (Route::Discovery, 1),
        (Route::Capture(1, "mock".into(), "mock".into()), 1),
    ] {
        let capture = Capture::new(Processor::default());
        capture.route.set(route).unwrap();
        let fx: IAudioSystemEffects2 = capture.into();
        let mut list = ptr::null_mut();
        let mut n = u32::MAX;
        unsafe {
            fx.GetEffectsList(&mut list, &mut n, Default::default())?;
            assert_eq!(n, count);
            if count == 0 {
                assert!(list.is_null());
            } else {
                assert!(!list.is_null());
                assert_eq!(*list, CLSID_LILT_CAPTURE);
                CoTaskMemFree(Some(list.cast()));
            }
        }
    }
    Ok(())
}

#[test]
fn usb_binding_rejects_other_instances_and_the_speaker_pin() {
    let path =
        r"{2}.\\?\usb#vid_0d8c&pid_0012&mi_00#test#{6994ad04-93ef-11d0-a3cc-00a0c9223196}\global";
    let mic = "{DFF21BE1-F70F-11D0-B917-00A0C9223196}";
    assert!(matches_mic(path, &path.to_ascii_uppercase(), mic));
    assert!(!matches_mic(&path.replace("#test#", "#other#"), path, mic));
    assert!(!matches_mic(
        path,
        path,
        "{DFF21CE1-F70F-11D0-B917-00A0C9223196}"
    ));
    assert!(!matches_mic("", "", mic));
}

#[test]
fn raw_unknown_and_unsupported_modes_always_pass() {
    assert_eq!(
        mode_bit(GUID::from_u128(0x9e90ea20_b493_4fd1_a1a8_7e1361a956cf)),
        None
    );
    assert_eq!(mode_bit(GUID::zeroed()), None);
    assert_eq!(
        mode_bit(GUID::from_u128(0x98951333_b9cd_48b1_a0a3_ff40682d73f7)),
        Some(2)
    );
    assert_eq!(
        mode_bit(GUID::from_u128(0xc18e2f7e_933d_4965_b7d1_1eef228d2af3)),
        Some(1)
    );
}
