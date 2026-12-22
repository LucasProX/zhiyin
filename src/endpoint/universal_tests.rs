//! Two independently clocked device mappings. No audio clients, microphones,
//! speakers or registry bindings are used by this harness.
use super::*;
use lilt_endpoint_core::wire::Reader;

struct Lab {
    ctl: Fleet,
    primary: Reader,
    calls: Reader,
    secondary: Reader,
}
fn token() -> String {
    format!(
        "{:032x}",
        unsafe { windows::Win32::System::Com::CoCreateGuid().unwrap() }.to_u128()
    )
}
impl Lab {
    fn new() -> Self {
        let (a, b) = (token(), token());
        let ca = Controller::lab_universal(&a).unwrap();
        let mut cb = Controller::lab_universal(&b).unwrap();
        // Device generations are never assumed to coincide.
        assert!(cb.cancel());
        assert_ne!(ca.ticket(), cb.ticket());
        let mut this = Self {
            primary: Reader::lab_universal(&a, 48000, 1).unwrap(),
            calls: Reader::lab_universal(&a, 16000, 2).unwrap(),
            secondary: Reader::lab_universal(&b, 16000, 1).unwrap(),
            ctl: Fleet::lab(vec![ca, cb], true),
        };
        this.passthrough();
        this
    }
    fn passthrough(&mut self) {
        for (i, r) in [&mut self.primary, &mut self.calls, &mut self.secondary]
            .into_iter()
            .enumerate()
        {
            let before = [0.4, -0.6, 0., f32::from_bits(1), -0., i as f32 * 0.01];
            let mut after = before;
            r.process(&mut after, if i == 0 { 2 } else { 1 });
            assert_eq!(before.map(f32::to_bits), after.map(f32::to_bits));
        }
        assert!(self.ctl.tick());
    }
    fn held_packet(&mut self, packet: &[f32]) {
        // A communications callback arrives first with different input.
        let mut phone = [-0.75; 160];
        let mut second = [0.9; 160];
        self.calls.process(&mut phone, 1);
        self.secondary.process(&mut second, 1);
        let mut stereo: Vec<_> = packet.iter().flat_map(|v| [*v, *v]).collect();
        self.primary.process(&mut stereo, 2);
        assert_eq!(phone, [0.; 160]);
        assert_eq!(second, [0.; 160]);
        assert!(stereo.iter().all(|x| *x == 0.));
        assert!(self.ctl.tick());
        assert!(self.ctl.muted());
    }
    fn release(&mut self, g: &mut Gate<'_>, rx: &Receiver<Notice>) -> (u64, Vec<f32>) {
        let now = Instant::now();
        g.edge(&mut self.ctl, false, now).unwrap();
        self.held_packet(&[-0.875; 480]); // must be muted but never translated
        assert!(!g.flush(&mut self.ctl, now + TAIL).unwrap());
        let Notice {
            ticket,
            event: Event::Released(pcm),
            ..
        } = rx.try_recv().unwrap()
        else {
            panic!("expected one complete source phrase");
        };
        assert!(rx.try_recv().is_err());
        self.passthrough();
        (ticket, pcm)
    }
    fn verify_audio(&mut self, reference: &[f32]) {
        let t = Instant::now();
        for (i, chunk) in reference.chunks(480).enumerate() {
            while t.elapsed() < Duration::from_millis(i as u64 * 10) {
                assert!(self.ctl.tick());
                thread::sleep(Duration::from_millis(2));
            }
            assert!(self.ctl.tick());
            let mut stereo = vec![0.; chunk.len() * 2];
            self.primary.process(&mut stereo, 2);
            for (frame, expected) in stereo.as_chunks::<2>().0.iter().zip(chunk) {
                assert_eq!(frame, &[*expected, *expected]);
            }
            let low: Vec<_> = chunk.iter().copied().step_by(3).collect();
            for r in [&mut self.calls, &mut self.secondary] {
                let mut v = vec![0.; low.len()];
                r.process(&mut v, 1);
                assert_eq!(v, low);
            }
        }
        assert_eq!(self.ctl.overruns(), 0);
    }
}

#[test]
fn two_mics_three_modes_one_source_and_no_tail_samples() {
    let _lock = tests::FIXTURES.lock().unwrap_or_else(|e| e.into_inner());
    let mut lab = Lab::new();
    let (tx, rx) = mpsc::channel();
    let state = Indicators::default();
    let mut g = Gate::new(5, &state, &tx);
    g.edge(&mut lab.ctl, true, Instant::now()).unwrap();
    assert!(matches!(rx.try_recv().unwrap().event, Event::Pressed));
    for _ in 0..50 {
        lab.held_packet(&[0.25; 480]);
        assert!(!g.flush(&mut lab.ctl, Instant::now()).unwrap());
    }
    let (ticket, pcm) = lab.release(&mut g, &rx);
    assert_eq!(pcm, vec![0.25; 8000]);
    let voice: Vec<f32> = (0..2400).map(|i| (i as f32 * 0.05).sin() * 0.25).collect();
    g.play(&mut lab.ctl, ticket, voice.clone()).unwrap();
    assert!(matches!(
        rx.try_recv().unwrap().event,
        Event::PlaybackStarted
    ));
    lab.verify_audio(&voice);
    lab.ctl.off();
    let mut passthrough = [0.6; 16];
    lab.secondary.process(&mut passthrough, 1);
    assert_eq!(passthrough, [0.6; 16]);
}

#[test]
fn a_missing_endpoint_or_mode_discards_the_entire_press() {
    let _lock = tests::FIXTURES.lock().unwrap_or_else(|e| e.into_inner());
    for missing_device in [true, false] {
        let mut lab = Lab::new();
        let (tx, rx) = mpsc::channel();
        let state = Indicators::default();
        let mut g = Gate::new(5, &state, &tx);
        let now = Instant::now();
        g.edge(&mut lab.ctl, true, now).unwrap();
        assert!(matches!(rx.try_recv().unwrap().event, Event::Pressed));
        lab.primary.process(&mut [0.5; 960], 2);
        let active = if missing_device {
            &mut lab.calls
        } else {
            &mut lab.secondary
        };
        active.process(&mut [0.8; 160], 1);
        g.edge(&mut lab.ctl, false, now).unwrap();
        assert!(!g.flush(&mut lab.ctl, now + TAIL).unwrap());
        assert!(rx.try_recv().is_err());
        assert!(g.flush(&mut lab.ctl, now + MAX_DRAIN).unwrap());
        assert!(matches!(rx.try_recv().unwrap().event,Event::Rejected(e) if e==NO_MUTE));
        assert!(rx.try_recv().is_err());
        assert!(lab.ctl.finish_source().is_err());
        lab.passthrough();
    }
}

#[test]
fn fast_repress_rearms_one_source_and_discards_late_translation_on_both_mics() {
    let _lock = tests::FIXTURES.lock().unwrap_or_else(|e| e.into_inner());
    let mut lab = Lab::new();
    let (tx, rx) = mpsc::channel();
    let state = Indicators::default();
    let mut g = Gate::new(5, &state, &tx);
    let now = Instant::now();
    g.edge(&mut lab.ctl, true, now).unwrap();
    let first = rx.try_recv().unwrap().ticket;
    lab.held_packet(&[0.25; 480]);
    g.edge(&mut lab.ctl, false, now).unwrap();
    lab.held_packet(&[0.375; 480]);
    g.edge(&mut lab.ctl, true, now + TAIL / 2).unwrap();
    assert!(matches!(rx.try_recv().unwrap().event, Event::Pressed));
    lab.held_packet(&[0.5; 480]);
    let (ticket, fresh) = lab.release(&mut g, &rx);
    assert_ne!(ticket, first);
    assert_eq!(fresh, vec![0.5; 160]);
    g.play(&mut lab.ctl, first, vec![0.2; 960]).unwrap();
    assert!(matches!(
        rx.try_recv().unwrap().event,
        Event::PlaybackSkipped
    ));
    assert!(!lab.ctl.speaking());
    lab.passthrough();
}

#[test]
#[ignore = "uses local Mandarin demo, Whisper and English SAPI in memory only"]
fn universal_two_mics_offline_translation() {
    let _lock = tests::FIXTURES.lock().unwrap_or_else(|e| e.into_inner());
    let demo = audio::demo().unwrap();
    let samples = audio::resample(&demo, 16000, 48000);
    let mut lab = Lab::new();
    let (tx, rx) = mpsc::channel();
    let state = Indicators::default();
    let mut g = Gate::new(5, &state, &tx);
    g.edge(&mut lab.ctl, true, Instant::now()).unwrap();
    assert!(matches!(rx.try_recv().unwrap().event, Event::Pressed));
    for packet in samples.chunks(480) {
        lab.held_packet(packet);
    }
    let (ticket, clip) = lab.release(&mut g, &rx);
    assert_eq!(clip, audio::resample(&samples, 48000, 16000));
    let voice = translate_fixture(clip, || lab.passthrough());
    g.play(&mut lab.ctl, ticket, voice.clone()).unwrap();
    assert!(matches!(
        rx.try_recv().unwrap().event,
        Event::PlaybackStarted
    ));
    lab.verify_audio(&voice);
    lab.ctl.off();
}

#[test]
fn initially_held_shortcut_mutes_without_arming_capture_then_allows_fresh_speech() {
    let _lock = tests::FIXTURES.lock().unwrap_or_else(|e| e.into_inner());
    let mut lab = Lab::new();
    let (tx, rx) = mpsc::channel();
    let state = Indicators::default();
    let mut g = Gate::new(5, &state, &tx);
    for key in [5, 6] {
        g.select_key(key);
        let start = Instant::now();
        g.sample(&mut lab.ctl, None, true, start).unwrap();
        assert!(matches!(rx.try_recv().unwrap().event, Event::Rejected(_)));
        lab.held_packet(&[0.75; 480]);
        assert_eq!(lab.ctl.level(None), 0);
        g.sample(&mut lab.ctl, None, false, start).unwrap();
        g.flush(&mut lab.ctl, start + TAIL).unwrap();
        assert!(rx.try_recv().is_err());
        assert!(lab.ctl.finish_source().is_err());
        lab.passthrough();
        g.sample(&mut lab.ctl, None, true, Instant::now()).unwrap();
        assert!(matches!(rx.try_recv().unwrap().event, Event::Pressed));
        lab.held_packet(&[0.5; 480]);
        let (_, voice) = lab.release(&mut g, &rx);
        assert_eq!(voice, vec![0.5; 160]);
    }
}

#[test]
fn pilot_and_universal_receive_the_same_voice_with_either_as_source() {
    let _lock = tests::FIXTURES.lock().unwrap_or_else(|e| e.into_inner());
    for new_source in [true, false] {
        let (a, b) = (token(), token());
        let legacy = Controller::lab(&a).unwrap();
        let mut generic = Controller::lab_universal(&b).unwrap();
        assert!(generic.cancel());
        let mut old = Reader::lab(&a, 48000).unwrap();
        let mut new = Reader::lab_universal(&b, 48000, 1).unwrap();
        let controllers = if new_source {
            vec![generic, legacy]
        } else {
            vec![legacy, generic]
        };
        let mut ctl = Fleet::lab(controllers, new_source);
        let (tx, rx) = mpsc::channel();
        let state = Indicators::default();
        let mut gate = Gate::new(5, &state, &tx);
        old.process(&mut [0.; 480], 1);
        new.process(&mut [0.; 480], 1);
        let start = Instant::now();
        gate.edge(&mut ctl, true, start).unwrap();
        assert!(matches!(rx.try_recv().unwrap().event, Event::Pressed));
        let mut p = [0.25; 480];
        let mut q = [0.5; 480];
        old.process(&mut p, 1);
        new.process(&mut q, 1);
        assert_eq!(p, [0.; 480]);
        assert_eq!(q, [0.; 480]);
        assert!(ctl.tick());
        assert!(ctl.muted());
        gate.edge(&mut ctl, false, start).unwrap();
        if !new_source {
            // Legacy translation is supplied by its separate RAW stream.
            gate.capture = Capture::Ready(vec![0.25; 160]);
        }
        gate.flush(&mut ctl, start + TAIL).unwrap();
        let Notice {
            event: Event::Released(clip),
            ticket,
            ..
        } = rx.try_recv().unwrap()
        else {
            panic!("mixed deployment must release one utterance");
        };
        assert_eq!(clip, vec![if new_source { 0.5 } else { 0.25 }; 160]);
        assert!(rx.try_recv().is_err());
        gate.play(&mut ctl, ticket, vec![0.125; 480]).unwrap();
        old.process(&mut p, 1);
        new.process(&mut q, 1);
        assert_eq!(p, [0.125; 480]);
        assert_eq!(p, q);
    }
}

#[test]
fn oversize_press_is_discarded_and_stays_muted_until_release() {
    let _lock = tests::FIXTURES.lock().unwrap_or_else(|e| e.into_inner());
    let mut lab = Lab::new();
    let (tx, rx) = mpsc::channel();
    let state = Indicators::default();
    let mut g = Gate::new(5, &state, &tx);
    let start = Instant::now();
    g.edge(&mut lab.ctl, true, start).unwrap();
    assert!(matches!(rx.try_recv().unwrap().event, Event::Pressed));
    lab.held_packet(&[0.5; 480]);
    let late = start + Duration::from_millis(15001);
    g.flush(&mut lab.ctl, late).unwrap();
    assert!(matches!(rx.try_recv().unwrap().event, Event::Limit));
    lab.held_packet(&[0.8; 480]);
    assert_eq!(lab.ctl.level(None), 0);
    g.edge(&mut lab.ctl, false, late).unwrap();
    g.flush(&mut lab.ctl, late + TAIL).unwrap();
    assert!(rx.try_recv().is_err());
    assert!(lab.ctl.finish_source().is_err());
    lab.passthrough();
}

fn halo() -> Device {
    Device {
        id: "test-hfp".into(),
        name: "Halo HFP fixture".into(),
        duplex: true,
        passive: true,
    }
}
#[test]
fn bluetooth_waits_for_a_real_client_handles_phone_rates_and_detaches() {
    let _lock = tests::FIXTURES.lock().unwrap_or_else(|e| e.into_inner());
    for rate in [8000, 16000, 24000, 32000, 48000] {
        let mut ctl = Fleet::standby();
        ctl.watch(vec![halo()]);
        assert!(!ctl.refresh_with(false, |_| None).unwrap());
        assert!(ctl.empty() && ctl.tick());
        let id = token();
        let c = Controller::lab_universal(&id).unwrap();
        let mut r = Reader::lab_universal(&id, rate, 2).unwrap();
        let n = rate as usize / 100;
        let mut original = vec![0.25; n];
        r.process(&mut original, 1);
        assert_eq!(original, vec![0.25; n]);
        let mut once = Some(c);
        assert!(ctl
            .refresh_with(false, |id| {
                assert_eq!(id, "test-hfp");
                once.take()
            })
            .unwrap());
        assert!(ctl.duplex && ctl.current(&[])[0].passive);
        let (tx, rx) = mpsc::channel();
        let state = Indicators::default();
        let mut g = Gate::new(5, &state, &tx);
        let t = Instant::now();
        g.edge(&mut ctl, true, t).unwrap();
        assert!(matches!(rx.try_recv().unwrap().event, Event::Pressed));
        for _ in 0..20 {
            let mut pcm = vec![0.5; n];
            r.process(&mut pcm, 1);
            assert_eq!(pcm, vec![0.; n]);
            assert!(ctl.tick() && ctl.muted());
        }
        g.edge(&mut ctl, false, t).unwrap();
        g.flush(&mut ctl, t + TAIL).unwrap();
        let Notice {
            ticket,
            event: Event::Released(pcm),
            ..
        } = rx.try_recv().unwrap()
        else {
            panic!()
        };
        assert_eq!(pcm, vec![0.5; 3200]);
        g.play(&mut ctl, ticket, vec![-0.25; 960]).unwrap();
        let mut output = vec![0.; n];
        r.process(&mut output, 1);
        assert_eq!(output, vec![-0.25; n]);
        ctl.watch(vec![]);
        assert!(ctl.refresh_with(false, |_| None).unwrap());
        assert!(ctl.empty() && ctl.tick());
        assert!(!ctl.voice(ticket, vec![0.75; 480]));
        r.process(&mut output, 1);
        assert_eq!(output, vec![-0.25; n]);
    }
}

#[test]
fn bluetooth_join_holds_silence_and_never_forwards_a_pending_wired_sentence() {
    let _lock = tests::FIXTURES.lock().unwrap_or_else(|e| e.into_inner());
    let (a, b) = (token(), token());
    let mut ctl = Fleet::lab(vec![Controller::lab(&a).unwrap()], false);
    let mut old = Reader::lab(&a, 48000).unwrap();
    let mut next = Some(Controller::lab_universal(&b).unwrap());
    let mut bt = Reader::lab_universal(&b, 16000, 2).unwrap();
    let (tx, rx) = mpsc::channel();
    let state = Indicators::default();
    let mut g = Gate::new(5, &state, &tx);
    let t = Instant::now();
    old.process(&mut [0.; 480], 1);
    g.edge(&mut ctl, true, t).unwrap();
    let pending = rx.try_recv().unwrap().ticket;
    old.process(&mut [0.25; 480], 1);
    bt.process(&mut [0.5; 160], 1);
    ctl.watch(vec![halo()]);
    assert!(ctl.refresh_with(true, |_| next.take()).unwrap());
    g.route_changed(&ctl, None, &[]);
    assert!(matches!(rx.try_recv().unwrap().event, Event::InputsChanged));
    let mut x = [0.25; 480];
    let mut y = [0.5; 160];
    old.process(&mut x, 1);
    bt.process(&mut y, 1);
    assert_eq!(x, [0.; 480]);
    assert_eq!(y, [0.; 160]);
    g.edge(&mut ctl, false, t).unwrap();
    g.flush(&mut ctl, t + TAIL).unwrap();
    assert!(rx.try_recv().is_err());
    g.play(&mut ctl, pending, vec![0.5; 480]).unwrap();
    assert!(matches!(
        rx.try_recv().unwrap().event,
        Event::PlaybackSkipped
    ));
    g.edge(&mut ctl, true, t + TAIL).unwrap();
    assert!(matches!(rx.try_recv().unwrap().event, Event::Pressed));
    x.fill(0.25);
    y.fill(0.5);
    old.process(&mut x, 1);
    bt.process(&mut y, 1);
    assert!(ctl.tick());
    assert_eq!(x, [0.; 480]);
    assert_eq!(y, [0.; 160]);
    g.edge(&mut ctl, false, t + TAIL).unwrap();
    g.flush(&mut ctl, t + TAIL * 2).unwrap();
    let Notice {
        ticket,
        event: Event::Released(data),
        ..
    } = rx.try_recv().unwrap()
    else {
        panic!()
    };
    assert_eq!(data, vec![0.5; 160]);
    g.play(&mut ctl, ticket, vec![0.125; 480]).unwrap();
    old.process(&mut x, 1);
    bt.process(&mut y, 1);
    assert_eq!(x, [0.125; 480]);
    assert_eq!(y, [0.125; 160]);
    ctl.watch(vec![]);
    assert!(ctl.refresh_with(false, |_| None).unwrap());
    assert!(!ctl.duplex && !ctl.empty() && !ctl.speaking());
    assert!(!ctl.voice(ticket, vec![0.75; 480]));
}

#[test]
fn hfp_callback_timeout_returns_to_standby_without_reopening_audio() {
    let _lock = tests::FIXTURES.lock().unwrap_or_else(|e| e.into_inner());
    let id = token();
    let mut c = Some(Controller::lab_universal(&id).unwrap());
    let mut r = Reader::lab_universal(&id, 16000, 2).unwrap();
    r.process(&mut [0.; 160], 1);
    let mut ctl = Fleet::standby();
    ctl.watch(vec![halo()]);
    assert!(ctl.refresh_with(false, |_| c.take()).unwrap());
    drop(r);
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(235) {
        assert!(ctl.tick());
        thread::sleep(LOOP);
    }
    assert!(ctl.refresh_with(false, |_| None).unwrap());
    assert!(ctl.empty());
}

#[test]
fn rapid_hfp_reopen_discards_the_old_sentence_even_before_inactivity_timeout() {
    let _lock = tests::FIXTURES.lock().unwrap_or_else(|e| e.into_inner());
    let id = token();
    let mut c = Some(Controller::lab_universal(&id).unwrap());
    let mut first = Reader::lab_universal(&id, 16000, 2).unwrap();
    first.process(&mut [0.; 160], 1);
    let mut ctl = Fleet::standby();
    ctl.watch(vec![halo()]);
    assert!(ctl.refresh_with(false, |_| c.take()).unwrap());
    let old = ctl.ticket();
    drop(first);
    let mut next = Reader::lab_universal(&id, 16000, 2).unwrap();
    next.process(&mut [0.; 160], 1);
    assert!(ctl.refresh_with(false, |_| None).unwrap());
    assert_ne!(old, ctl.ticket());
    assert!(!ctl.voice(old, vec![0.8; 4800]));
    let mut block = [0.2; 160];
    next.process(&mut block, 1);
    assert_eq!(block, [0.2; 160]);
    assert!(!ctl.refresh_with(false, |_| None).unwrap());
    assert!(ctl.voice(ctl.ticket(), vec![0.1; 4800]));
}

fn translate_fixture(mut clip: Vec<f32>, mut keep_alive: impl FnMut()) -> Vec<f32> {
    let engine = thread::spawn(move || {
        let t = Instant::now();
        let text = crate::speech::translate(&clip).unwrap();
        clip.fill(0.);
        let translated = t.elapsed();
        let (pcm, hz) = crate::voice::synthesize(&text).unwrap();
        (
            text,
            audio::resample(&pcm, hz, 48000),
            translated,
            t.elapsed(),
        )
    });
    while !engine.is_finished() {
        keep_alive();
        thread::sleep(LOOP);
    }
    let (text, voice, translated, total) = engine.join().unwrap();
    eprintln!("{text} | offline translation {translated:?}, including synthesis {total:?}, English {:.2}s",voice.len() as f32/48000.);
    let lower = text.to_lowercase();
    assert!(lower.contains("left") && (lower.contains("two") || lower.contains('2')));
    assert!(voice.len() > 24000 && voice.iter().any(|x| x.abs() > 0.05));
    voice
}

#[test]
#[ignore = "in-memory HFP source, legacy wired output, Whisper and SAPI, no real devices"]
fn halo_and_pilot_offline_translation() {
    let _lock = tests::FIXTURES.lock().unwrap_or_else(|e| e.into_inner());
    let demo = audio::demo().unwrap();
    let (a, b) = (token(), token());
    let mut ctl = Fleet::lab(vec![Controller::lab(&a).unwrap()], false);
    let mut usb = Reader::lab(&a, 48000).unwrap();
    let mut next = Some(Controller::lab_universal(&b).unwrap());
    let mut hfp = Reader::lab_universal(&b, 16000, 2).unwrap();
    let (tx, rx) = mpsc::channel();
    let state = Indicators::default();
    let mut gate = Gate::new(5, &state, &tx);
    let passthrough = |usb: &mut Reader, hfp: &mut Reader| {
        let mut wired = [-0.375; 480];
        let mut phone = [0.625; 160];
        usb.process(&mut wired, 1);
        hfp.process(&mut phone, 1);
        assert_eq!(wired, [-0.375; 480]);
        assert_eq!(phone, [0.625; 160]);
    };
    passthrough(&mut usb, &mut hfp);
    ctl.watch(vec![halo()]);
    assert!(ctl.refresh_with(false, |_| next.take()).unwrap());
    assert!(ctl.duplex);
    let start = Instant::now();
    gate.sample(&mut ctl, None, false, start).unwrap();
    gate.sample(&mut ctl, None, true, start).unwrap();
    assert!(matches!(rx.try_recv().unwrap().event, Event::Pressed));
    for frames in demo.chunks(160) {
        let mut phone = frames.to_vec();
        let mut wired = [-0.375; 480];
        usb.process(&mut wired, 1);
        hfp.process(&mut phone, 1);
        assert_eq!(wired, [0.; 480]);
        assert!(phone.iter().all(|x| *x == 0.));
        assert!(ctl.tick() && ctl.muted());
    }
    let up = Instant::now();
    gate.sample(&mut ctl, None, false, up).unwrap();
    gate.flush(&mut ctl, up + TAIL).unwrap();
    let Notice {
        ticket,
        event: Event::Released(clip),
        ..
    } = rx.try_recv().unwrap()
    else {
        panic!("no HFP utterance")
    };
    assert!(rx.try_recv().is_err());
    assert_eq!(
        clip, demo,
        "the legacy USB input must not enter the translation"
    );
    let voice = translate_fixture(clip, || {
        passthrough(&mut usb, &mut hfp);
        assert!(ctl.tick());
        assert!(!ctl.refresh_with(false, |_| None).unwrap());
    });
    assert!(!ctl.check_before_play(false).unwrap());
    gate.play(&mut ctl, ticket, voice.clone()).unwrap();
    assert!(matches!(
        rx.try_recv().unwrap().event,
        Event::PlaybackStarted
    ));
    let start = Instant::now();
    for (i, chunk) in voice.chunks(480).enumerate() {
        while start.elapsed() < Duration::from_millis(i as u64 * 10) {
            assert!(ctl.tick());
            thread::sleep(Duration::from_millis(2));
        }
        assert!(ctl.tick());
        let mut wired = vec![0.; chunk.len()];
        let mut phone = vec![0.; chunk.len().div_ceil(3)];
        usb.process(&mut wired, 1);
        hfp.process(&mut phone, 1);
        assert_eq!(wired, chunk);
        assert!(phone.iter().eq(chunk.iter().step_by(3)));
    }
    assert_eq!(ctl.overruns(), 0);
    ctl.watch(vec![]);
    assert!(ctl.refresh_with(false, |_| None).unwrap());
    assert!(!ctl.duplex && !ctl.empty() && !ctl.speaking());
    passthrough(&mut usb, &mut hfp);
    eprintln!("PASS mixed HFP 16 kHz source and USB 48 kHz output. {} Mandarin frames, {} English frames, no cross-talk or overruns", demo.len(), voice.len());
}
