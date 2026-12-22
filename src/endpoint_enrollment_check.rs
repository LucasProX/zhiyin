// Explicit opt-in hardware test. The driver buffer is returned immediately,
// without reading a single sample. Only timing metadata is kept in memory.
use super::super::sample_clock::{SampleClock, TimingPacket};

fn y360_timing(kind: StreamKind) -> Result<(u32, u64, Vec<TimingPacket>), String> {
    if std::env::var("LILT_Y360_ENROLL_TIMING").as_deref() != Ok("1") {
        return Err("Missing opt-in for Y360 timing test".into());
    }
    let _apt = Apartment::open()?;
    let id = source_id()?;
    if !crate::endpoint::devices::preview_id()?.eq_ignore_ascii_case(&id) {
        return Err("Y360 is not the selected preview input".into());
    }
    idle()?;
    let stream = prepare(&id, kind)?;
    let mut packets = Vec::with_capacity(4096);
    idle()?;
    unsafe { stream.client.Start() }.map_err(|e| e.to_string())?;
    let running = Active(&stream.client);
    let start = Instant::now();
    recording_sample(&id)?;
    let mut checked = Instant::now();
    let mut begin = 0;
    while start.elapsed() < Duration::from_millis(10_400) {
        if checked.elapsed() >= Duration::from_millis(500) {
            recording_sample(&id)?;
            checked = Instant::now();
        }
        match unsafe { WaitForSingleObject(stream.signal.0, 20) } {
            WAIT_OBJECT_0 => {}
            WAIT_TIMEOUT => continue,
            _ => return Err(OFFLINE.into()),
        }
        for _ in 0..8 {
            if unsafe { stream.input.GetNextPacketSize() }.map_err(|_| OFFLINE)? == 0 {
                break;
            }
            let mut pkt = TimingPacket {
                pos: 0,
                qpc: 0,
                flags: 0,
                frames: 0,
            };
            let mut unused = std::ptr::null_mut();
            unsafe {
                stream
                    .input
                    .GetBuffer(
                        &mut unused,
                        &mut pkt.frames,
                        &mut pkt.flags,
                        Some(&mut pkt.pos),
                        Some(&mut pkt.qpc),
                    )
                    .map_err(|_| OFFLINE)?;
                if pkt.frames == 0 {
                    break;
                }
                stream
                    .input
                    .ReleaseBuffer(pkt.frames)
                    .map_err(|_| OFFLINE)?;
            }
            if pkt.frames > stream.size || packets.len() >= 20_000 {
                return Err(BAD_FORMAT.into());
            }
            packets.push(pkt);
            if begin == 0 && start.elapsed() >= Duration::from_millis(100) {
                begin = now();
            }
        }
    }
    recording_sample(&id)?;
    let rate = stream.fmt.rate;
    drop(running);
    drop(stream);
    idle()?;
    if packets.is_empty() || begin == 0 {
        return Err(OFFLINE.into());
    }
    Ok((rate, begin, packets))
}

#[test]
#[ignore = "authorized Y360 metadata only, no input sample access"]
fn y360_legacy_enrollment_clock() -> Result<(), String> {
    let (rate, start, packets) = y360_timing(StreamKind::Preview)?;
    let fmt = Format {
        rate,
        channels: 1,
        bytes: 4,
        float: true,
    };
    let mut gate = Gate::default();
    gate.key(true, start);
    gate.key(false, start + 10 * TICKS);
    let (mut warnings, mut bad_time, mut gaps, mut missing, mut resets) = (0, 0, 0, 0, 0);
    let mut next = None;
    let mut detail = Vec::new();
    for (index, pkt) in packets.iter().enumerate() {
        let delta = i128::from(pkt.pos) - i128::from(next.unwrap_or(pkt.pos));
        next = Some(pkt.pos + u64::from(pkt.frames));
        let marked = pkt.flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0;
        let bad = pkt.qpc == 0 || pkt.flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0;
        warnings += u32::from(marked);
        bad_time += u32::from(bad);
        if delta != 0 {
            gaps += 1;
            missing += delta.max(0);
            resets += i32::from(delta < 0);
        }
        if detail.len() < 12 && (marked || bad || delta != 0) {
            detail.push((index, pkt.flags, delta));
        }
        gate.packet(fmt, pkt.qpc, pkt.frames as usize, None, pkt.flags);
    }
    eprintln!("rate={rate} packets={} warnings={warnings} bad_timestamps={bad_time} jumps={gaps} missing_frames={missing} regressions={resets} first_events={detail:?}", packets.len());
    eprintln!(
        "Original gate: {:?}, no samples read",
        gate.ready.map(|r| r.map(|s| s.len()))
    );
    Ok(())
}

// Replay the clock after the device has closed. Every value entering the
// speech path comes from the built-in synthetic Mandarin WAV.
fn replay_sample(
    rate: u32,
    start: u64,
    duration: u64,
    packets: &[TimingPacket],
) -> Result<Vec<f32>, String> {
    let mut gate = Gate::default();
    let mut clock = SampleClock::default();
    let fmt = Format {
        rate,
        bytes: 4,
        channels: 1,
        float: true,
    };
    let demo = crate::audio::resample(&crate::audio::demo()?, 16_000, rate);
    let mut cycle = demo.into_iter().cycle();
    let mut armed = false;
    let mut stopped = false;
    let end = start + duration;
    for pkt in packets {
        if !armed && pkt.qpc >= start && pkt.qpc != u64::MAX {
            gate.key(true, start);
            armed = true;
        }
        if armed
            && !stopped
            && (pkt
                .qpc
                .saturating_add(u64::from(pkt.frames) * TICKS / u64::from(rate))
                >= end)
        {
            gate.key(false, end);
            stopped = true;
        }
        let time = clock.timing(&mut gate, *pkt, rate);
        if let Some(t) = time {
            if gate.start != 0 {
                let data = cycle
                    .by_ref()
                    .take(pkt.frames as usize)
                    .flat_map(f32::to_le_bytes)
                    .collect::<Vec<_>>();
                gate.packet(fmt, t, pkt.frames as usize, Some(&data), 0);
            }
        }
        if let Some(clip) = gate.ready.take() {
            let pcm = crate::audio::resample(&clip?, rate, 16_000);
            let expected = (duration * 16000 / TICKS) as usize;
            if pcm.len().abs_diff(expected) > 320 {
                return Err(format!("duration mismatch {} / {expected}", pcm.len()));
            }
            return crate::personal::profile::prepare(&pcm);
        }
    }
    Err("The sample never reached review".into())
}

#[test]
#[ignore = "authorized Y360 metadata only, synthetic reference for review"]
fn y360_sample_clock_review() -> Result<(), String> {
    let (rate, start, packets) = y360_timing(StreamKind::Enrollment)?;
    let marked = packets
        .iter()
        .filter(|p| {
            p.flags
                & (AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32
                    | AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32)
                != 0
        })
        .count();
    eprintln!(
        "Y360 enrollment: rate={rate}, packets={}, marked={marked}, device closed, no audio read",
        packets.len()
    );
    for duration in [8 * TICKS, 10 * TICKS] {
        let sample = replay_sample(rate, start, duration, &packets)?;
        eprintln!(
            "{}s review: synthetic sample {}ms",
            duration / TICKS,
            sample.len() / 16
        );
        assert!((48_000..=160_000).contains(&sample.len()));
    }
    Ok(())
}

fn mock_packets(rate: u32) -> Vec<TimingPacket> {
    (0..1_080u64)
        .map(|i| TimingPacket {
            qpc: TICKS + i * (TICKS / 100),
            pos: i * u64::from(rate / 100),
            frames: rate / 100,
            flags: 0,
        })
        .collect()
}

#[test]
fn sample_clock_reaches_review_after_startup_noise_and_clock_warnings() -> Result<(), String> {
    for rate in [16_000, 44_100, 48_000] {
        let mut packets = mock_packets(rate);
        packets[0].qpc = 0;
        packets[1].flags = AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32;
        for i in (11..1_030).step_by(7) {
            packets[i].flags = AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32;
            packets[i].qpc += 21_000;
        }
        packets[203].flags = AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32;
        packets[203].qpc = 0;
        packets[203].pos = u64::MAX;
        for duration in [8 * TICKS + 30_000, 10 * TICKS] {
            let clip = replay_sample(rate, TICKS + TICKS / 10, duration, &packets)?;
            assert!((48_000..=160_000).contains(&clip.len()));
        }
    }
    Ok(())
}

#[test]
fn sample_clock_rejects_real_gaps_rewinds_and_long_untrusted_runs() {
    let mut packets = mock_packets(48000);
    for pos in [0, 48001, 48480, u64::MAX] {
        packets[100].pos = pos;
        assert_eq!(
            replay_sample(48000, TICKS + TICKS / 10, 8 * TICKS, &packets).unwrap_err(),
            super::super::sample_clock::INTERRUPTED
        );
    }
    for p in &mut packets[96..110] {
        p.flags = AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32;
    }
    assert_eq!(
        replay_sample(48000, TICKS + TICKS / 10, 8 * TICKS, &packets).unwrap_err(),
        super::super::sample_clock::INTERRUPTED
    );
}

#[test]
fn sample_clock_checks_the_last_uncertain_packet_before_exposing_audio() {
    let mut clock = SampleClock::default();
    let mut gate = Gate::default();
    let fmt = Format {
        rate: 48000,
        bytes: 4,
        channels: 1,
        float: true,
    };
    let packets = mock_packets(48000);
    clock.timing(&mut gate, packets[0], fmt.rate).unwrap();
    gate.key(true, packets[1].qpc);
    gate.key(false, packets[1].qpc + 50_000);
    let mut flagged = packets[1];
    flagged.flags = AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32;
    let time = clock.timing(&mut gate, flagged, fmt.rate).unwrap();
    gate.packet(fmt, time, 480, None, 0);
    assert!(gate.ready.is_none());
    let time = clock.timing(&mut gate, packets[2], fmt.rate).unwrap();
    gate.packet(fmt, time, 480, None, 0);
    assert_eq!(gate.ready.take().unwrap().unwrap().len(), 240);
}
