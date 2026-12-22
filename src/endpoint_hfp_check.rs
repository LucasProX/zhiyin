// Opt-in, device-specific tests. Only the helper opens a simulated game stream.
// The controller follows the existing APO mapping and never enables mic return.
// No render endpoint, microphone recording, file writer or network is involved.
fn halo_trial_id() -> Result<String, String> {
    let id = std::env::var("LILT_HFP_TARGET").map_err(|_| "Missing exact Halo capture ID")?;
    if endpoint_guid(&id).is_none() {
        return Err("Invalid Halo capture ID".into());
    }
    Ok(id)
}
fn halo_manager(dev: &IMMDevice) -> Result<IAudioSessionManager2, String> {
    let m: IAudioSessionManager2 = unsafe { dev.Activate(CLSCTX_ALL, None) }.map_err(|_| BUSY)?;
    if private_capture(&m)? {
        return Err(BUSY.into());
    }
    Ok(m)
}

#[test]
#[ignore = "read-only exact Halo input, no audio stream"]
fn verify_halo_idle() -> Result<(), String> {
    let _apt = Apartment::open()?;
    let id = halo_trial_id()?;
    let dev = crate::endpoint::devices::trial_halo(&id, false)?;
    let _manager = halo_manager(&dev)?;
    if default_ids().map_err(|e| e.to_string())?.len() != 6 {
        return Err("Default audio roles unavailable".into());
    }
    eprintln!(
        "PASS Halo HFP native proxy, capture idle, six default roles present. No stream opened."
    );
    Ok(())
}

fn check_halo_mode(
    id: &str,
    dev: &IMMDevice,
    kind: StreamKind,
    speech: Option<&[f32]>,
) -> Result<(), String> {
    let manager = halo_manager(dev)?;
    // Extra queue capacity for a diagnostic client that also checks session
    // ownership on every packet. The shipping passive bridge opens no stream.
    let stream = prepare_with_buffer(dev, kind, 1_000_000)?;
    graph_report(
        &stream,
        "Halo",
        GUID::from_u128(0x745aed33_0088_4a9e_ac43_521a4eb9b751),
    );
    let rate = stream.fmt.rate;
    eprintln!(
        "Halo {} client at {} Hz / {} ch, buffer {} frames",
        kind.label(),
        rate,
        stream.fmt.channels,
        stream.size
    );
    unsafe { stream.client.Start() }.map_err(|e| format!("Halo HFP client start: {}", e.code()))?;
    let _stop = Active(&stream.client);
    let start = Instant::now();
    let mut last = String::new();
    let ctl = loop {
        if start.elapsed() >= Duration::from_secs(4) {
            return Err(format!(
                "HFP graph has no active Lilt callbacks ({last}). No audio injected."
            ));
        }
        if private_capture(&manager)? {
            match Controller::follow_universal(id) {
                Ok(Some(c)) => break c,
                Ok(None) => last = "map present, waiting for frames".into(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => last = "map absent".into(),
                Err(e) => return Err(format!("HFP controller: {e}")),
            }
        }
        probe_packets(&stream, &mut ProbeMeter::Discard)?;
        thread::sleep(Duration::from_millis(4));
    };
    let mut probe = Probe {
        id,
        manager: &manager,
        stream: &stream,
        ctl,
        checked: Instant::now(),
        cancelled: None,
        target_only: true,
        continuity: Some(PacketContinuity::default()),
        replenish: None,
    };
    eprintln!(
        "HFP {} live after {:?}, mask {:#x}",
        kind.label(),
        start.elapsed(),
        probe.ctl.mode_mask()
    );
    // HFP may renegotiate its clock on the first packets of a call. Require
    // at least 450 ms of continuous packets BEFORE any marker is submitted.
    // Every lost frame or unreliable discontinuity during measurement fails.
    let mut warm = ProbeMeter::Stabilizing(HaloTiming::default());
    let settling = Instant::now();
    loop {
        probe.poll(&mut warm)?;
        if let ProbeMeter::Stabilizing(ref stats) = warm {
            if stats.consecutive >= rate * 45 / 100 {
                eprintln!(
                    "HFP ready after {:?}, {} discontinuities before measurement",
                    settling.elapsed(),
                    stats.gaps
                );
                break;
            }
        }
        if settling.elapsed() > Duration::from_secs(3) {
            let ProbeMeter::Stabilizing(stats) = warm else {
                unreachable!()
            };
            return Err(format!(
                "Bluetooth clock did not settle; no markers sent ({stats:?}; callbacks={})",
                probe.ctl.callbacks()
            ));
        }
    }
    let audit = probe.continuity.as_mut().unwrap();
    audit.strict = true;
    audit.frames = 0;
    let warm_flags = audit.warnings;
    if let Some(reference_pcm) = speech {
        if !rate.is_multiple_of(200) {
            return Err("Test needs integral five millisecond blocks".into());
        }
        // Correlate three independent portions of a known phrase without
        // retaining mic audio. Input may be HFP narrowband or wideband.
        let expected = expected_energy(reference_pcm);
        let mut score = PhraseScore::new(expected.clone());
        score.set_rate(rate);
        let mut meter = ProbeMeter::Phrase(score);
        let before = probe.ctl.overruns();
        probe.send(reference_pcm.to_vec())?;
        let deadline = Instant::now() + Duration::from_millis(expected.len() as u64 * 5 + 310);
        while Instant::now() < deadline {
            probe.poll(&mut meter)?;
        }
        if before != probe.ctl.overruns() {
            return Err("HFP playback overrun".into());
        }
        let ProbeMeter::Phrase(score) = meter else {
            unreachable!()
        };
        let (lag, scores) = score.best();
        eprintln!(
            "Halo HFP English phrase delay {lag}ms, three-part energy correlation {scores:.3?}"
        );
        if scores.iter().any(|s| !s.is_finite() || *s < 0.80) {
            return Err("HFP English check failed".into());
        }
        probe.ctl.off();
    } else {
        probe.verify()?;
    }
    let audit = probe.continuity.as_ref().unwrap();
    eprintln!(
        "Halo audited {} frames; {} transport warnings during measurement, no missing positions",
        audit.frames,
        audit.warnings - warm_flags
    );
    drop(probe);
    drop(_stop);
    drop(stream);
    let until = Instant::now() + Duration::from_secs(3);
    while private_capture(&manager)? {
        if Instant::now() > until {
            return Err("Halo capture was not released".into());
        }
        thread::sleep(Duration::from_millis(30));
    }
    Ok(())
}

fn check_halo_passive(id: &str, dev: &IMMDevice) -> Result<(), String> {
    let manager = halo_manager(dev)?;
    let bridge = crate::endpoint::EndpointBridge::passive_trial(id)?;
    let wait = |live: bool, stream: Option<&Prepared>| -> Result<(), String> {
        let start = Instant::now();
        loop {
            while let Some(event) = bridge.poll() {
                if let crate::bridge::Event::Error(e) = event {
                    return Err(e);
                }
            }
            if bridge.held() || bridge.is_playing() {
                return Err("Unexpected hotkey or audio on a standby bridge".into());
            }
            if let Some(c) = stream {
                probe_packets(c, &mut ProbeMeter::Discard)?;
            }
            let session = private_capture(&manager)?;
            let inputs = bridge.ids();
            let ready = if live {
                session && inputs.len() == 1 && inputs[0].eq_ignore_ascii_case(id)
            } else {
                !session && inputs.is_empty()
            };
            if ready && start.elapsed() >= Duration::from_millis(125) {
                eprintln!(
                    "Halo passive live={live}, observed after {:?}",
                    start.elapsed()
                );
                return Ok(());
            }
            if start.elapsed() >= Duration::from_secs(5) {
                return Err(format!(
                    "Passive state timeout live={live}, active={}, session={session}",
                    inputs.len()
                ));
            }
            thread::sleep(Duration::from_millis(5));
        }
    };
    wait(false, None)?;
    {
        let stream = prepare_device(dev, StreamKind::CommunicationsProbe)?;
        unsafe { stream.client.Start() }
            .map_err(|e| format!("HFP passive client: {}", e.code()))?;
        let _stop = Active(&stream.client);
        wait(true, Some(&stream))?;
    }
    wait(false, None)?;
    drop(bridge);
    let _ = halo_manager(dev)?;
    Ok(())
}

#[test]
#[ignore = "explicitly authorized Halo HFP tone/translated speech verification, no mic recording"]
fn verify_halo_capture() -> Result<(), String> {
    let _apt = Apartment::open()?;
    let id = halo_trial_id()?;
    let stage = std::env::var("LILT_HFP_CHECK").map_err(|_| "No HFP test stage")?;
    let dev = crate::endpoint::devices::trial_halo(&id, true)?;
    let before = default_ids().map_err(|e| e.to_string())?;
    if before.len() != 6 {
        return Err("Missing Windows role".into());
    }
    let _ = halo_manager(&dev)?;
    match stage.as_str() {
        "passive" => check_halo_passive(&id, &dev)?,
        "tones" => check_halo_mode(&id, &dev, StreamKind::Anchor, None)?,
        "calls" => check_halo_mode(&id, &dev, StreamKind::CommunicationsProbe, None)?,
        "phrase" => {
            let en = crate::speech::translate(&crate::audio::demo()?)?;
            if !en.to_lowercase().contains("left") {
                return Err("Unexpected demo output".into());
            }
            let (pcm, hz) = crate::voice::synthesize(&en)?;
            let pcm = crate::audio::resample(&pcm, hz, 48000);
            eprintln!("Translated local demo: {en}");
            check_halo_mode(&id, &dev, StreamKind::CommunicationsProbe, Some(&pcm))?;
        }
        _ => return Err("Unknown HFP verification stage".into()),
    }
    if before != default_ids().map_err(|e| e.to_string())? {
        return Err("A default role changed".into());
    }
    let _ = crate::endpoint::devices::trial_halo(&id, true)?;
    eprintln!("PASS Halo {stage}, native proxy intact, stream released, six defaults unchanged.");
    Ok(())
}

#[test]
#[ignore = "short opt-in Halo transport timing only, discard all packet payloads"]
fn verify_halo_transport() -> Result<(), String> {
    let _apt = Apartment::open()?;
    let id = halo_trial_id()?;
    let bound = std::env::var("LILT_HFP_BOUND").as_deref() == Ok("1");
    let dev = crate::endpoint::devices::trial_halo(&id, bound)?;
    let before = default_ids().map_err(|e| e.to_string())?;
    let kind = match std::env::var("LILT_HFP_CHECK").as_deref() {
        Ok("clock-default") => StreamKind::Anchor,
        Ok("clock-communications") => StreamKind::CommunicationsProbe,
        _ => return Err("Specify the HFP clock test".into()),
    };
    let manager = halo_manager(&dev)?;
    let capacity = if std::env::var("LILT_HFP_QUEUE").as_deref() == Ok("100") {
        1_000_000
    } else {
        0
    };
    {
        let stream = prepare_with_buffer(&dev, kind, capacity)?;
        graph_report(
            &stream,
            "Halo baseline",
            GUID::from_u128(0x745aed33_0088_4a9e_ac43_521a4eb9b751),
        );
        unsafe { stream.client.Start() }.map_err(|e| format!("HFP baseline: {}", e.code()))?;
        let _stop = Active(&stream.client);
        let start = Instant::now();
        let mut meter = ProbeMeter::Stabilizing(HaloTiming::default());
        while start.elapsed() < Duration::from_millis(700) {
            unsafe {
                let _ = WaitForSingleObject(stream.signal.0, 5);
            }
            if !private_capture(&manager)? {
                return Err(BUSY.into());
            }
            probe_packets(&stream, &mut meter)?;
        }
        let ProbeMeter::Stabilizing(stats) = meter else {
            unreachable!()
        };
        eprintln!("HFP initial continuity: {stats:?}");
        let mut expected = None;
        let mut total = 0u64;
        let mut flags_histogram = [0usize; 8];
        let mut position_changes = 0;
        let mut longest = 0;
        let mut continuous = 0;
        let mut deltas = std::collections::BTreeMap::<i64, u32>::new();
        let mut gap_intervals = std::collections::BTreeMap::<u64, u32>::new();
        let mut gap_at = 0;
        while start.elapsed() < Duration::from_millis(2200) {
            unsafe {
                let _ = WaitForSingleObject(stream.signal.0, 7);
            }
            if !private_capture(&manager)? && start.elapsed() > Duration::from_millis(350) {
                return Err(BUSY.into());
            }
            while unsafe { stream.input.GetNextPacketSize() }.map_err(|_| OFFLINE)? != 0 {
                let (mut n, mut f, mut pos, mut stamp) = (0, 0, 0, 0);
                let mut opaque = std::ptr::null_mut();
                unsafe {
                    stream.input.GetBuffer(
                        &mut opaque,
                        &mut n,
                        &mut f,
                        Some(&mut pos),
                        Some(&mut stamp),
                    )
                }
                .map_err(|_| OFFLINE)?;
                if n == 0 {
                    break;
                }
                unsafe { stream.input.ReleaseBuffer(n) }.map_err(|_| OFFLINE)?;
                flags_histogram[(f & 7) as usize] += 1;
                if let Some(prev) = expected {
                    if pos != prev {
                        position_changes += 1;
                        *deltas.entry(pos as i64 - prev as i64).or_default() += 1;
                    }
                }
                if f & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0 {
                    *gap_intervals.entry(total - gap_at).or_default() += 1;
                    gap_at = total;
                    continuous = 0;
                } else {
                    continuous += n;
                    longest = longest.max(continuous);
                }
                total += u64::from(n);
                expected = Some(pos + u64::from(n));
            }
        }
        eprintln!("HFP {} queue={} rate={} frames={total}, flags={flags_histogram:?}, longest unflagged={longest}, position changes={position_changes} {deltas:?}, flagged intervals={gap_intervals:?}",kind.label(),stream.size,stream.fmt.rate);
        if total < u64::from(stream.fmt.rate) {
            return Err("Too few packets".into());
        }
    }
    if default_ids().map_err(|e| e.to_string())? != before {
        return Err("Defaults changed".into());
    }
    Ok(())
}

// The regular desktop program must own the controller. This independent
// process acts only as a short-lived recording client. It inspects activity
// counters, never claims a controller and never reads packet payloads.
#[test]
#[ignore = "opt-in Halo communications stream, running Lilt required, discard buffers"]
fn verify_running_halo_follow() -> Result<(), String> {
    if std::env::var("LILT_HFP_CHECK").as_deref() != Ok("running") {
        return Err("Explicit running-app check required".into());
    }
    let _apt = Apartment::open()?;
    let id = halo_trial_id()?;
    let dev = crate::endpoint::devices::trial_halo(&id, true)?;
    let manager = halo_manager(&dev)?;
    let before = default_ids().map_err(|e| e.to_string())?;
    if before.len() != 6 {
        return Err("Missing default role".into());
    }
    let observe = || match Controller::observe_universal(&id) {
        Ok(activity) => Ok(activity),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Default::default()),
        Err(e) => Err(format!("Cannot inspect Halo liveness: {e}")),
    };
    let idle = observe()?;
    if idle.connected || idle.callbacks {
        return Err("Halo already in use, skipped".into());
    }
    {
        let stream = prepare_with_buffer(&dev, StreamKind::CommunicationsProbe, 1_000_000)?;
        if private_capture(&manager)? {
            return Err(BUSY.into());
        }
        unsafe { stream.client.Start() }.map_err(|e| format!("HFP client: {}", e.code()))?;
        let _stop = Active(&stream.client);
        let start = Instant::now();
        let mut stable = None;
        let mut audit = PacketContinuity::default();
        loop {
            probe_packets_checked(&stream, &mut ProbeMeter::Discard, Some(&mut audit))?;
            let session = private_capture(&manager)?;
            let a = observe()?;
            let attached = session && a.connected && a.callbacks && a.passthrough && a.readers != 0;
            if let Some((since, initial)) = stable {
                if !attached || a != initial {
                    return Err(format!("Unstable desktop attachment: {initial:?} -> {a:?}"));
                }
                if start.elapsed() - since >= Duration::from_millis(1400) {
                    if audit.frames < u64::from(stream.fmt.rate) {
                        return Err("Too few capture packets".into());
                    }
                    eprintln!("Desktop attached after {since:?} from client Start, stable for 1.4 s, {} frames discarded, {} reader(s), no gate changes", audit.frames, a.readers);
                    break;
                }
            } else if attached {
                stable = Some((start.elapsed(), a));
            }
            if start.elapsed() >= Duration::from_secs(5) {
                return Err(format!("Desktop did not follow Halo: {a:?}"));
            }
            thread::sleep(Duration::from_millis(6));
        }
    }
    let end = Instant::now();
    loop {
        let a = observe()?;
        if !private_capture(&manager)? && !a.connected && !a.callbacks {
            eprintln!("Passive again after {:?} from client close", end.elapsed());
            break;
        }
        if end.elapsed() >= Duration::from_secs(3) {
            return Err(format!("Desktop did not release the idle device: {a:?}"));
        }
        thread::sleep(Duration::from_millis(12));
    }
    if before != default_ids().map_err(|e| e.to_string())? {
        return Err("A default audio role changed".into());
    }
    let _ = crate::endpoint::devices::trial_halo(&id, true)?;
    let _ = halo_manager(&dev)?;
    eprintln!("PASS desktop followed independently, native proxy intact, six defaults unchanged.");
    Ok(())
}
