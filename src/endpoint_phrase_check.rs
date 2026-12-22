#[test]
fn phrase_check_requires_all_three_intervals_and_a_shared_delay() {
    let pcm: Vec<_> = (0..BLOCK * 160)
        .map(|i| ((i / BLOCK * 37 % 73) as f32 / 80.) - 0.4)
        .collect();
    let mut good = PhraseScore::new(expected_energy(&pcm));
    let mut partial = PhraseScore::new(expected_energy(&pcm));
    for _ in 0..BLOCK * 9 {
        good.sample(0.);
        partial.sample(0.);
    }
    for (i, &x) in pcm.iter().enumerate() {
        good.sample(0.7 * x);
        partial.sample(if i < pcm.len() / 2 { x } else { 0. });
    }
    assert_eq!(good.best().0, 45);
    assert!(good.best().1.iter().all(|&s| s > 0.999));
    assert_eq!(partial.best().1, [0.; 3]);
}

#[test]
#[ignore = "opt-in, two ordinary WASAPI consumers, in-memory synthesized speech only"]
fn verify_live_translated_sentence() -> Result<(), String> {
    if std::env::var("LILT_Y360_LIVE_PHRASE").as_deref() != Ok("1") {
        return Err("Live test disabled".into());
    }
    let _apt = Apartment::open()?;
    let (id, dev) = probe_device()?;
    if !crate::endpoint::registered(&id) {
        return Err("Missing registered effect".into());
    }
    let manager = wait_private_manager(&id, &dev)?;
    let demo = crate::audio::resample(&crate::audio::demo()?, 16000, 48000);
    let data = fixture_phrase(&demo)?;
    let start = Instant::now();
    let text = crate::speech::translate(&data)?;
    if !["left", "two"]
        .iter()
        .all(|word| text.to_ascii_lowercase().contains(word))
    {
        return Err("Unexpected translation".into());
    }
    let (voice, hz) = crate::voice::synthesize(&text)?;
    let pcm = crate::audio::resample(&voice, hz, 48000);
    eprintln!(
        "[Y360 phrase] local fixture translated and synthesized in {:?}: {text}",
        start.elapsed()
    );
    let reference = expected_energy(&pcm);
    let streams = [
        prepare(&id, StreamKind::Anchor)?,
        prepare(&id, StreamKind::CommunicationsProbe)?,
    ];
    for s in &streams {
        if s.fmt.rate != 48000 {
            return Err(BAD_FORMAT.into());
        }
        graph_report(
            s,
            "Y360",
            GUID::from_u128(0xdc3b55cb_b040_45e3_8707_2bc829d7b1f4),
        );
    }
    check_apps(&id)?;
    if private_capture(&manager)? {
        return Err(BUSY.into());
    }
    // Real RAW client is open concurrently, its capture gate is never pressed.
    // Do not copy or translate a microphone sample from this test.
    let raw = RawCapture::start(&id)?;
    let mut active = Vec::new();
    for s in &streams {
        private_capture(&manager)?;
        unsafe { s.client.Start() }.map_err(|e| e.to_string())?;
        active.push(Active(&s.client));
    }
    let until = Instant::now() + Duration::from_secs(3);
    let mut ctl = loop {
        if Instant::now() > until {
            return Err("No active controller".into());
        }
        if private_capture(&manager)? {
            match Controller::device(&id) {
                Ok(c) => break c,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(section_error(&e)),
            }
        }
        for s in &streams {
            probe_packets(s, &mut ProbeMeter::Discard)?;
        }
        thread::sleep(Duration::from_millis(3));
    };
    let before = ctl.overruns();
    let mut last = Instant::now();
    let mut drain = |c: &mut Controller, meters: &mut [ProbeMeter; 2]| -> Result<(), String> {
        if !private_capture(&manager)? {
            return Err(BUSY.into());
        }
        if last.elapsed() >= Duration::from_millis(55) {
            check_apps(&id)?;
            last = Instant::now();
        }
        if !c.tick() || raw.poll().is_some() {
            return Err("Unexpected controller or RAW state".into());
        }
        for (s, m) in streams.iter().zip(meters) {
            probe_packets(s, m)?;
        }
        thread::sleep(Duration::from_millis(3));
        Ok(())
    };
    let mut discard = [ProbeMeter::Discard, ProbeMeter::Discard];
    let warm = Instant::now();
    while warm.elapsed() < Duration::from_millis(180) {
        drain(&mut ctl, &mut discard)?;
    }
    if ctl.mode_mask() & 3 != 3 || !ctl.hold(true) {
        return Err("Both live modes required".into());
    }
    let held = Instant::now();
    while held.elapsed() < Duration::from_millis(80) {
        drain(&mut ctl, &mut discard)?;
    }
    let mut quiet = std::array::from_fn(|_| ProbeMeter::Quiet {
        frames: 0,
        peak: 0.,
    });
    while held.elapsed() < Duration::from_millis(220) {
        drain(&mut ctl, &mut quiet)?;
    }
    for m in &quiet {
        if !matches!(m,ProbeMeter::Quiet{frames,peak} if *frames>=4800 && *peak<=0.0001) {
            return Err("Concurrent mute failed".into());
        }
    }
    if ctl.held_modes() & 3 != 3 || !ctl.hold(false) {
        return Err("Missing dual acknowledgement".into());
    }
    let mut meters =
        std::array::from_fn(|_| ProbeMeter::Phrase(PhraseScore::new(reference.clone())));
    check_apps(&id)?;
    if !private_capture(&manager)? || !ctl.voice(ctl.ticket(), pcm) {
        return Err(BUSY.into());
    }
    let deadline = Instant::now() + Duration::from_millis((reference.len() * 5 + 300) as u64);
    while Instant::now() < deadline {
        drain(&mut ctl, &mut meters)?;
    }
    if ctl.overruns() != before || ctl.mode_mask() & 3 != 3 || ctl.speaking() {
        return Err("Stream interrupted".into());
    }
    ctl.off();
    for (name, meter) in ["default", "communications"].iter().zip(&meters) {
        let ProbeMeter::Phrase(score) = meter else {
            unreachable!()
        };
        let (lag, correlations) = score.best();
        eprintln!("[Y360 phrase] {name} delay={lag}ms three-part correlation={correlations:.3?}");
        if correlations.iter().any(|s| !s.is_finite() || *s < 0.85) {
            return Err(format!("Sentence mismatch: {name}"));
        }
    }
    eprintln!("PASS: two live consumers muted then received the same synthesized translation. No overruns, no recorded files.");
    Ok(())
}

#[test]
#[ignore = "opt-in start/stop of the app audio bridge without any bound hotkey"]
fn verify_live_switch_and_release() -> Result<(), String> {
    if std::env::var("LILT_Y360_LIVE_SWITCH").as_deref() != Ok("1") {
        return Err("Live switch test disabled".into());
    }
    let _apt = Apartment::open()?;
    let (id, dev) = probe_device()?;
    if !crate::endpoint::registered(&id) {
        return Err("Missing registered effect".into());
    }
    let defaults = default_ids().map_err(|e| e.to_string())?;
    #[cfg(feature = "universal")]
    {
        let view = crate::endpoint::devices::overview(&[]);
        let count = view["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d["attached"] == true)
            .count();
        if count != 1 {
            return Err("This check requires only the registered pilot device".into());
        }
    }
    for pass in 1..=2 {
        let manager = wait_private_manager(&id, &dev)?;
        // No hotkey is bound. Gate stays idle. Never enqueue a phrase.
        let bridge = crate::endpoint::EndpointBridge::start(0)?;
        #[cfg(feature = "universal")]
        {
            bridge.check_inputs()?;
            let view = crate::endpoint::devices::overview(&bridge.ids());
            let inputs = view["inputs"].as_array().unwrap();
            assert_eq!(inputs.iter().filter(|d| d["live"] == true).count(), 1);
            assert_eq!(inputs.iter().filter(|d| d["primary"] == true).count(), 1);
        }
        let begin = Instant::now();
        while begin.elapsed() < Duration::from_millis(720) {
            if bridge.held() || bridge.is_playing() || bridge.poll().is_some() || bridge.id() != id
            {
                return Err("Active controller did not stay idle".into());
            }
            if !private_capture(&manager)? {
                return Err(BUSY.into());
            }
            thread::sleep(Duration::from_millis(30));
        }
        drop(bridge);
        let until = Instant::now() + Duration::from_secs(2);
        while private_capture(&manager)? {
            if Instant::now() > until {
                return Err("Recording session remained active after switch-off".into());
            }
            thread::sleep(Duration::from_millis(40));
        }
        if defaults != default_ids().map_err(|e| e.to_string())? {
            return Err("Audio role changed".into());
        }
        eprintln!("[Y360 switch] cycle {pass}: application bridge active, then microphone released. All six roles preserved.");
    }
    Ok(())
}
