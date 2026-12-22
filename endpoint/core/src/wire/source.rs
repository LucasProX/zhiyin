//! The legacy endpoint transport has no return path. This region exists only
//! in an opt-in, pagefile-backed v2 mapping. Each consumed sample is
//! overwritten immediately. Only the controller retains a complete phrase.
use super::{mapping, Header, Mapping, Reader, HELD, TTL};
use std::{
    io,
    sync::atomic::{
        AtomicU32, AtomicU64,
        Ordering::{AcqRel, Acquire, Relaxed, Release},
    },
    time::{Duration, Instant},
};

const MAGIC: u64 = 0x4c49_4c54_0200_0001;
const CAPACITY: usize = 8192;
const MAX_MS: u64 = 15_150; // 15s plus key sampling, mic packet and mute tail
const GAP_MS: u64 = 200;
const BAD_INPUT: &str = "麦克风回传不连续，本句已丢弃";
const LIMIT: &str = "单次最多 15 秒，请松开按键后重试";
const LOST: &str = "麦克风连接失效，本句已丢弃";

#[repr(C, align(64))]
pub(crate) struct Duplex {
    _header: Header,
    // 106 ms of 48 kHz audio. A compact v2 layout allows two simultaneous
    // locked endpoint views without changing audiodg's working-set quota.
    pub(crate) frames: [AtomicU64; 5120],
    pub(crate) source: SourcePage,
}

#[repr(C, align(64))]
pub(crate) struct SourcePage {
    magic: AtomicU64,
    next_reader: AtomicU64,
    granted: AtomicU64, // exact HELD state, zero outside an authorized press
    publisher: AtomicU64,
    last: AtomicU64,
    mode: AtomicU32,
    rate: AtomicU32,
    consumed: AtomicU32,
    written: AtomicU32,
    fault: AtomicU32,
    writing: AtomicU32,
    frames: [AtomicU32; CAPACITY],
}

struct ReleaseWriter<'a>(&'a SourcePage);
impl Drop for ReleaseWriter<'_> {
    fn drop(&mut self) {
        if self
            .0
            .writing
            .compare_exchange(1, 0, AcqRel, Acquire)
            .is_err()
        {
            // A preempted callback outlived the bounded release wait. No
            // worker will use this phrase. Wipe before any future press.
            self.0.wipe();
            self.0.writing.store(0, Release);
        }
    }
}

impl SourcePage {
    pub(crate) fn init(&self) {
        self.magic.store(MAGIC, Release)
    }
    pub(crate) fn valid(&self) -> bool {
        self.magic.load(Acquire) == MAGIC
    }
    pub(super) fn generation(&self) -> u64 {
        self.next_reader.load(Acquire)
    }
    pub(super) fn allocate_id(&self) -> io::Result<u64> {
        self.next_reader
            .try_update(AcqRel, Acquire, |old| old.checked_add(1))
            .map(|old| old + 1)
            .map_err(|_| io::ErrorKind::InvalidData.into())
    }
    fn try_writer(&self) -> Option<ReleaseWriter<'_>> {
        // Never spin or wait for another instance in the audio callback.
        self.writing.compare_exchange(0, 1, AcqRel, Acquire).ok()?;
        Some(ReleaseWriter(self))
    }
    fn quiesce(&self) -> Option<ReleaseWriter<'_>> {
        // Only called by the desktop worker, at an edge. Disarm before
        // retiring the last in-flight callback. Stop even on corrupt metadata.
        self.granted.store(0, Release);
        let start = Instant::now();
        loop {
            if let Some(guard) = self.try_writer() {
                return Some(guard);
            }
            if start.elapsed() >= Duration::from_millis(4) {
                // If the producer retired at this precise instant, complete
                // the wipe here. Otherwise pass responsibility to its guard.
                let _ = self.writing.compare_exchange(1, 2, AcqRel, Acquire);
                return self.try_writer();
            }
            std::thread::yield_now();
        }
    }
    fn wipe(&self) {
        for x in &self.frames {
            x.store(0, Relaxed);
        }
        self.publisher.store(0, Relaxed);
        self.last.store(0, Relaxed);
        self.mode.store(0, Relaxed);
        self.rate.store(0, Relaxed);
        self.consumed.store(0, Relaxed);
        self.written.store(0, Relaxed);
        self.fault.store(0, Relaxed);
    }
    pub(super) fn reset(&self, grant: u64, mode: u32) -> bool {
        let Some(_exclusive) = self.quiesce() else {
            return false;
        };
        self.wipe();
        self.mode.store(mode, Relaxed);
        self.granted.store(grant, Release);
        true
    }
    pub(super) fn expire(&self, state: u64) {
        // Do not clear a new controller's press during a timeout race.
        if self.granted.load(Acquire) == state {
            if let Some(_exclusive) = self.try_writer() {
                if self
                    .granted
                    .compare_exchange(state, 0, AcqRel, Acquire)
                    .is_ok()
                {
                    self.wipe();
                }
            }
        }
    }
    pub(super) fn detach(&self, reader: u64) {
        if self.granted.load(Acquire) != 0 && self.publisher.load(Acquire) == reader {
            if let Some(_exclusive) = self.try_writer() {
                if self.granted.load(Acquire) != 0 && self.publisher.load(Acquire) == reader {
                    self.fault.store(1, Release);
                }
            }
        }
    }
    #[inline]
    pub(super) fn push(&self, reader: &Reader, state: u64, now: u64, pcm: &[f32], channels: usize) {
        if self.granted.load(Acquire) != state || self.fault.load(Relaxed) != 0 {
            return;
        }
        let wanted = self.mode.load(Relaxed);
        let publisher = self.publisher.load(Acquire);
        if (wanted != 0 && wanted != reader.mode)
            || (publisher != 0 && publisher != reader.source_id)
        {
            return;
        }
        let Some(_exclusive) = self.try_writer() else {
            return;
        };
        if self.granted.load(Acquire) != state || reader.map.page().state.load(Acquire) != state {
            return;
        }
        // One stable producer for the whole press, even when Windows creates
        // two APO instances for the same mode. Never splice a different mic.
        let publisher = self.publisher.load(Relaxed);
        if publisher == 0 {
            self.publisher.store(reader.source_id, Release);
            self.rate.store(reader.rate as u32, Relaxed);
        } else if publisher != reader.source_id {
            return;
        }
        let pos = self.written.load(Relaxed) as usize;
        let read = self.consumed.load(Acquire) as usize;
        let n = pcm.len() / channels;
        let last = self.last.load(Relaxed);
        if read > pos
            || pos - read > CAPACITY
            || n > CAPACITY - (pos - read)
            || pos > u32::MAX as usize - n
            || (last != 0 && now.saturating_sub(last) > GAP_MS)
        {
            self.fault.store(1, Release);
            return;
        }
        for (i, frame) in pcm.chunks_exact(channels).enumerate() {
            let mono = frame
                .iter()
                .map(|v| if v.is_finite() { v.clamp(-1., 1.) } else { 0. })
                .sum::<f32>()
                / channels as f32;
            self.frames[(pos + i) % CAPACITY].store(mono.to_bits(), Relaxed);
        }
        self.last.store(now, Release);
        self.written.store((pos + n) as u32, Release);
    }
}

#[derive(Default)]
pub(super) struct Input {
    pub enabled: bool,
    pub rearm: bool,
    pub level: u32,
    active: bool,
    rate: u32,
    start: u64,
    frames: Vec<f32>,
    fault: Option<&'static str>,
}

impl Input {
    pub fn forget(&mut self) {
        self.active = false;
        self.rearm = false;
        self.level = 0;
        self.rate = 0;
        self.frames.fill(0.);
        self.frames.clear();
        self.fault = None;
    }
    pub fn discard(&mut self, map: &Mapping) {
        if self.active {
            if let Some(s) = map.source() {
                s.reset(0, 0);
            }
        }
        self.forget();
    }
    pub fn begin(&mut self, map: &Mapping, next: u64, modes: u32) -> bool {
        self.forget();
        if !self.enabled {
            return true;
        }
        let Some(s) = map.source() else { return false };
        // Default (the app's anchor) wins. Otherwise choose exactly one
        // active mode. A new graph with no history elects one reader once.
        let mode = modes.isolate_lowest_one();
        if !map.session_valid() || !s.reset(next, mode) {
            return false;
        }
        self.active = true;
        self.start = mapping::ms();
        true
    }
    fn read(&mut self, s: &SourcePage, now: u64) -> Result<(), &'static str> {
        let end = s.written.load(Acquire) as usize;
        let pos = s.consumed.load(Relaxed) as usize;
        let last = s.last.load(Acquire);
        if s.fault.load(Acquire) != 0
            || pos > end
            || end - pos > CAPACITY
            || pos != self.frames.len()
            || now.saturating_sub(if last == 0 { self.start } else { last }) > GAP_MS
        {
            return Err(BAD_INPUT);
        }
        if now.saturating_sub(self.start) > MAX_MS {
            return Err(LIMIT);
        }
        if pos == end {
            return Ok(());
        }
        let rate = s.rate.load(Relaxed);
        if !(8_000..=192_000).contains(&rate) || (self.rate != 0 && rate != self.rate) {
            return Err(BAD_INPUT);
        }
        if end as u64 * 1000 > u64::from(rate) * MAX_MS {
            return Err(LIMIT);
        }
        self.rate = rate;
        let mut peak = 0f32;
        self.frames.reserve(end - pos);
        for i in pos..end {
            let v = f32::from_bits(s.frames[i % CAPACITY].swap(0, Relaxed));
            if !v.is_finite() || v.abs() > 1.0 {
                return Err(BAD_INPUT);
            }
            peak = peak.max(v.abs());
            self.frames.push(v);
        }
        self.level = (peak * 100.).round() as u32;
        s.consumed.store(end as u32, Release);
        Ok(())
    }
    pub fn drain(&mut self, map: &Mapping, state: u64, now: u64) {
        if !self.active {
            return;
        }
        let Some(s) = map.source() else { return };
        let result = if state & 3 != HELD || s.granted.load(Acquire) != state {
            Err(LOST)
        } else {
            self.read(s, now)
        };
        if let Err(reason) = result {
            self.discard(map);
            self.fault = Some(reason);
        }
    }
    pub fn finish(&mut self, map: &Mapping, state: u64) {
        if !self.active {
            return;
        }
        let Some(s) = map.source() else { return };
        let now = mapping::ms();
        if map.page().state.load(Acquire) != state {
            self.forget();
            self.fault = Some(LOST);
            return;
        }
        let valid = map.session_valid()
            && s.granted.load(Acquire) == state
            && now.saturating_sub(map.page().heartbeat.load(Acquire)) < TTL;
        let result = if let Some(_exclusive) = s.quiesce() {
            let outcome = if valid { self.read(s, now) } else { Err(LOST) };
            s.wipe();
            outcome
        } else {
            Err(LOST)
        };
        self.active = false;
        self.level = 0;
        if let Err(reason) = result {
            self.forget();
            self.fault = Some(reason);
        }
    }
    pub fn take(&mut self) -> Result<Option<(Vec<f32>, u32)>, String> {
        if let Some(reason) = self.fault.take() {
            return Err(reason.to_owned());
        }
        if self.frames.is_empty() || self.active {
            return Ok(None);
        }
        Ok(Some((std::mem::take(&mut self.frames), self.rate)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{
        tests::{duplex, token, SINGLE_ENDPOINT},
        Controller,
    };
    fn empty(m: &Mapping) -> bool {
        let p = m.source().unwrap();
        p.granted.load(Acquire) == 0
            && p.written.load(Acquire) == 0
            && p.frames.iter().all(|x| x.load(Acquire) == 0)
    }
    #[test]
    fn no_pcm_before_consent_or_during_tail_and_clean_up_on_shutdown() {
        let _serial = SINGLE_ENDPOINT.lock().unwrap();
        let (mut c, mut a, _, _) = duplex();
        a.process(&mut [0.2; 80], 1);
        assert!(c.hold(true));
        a.process(&mut [0.25; 80], 1);
        assert!(empty(&a.map));
        assert!(c.hold(false) && c.set_source(true));
        a.process(&mut [0.25; 80], 1);
        assert!(empty(&a.map));
        assert!(c.hold(true));
        a.process(&mut [0.2; 80], 1);
        assert!(!empty(&a.map));
        assert!(c.tick());
        let s = a.map.source().unwrap();
        assert!(s.frames.iter().all(|x| x.load(Acquire) == 0));
        a.process(&mut [0.2; 80], 1);
        assert!(c.stop_source());
        let mut tail = [0.9; 80];
        a.process(&mut tail, 1);
        assert_eq!(tail, [0.; 80]);
        assert!(empty(&a.map));
        assert!(c.hold(false));
        assert_eq!(c.take_source(), Ok(Some((vec![0.2; 160], 48_000))));
        assert!(c.hold(true));
        a.process(&mut [0.75; 80], 1);
        drop(c);
        assert!(empty(&a.map));
        let mut after = [0.6; 80];
        a.process(&mut after, 1);
        assert_eq!(after, [0.6; 80]);
    }
    #[test]
    fn expired_or_disappearing_source_discards_the_whole_phrase() {
        let _serial = SINGLE_ENDPOINT.lock().unwrap();
        let (mut c, mut a, mut b, _) = duplex();
        assert!(c.set_source(true) && c.hold(true));
        a.process(&mut [0.4; 32], 1);
        drop(a);
        b.process(&mut [0.5; 32], 1);
        assert!(c.hold(false));
        assert!(c.take_source().is_err());
        assert!(empty(&b.map));
        c.map.page().completed[0].store(0, Release);
        assert!(c.hold(true));
        b.process(&mut [0.5; 32], 1);
        assert!(!empty(&b.map));
        c.map
            .page()
            .heartbeat
            .store(mapping::ms().saturating_sub(501), Release);
        let mut resumed = [0.8; 32];
        b.process(&mut resumed, 1);
        assert_eq!(resumed, [0.8; 32]);
        assert!(empty(&b.map));
        assert!(!c.tick() && !c.hold(false));
        assert_eq!(c.take_source(), Ok(None));
    }
    #[test]
    fn corrupt_cursors_rates_and_samples_cannot_escape_this_press() {
        let _serial = SINGLE_ENDPOINT.lock().unwrap();
        let (mut c, mut a, _, _) = duplex();
        assert!(c.set_source(true));
        for field in 0..4 {
            assert!(c.hold(true));
            a.process(&mut [0.75; 100], 1);
            let s = a.map.source().unwrap();
            match field {
                0 => s.written.store(u32::MAX, Release),
                1 => s.consumed.store(u32::MAX, Release),
                2 => s.rate.store(0, Release),
                _ => s.frames[40].store(f32::NAN.to_bits(), Release),
            }
            assert!(c.tick() && c.hold(false));
            assert!(c.take_source().is_err());
            assert!(empty(&a.map));
        }
    }
    #[test]
    fn preempted_writer_wipes_after_a_bounded_release_timeout() {
        let _serial = SINGLE_ENDPOINT.lock().unwrap();
        let (mut c, mut a, _, _) = duplex();
        assert!(c.set_source(true) && c.hold(true));
        a.process(&mut [0.25; 10], 1);
        let pending = a.map.source().unwrap().try_writer().unwrap();
        assert!(c.hold(false));
        assert!(c.take_source().is_err());
        drop(pending);
        assert!(empty(&a.map));
        assert!(c.hold(true));
        a.process(&mut [0.5; 10], 1);
        assert!(c.hold(false));
        assert_eq!(c.take_source(), Ok(Some((vec![0.5; 10], 48_000))));
    }
    #[test]
    fn frame_limit_allows_fifteen_seconds_and_the_mute_tail() {
        let _serial = SINGLE_ENDPOINT.lock().unwrap();
        let key = token();
        let mut c = Controller::lab_universal(&key).unwrap();
        let mut a = Reader::lab_universal(&key, 8_000, 1).unwrap();
        assert!(c.set_source(true));
        for count in [120_360, 121_201] {
            assert!(c.hold(true));
            for block in vec![0.25; count].chunks_mut(800) {
                a.process(block, 1);
                assert!(c.tick());
                assert!(block.iter().all(|&v| v == 0.));
            }
            assert!(c.hold(false));
            if count == 120_360 {
                assert_eq!(c.take_source().unwrap().unwrap().0.len(), count);
            } else {
                assert_eq!(c.take_source(), Err(LIMIT.to_string()));
            }
            assert!(empty(&a.map));
        }
    }
}
