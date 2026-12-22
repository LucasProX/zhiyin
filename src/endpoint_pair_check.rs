// Opt-in two-process check. The recorder runs in the parent, the *normal*
// passive bridge and its silent render worker run in the child. The only
// PCM sent through the pipe is a fixed synthesized test sentence.
use std::io::{BufRead, Read, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};

fn exact_pair() -> Result<(String, String), String> {
    let id = std::env::var("LILT_PAIR_TRIAL_INPUT").map_err(|_| "Missing trial capture")?;
    let render = std::env::var("LILT_PAIR_TRIAL_OUTPUT").map_err(|_| "Missing HFP render")?;
    let pair = Pair::read().ok_or("No approved local preference")?;
    if !pair
        .output_for(&id)
        .is_some_and(|v| v.eq_ignore_ascii_case(&render))
    {
        return Err("Pair changed".into());
    }
    let dev = crate::endpoint::devices::bound_headset(&id)?;
    crate::endpoint::devices::paired_headset_render(&dev, &render)?;
    Ok((id, render))
}

// This check only keeps an absolute peak and frame count. It never enables
// the microphone return ring, sends a test tone or invokes speech recognition.
#[test]
#[ignore = "only with permission for the exact paired microphone's signal level"]
fn paired_signal_present() -> Result<(), String> {
    if std::env::var("LILT_PAIR_LEVEL_ONLY").as_deref() != Ok("1") {
        return Err("Signal check not requested".into());
    }
    let _apt = Apartment::open()?;
    let (id, render) = exact_pair()?;
    let roles = default_ids().map_err(|_| BUSY)?;
    if roles
        .iter()
        .any(|v| v.eq_ignore_ascii_case(&id) || v.eq_ignore_ascii_case(&render))
    {
        return Err("Pair is a default device".into());
    }
    idle()?;
    let input = crate::endpoint::devices::bound_headset(&id)?;
    if crate::endpoint::devices::muted(&id) != Some(false) {
        return Err("Microphone muted or gain unreadable".into());
    }
    let output = SilentOutput::open_exclusive_test(&input, &render)?;
    let sessions: IAudioSessionManager2 =
        unsafe { input.Activate(CLSCTX_ALL, None) }.map_err(|_| BUSY)?;
    let stream = prepare_with_buffer(&input, StreamKind::CommunicationsProbe, 1_000_000)?;
    idle()?;
    unsafe { stream.client.Start() }.map_err(|e| e.to_string())?;
    let stop = Active(&stream.client);
    let start = Instant::now();
    let mut previous = start;
    let mut received = 0;
    let mut with_signal = 0;
    let mut measured = ProbeMeter::Quiet {
        frames: 0,
        peak: 0.0,
    };
    let mut clock = PacketContinuity::default();
    while start.elapsed() < Duration::from_secs(6) {
        output.poll()?;
        let _ = unsafe { WaitForSingleObject(stream.signal.0, 5) };
        if !private_capture(&sessions)? {
            return Err(BUSY.into());
        }
        if previous.elapsed() > Duration::from_millis(60) {
            check_apps(&id)?;
            if default_ids().map_err(|_| BUSY)? != roles {
                return Err("Roles changed".into());
            }
            for (dev, other) in crate::routing::capture_devices().map_err(|_| BUSY)? {
                if other.eq_ignore_ascii_case(&id) {
                    continue;
                }
                let m: IAudioSessionManager2 =
                    unsafe { dev.Activate(CLSCTX_ALL, None) }.map_err(|_| BUSY)?;
                if private_capture(&m)? {
                    return Err(BUSY.into());
                }
            }
            previous = Instant::now();
        }
        // Ignore start-up transients. Allow the initial clock to negotiate.
        if start.elapsed() < Duration::from_millis(650) {
            probe_packets_checked(&stream, &mut ProbeMeter::Discard, Some(&mut clock))?;
            continue;
        }
        clock.strict = true;
        probe_packets_checked(&stream, &mut measured, Some(&mut clock))?;
        if let ProbeMeter::Quiet { frames, peak } = &mut measured {
            if *frames >= stream.fmt.rate / 10 {
                received += 1;
                if *peak > 0.0001 {
                    with_signal += 1;
                }
                *frames = 0;
                *peak = 0.;
            }
        }
        if received >= 18 && with_signal >= 5 {
            break;
        }
    }
    drop(stop);
    drop(stream);
    output.finish()?;
    idle()?;
    eprintln!("Input level check: nonzero signal in {with_signal}/{received} windows. No storage or transcription.");
    if default_ids().map_err(|_| BUSY)? != roles
        || crate::endpoint::devices::muted(&id) != Some(false)
    {
        return Err("Role or level changed".into());
    }
    if with_signal < 3 {
        return Err("No sustained nonzero input".into());
    }
    Ok(())
}

#[test]
#[ignore = "internal child, explicit two-process AirPods check only"]
fn passive_bridge_child() -> Result<(), String> {
    if std::env::var("LILT_PAIR_CHILD").as_deref() != Ok("synthetic-only") {
        return Err("No test controller".into());
    }
    let _apt = Apartment::open()?;
    let (id, _) = exact_pair()?;
    let mut source = std::io::stdin().lock();
    let read = |_| "Synthetic test pipe closed";
    let mut size = [0; 4];
    source.read_exact(&mut size).map_err(read)?;
    let n = u32::from_le_bytes(size) as usize;
    if !(24000..=480000).contains(&n) {
        return Err("Invalid sample count".into());
    }
    let mut bytes = vec![0; n * 4];
    source.read_exact(&mut bytes).map_err(read)?;
    let pcm: Vec<_> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|a| f32::from_le_bytes(*a))
        .collect();
    if pcm.iter().any(|v| !v.is_finite() || v.abs() > 1.1) {
        return Err(BAD_FORMAT.into());
    }
    let bridge = crate::endpoint::EndpointBridge::passive_trial(&id)?;
    if bridge.held()
        || bridge.is_playing()
        || !bridge.ids().is_empty()
        || bridge.phone_output() != 0
    {
        return Err("Expected standby before opening a recorder".into());
    }
    eprintln!("pair-child-ready");
    loop {
        let mut cmd = [0];
        source.read_exact(&mut cmd).map_err(read)?;
        while let Some(event) = bridge.poll() {
            match event {
                crate::bridge::Event::Error(e) | crate::bridge::Event::Rejected(e) => {
                    return Err(e)
                }
                crate::bridge::Event::Pressed | crate::bridge::Event::Released(_) => {
                    return Err("Unexpected microphone return".into())
                }
                _ => {}
            }
        }
        match cmd[0] {
            b'm' => bridge.synthetic_only(None)?,
            b'v' => bridge.synthetic_only(Some(pcm.clone()))?,
            b'q' => break,
            _ => return Err("Invalid local test command".into()),
        }
    }
    drop(bridge);
    Ok(())
}

struct PassiveApp(Child);
impl PassiveApp {
    fn send(&mut self, value: u8) -> Result<(), String> {
        self.0
            .stdin
            .as_mut()
            .ok_or("No child input")?
            .write_all(&[value])
            .map_err(|e| e.to_string())
    }
    fn launch(pcm: &[f32]) -> Result<Self, String> {
        let mut cmd = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
        cmd.env("LILT_PAIR_CHILD", "synthetic-only")
            .args([
                "--exact",
                "endpoint_raw::audit::checks::passive_bridge_child",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut app = Self(cmd.spawn().map_err(|e| e.to_string())?);
        let out = app.0.stdin.as_mut().ok_or("Child input unavailable")?;
        out.write_all(&(pcm.len() as u32).to_le_bytes())
            .map_err(|e| e.to_string())?;
        let bytes: Vec<u8> = pcm.iter().flat_map(|v| v.to_le_bytes()).collect();
        out.write_all(&bytes).map_err(|e| e.to_string())?;
        let err = app.0.stderr.take().ok_or("Child diagnostics unavailable")?;
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            for line in std::io::BufReader::new(err).lines().map_while(Result::ok) {
                if line.contains("pair-child-ready") {
                    let _ = tx.send(());
                } else {
                    eprintln!("Passive child: {line}");
                }
            }
        });
        rx.recv_timeout(Duration::from_secs(8))
            .map_err(|_| "Passive client did not start")?;
        Ok(app)
    }
    fn stop(&mut self) -> Result<(), String> {
        self.send(b'q')?;
        self.0.stdin.take();
        if !self.0.wait().map_err(|e| e.to_string())?.success() {
            return Err("Passive Lilt instance failed".into());
        }
        Ok(())
    }
}
impl Drop for PassiveApp {
    fn drop(&mut self) {
        self.0.stdin.take();
        let _ = self.0.wait();
    }
}

fn paired_writer(manager: &IAudioSessionManager2, child: u32) -> Result<bool, String> {
    let mut found = false;
    unsafe {
        let sessions = manager.GetSessionEnumerator().map_err(|_| BUSY)?;
        for i in 0..sessions.GetCount().map_err(|_| BUSY)? {
            let s = sessions.GetSession(i).map_err(|_| BUSY)?;
            if s.GetState().map_err(|_| BUSY)? != AudioSessionStateActive {
                continue;
            }
            let c: IAudioSessionControl2 = s.cast().map_err(|_| BUSY)?;
            let mut pid = 0;
            if (c.vtable().GetProcessId)(c.as_raw(), &mut pid).0 != 0 || pid != child || found {
                return Err("Unexpected playback owner".into());
            }
            found = true;
        }
    }
    Ok(found)
}

#[test]
#[ignore = "requires explicit permission for real paired passive capture, silent output and synthetic readback"]
fn verify_paired_passive_app() -> Result<(), String> {
    let _apt = Apartment::open()?;
    let (id, render) = exact_pair()?;
    let roles = default_ids().map_err(|_| BUSY)?;
    if roles
        .iter()
        .any(|v| v.eq_ignore_ascii_case(&id) || v.eq_ignore_ascii_case(&render))
    {
        return Err("Expected non-default test pair".into());
    }
    idle()?;
    let (pcm, _) = synthesized(&AtomicBool::new(false), false)?;
    let input = crate::endpoint::devices::bound_headset(&id)?;
    let output = crate::endpoint::devices::paired_headset_render(&input, &render)?;
    let readers: IAudioSessionManager2 =
        unsafe { input.Activate(CLSCTX_ALL, None) }.map_err(|_| BUSY)?;
    let writers: IAudioSessionManager2 =
        unsafe { output.Activate(CLSCTX_ALL, None) }.map_err(|_| BUSY)?;
    if private_capture(&readers)? || private_capture(&writers)? {
        return Err(BUSY.into());
    }
    let mut app = PassiveApp::launch(&pcm)?;
    let pid = app.0.id();
    for (idx, kind) in [StreamKind::Anchor, StreamKind::CommunicationsProbe]
        .into_iter()
        .enumerate()
    {
        idle()?;
        if paired_writer(&writers, pid)? {
            return Err("Standby opened an output".into());
        }
        let stream = prepare_with_buffer(&input, kind, 1_000_000)?;
        let rate = stream.fmt.rate;
        idle()?;
        unsafe { stream.client.Start() }.map_err(|e| e.to_string())?;
        let stop = Active(&stream.client);
        let started = Instant::now();
        let mut checked = Instant::now();
        let mut clock = PacketContinuity::default();
        let mut poll = |meter: &mut ProbeMeter,
                        clock: &mut PacketContinuity,
                        check_silent: bool|
         -> Result<(), String> {
            let _ = unsafe { WaitForSingleObject(stream.signal.0, 5) };
            if checked.elapsed() >= Duration::from_millis(60) {
                check_apps(&id)?;
                if default_ids().map_err(|_| BUSY)? != roles {
                    return Err("Default audio roles changed".into());
                }
                for (d, other) in crate::routing::capture_devices().map_err(|_| BUSY)? {
                    if other.eq_ignore_ascii_case(&id) {
                        continue;
                    }
                    let m: IAudioSessionManager2 =
                        unsafe { d.Activate(CLSCTX_ALL, None) }.map_err(|_| BUSY)?;
                    if private_capture(&m)? {
                        return Err(BUSY.into());
                    }
                }
                if check_silent && !paired_writer(&writers, pid)? {
                    return Err("Silent output stopped early".into());
                }
                checked = Instant::now();
            }
            if !private_capture(&readers)? {
                return Err(BUSY.into());
            }
            probe_packets_checked(&stream, meter, Some(clock))
        };
        while !paired_writer(&writers, pid)? {
            if started.elapsed() > Duration::from_secs(3) {
                return Err("No automatic HFP output after capture began".into());
            }
            poll(&mut ProbeMeter::Discard, &mut clock, false)?;
        }
        let attached = started.elapsed().as_millis();
        let settle = Instant::now();
        while settle.elapsed() < Duration::from_millis(650) {
            poll(&mut ProbeMeter::Discard, &mut clock, true)?;
        }
        let measure = Instant::now();
        let initial = clock.frames;
        let warnings = clock.warnings;
        let jitter = clock.jitter;
        clock.strict = true;
        while measure.elapsed() < Duration::from_millis(6500) {
            poll(&mut ProbeMeter::Discard, &mut clock, true)?;
        }
        check_apps(&id)?;
        app.send(b'm')?;
        let begin = Instant::now();
        while begin.elapsed() < Duration::from_millis(105) {
            poll(&mut ProbeMeter::Discard, &mut clock, true)?;
        }
        let mut quiet = ProbeMeter::Quiet {
            frames: 0,
            peak: 0.,
        };
        while begin.elapsed() < Duration::from_millis(260) {
            poll(&mut quiet, &mut clock, true)?;
        }
        if !matches!(quiet,ProbeMeter::Quiet{frames,peak} if frames>=rate/10 && peak<=0.0001) {
            return Err("Mute check failed".into());
        }
        check_apps(&id)?;
        let mut score = PhraseScore::new(expected_energy(&pcm));
        score.set_rate(rate);
        let mut meter = ProbeMeter::Phrase(score);
        app.send(b'v')?;
        let until = Instant::now() + Duration::from_millis(pcm.len() as u64 / 48 + 380);
        while Instant::now() < until {
            poll(&mut meter, &mut clock, true)?;
        }
        let ProbeMeter::Phrase(score) = meter else {
            unreachable!()
        };
        let (delay, scores) = score.best();
        let elapsed = measure.elapsed().as_millis() as u64;
        let frames = clock.frames - initial;
        eprintln!(
            "{} packets with unflagged scheduling jitter",
            clock.jitter - jitter
        );
        eprintln!("{}: attached in {attached} ms, {frames} frames / {elapsed} ms, {} timing warnings, synthetic lag {delay} ms, correlations {scores:.5?}",kind.label(),clock.warnings-warnings);
        if !accepted(&scores) || !realtime_coverage(frames, rate, elapsed) {
            return Err("Incomplete real-time delivery".into());
        }
        let releasing = Instant::now();
        if idx == 1 {
            app.stop()?;
            if !private_capture(&readers)? {
                return Err("Stopping Lilt stopped the client".into());
            }
            if paired_writer(&writers, pid)? {
                return Err("Lilt kept playback open after shutdown".into());
            }
            // The outside client must actually keep receiving native frames
            // after disabling Lilt, not just have an active session object.
            let mut native = PacketContinuity::default();
            while native.frames < u64::from(rate / 10) {
                if releasing.elapsed() > Duration::from_secs(2) {
                    return Err("No native capture after stop".into());
                }
                poll(&mut ProbeMeter::Discard, &mut native, false)?;
            }
            eprintln!(
                "Native microphone still delivered {} frames after Lilt quit",
                native.frames
            );
        }
        drop(stop);
        drop(stream);
        while paired_writer(&writers, pid)? || private_capture(&readers)? {
            if releasing.elapsed() > Duration::from_secs(3) {
                return Err("Client or output not released".into());
            }
            thread::sleep(Duration::from_millis(12));
        }
        eprintln!(
            "Stream released after {} ms, switch-off during capture={}",
            releasing.elapsed().as_millis(),
            idx == 1
        );
        thread::sleep(Duration::from_millis(460));
        idle()?;
        if paired_writer(&writers, pid)? || default_ids().map_err(|_| BUSY)? != roles {
            return Err("Standby or role check failed".into());
        }
    }
    Ok(())
}
