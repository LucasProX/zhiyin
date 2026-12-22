//! Explicit, local capture validation. Never run as part of inventory or normal startup.
//! The microphone return channel is kept disarmed. All injected audio is synthetic.
use super::*;
use crate::endpoint::devices::{audit_ids, audit_target};
use crate::endpoint::duplex::{valid_render_id, Pair, SilentOutput};
use serde_json::{json, Value};
include!("endpoint_probe.rs");

fn ensure_active(cancelled: &AtomicBool) -> Result<(), String> {
    if cancelled.load(Acquire) || cfg!(feature = "preview") {
        return Err("检测已取消".into());
    }
    Ok(())
}

// A muted system session, a foreign process, or an ambiguous multi-process session
// cannot authorize injection. Check *all* recording endpoints before starting a test.
pub(crate) fn idle() -> Result<(), String> {
    capture_guard(None)
}

// Enrollment has already started a shared WASAPI stream. Expect *only* this
// process on the selected endpoint. The preflight and injection guards still
// require every endpoint to be idle, including streams owned by Lilt.
pub(crate) fn recording_sample(id: &str) -> Result<(), String> {
    if id.is_empty() {
        return Err(OFFLINE.into());
    }
    capture_guard(Some(id))
}

fn capture_guard(expected: Option<&str>) -> Result<(), String> {
    let _apt = Apartment::open()?;
    let devices = crate::routing::capture_devices().map_err(|_| BUSY)?;
    validate_sessions(
        expected,
        devices.into_iter().map(|(device, id)| {
            let manager: IAudioSessionManager2 =
                unsafe { device.Activate(CLSCTX_ALL, None) }.map_err(|_| BUSY)?;
            // Err also covers a foreign session alongside our own, and unknown
            // or shared ownership. Do not infer permission from a friendly name.
            Ok((id, private_capture(&manager)?))
        }),
    )
}

fn validate_sessions(
    expected: Option<&str>,
    sessions: impl IntoIterator<Item = Result<(String, bool), String>>,
) -> Result<(), String> {
    let mut found = false;
    for item in sessions {
        let (id, own) = item?;
        let target = expected.is_some_and(|want| want.eq_ignore_ascii_case(&id));
        if target != own || (target && found) {
            return Err(BUSY.into());
        }
        found |= target;
    }
    if expected.is_some() && !found {
        return Err(OFFLINE.into());
    }
    Ok(())
}

fn synthesized(cancelled: &AtomicBool, personal: bool) -> Result<(Vec<f32>, u128), String> {
    ensure_active(cancelled)?;
    let input = crate::audio::demo()?;
    let start = Instant::now();
    let renderer = personal
        .then(crate::personal::Pending::prepare)
        .transpose()?;
    let text = crate::speech::translate_while(&input, || !cancelled.load(Acquire))?;
    if !text.to_ascii_lowercase().contains("left") || !text.to_ascii_lowercase().contains("two") {
        return Err("离线翻译未识别样例中的方位或数量".into());
    }
    ensure_active(cancelled)?;
    let (audio, hz) = if let Some(worker) = renderer {
        let (audio, hz, source) = crate::personal::render_with_reference(
            "en",
            Ok(worker),
            &text,
            &input,
            || !cancelled.load(Acquire),
            |_| {},
        )?;
        if source != crate::personal::Source::Matched {
            return Err("未能生成本人音色测试音，请用系统音色再检测".into());
        }
        (audio, hz)
    } else {
        crate::voice::synthesize(&text)?
    };
    let pcm = crate::audio::resample(&audio, hz, 48000);
    if pcm.len() < 24000 || pcm.len() > 480000 || pcm.iter().any(|v| !v.is_finite()) {
        return Err("英语测试音长度或格式异常".into());
    }
    Ok((pcm, start.elapsed().as_millis()))
}

fn one_mode(
    id: &str,
    kind: StreamKind,
    pcm: &[f32],
    render_id: Option<&str>,
    cancelled: &AtomicBool,
) -> Result<Value, String> {
    ensure_active(cancelled)?;
    idle()?;
    let (device, v2, bt, _) = audit_target(id)?;
    let silent = render_id
        .map(|render| {
            let roles = default_ids().map_err(|_| "无法核实 Windows 默认设备")?;
            if !bt
                || !v2
                || roles
                    .iter()
                    .any(|r| r.eq_ignore_ascii_case(id) || r.eq_ignore_ascii_case(render))
            {
                return Err("双向测试只允许非默认的配对蓝牙通话设备".into());
            }
            SilentOutput::open_exclusive_test(&device, render)
        })
        .transpose()?;
    let replenish = || silent.as_ref().map_or(Ok(()), SilentOutput::poll);
    let manager: IAudioSessionManager2 =
        unsafe { device.Activate(CLSCTX_ALL, None) }.map_err(|_| BUSY)?;
    let stream = prepare_with_buffer(&device, kind, 1_000_000)?;
    let rate = stream.fmt.rate;
    idle()?;
    ensure_active(cancelled)?;
    unsafe { stream.client.Start() }
        .map_err(|e| format!("无法启动{}（{}）", kind.label(), e.code()))?;
    let stop = Active(&stream.client);
    let start = Instant::now();
    let ctl = loop {
        replenish()?;
        ensure_active(cancelled)?;
        if start.elapsed() >= Duration::from_secs(4) {
            return Err("未收到音效回调，没有送出测试音".into());
        }
        if private_capture(&manager)? {
            let result = if v2 {
                Controller::universal(id)
            } else {
                Controller::device(id)
            };
            match result {
                Ok(c) => break c,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    return Err("音效正由其他 zhiyin 会话使用".into())
                }
                Err(e) => return Err(format!("无法核实音效控制通道（{e}）")),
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
        target_only: false,
        cancelled: Some(cancelled),
        continuity: Some(PacketContinuity::default()),
        replenish: Some(&replenish),
    };
    let mut warm = ProbeMeter::Stabilizing(HaloTiming::default());
    let settling = Instant::now();
    while settling.elapsed() < Duration::from_secs(4) {
        probe.poll(&mut warm)?;
        if matches!(&warm,ProbeMeter::Stabilizing(stats) if stats.consecutive>=rate*(if bt {45}else{14})/100)
        {
            break;
        }
    }
    if !matches!(&warm,ProbeMeter::Stabilizing(stats) if stats.consecutive>=rate*(if bt {45}else{14})/100)
    {
        return Err("录音时钟尚未稳定，未发送测试音".into());
    }
    let current = audit_target(id)?;
    if current.1 != v2 || current.2 != bt {
        return Err("检测时设备身份已变化".into());
    }
    let timing = probe.continuity.as_mut().unwrap();
    timing.strict = true;
    let warnings = timing.warnings;
    let initial_jitter = timing.jitter;
    let measured = Instant::now();
    let initial_frames = timing.frames;
    let begin_overruns = probe.ctl.overruns();
    let muted = probe.verify_markers()?;
    let until = Instant::now() + Duration::from_secs(1);
    while probe.ctl.speaking() {
        if Instant::now() >= until {
            return Err("测试音未正常结束".into());
        }
        probe.poll(&mut ProbeMeter::Discard)?;
    }
    // Drain the final notes, then correlate an independently synthesized sentence.
    let settle = Instant::now();
    while settle.elapsed() < Duration::from_millis(80) {
        probe.poll(&mut ProbeMeter::Discard)?;
    }
    let reference = expected_energy(pcm);
    let mut score = PhraseScore::new(reference.clone());
    // Convert frame counts to 5 ms windows with an integer phase accumulator. This
    // handles fractional periods (44.1 kHz, 22.05 kHz) without cumulative drift.
    score.set_rate(rate);
    let mut meter = ProbeMeter::Phrase(score);
    probe.send(pcm.to_vec())?;
    let deadline = Instant::now() + Duration::from_millis(reference.len() as u64 * 5 + 360);
    while Instant::now() < deadline {
        probe.poll(&mut meter)?;
    }
    let ProbeMeter::Phrase(score) = meter else {
        unreachable!()
    };
    let (delay, scores) = score.best();
    if !accepted(&scores) || probe.ctl.overruns() != begin_overruns || probe.ctl.speaking() {
        return Err("英文回读不完整，或音频缓冲区已超限".into());
    }
    probe.guard(true)?;
    let clock = probe.continuity.as_ref().unwrap();
    let gaps = clock.warnings - warnings;
    let jitter = clock.jitter - initial_jitter;
    let received = clock.frames - initial_frames;
    let measured_ms = measured.elapsed().as_millis() as u64;
    if !realtime_coverage(received, rate, measured_ms) {
        return Err("录音帧数与实际时间不符，无法连续传送整句译音".into());
    }
    let clock_after = clock.expected;
    probe.ctl.off();
    drop(probe);
    // OFF must also leave the same application receiving packets. A quiet room
    // cannot prove transparent speech, so actual speech is tested separately.
    let mut restored = PacketContinuity {
        strict: true,
        expected: clock_after,
        ..Default::default()
    };
    let start = Instant::now();
    while restored.frames < u64::from(rate / 10) {
        replenish()?;
        if start.elapsed() > Duration::from_millis(500) {
            return Err("关闭音效后录音流未恢复".into());
        }
        ensure_active(cancelled)?;
        if !private_capture(&manager)? {
            return Err(BUSY.into());
        }
        probe_packets_checked(&stream, &mut ProbeMeter::Discard, Some(&mut restored))?;
        thread::sleep(Duration::from_millis(3));
    }
    let channels = stream.fmt.channels;
    drop(stop);
    drop(stream);
    if let Some(output) = silent {
        output.finish()?;
    }
    let start = Instant::now();
    while private_capture(&manager)? {
        if start.elapsed() > Duration::from_secs(3) {
            return Err("检测结束后录音会话未释放".into());
        }
        thread::sleep(Duration::from_millis(20));
    }
    Ok(
        json!({"mode":kind.label(),"rate":rate,"channels":channels,"mutedFrames":muted,
        "orderedMarkers":3,"phraseSegments":scores,"signalDelayMs":delay,"clockWarnings":gaps,"timestampJitterPackets":jitter,
        "measuredMs":measured_ms,"receivedFrames":received,"silentPairedOutput":render_id.is_some(),
        "streamResumed":true,"released":true}),
    )
}

// A full sentence must arrive in real time. A monotonically increasing
// frame index alone did not expose multi-second HFP capture stalls.
fn realtime_coverage(frames: u64, rate: u32, ms: u64) -> bool {
    rate > 0 && ms > 0 && (frames * 1000).abs_diff(ms * u64::from(rate)) <= 80 * u64::from(rate)
}

fn accepted(scores: &[f64; 3]) -> bool {
    scores.iter().all(|x| x.is_finite() && *x >= 0.80)
}

pub(crate) fn run(
    ids: &[String],
    cancelled: &AtomicBool,
    personal: bool,
    progress: impl FnMut(String),
) -> Result<Value, String> {
    run_with_output(ids, cancelled, personal, Output::Configured, progress)
}

enum Output<'a> {
    Configured,
    Explicit(Option<&'a str>),
}
fn run_with_output(
    ids: &[String],
    cancelled: &AtomicBool,
    personal: bool,
    output: Output<'_>,
    mut progress: impl FnMut(String),
) -> Result<Value, String> {
    if matches!(output, Output::Explicit(Some(_))) && ids.len() != 1 {
        return Err("双向验收需要唯一的配对设备".into());
    }
    ensure_active(cancelled)?;
    let _apt = Apartment::open()?;
    let current = audit_ids()?;
    if ids.is_empty()
        || ids.iter().enumerate().any(|(i, id)| {
            !current.iter().any(|d| d.eq_ignore_ascii_case(id))
                || ids[..i].iter().any(|d| d.eq_ignore_ascii_case(id))
        })
    {
        return Err("请检查麦克风是否仍已接入".into());
    }
    idle()?;
    let roles = default_ids().map_err(|_| "无法核实 Windows 默认设备")?;
    progress("正在检查离线翻译".into());
    let (pcm, latency) = synthesized(cancelled, personal)?;
    let mut devices = Vec::new();
    let pair = matches!(output, Output::Configured)
        .then(Pair::read)
        .flatten();
    for id in ids {
        let render = match output {
            Output::Configured => pair.as_ref().and_then(|p| p.output_for(id)),
            Output::Explicit(render) => render,
        };
        let (_, v2, bt, name) = audit_target(id)?;
        let mut modes = Vec::new();
        for kind in [StreamKind::Anchor, StreamKind::CommunicationsProbe] {
            ensure_active(cancelled)?;
            progress(format!("{name} · {}", kind.label()));
            let check = one_mode(id, kind, &pcm, render, cancelled);
            let after = default_ids().map_err(|_| "无法核实默认音频设备")?;
            if roles != after {
                let names = [
                    "录音",
                    "媒体录音",
                    "通信录音",
                    "播放",
                    "媒体播放",
                    "通信播放",
                ];
                let changed = roles
                    .iter()
                    .zip(&after)
                    .zip(names)
                    .filter_map(|((before, now), role)| (before != now).then_some(role))
                    .collect::<Vec<_>>()
                    .join("、");
                let detail = check
                    .as_ref()
                    .err()
                    .map(|why| format!("，{why}"))
                    .unwrap_or_default();
                return Err(format!(
                    "{}期间默认音频设备变化（{changed}）{detail}",
                    kind.label()
                ));
            }
            let (_, now_v2, now_bt, _) = audit_target(id)?;
            if (v2, bt) != (now_v2, now_bt) {
                return Err("设备关联已变化，请重新检测".into());
            }
            modes.push(check.map_err(|e| format!("{name} · {}，{e}", kind.label()))?);
        }
        devices.push(json!({"name":name,"handsFree":bt,"modes":modes}));
    }
    idle()?;
    ensure_active(cancelled)?;
    Ok(
        json!({"graphVerified":true,"defaultsChanged":false,"translationAndSynthesisMs":latency,
        "devices":devices,"syntheticVoice":if personal{"matched"}else{"system"},"verificationScope":"local-shared-capture","gameVerified":false}),
    )
}

pub(crate) fn cli(args: &[String]) -> Option<(Value, bool)> {
    let first = args.first()?.as_str();
    if !matches!(
        first,
        "--verify-input" | "--check-capture-idle" | "--check-speech"
    ) {
        return None;
    }
    let cancelled = AtomicBool::new(false);
    let result = match (first, args.get(1).map(String::as_str), args.len()) {
        ("--check-capture-idle", None, 1) => {
            idle().map(|_| json!({"idle":true,"captureStarted":false}))
        }
        ("--check-speech", None, 1) | ("--check-speech", Some("--synthetic-personal"), 2) => {
            let matched = args.len() == 2;
            synthesized(&cancelled, matched).map(|(pcm, ms)| {
                json!({"offline":true, "syntheticVoice":if matched {"matched"}else{"system"},
                "translationAndSynthesisMs":ms,"englishMs":pcm.len()/48,"captureStarted":false})
            })
        }
        ("--verify-input", Some(id), 3 | 5)
            if (args.len() == 3
                || (args[3] == "--silent-hfp-output" && valid_render_id(&args[4])))
                && matches!(args[2].as_str(), "--synthetic" | "--synthetic-personal")
                && lilt_endpoint_core::wire::capture_guid(id).is_some() =>
        {
            run_with_output(
                &[id.to_owned()],
                &cancelled,
                args[2] == "--synthetic-personal",
                Output::Explicit(args.get(4).map(String::as_str)),
                |_| {},
            )
        }
        _ => Err("检测需要一个完整的录音端点 ID 和显式的合成音选项".into()),
    };
    Some(match result {
        Ok(report) => (report, true),
        Err(reason) => (
            json!({"error":reason,"graphVerified":false,"idle":false}),
            false,
        ),
    })
}

#[cfg(test)]
mod checks {
    use super::*;
    include!("endpoint_pair_check.rs");
    include!("endpoint_enrollment_check.rs");

    #[test]
    fn sample_guard_only_allows_the_expected_live_session() {
        let own = || Ok(("mic".to_owned(), true));
        let quiet = || Ok(("other".to_owned(), false));
        let foreign = || Err(BUSY.to_owned());
        assert!(validate_sessions(None, [quiet()]).is_ok());
        assert!(validate_sessions(None, [own()]).is_err());
        assert!(validate_sessions(None, [foreign()]).is_err());
        let recording = Some("MIC");
        assert!(validate_sessions(recording, [quiet(), own()]).is_ok());
        assert!(validate_sessions(recording, [own(), foreign()]).is_err());
        assert!(validate_sessions(recording, [foreign(), own()]).is_err());
        assert!(validate_sessions(recording, [own(), Ok(("other".into(), true))]).is_err());
        assert!(validate_sessions(recording, [quiet()]).is_err());
        assert!(validate_sessions(recording, [Ok(("mic".into(), false))]).is_err());
        assert!(validate_sessions(recording, [own(), own()]).is_err());
    }

    #[test]
    #[ignore = "requires explicit consent to open an unarmed Y360 preview stream"]
    fn y360_sample_guard_without_reading_audio() -> Result<(), String> {
        if std::env::var("LILT_Y360_GUARD_TEST").as_deref() != Ok("1") {
            return Err("Missing consent for the Y360 session check".into());
        }
        let id = source_id()?;
        if !crate::endpoint::devices::preview_id()?.eq_ignore_ascii_case(&id) {
            return Err("Y360 is not the selected preview input".into());
        }
        idle()?;
        let raw = RawCapture::preview(&id)?;
        // Never call set_held. The worker releases every buffer without
        // accessing samples, exactly as it does during the opening check.
        recording_sample(&id)?;
        assert!(
            idle().is_err(),
            "the old idle check must reject our session"
        );
        for _ in 0..7 {
            thread::sleep(Duration::from_millis(500));
            recording_sample(&id)?;
            if let Some(error) = raw.0.poll_error() {
                return Err(error);
            }
            let gate = raw.0.state.lock();
            assert!(gate.start == 0 && gate.audio.is_empty() && gate.ready.is_none());
        }
        drop(raw);
        idle()?;
        eprintln!("Y360: old guard rejected, 8 live checks passed, no audio read, released.");
        Ok(())
    }
    #[test]
    #[ignore = "authorized AirPods capture timing only, requires explicit endpoint ID"]
    fn headset_clock_without_reading_samples() -> Result<(), String> {
        let id = std::env::var("LILT_HEADSET_CLOCK_TARGET").map_err(|_| "No authorized target")?;
        let _apt = Apartment::open()?;
        let roles = default_ids().map_err(|_| "Missing audio roles")?;
        if roles.iter().any(|role| role.eq_ignore_ascii_case(&id)) {
            return Err("Default input".into());
        }
        for kind in [StreamKind::Anchor, StreamKind::CommunicationsProbe] {
            idle()?;
            let bound = std::env::var("LILT_HEADSET_CLOCK_BOUND").as_deref() == Ok("1");
            let dev = if bound {
                if exact_pair()?.0 != id {
                    return Err("Incorrect headset for timing".into());
                }
                crate::endpoint::devices::bound_headset(&id)?
            } else {
                crate::endpoint::devices::unbound_headset_for_clock(&id)?
            };
            let silent = std::env::var("LILT_HEADSET_CLOCK_RENDER")
                .ok()
                .map(|render| {
                    if roles.iter().any(|r| r.eq_ignore_ascii_case(&render)) {
                        return Err("Refusing default render".into());
                    }
                    SilentOutput::open_exclusive_test(&dev, &render)
                })
                .transpose()?;
            let mgr: IAudioSessionManager2 =
                unsafe { dev.Activate(CLSCTX_ALL, None) }.map_err(|_| BUSY)?;
            let short = std::env::var_os("LILT_HEADSET_CLOCK_SHORT").is_some();
            let stream = prepare_with_buffer(&dev, kind, if short { 0 } else { 1_000_000 })?;
            eprintln!("Timing-only buffer: {} frames", stream.size);
            idle()?;
            unsafe { stream.client.Start() }.map_err(|e| e.to_string())?;
            let stop = Active(&stream.client);
            let mut clock = PacketContinuity::default();
            let start = Instant::now();
            let mut checked = Instant::now();
            let mut slots = vec![[0u32; 5]; if short || bound { 10 } else { 21 }];
            let mut drift_min = 0i64;
            let mut drift_max = 0i64;
            let mut origin = None;
            let mut variation = [0u64; 8];
            let mut longest = 0u32;
            let mut streak = 0u32;
            let mut errors = Vec::new();
            while start.elapsed() < Duration::from_secs(slots.len() as u64) {
                if let Some(silent) = &silent {
                    silent.poll()?;
                }
                if checked.elapsed() >= Duration::from_millis(60) {
                    check_apps(&id)?;
                    if default_ids().map_err(|_| "Missing roles")? != roles {
                        return Err("Audio roles changed".into());
                    }
                    checked = Instant::now();
                }
                if !private_capture(&mgr)? && start.elapsed() > Duration::from_millis(900) {
                    return Err(BUSY.into());
                }
                let _ = unsafe { WaitForSingleObject(stream.signal.0, 5) };
                while unsafe { stream.input.GetNextPacketSize() }.map_err(|_| OFFLINE)? > 0 {
                    let (mut frames, mut flags, mut pos, mut qpc) = (0, 0, 0, 0);
                    let mut ptr = std::ptr::null_mut();
                    unsafe {
                        stream.input.GetBuffer(
                            &mut ptr,
                            &mut frames,
                            &mut flags,
                            Some(&mut pos),
                            Some(&mut qpc),
                        )
                    }
                    .map_err(|_| OFFLINE)?;
                    if frames == 0 {
                        break;
                    }
                    // No dereference or copying of the microphone buffer.
                    unsafe { stream.input.ReleaseBuffer(frames) }.map_err(|_| OFFLINE)?;
                    let count = slots.len();
                    let slot = &mut slots[(start.elapsed().as_secs() as usize).min(count - 1)];
                    slot[0] += frames;
                    slot[1] += u32::from(flags & 1 != 0);
                    let prev = clock.expected;
                    let (zero_pos, zero_time) = *origin.get_or_insert((pos, qpc));
                    let drift = (qpc as i64 - zero_time as i64) / 10
                        - (pos as i64 - zero_pos as i64) * 1_000_000 / i64::from(stream.fmt.rate);
                    drift_min = drift_min.min(drift);
                    drift_max = drift_max.max(drift);
                    if let Some((_, time)) = prev {
                        let k = (flags & 7) as usize;
                        variation[k] = variation[k].max(qpc.abs_diff(time) / 10);
                    }
                    if !clock.observe(pos, qpc, frames, stream.fmt.rate, flags) {
                        streak = 0;
                        slot[2] += 1;
                        if let Some((next, time)) = prev {
                            slot[3] += u32::from(next != pos);
                            slot[4] += u32::from(qpc.abs_diff(time) >= 50000);
                            if errors.len() < 10 {
                                errors.push((
                                    start.elapsed().as_millis(),
                                    flags,
                                    pos as i64 - next as i64,
                                    (qpc as i64 - time as i64) / 10,
                                ));
                            }
                        }
                    } else {
                        streak += frames;
                        longest = longest.max(streak);
                    }
                }
            }
            eprintln!("{} {}Hz. Per second [frames, flags, rejected, position jumps, time jumps] {slots:?}, longest {} ms, first issues [ms, flags, frame gap, clock us] {errors:?}",kind.label(),stream.fmt.rate,u64::from(longest)*1000/u64::from(stream.fmt.rate));
            eprintln!("QPC variation by flag {variation:?} us. Cumulative range {drift_min}..{drift_max} us");
            drop(stop);
            drop(stream);
            if let Some(output) = silent {
                output.finish()?;
            }
            thread::sleep(Duration::from_millis(450));
            idle()?;
            if default_ids().map_err(|_| "Missing roles")? != roles {
                return Err("Audio roles changed".into());
            }
        }
        Ok(())
    }
    #[test]
    fn rejects_an_unpaired_output_or_a_stalled_capture_clock() {
        let guid = "{00000000-0000-0000-0000-000000000123}";
        assert!(valid_render_id(&format!("{{0.0.0.00000000}}.{guid}")));
        assert!(!valid_render_id(&format!("{{0.0.1.00000000}}.{guid}")));
        assert!(!valid_render_id(&format!(
            "{{0.0.0.00000000}}.{guid}\\extra"
        )));
        assert!(realtime_coverage(63840, 16000, 4000));
        assert!(!realtime_coverage(40800, 16000, 4000));
        assert!(!realtime_coverage(88000, 16000, 4000));
        assert!(!realtime_coverage(0, 0, 0));
    }
    #[test]
    fn no_partial_or_invalid_sentence_is_accepted() {
        assert!(accepted(&[0.84, 0.95, 1.]));
        for x in [0., 0.79, f64::NAN, f64::INFINITY] {
            assert!(!accepted(&[1., x, 1.]));
        }
    }
    #[test]
    fn malformed_verification_never_opens_a_device() {
        for a in [
            vec!["--verify-input"],
            vec!["--verify-input", "all", "--synthetic"],
            vec!["--verify-input", "1"],
        ] {
            assert!(
                !cli(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
                    .unwrap()
                    .1
            );
        }
        assert!(run(&[], &AtomicBool::new(true), false, |_| panic!()).is_err());
    }
    #[test]
    fn five_millisecond_blocks_do_not_drift() {
        let reference = Arc::new(
            (0..600)
                .map(|i| ((i * 7) % 19) as f64 / 50.)
                .collect::<Vec<_>>(),
        );
        for rate in [8000, 16000, 22050, 32000, 44100, 48000, 96000] {
            let mut score = PhraseScore::new(reference.clone());
            score.set_rate(rate);
            for i in 0..rate * 3 {
                score.sample(reference[(i * 200 / rate) as usize] as f32);
            }
            assert!(accepted(&score.best().1), "rate: {rate}");
        }
    }
}
