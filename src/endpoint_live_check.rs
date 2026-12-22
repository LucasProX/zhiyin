// Included only by endpoint_raw::tests in the Star Y360 build. No RAW
// stream, playback device, file, recorder, transcript, or network access.
include!("endpoint_probe.rs");

// Diagnostics only. The pilot still selects audio exclusively via find_device,
// and the live test still requires endpoint::registered and private_capture.
// Don't print unrelated device names, hardware serials, user SIDs or paths.
const LILT_EFFECT: &str = "{DC3B55CB-B040-45E3-8707-2BC829D7B1F4}";
const MIC_PIN: &str = "{DFF21BE1-F70F-11D0-B917-00A0C9223196}";
const MODES: [(&str, &str); 4] = [
    ("default", "{C18E2F7E-933D-4965-B7D1-1EEF228D2AF3}"),
    ("communications", "{98951333-B9CD-48B1-A0A3-FF40682D73F7}"),
    ("speech", "{FC1CFC9B-B9D6-4CFA-B5E0-4BB2166878B2}"),
    ("media", "{4780004E-7133-41D8-8C74-660DADD2C0EE}"),
];

#[link(name = "advapi32")]
extern "system" {
    fn RegGetValueW(
        root: isize,
        path: *const u16,
        name: *const u16,
        flags: u32,
        ty: *mut u32,
        data: *mut std::ffi::c_void,
        size: *mut u32,
    ) -> i32;
}
fn endpoint_guid(id: &str) -> Option<&str> {
    let guid = id.strip_prefix("{0.0.1.00000000}.")?;
    if guid.len() != 38
        || !guid.bytes().enumerate().all(|(i, b)| match i {
            0 => b == b'{',
            37 => b == b'}',
            9 | 14 | 19 | 24 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
    {
        return None;
    }
    Some(guid)
}
fn short_id(id: &str) -> &str {
    endpoint_guid(id).map_or("invalid", |g| &g[29..37])
}
fn summarize_value(ty: u32, data: &[u16]) -> String {
    match ty {
        4 if data.len() == 2 => {
            format!("DWORD({})", data[0] as u32 | ((data[1] as u32) << 16))
        }
        1 | 7 => {
            let mut names = Vec::new();
            for item in data
                .split(|c| *c == 0)
                .take_while(|s| !s.is_empty())
                .take(16)
            {
                let value = String::from_utf16_lossy(item);
                names.push(if value.eq_ignore_ascii_case(LILT_EFFECT) {
                    "Lilt"
                } else if value.eq_ignore_ascii_case(MIC_PIN) {
                    "microphone"
                } else {
                    MODES
                        .iter()
                        .find_map(|(name, id)| value.eq_ignore_ascii_case(id).then_some(*name))
                        .unwrap_or("other")
                });
            }
            format!(
                "{}({})",
                if ty == 1 { "SZ" } else { "MULTI_SZ" },
                names.join(",")
            )
        }
        _ => format!("type={ty},bytes={}", data.len() * 2),
    }
}
fn read_value(path: &str, key: &str) -> String {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let mut data = [0u16; 1024];
    let mut bytes = std::mem::size_of_val(&data) as u32;
    let mut ty = 0;
    let rc = unsafe {
        RegGetValueW(
            0x80000002u32 as i32 as isize,
            wide(path).as_ptr(),
            wide(key).as_ptr(),
            0x1000_ffff, // RRF_NOEXPAND | RRF_RT_ANY
            &mut ty,
            data.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    match rc {
        0 if bytes.is_multiple_of(2) && bytes as usize <= std::mem::size_of_val(&data) => {
            summarize_value(ty, &data[..bytes as usize / 2])
        }
        0 => format!("type={ty},bytes={bytes}"),
        2 | 3 => "absent".into(),
        5 => "access-denied".into(),
        _ => format!("win32={rc}"),
    }
}
fn registration_report(id: &str) {
    let Some(guid) = endpoint_guid(id) else {
        eprintln!("[Y360 registry] malformed capture endpoint identifier");
        return;
    };
    let base = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Capture\{guid}");
    let fx = |name| read_value(&format!(r"{base}\FxProperties"), name);
    let pin = read_value(
        &format!(r"{base}\Properties"),
        "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},8",
    );
    eprintln!(
        "[Y360 registry] id=…{} pin={} strictRegistration={} MFX={} compositeMFX={} modes={} disableSysFx={}",
        short_id(id), pin, crate::endpoint::registered(id),
        fx("{D04E05A6-594B-4FB6-A80D-01AF5EED7D1D},6"),
        fx("{D04E05A6-594B-4FB6-A80D-01AF5EED7D1D},14"),
        fx("{D3993A3F-99C2-4402-B5EC-A92A0367664B},6"),
        fx("{1DA5D803-D492-4EDD-8C23-E0C0FFEE7F0E},5")
    );
}
fn inventory() -> windows::core::Result<()> {
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
    let inputs =
        unsafe { enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE(DEVICE_STATEMASK_ALL))? };
    let count = unsafe { inputs.GetCount()? };
    let mut candidates = 0;
    let mut unavailable = 0;
    for i in 0..count {
        let Ok(dev) = (unsafe { inputs.Item(i) }) else {
            unavailable += 1;
            continue;
        };
        let Ok(raw) = (unsafe { dev.GetId() }) else {
            unavailable += 1;
            continue;
        };
        let id = unsafe { raw.to_string() };
        unsafe { CoTaskMemFree(Some(raw.0.cast())) };
        let Ok(id) = id else {
            unavailable += 1;
            continue;
        };
        let mut path: Vec<_> = format!(r"SWD\MMDEVAPI\{id}")
            .encode_utf16()
            .chain([0])
            .collect();
        let (mut node, mut usb) = (0, 0);
        let parent_ok = unsafe {
            CM_Locate_DevNodeW(&mut node, path.as_mut_ptr(), 0) == 0
                && CM_Get_Parent(&mut usb, node, 0) == 0
        };
        if !parent_ok {
            unavailable += 1;
            if crate::endpoint::registered(&id) {
                eprintln!(
                    "[Y360 PnP] registered endpoint …{} has no present parent",
                    short_id(&id)
                );
                registration_report(&id);
            }
            continue;
        }
        let usb_match = property(usb, &PKEY_Device_HardwareIds, 0x2012)
            .is_some_and(|v| v.iter().any(|hw| hw.eq_ignore_ascii_case(HWID)));
        let product_match = property(usb, &PKEY_Device_BusReportedDeviceDesc, 18)
            .is_some_and(|v| v.as_slice() == ["Star Y360"]);
        if !usb_match && !product_match && !crate::endpoint::registered(&id) {
            continue;
        }
        candidates += 1;
        let service_match = property(usb, &PKEY_Device_Service, 18)
            .is_some_and(|v| v.len() == 1 && v[0].eq_ignore_ascii_case("usbaudio"));
        let state = unsafe { dev.GetState() }.map(|x| x.0).ok();
        eprintln!(
            "[Y360 PnP] id=…{} state={state:?} active={} hardwareIdMatch={usb_match} productMatch={product_match} serviceMatch={service_match} RAW={:?}",
            short_id(&id), state == Some(DEVICE_STATE_ACTIVE.0), supported(&dev)
        );
        registration_report(&id);
    }
    eprintln!("[Y360 PnP] {count} capture endpoints, {candidates} related, {unavailable} without accessible IDs or present parents");
    Ok(())
}
fn probe_device() -> Result<(String, IMMDevice), String> {
    match find_device() {
        Ok((id, device)) => {
            eprintln!(
                "[Y360 selection] one active USB microphone, RAW supported, id=…{}",
                short_id(&id)
            );
            registration_report(&id);
            Ok((id, device))
        }
        Err(e) => {
            if let Err(why) = inventory() {
                eprintln!("[Y360 PnP] diagnostic inventory failed: {}", why.code());
            }
            Err(format!("[Y360 selection] {e}"))
        }
    }
}

#[test]
#[ignore = "read-only PnP and effect inventory, no audio stream or controller"]
fn diagnose_capture_registration() -> Result<(), String> {
    let _apt = Apartment::open()?;
    inventory().map_err(|e| format!("[Y360 PnP] inventory failed: {}", e.code()))?;
    match find_device() {
        Ok((id, _)) => eprintln!("[Y360 selection] resolved id=…{}", short_id(&id)),
        Err(e) => eprintln!("[Y360 selection] {e}"),
    }
    eprintln!("[Y360] Diagnostic report only. No audio started or graph verified.");
    Ok(())
}

fn section_error(error: &std::io::Error) -> String {
    use std::io::ErrorKind;
    let reason = match error.kind() {
        ErrorKind::NotFound => {
            "共享区未出现，请检查当前端点的 MFX 注册、系统效果开关及 DLL 是否已加载"
        }
        ErrorKind::PermissionDenied => {
            "无法验证访问权限，请检查当前控制台用户、安装时绑定的用户及共享区所有者"
        }
        ErrorKind::WouldBlock => "已有音效控制会话，请先退出正在运行的 zhiyin",
        ErrorKind::InvalidData => "共享区格式不兼容，请核对测试程序与音效 DLL 是否为同一版本",
        _ => "无法打开音效共享区",
    };
    format!("[Y360 IPC] {reason}，系统错误 {error}")
}

#[test]
fn installed_probe_diagnostics_omit_identifiers_and_distinguish_link_errors() {
    let id = "{0.0.1.00000000}.{01234567-89ab-cdef-0123-456789abcdef}";
    assert_eq!(short_id(id), "89abcdef");
    assert!(endpoint_guid(&id.replace(".1.", ".0.")).is_none());
    assert!(endpoint_guid(&id.replace("0123-", "0123\\")).is_none());
    let multi = format!(
        "{}\0{}\0unrelated-device-serial\0\0",
        MODES[0].1, MODES[1].1
    );
    assert_eq!(
        summarize_value(7, &multi.encode_utf16().collect::<Vec<_>>()),
        "MULTI_SZ(default,communications,other)"
    );
    assert_eq!(summarize_value(4, &[1, 0]), "DWORD(1)");
    assert_eq!(
        summarize_value(1, &LILT_EFFECT.encode_utf16().collect::<Vec<_>>()),
        "SZ(Lilt)"
    );
    let missing = section_error(&std::io::ErrorKind::NotFound.into());
    let busy = section_error(&std::io::ErrorKind::WouldBlock.into());
    assert!(missing.contains("共享区未出现") && busy.contains("已有音效控制会话"));
}

#[test]
fn installed_probe_recognizes_only_ordered_markers() {
    let detect = |notes: &[f64], rate| {
        let mut d = MarkerDetector::default();
        let pcm = crate::audio::resample(&marker(notes, 100), 48_000, rate);
        for x in std::iter::repeat_n(0., 317).chain(pcm) {
            d.push(0.55 * x + 0.001, rate);
        }
        d.matched
    };
    for rate in [16_000, 44_100, 48_000] {
        assert_eq!(detect(&NOTES, rate), 3);
        assert_eq!(detect(&[0., 0., 0.], rate), 0);
        assert_eq!(detect(&[900., 900., 900.], rate), 1);
        assert_ne!(detect(&[2100., 1500., 900.], rate), 3);
    }
}

#[test]
fn installed_probe_checks_both_channels_for_leakage() {
    let mut meter = ProbeMeter::Quiet {
        frames: 0,
        peak: 0.,
    };
    meter.frame(stereo(), None);
    let frame = [0.2f32.to_le_bytes(), (-0.2f32).to_le_bytes()].concat();
    meter.frame(stereo(), Some(&frame));
    assert!(matches!(meter, ProbeMeter::Quiet { frames: 2, peak } if peak > 0.19));
}

#[test]
fn transport_flags_never_hide_missing_frames_or_an_unreliable_clock() {
    let mut clock = PacketContinuity::default();
    assert!(clock.observe(0, 50_000, 160, 16000, 0));
    assert!(clock.observe(160, 150_000, 160, 16000, 1));
    assert!(!clock.observe(321, 250_000, 160, 16000, 0));
    assert!(!clock.observe(481, 450_000, 160, 16000, 1));
    assert!(!clock.observe(641, 550_000, 160, 16000, 5));
    assert!(!clock.observe(801, 950_000, 160, 16000, 0));
    assert!(!clock.observe(961, 1_050_000, 160, 16000, 4));
    assert!(!clock.observe(1121, 0, 160, 16000, 0));
}

#[test]
fn unflagged_scheduling_jitter_is_distinguished_from_hfp_stalls() {
    let mut clock = PacketContinuity {
        strict: true,
        ..Default::default()
    };
    assert!(clock.observe(0, 100_000, 160, 16000, 2));
    assert!(clock.observe(160, 260_000, 160, 16000, 2));
    assert!(clock.observe(320, 300_000, 160, 16000, 2));
    assert_eq!(clock.jitter, 2);
    assert!(!clock.observe(480, 460_000, 160, 16000, 1));
    assert!(!clock.observe(640, 1_030_000, 160, 16000, 0));
    let mut drift = PacketContinuity {
        strict: true,
        ..Default::default()
    };
    for i in 0..20 {
        assert!(drift.observe(i * 160, 20_000 + i * 140_000, 160, 16000, 0));
    }
    assert!(!drift.observe(3200, 2_820_000, 160, 16000, 0));
}

#[test]
#[ignore = "read-only check for other microphone owners before device work"]
fn verify_idle_before_trial() -> Result<(), String> {
    let _apt = Apartment::open()?;
    let (id, dev) = probe_device()?;
    check_apps(&id)?;
    let manager: IAudioSessionManager2 =
        unsafe { dev.Activate(CLSCTX_ALL, None) }.map_err(|_| BUSY)?;
    if private_capture(&manager)? {
        return Err(BUSY.into());
    }
    if crate::endpoint::registered(&id) {
        return Err("zhiyin 音效已经安装，跳过试装".into());
    }
    eprintln!("No other recording sessions, no Lilt effect. No audio started.");
    Ok(())
}

// A freshly re-enumerated device can already be ACTIVE while AudioSrv is
// still publishing its format and session manager. Retry only read-only
// queries. A known active third party always aborts the entire attempt.
fn wait_private_manager(id: &str, dev: &IMMDevice) -> Result<IAudioSessionManager2, String> {
    let until = Instant::now() + Duration::from_secs(18);
    let mut last = String::new();
    loop {
        let err = match crate::routing::endpoint_apps(&[id.to_owned()]) {
            Ok(apps) if !apps.connected.is_empty() || !apps.bypass.is_empty() => {
                return Err(BUSY.into())
            }
            Ok(_) => match unsafe { dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) } {
                Ok(manager) => {
                    if private_capture(&manager)? {
                        return Err(BUSY.into());
                    }
                    return Ok(manager);
                }
                Err(e) => format!("会话管理器尚未就绪（{}）", e.code()),
            },
            Err(e) => e,
        };
        if last != err {
            eprintln!("[Y360 warming up] {err}");
            last = err;
        }
        if Instant::now() >= until {
            return Err(last);
        }
        thread::sleep(Duration::from_millis(400));
        if !crate::endpoint::registered(id) || !find_device()?.0.eq_ignore_ascii_case(id) {
            return Err("等待期间录音设备发生变化，未开始测试".into());
        }
    }
}

// A graph inventory helps distinguish discovery from actual data callbacks.
// This function never changes the audio effect state.
fn graph_report(stream: &Prepared, name: &str, expected: GUID) {
    unsafe {
        let manager = match stream.client.GetService::<IAudioEffectsManager>() {
            Ok(m) => m,
            Err(e) => {
                eprintln!("[{name} graph] effects manager unavailable: {}", e.code());
                return;
            }
        };
        let mut effects = std::ptr::null_mut();
        let mut count = 0;
        if let Err(e) = manager.GetAudioEffects(&mut effects, &mut count) {
            eprintln!("[{name} graph] query failed: {}", e.code());
            return;
        }
        let mut lilt = None;
        if !effects.is_null() && count <= 4096 {
            for item in std::slice::from_raw_parts(effects, count as usize) {
                if item.id == expected {
                    lilt = Some(item.state == AUDIO_EFFECT_STATE_ON);
                }
            }
        }
        CoTaskMemFree(Some(effects.cast()));
        eprintln!(
            "[{name} graph] {count} effects, Lilt active={lilt:?}, {} Hz, {} channels",
            stream.fmt.rate, stream.fmt.channels
        );
    }
}

#[test]
#[ignore = "explicit live Star Y360 MFX test; no speakers and no saved audio"]
fn verify_installed_capture() -> Result<(), String> {
    if std::env::var("LILT_Y360_LIVE_CHECK").as_deref() != Ok("1") {
        return Err("set LILT_Y360_LIVE_CHECK=1 to opt in".into());
    }
    let _apt = Apartment::open()?;
    let (id, dev) = probe_device()?;
    if !crate::endpoint::registered(&id) {
        return Err("当前 Star Y360 未注册 zhiyin 录音音效，未启动测试".into());
    }
    let manager = wait_private_manager(&id, &dev)?;
    let kind = if std::env::var("LILT_Y360_LIVE_COMMUNICATIONS").as_deref() == Ok("1") {
        StreamKind::CommunicationsProbe
    } else {
        StreamKind::Anchor
    };
    eprintln!("[Y360 WASAPI] requested {}", kind.label());
    let stream =
        prepare(&id, kind).map_err(|e| format!("[Y360 prepare / {}] {e}", kind.label()))?;
    graph_report(
        &stream,
        "Y360",
        GUID::from_u128(0xdc3b55cb_b040_45e3_8707_2bc829d7b1f4),
    );
    check_apps(&id)?;
    if private_capture(&manager)? {
        return Err(BUSY.into());
    }
    unsafe { stream.client.Start() }
        .map_err(|e| format!("[Y360 Start / {}] {OFFLINE} ({})", kind.label(), e.code()))?;
    let _running = Active(&stream.client);
    // Controller drops before Active on every exit, clearing the shared
    // marker and removing mute before stopping this test's capture stream.
    let until = Instant::now() + Duration::from_secs(3);
    let mut last_missing = None;
    let ctl = loop {
        if Instant::now() >= until {
            return Err(match last_missing {
                Some(e) => format!("{}（已等待 3 秒，未发送测试音）", section_error(&e)),
                None => {
                    "[Y360 WASAPI] 3 秒内未检测到本进程的活动录音会话，未连接共享区或发送测试音"
                        .into()
                }
            });
        }
        if private_capture(&manager)? {
            match Controller::device(&id) {
                Ok(c) => break c,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => last_missing = Some(e),
                Err(e) => return Err(section_error(&e)),
            }
        }
        probe_packets(&stream, &mut ProbeMeter::Discard)?;
        thread::sleep(Duration::from_millis(5));
    };
    let mut probe = Probe {
        id: &id,
        manager: &manager,
        stream: &stream,
        ctl,
        checked: Instant::now(),
        cancelled: None,
        target_only: false,
        continuity: None,
        replenish: None,
    };
    eprintln!(
        "[Y360 IPC] controller connected, isolated {}, {} Hz, {} channels, {} buffer frames.",
        kind.label(),
        stream.fmt.rate,
        stream.fmt.channels,
        stream.size
    );
    let start = probe.ctl.callbacks();
    let overruns = probe.ctl.overruns();
    let result = probe.verify();
    if let Err(error) = result {
        let report = format!(
            "[Y360 {}] {error} (callbacks={}, modes={:#x}, heldModes={:#x}, overruns={})",
            kind.label(),
            probe.ctl.callbacks().wrapping_sub(start),
            probe.ctl.mode_mask(),
            probe.ctl.held_modes(),
            probe.ctl.overruns().wrapping_sub(overruns),
        );
        probe.ctl.off();
        return Err(report);
    }
    Ok(())
}
