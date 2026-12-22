// Shared by the non-elevated verifier and the original on-device tests.
// Keep only running statistics and a reference made from synthetic audio.
use lilt_endpoint_core::wire::Controller;
fn default_ids() -> windows::core::Result<Vec<String>> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let mut ids = Vec::new();
        for direction in [eCapture, eRender] {
            for role in [eConsole, eMultimedia, eCommunications] {
                let dev = enumerator.GetDefaultAudioEndpoint(direction, role)?;
                let raw = dev.GetId()?;
                let value = raw.to_string();
                CoTaskMemFree(Some(raw.0.cast()));
                ids.push(value?);
            }
        }
        Ok(ids)
    }
}
#[cfg(feature = "universal")]
#[derive(Debug, Default)]
struct HaloTiming {
    consecutive: u32,
    longest: u32,
    total: u32,
    gaps: u32,
    offsets: u32,
    expected: Option<u64>,
}
#[cfg(feature = "universal")]
impl HaloTiming {
    fn packet(&mut self, frames: u32, position: u64, gap: bool) {
        let missing = self.expected.is_some_and(|p| p != position);
        self.expected = Some(position + u64::from(frames));
        self.total += frames;
        if missing {
            self.offsets += 1;
        }
        if gap {
            self.gaps += 1;
        }
        if missing {
            self.consecutive = 0;
        } else {
            self.consecutive += frames;
            self.longest = self.longest.max(self.consecutive);
        }
    }
}

// Only the expected synthesized sentence and streaming correlations are
// retained. No microphone samples or microphone envelope are stored.
const BLOCK: usize = 240; // 5 ms of the 48 kHz synthesized reference.
#[derive(Clone, Copy, Default)]
struct Moments {
    n: f64,
    x: f64,
    y: f64,
    xx: f64,
    yy: f64,
    xy: f64,
}
impl Moments {
    fn add(&mut self, x: f64, y: f64) {
        self.n += 1.;
        self.x += x;
        self.y += y;
        self.xx += x * x;
        self.yy += y * y;
        self.xy += x * y;
    }
    fn similarity(self) -> f64 {
        let a = self.n * self.xx - self.x * self.x;
        let b = self.n * self.yy - self.y * self.y;
        if a < 1e-9 || b < 1e-9 {
            return 0.;
        }
        (self.n * self.xy - self.x * self.y) / (a * b).sqrt()
    }
}
struct PhraseScore {
    reference: Arc<Vec<f64>>,
    rate: u32,
    phase: u32,
    blocks: usize,
    lags: Box<[[Moments; 3]; 41]>,
    energy: f64,
    frames: usize,
}
fn expected_energy(pcm: &[f32]) -> Arc<Vec<f64>> {
    Arc::new(
        pcm.as_chunks::<BLOCK>()
            .0
            .iter()
            .map(|block| {
                (block.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / BLOCK as f64).sqrt()
            })
            .collect(),
    )
}
impl PhraseScore {
    fn new(reference: Arc<Vec<f64>>) -> Self {
        Self {
            reference,
            rate: 48000,
            phase: 0,
            blocks: 0,
            lags: Box::new([[Moments::default(); 3]; 41]),
            energy: 0.,
            frames: 0,
        }
    }
    #[cfg(feature = "universal")]
    fn set_rate(&mut self, rate: u32) {
        self.rate = rate;
    }
    fn sample(&mut self, value: f32) {
        self.energy += f64::from(value).powi(2);
        self.frames += 1;
        self.phase += 200;
        if self.phase < self.rate {
            return;
        }
        self.phase -= self.rate;
        let measured = (self.energy / self.frames as f64).sqrt();
        self.frames = 0;
        self.energy = 0.;
        let index = self.blocks;
        self.blocks += 1;
        for (delay, stats) in self.lags.iter_mut().enumerate() {
            if delay > index {
                break;
            }
            let pos = index - delay;
            if let Some(&expected) = self.reference.get(pos) {
                stats[3 * pos / self.reference.len()].add(expected, measured);
            }
        }
    }
    fn best(&self) -> (usize, [f64; 3]) {
        let mut best = (0, [0.; 3]);
        let mut max = 0.;
        for (i, windows) in self.lags.iter().enumerate() {
            if windows.iter().map(|s| s.n as usize).sum::<usize>() != self.reference.len() {
                continue;
            }
            let scores = windows.map(Moments::similarity);
            let low = scores.into_iter().fold(1., f64::min);
            if low > max {
                best = (5 * i, scores);
                max = low;
            }
        }
        best
    }
}

const NOTES: [f64; 3] = [900., 1500., 2100.];

// The first long note is deliberately cut short by hold(true). After the
// hold we require three distinct tones in order, not just an increase in RMS.
fn marker(notes: &[f64], ms: usize) -> Vec<f32> {
    let n = 48 * ms;
    let mut pcm = Vec::with_capacity(n * notes.len());
    for &hz in notes {
        for i in 0..n {
            let fade = i.min(n - 1 - i).min(240) as f64 / 240.;
            let angle = std::f64::consts::TAU * hz * i as f64 / 48_000.;
            pcm.push((0.08 * fade * angle.sin()) as f32);
        }
    }
    pcm
}

#[derive(Default)]
struct MarkerDetector {
    // Only running statistics for the current 20 ms window are retained.
    energy: f64,
    sine: f64,
    cosine: f64,
    count: usize,
    streak: usize,
    matched: usize,
}
impl MarkerDetector {
    fn push(&mut self, value: f32, rate: u32) {
        let Some(&hz) = NOTES.get(self.matched) else {
            return;
        };
        let angle = std::f64::consts::TAU * hz * self.count as f64 / f64::from(rate);
        let (s, c) = angle.sin_cos();
        let x = f64::from(value);
        self.sine += x * s;
        self.cosine += x * c;
        self.energy += x * x;
        self.count += 1;
        if self.count < rate as usize / 50 {
            return;
        }
        let n = self.count as f64;
        let power = 2. * (self.sine.powi(2) + self.cosine.powi(2)) / n;
        if power > n * 0.004_f64.powi(2) && power > self.energy * 0.60 {
            self.streak += 1;
            if self.streak == 2 {
                self.matched += 1;
                self.streak = 0;
            }
        } else {
            self.streak = 0;
        }
        self.count = 0;
        self.energy = 0.;
        self.sine = 0.;
        self.cosine = 0.;
    }
}

const BUSY: &str = "检测到其他录音会话或无法核实会话所有者，已停止测试";
fn check_apps(id: &str) -> Result<(), String> {
    let apps = crate::routing::endpoint_apps(&[id.to_owned()])?;
    if !apps.connected.is_empty() {
        return Err(format!(
            "目标麦克风正在由 {} 使用，未发送测试音",
            apps.connected.join("、")
        ));
    }
    if !apps.bypass.is_empty() {
        return Err(format!(
            "{} 正在使用其他录音设备，已暂停测试",
            apps.bypass.join("、")
        ));
    }
    Ok(())
}

// Unlike the UI's friendly app list this rejects system/broker PIDs and
// multi-process sessions too. Refresh the enumeration on every polling pass.
pub(crate) fn private_capture(manager: &IAudioSessionManager2) -> Result<bool, String> {
    let mut own = false;
    unsafe {
        let sessions = manager.GetSessionEnumerator().map_err(|_| BUSY)?;
        for i in 0..sessions.GetCount().map_err(|_| BUSY)? {
            let s = sessions.GetSession(i).map_err(|_| BUSY)?;
            if s.GetState().map_err(|_| BUSY)? != AudioSessionStateActive {
                continue;
            }
            let ctl: IAudioSessionControl2 = s.cast().map_err(|_| BUSY)?;
            let mut pid = 0;
            // GetProcessId can succeed with AUDCLNT_S_NO_SINGLE_PROCESS.
            // The projected wrapper discards that distinction. Accept S_OK only.
            let hr = (ctl.vtable().GetProcessId)(ctl.as_raw(), &mut pid);
            if hr.0 != 0 || pid != std::process::id() {
                return Err(BUSY.into());
            }
            own = true;
        }
    }
    Ok(own)
}

enum ProbeMeter {
    Discard,
    #[cfg(feature = "universal")]
    Stabilizing(HaloTiming),
    Quiet {
        frames: u32,
        peak: f32,
    },
    Notes(MarkerDetector),
    Phrase(PhraseScore),
}
impl ProbeMeter {
    fn frame(&mut self, fmt: Format, data: Option<&[u8]>) {
        match self {
            Self::Discard => {}
            #[cfg(feature = "universal")]
            Self::Stabilizing(_) => {}
            Self::Quiet { frames, peak } => {
                *frames += 1;
                // Check each channel independently. Opposite polarities
                // must not cancel out and pass the mute test.
                if let Some(frame) = data {
                    let mono = Format { channels: 1, ..fmt };
                    for channel in frame.chunks_exact(fmt.bytes) {
                        *peak = peak.max(mono.mono(channel).abs());
                    }
                }
            }
            Self::Notes(detector) => detector.push(data.map_or(0., |p| fmt.mono(p)), fmt.rate),
            Self::Phrase(score) => score.sample(data.map_or(0., |p| fmt.mono(p))),
        }
    }
}

// Borrow WASAPI's packet only until ReleaseBuffer. Never copy input samples
// into the controller or retain a series of samples, even in the test.
fn probe_packets(stream: &Prepared, meter: &mut ProbeMeter) -> Result<(), String> {
    probe_packets_checked(stream, meter, None)
}

#[derive(Default)]
struct PacketContinuity {
    expected: Option<(u64, u64)>,
    origin: Option<(u64, u64)>,
    warnings: u32,
    jitter: u32,
    frames: u64,
    strict: bool,
}
impl PacketContinuity {
    // A Bluetooth transport warning alone does not tell us whether the
    // post-APO client actually lost samples. On an uninterrupted timeline,
    // still require the tone order, quiet window and all phrase segments.
    fn observe(&mut self, pos: u64, stamp: u64, frames: u32, rate: u32, flags: u32) -> bool {
        let warning = flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0;
        // In a two-way Bluetooth stream, Windows can timestamp an unflagged
        // 10 ms packet at a 16 ms scheduling boundary, then catch up on
        // the following packets. Check both the position and the accumulated
        // time rather than treating each change of cadence as lost audio.
        // A transport discontinuity still requires <5 ms corroboration.
        let (base_pos, base_time) = *self.origin.get_or_insert((pos, stamp));
        let expected_stamp = base_time.saturating_add(
            pos.saturating_sub(base_pos).saturating_mul(10_000_000) / u64::from(rate),
        );
        let continuity = stamp != 0
            && flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 == 0
            && stamp.abs_diff(expected_stamp) < 800_000
            && match self.expected {
                Some((next, time)) => {
                    let diff = stamp.abs_diff(time);
                    if diff >= 50_000 {
                        self.jitter += 1;
                    }
                    next == pos && diff < if warning { 50_000 } else { 200_000 }
                }
                None => !warning,
            };
        if !continuity && !self.strict {
            self.origin = Some((pos, stamp));
        }
        if warning {
            self.warnings += 1;
        }
        self.frames += u64::from(frames);
        self.expected = Some((
            pos.saturating_add(u64::from(frames)),
            stamp.saturating_add(u64::from(frames) * 10_000_000 / u64::from(rate)),
        ));
        continuity
    }
}
fn probe_packets_checked(
    stream: &Prepared,
    meter: &mut ProbeMeter,
    mut audit: Option<&mut PacketContinuity>,
) -> Result<(), String> {
    let input = &stream.input;
    let fmt = stream.fmt;
    let stride = fmt.bytes * fmt.channels;
    let fail = |_| OFFLINE;
    for _ in 0..8 {
        if unsafe { input.GetNextPacketSize() }.map_err(fail)? == 0 {
            return Ok(());
        }
        let (mut frames, mut flags) = (0, 0);
        let mut ptr = std::ptr::null_mut();
        let (mut position, mut qpc) = (0, 0);
        unsafe {
            input.GetBuffer(
                &mut ptr,
                &mut frames,
                &mut flags,
                Some(&mut position),
                Some(&mut qpc),
            )
        }
        .map_err(fail)?;
        if frames == 0 {
            return Ok(());
        }
        let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
        let valid = frames <= stream.size && (silent || !ptr.is_null());
        let gap = flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0;
        let measuring = match meter {
            ProbeMeter::Discard => false,
            #[cfg(feature = "universal")]
            ProbeMeter::Stabilizing(stats) => {
                stats.packet(frames, position, gap);
                false
            }
            _ => true,
        };
        let prior = audit.as_deref().and_then(|clock| clock.expected);
        let discontinuity = if let Some(clock) = audit.as_deref_mut() {
            !clock.observe(position, qpc, frames, fmt.rate, flags)
        } else {
            gap
        };
        #[cfg(feature = "universal")]
        if discontinuity {
            if let ProbeMeter::Stabilizing(stats) = meter {
                stats.consecutive = 0;
            }
        }
        let strict = audit.as_deref().is_some_and(|c| c.strict);
        let mut bad = !valid || ((measuring || strict) && discontinuity);
        if !bad && measuring {
            if silent {
                for _ in 0..frames {
                    meter.frame(fmt, None);
                }
            } else {
                let data = unsafe { std::slice::from_raw_parts(ptr, frames as usize * stride) };
                for frame in data.chunks_exact(stride) {
                    if fmt.float
                        && frame
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .any(|p| !f32::from_le_bytes(*p).is_finite())
                    {
                        bad = true;
                        break;
                    }
                    meter.frame(fmt, Some(frame));
                }
            }
        }
        unsafe { input.ReleaseBuffer(frames) }.map_err(fail)?;
        if bad {
            let (frame_gap, time_delta) = prior.map_or((0, 0), |(pos, stamp)| {
                (
                    i128::from(position) - i128::from(pos),
                    (i128::from(qpc) - i128::from(stamp)) / 10,
                )
            });
            return Err(format!(
                "测试期间录音数据无效或不连续 (flags={flags:#x}, frames={frames}, capacity={}, frameGap={frame_gap}, clockDeltaUs={time_delta})",
                stream.size
            ));
        }
    }
    Err("测试录音流积压，已停止".into())
}

struct Probe<'a> {
    id: &'a str,
    manager: &'a IAudioSessionManager2,
    stream: &'a Prepared,
    ctl: Controller,
    checked: Instant,
    target_only: bool,
    cancelled: Option<&'a AtomicBool>,
    continuity: Option<PacketContinuity>,
    replenish: Option<&'a dyn Fn() -> Result<(), String>>,
}
impl Probe<'_> {
    fn guard(&mut self, force: bool) -> Result<(), String> {
        if let Some(poll) = self.replenish {
            poll()?;
        }
        if self.cancelled.is_some_and(|v| v.load(Acquire)) {
            return Err("检测已取消".into());
        }
        if !self.target_only && (force || self.checked.elapsed() >= Duration::from_millis(60)) {
            check_apps(self.id)?;
            if self.cancelled.is_some() {
                // The recording UI may omit broker or multi-process sessions.
                // Refuse if any other endpoint started recording during this test.
                for (dev, id) in crate::routing::capture_devices().map_err(|_| BUSY)? {
                    if id.eq_ignore_ascii_case(self.id) {
                        continue;
                    }
                    let sessions: IAudioSessionManager2 =
                        unsafe { dev.Activate(CLSCTX_ALL, None) }.map_err(|_| BUSY)?;
                    if private_capture(&sessions)? {
                        return Err(BUSY.into());
                    }
                }
            }
            self.checked = Instant::now();
        }
        if !private_capture(self.manager)? {
            return Err(BUSY.into());
        }
        if !self.ctl.tick() {
            return Err("音效控制会话已断开".into());
        }
        Ok(())
    }
    fn poll(&mut self, meter: &mut ProbeMeter) -> Result<(), String> {
        match unsafe { WaitForSingleObject(self.stream.signal.0, 5) } {
            WAIT_OBJECT_0 | WAIT_TIMEOUT => {}
            _ => return Err(OFFLINE.into()),
        }
        self.guard(false)?;
        probe_packets_checked(self.stream, meter, self.continuity.as_mut())
    }
    fn send(&mut self, pcm: Vec<f32>) -> Result<(), String> {
        self.guard(true)?;
        if !self.ctl.voice(self.ctl.ticket(), pcm) {
            return Err("测试提示音未能送出".into());
        }
        Ok(())
    }
    fn receive(&mut self, count: usize, timeout_ms: u64) -> Result<(), String> {
        let start = Instant::now();
        let mut meter = ProbeMeter::Notes(MarkerDetector::default());
        while start.elapsed() < Duration::from_millis(timeout_ms) {
            self.poll(&mut meter)?;
            if matches!(&meter, ProbeMeter::Notes(d) if d.matched >= count) {
                return Ok(());
            }
        }
        let ProbeMeter::Notes(detector) = meter else {
            unreachable!()
        };
        Err(format!(
            "[MFX tones] 在 {timeout_ms} ms 内仅检测到 {} / {count} 段有序测试音",
            detector.matched
        ))
    }
    #[cfg(test)]
    #[allow(dead_code)]
    fn verify(&mut self) -> Result<(), String> {
        let result = self.verify_markers();
        self.ctl.off();
        result.map(|_| ())
    }
    fn verify_markers(&mut self) -> Result<u32, String> {
        let begin = self.ctl.callbacks();
        let overruns = self.ctl.overruns();
        let until = Instant::now() + Duration::from_secs(2);
        while self.ctl.callbacks().wrapping_sub(begin) < 4 || self.ctl.mode_mask() == 0 {
            if Instant::now() >= until {
                return Err(format!(
                    "[MFX callbacks] 2 秒内收到 {} / 4 次新回调，近期模式 {:#x}，未发送测试音",
                    self.ctl.callbacks().wrapping_sub(begin),
                    self.ctl.mode_mask()
                ));
            }
            self.poll(&mut ProbeMeter::Discard)?;
        }
        self.send(marker(&NOTES[..1], 400))?;
        self.receive(1, 340)?;
        self.guard(true)?;
        if !self.ctl.mute_only() {
            return Err("无法启用测试静音".into());
        }
        let held = Instant::now();
        let held_start = self.ctl.callbacks();
        while held.elapsed() < Duration::from_millis(65) {
            self.poll(&mut ProbeMeter::Discard)?;
        }
        let mut quiet = ProbeMeter::Quiet {
            frames: 0,
            peak: 0.,
        };
        let frames = loop {
            if held.elapsed() >= Duration::from_millis(280) {
                return Err("测试静音区间没有足够的音频帧".into());
            }
            self.poll(&mut quiet)?;
            if let ProbeMeter::Quiet { frames, peak } = quiet {
                if peak > 0.0001 {
                    return Err("按住期间检测到非静音信号".into());
                }
                if frames >= self.stream.fmt.rate / 10 {
                    break frames;
                }
            }
        };
        let held_modes = self.ctl.held_modes();
        let held_callbacks = self.ctl.callbacks().wrapping_sub(held_start);
        if held_callbacks < 3 || held_modes == 0 || !self.ctl.hold(false) {
            return Err(format!("[MFX mute] 静音确认失败，{held_callbacks} 次回调，确认模式 {held_modes:#x}，静音帧数 {frames}"));
        }
        self.send(marker(&NOTES, 100))?;
        self.receive(NOTES.len(), 600)?;
        self.guard(true)?;
        if self.ctl.overruns() != overruns {
            return Err(format!(
                "[MFX buffer] 测试过程中出现 {} 次音效缓冲超限",
                self.ctl.overruns().wrapping_sub(overruns)
            ));
        }
        #[cfg(test)]
        eprintln!(
            "MFX verified: {} Hz, {} channels, {} new callbacks, mode mask {:#x}, {} muted frames, 3 ordered tones, no overruns.",
            self.stream.fmt.rate, self.stream.fmt.channels,
            self.ctl.callbacks().wrapping_sub(begin), self.ctl.mode_mask(), frames,
        );
        Ok(frames)
    }
}
