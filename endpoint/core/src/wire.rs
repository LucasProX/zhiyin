//! One writer and independent capture-mode readers. The legacy ABI is
//! output-only. Universal mode adds a separate, per-press microphone ring.
//! No allocation, I/O, blocking, pointers from another process, or COM calls
//! in the callback. Slow clients skip expired audio instead of replaying it.
use crate::mapping::{self, Mapping};
pub use crate::mapping::{capture_guid, current_user_sid, valid_owner_sid};
mod source;
use source::Input;
pub(crate) use source::{Duplex, SourcePage};
use std::{
    io,
    sync::atomic::{
        AtomicU32, AtomicU64,
        Ordering::{AcqRel, Acquire, Relaxed, Release},
    },
};
const MAGIC: u64 = 0x4c494c5400030002;
const HZ: usize = 48000;
const CAP: usize = 10240; // 213ms. Each slot also carries its absolute frame index.
const LEAD: usize = 4800;
const DUPLEX_LEAD: usize = 3072; // 64 ms lead, 42 ms history in the v2 ring
const TTL: u64 = 500;
// During a normal disconnect readers already pass through, but a replacement
// controller must wait until the old one has finished clearing its PCM.
const RETIRING: u64 = 1 << 63;
const OFF: u64 = 0;
const HELD: u64 = 1;
const LIVE: u64 = 2;
const PLAY: u64 = 3;
const MAX: usize = HZ * 45;

#[repr(C, align(64))]
pub(crate) struct Page {
    header: Header,
    pub(crate) frames: [AtomicU64; CAP],
}
#[repr(C)]
pub(crate) struct Header {
    magic: AtomicU64,
    state: AtomicU64,
    heartbeat: AtomicU64,
    start: AtomicU64,
    callbacks: AtomicU64,
    total: AtomicU32,
    published: AtomicU32,
    overruns: AtomicU32,
    completed: [AtomicU64; 4],
    muted: [AtomicU64; 4],
}
impl Header {
    pub fn init(&self) {
        self.magic.store(MAGIC, Release)
    }
    pub fn valid(&self) -> bool {
        self.magic.load(Acquire) == MAGIC
    }
}
/// Activity counters for an external diagnostic. Contains no audio data.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Activity {
    pub connected: bool,
    pub callbacks: bool,
    pub passthrough: bool,
    pub readers: u64,
    pub generation: u64,
}
/// All methods belong to a single controller. There is no public way for a
/// desktop client to connect to a lab DLL through the production namespace.
pub struct Controller {
    map: Mapping,
    state: u64,
    start: u64,
    sent: usize,
    voice: Vec<f32>,
    service: bool,
    input: Input,
}
impl Controller {
    pub fn lab(token: &str) -> io::Result<Self> {
        Self::open(Mapping::lab_create(token)?, false)
    }
    pub fn device(id: &str) -> io::Result<Self> {
        Self::open(Mapping::device_open(id)?, true)
    }
    pub fn universal(id: &str) -> io::Result<Self> {
        Self::open(Mapping::universal_open(id)?, true)
    }
    /// Sequence of APO reader creations. Reusing this existing counter
    /// preserves both shared layouts and permits a controller to invalidate
    /// pending playback when a Bluetooth graph reopens in the idle grace period.
    pub fn reader_generation(&self) -> u64 {
        self.map.source().map_or(0, SourcePage::generation)
    }
    /// Read liveness only. No controller claim, audio access or state update.
    #[doc(hidden)]
    pub fn observe_universal(id: &str) -> io::Result<Activity> {
        let map = Mapping::universal_open(id)?;
        let p = map.page();
        let now = mapping::ms();
        let state = p.state.load(Acquire);
        Ok(Activity {
            connected: map.session_valid()
                && state & 3 != OFF
                && state & RETIRING == 0
                && now.saturating_sub(p.heartbeat.load(Acquire)) < 100,
            callbacks: p.completed.iter().any(|at| {
                let at = at.load(Acquire);
                at != 0 && now.saturating_sub(at) < 80
            }),
            passthrough: state & 3 == LIVE,
            readers: map.source().map_or(0, SourcePage::generation),
            generation: state & !3,
        })
    }
    /// Passive HFP attachment. This opens a pre-existing system mapping
    /// only. No WASAPI activation, microphone stream or graph is created.
    /// Do not claim a stale graph merely because its last handle still exists.
    pub fn follow_universal(id: &str) -> io::Result<Option<Self>> {
        let map = Mapping::universal_open(id)?;
        let now = mapping::ms();
        if !map.page().completed.iter().any(|at| {
            let at = at.load(Acquire);
            at != 0 && now.saturating_sub(at) <= 60
        }) {
            return Ok(None);
        }
        Self::open(map, true).map(Some)
    }
    pub fn lab_universal(token: &str) -> io::Result<Self> {
        Self::open(Mapping::lab_universal(token, true)?, false)
    }
    fn open(map: Mapping, service: bool) -> io::Result<Self> {
        let p = map.page();
        let old = p.state.load(Acquire);
        let now = mapping::ms();
        if old & (RETIRING | 3) != OFF && now.saturating_sub(p.heartbeat.load(Acquire)) < TTL {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let state = ((old & !3).wrapping_add(4) & !RETIRING) | LIVE;
        p.state
            .compare_exchange(old, state, AcqRel, Acquire)
            .map_err(|_| io::Error::from(io::ErrorKind::WouldBlock))?;
        p.heartbeat.store(now, Release);
        if let Some(source) = map.source() {
            if !source.reset(0, 0) {
                let _ = p.state.compare_exchange(state, state & !3, AcqRel, Acquire);
                return Err(io::ErrorKind::WouldBlock.into());
            }
        }
        Ok(Self {
            map,
            state,
            start: 0,
            sent: 0,
            voice: vec![],
            service,
            input: Input::default(),
        })
    }
    /// Opt in for **one** selected input. Other controllers only send mute
    /// commands and translated speech. Enabling mid-press would cut off speech.
    pub fn set_source(&mut self, enable: bool) -> bool {
        if self.map.source().is_none()
            || self.state & 3 == OFF
            || (enable && self.state & 3 != LIVE)
            || self.map.page().state.load(Acquire) != self.state
        {
            return false;
        }
        if !enable {
            self.input.discard(&self.map);
        }
        self.input.enabled = enable;
        true
    }
    pub fn source_level(&self) -> u32 {
        self.input.level
    }
    /// Optional: stop collecting while keeping a separate mute tail.
    pub fn stop_source(&mut self) -> bool {
        if self.state & 3 != HELD || self.map.page().state.load(Acquire) != self.state {
            return false;
        }
        self.input.finish(&self.map, self.state);
        true
    }
    /// One-shot, mono samples at the native rate of the selected capture mode.
    /// Only a successfully released press may hand its phrase to the caller.
    pub fn take_source(&mut self) -> Result<Option<(Vec<f32>, u32)>, String> {
        if self.state & 3 != LIVE {
            return Ok(None);
        }
        if !self.map.session_valid() || self.map.page().state.load(Acquire) != self.state {
            self.input.forget();
            return Err("麦克风连接已更改，本句已丢弃".into());
        }
        self.input.take()
    }
    pub fn callbacks(&self) -> u64 {
        self.map.page().callbacks.load(Acquire)
    }
    /// Modes with completed callbacks in the last 200 ms. A mode that
    /// disconnected during the previous sentence must not remain "active".
    pub fn mode_mask(&self) -> u32 {
        let now = mapping::ms();
        self.map
            .page()
            .completed
            .iter()
            .enumerate()
            .fold(0, |mask, (i, time)| {
                let last = time.load(Acquire);
                if last != 0 && now.saturating_sub(last) <= 200 {
                    mask | (1 << i)
                } else {
                    mask
                }
            })
    }
    /// Acknowledgements apply only to this particular press.
    pub fn held_modes(&self) -> u32 {
        if self.state & 3 != HELD {
            return 0;
        }
        let acknowledged = self
            .map
            .page()
            .muted
            .iter()
            .enumerate()
            .fold(0, |mask, (i, seq)| {
                if seq.load(Acquire) == self.state {
                    mask | (1 << i)
                } else {
                    mask
                }
            });
        self.mode_mask() & acknowledged
    }
    pub fn overruns(&self) -> u32 {
        self.map.page().overruns.load(Acquire)
    }
    fn publish(&mut self, next: u64) -> bool {
        let p = self.map.page();
        if p.state
            .compare_exchange(self.state, next, AcqRel, Acquire)
            .is_err()
        {
            return false;
        }
        self.state = next;
        p.heartbeat.store(mapping::ms(), Release);
        true
    }
    /// Press supersedes any playing sentence. Release permits live sound
    /// immediately while recognition/synthesis runs on another thread.
    pub fn hold(&mut self, held: bool) -> bool {
        if self.state & 3 == OFF {
            return false;
        }
        if self.map.source().is_some() {
            let p = self.map.page();
            if !self.map.session_valid()
                || p.state.load(Acquire) != self.state
                || mapping::ms().saturating_sub(p.heartbeat.load(Acquire)) >= TTL
            {
                self.off();
                return false;
            }
        }
        if (self.state & 3 == HELD) == held {
            if held && self.input.rearm {
                return self.input.begin(&self.map, self.state, self.mode_mask());
            }
            return true;
        }
        let next = if held {
            (self.state & !3).wrapping_add(4) | HELD
        } else {
            self.ticket() | LIVE
        };
        self.voice.clear();
        if held {
            if !self.input.begin(&self.map, next, self.mode_mask()) {
                return false;
            }
        } else {
            self.input.finish(&self.map, self.state);
        }
        self.publish(next)
    }
    /// A shortcut already held at startup must not authorize any samples.
    /// Keep the outputs muted until release without enabling this press.
    pub fn mute_only(&mut self) -> bool {
        let enabled = self.input.enabled;
        self.input.enabled = false;
        let ok = self.hold(true);
        self.input.enabled = enabled;
        ok
    }
    pub fn ticket(&self) -> u64 {
        self.state & !3
    }
    pub fn cancel(&mut self) -> bool {
        self.voice.clear();
        let mode = if self.state & 3 == HELD { HELD } else { LIVE };
        if self.state & 3 != OFF && self.map.page().state.load(Acquire) == self.state {
            self.input.discard(&self.map);
            self.input.rearm = mode == HELD && self.input.enabled;
        }
        self.state & 3 != OFF && self.publish(self.ticket().wrapping_add(4) | mode)
    }
    pub fn speaking(&self) -> bool {
        self.state & 3 == PLAY
    }
    pub fn voice(&mut self, ticket: u64, pcm: Vec<f32>) -> bool {
        if self.state != ticket | LIVE
            || pcm.is_empty()
            || pcm.len() > MAX
            || pcm.iter().any(|v| !v.is_finite())
        {
            return false;
        }
        if self.map.page().state.load(Acquire) != self.state {
            return false;
        }
        self.voice = pcm;
        self.sent = 0;
        let p = self.map.page();
        p.total.store(self.voice.len() as u32, Relaxed);
        p.published.store(0, Release);
        self.start = mapping::ms();
        p.start.store(self.start, Relaxed);
        self.fill(0);
        self.publish(ticket | PLAY)
    }
    fn fill(&mut self, elapsed: usize) {
        let p = self.map.page();
        let frames = self.map.frames();
        let lead = if frames.len() == CAP {
            LEAD
        } else {
            DUPLEX_LEAD
        };
        let end = self.voice.len().min(elapsed.saturating_add(lead));
        for i in self.sent..end {
            let x = self.voice[i].clamp(-1., 1.).to_bits();
            frames[i % frames.len()].store((((i as u64) + 1) << 32) | x as u64, Relaxed);
        }
        self.sent = end;
        p.published.store(end as u32, Release);
    }
    /// Service at least every 30ms from the controller, never the APO thread.
    pub fn tick(&mut self) -> bool {
        let p = self.map.page();
        let now = mapping::ms();
        if self.state & 3 == OFF
            || p.state.load(Acquire) != self.state
            || (self.service && !mapping::is_console())
            || !self.map.session_valid()
            || now.saturating_sub(p.heartbeat.load(Acquire)) >= TTL
        {
            self.off();
            return false;
        }
        p.heartbeat.store(now, Release);
        self.input.drain(&self.map, self.state, now);
        if self.speaking() {
            let elapsed = (now.saturating_sub(self.start) as usize).saturating_mul(HZ / 1000);
            if elapsed > self.voice.len() + HZ / 10 {
                self.voice.clear();
                return self.publish(self.ticket() | LIVE);
            }
            self.fill(elapsed);
        }
        true
    }
    pub fn off(&mut self) {
        if self.state & 3 != OFF {
            let next = self.ticket().wrapping_add(4) | OFF;
            if self.publish(next | RETIRING) {
                self.input.discard(&self.map);
                let p = self.map.page();
                p.published.store(0, Release);
                for frame in self.map.frames() {
                    frame.store(0, Relaxed);
                }
                self.publish(next);
            }
        }
        self.voice.clear();
        self.input.forget();
    }
}
impl Drop for Controller {
    fn drop(&mut self) {
        self.off()
    }
}

use std::sync::{Arc, Mutex, Weak};
pub struct Reader {
    map: Arc<Mapping>,
    rate: usize,
    mode: u32,
    state: u64,
    phase: u64,
    missed: bool,
    source_id: u64,
}
impl Drop for Reader {
    fn drop(&mut self) {
        if let Some(source) = self.map.source() {
            source.detach(self.source_id);
        }
    }
}
impl Reader {
    pub fn lab(token: &str, rate: u32) -> io::Result<Self> {
        Self::new(Arc::new(Mapping::lab_read(token)?), rate, 1)
    }
    pub fn lab_universal(token: &str, rate: u32, mode: u32) -> io::Result<Self> {
        Self::shared_view(format!("lab:{token}"), rate, mode, || {
            Mapping::lab_universal(token, false)
        })
    }
    pub fn universal(id: &str, owner: &str, rate: u32, mode: u32) -> io::Result<Self> {
        let console = mapping::console_id();
        let key = mapping::universal_name(id, owner, console)?;
        Self::shared_view(key, rate, mode, || {
            Mapping::universal_create(id, owner, console)
        })
    }
    fn shared_view(
        key: String,
        rate: u32,
        mode: u32,
        create: impl FnOnce() -> io::Result<Mapping>,
    ) -> io::Result<Self> {
        // Setup/LockForProcess only. Each endpoint pins one view regardless
        // of how many apps and modes the Windows engine has instantiated.
        use std::{collections::HashMap, sync::LazyLock};
        static VIEWS: LazyLock<Mutex<HashMap<String, Weak<Mapping>>>> =
            LazyLock::new(|| Mutex::new(HashMap::new()));
        let mut views = VIEWS.lock().map_err(|_| io::ErrorKind::Other)?;
        views.retain(|_, weak| weak.strong_count() != 0);
        let view = match views.get(&key).and_then(Weak::upgrade) {
            Some(view) => view,
            None => {
                let view = Arc::new(create()?);
                views.insert(key, Arc::downgrade(&view));
                view
            }
        };
        Self::new(view, rate, mode)
    }
    pub fn device(id: &str, ks: &str, rate: u32, mode: u32) -> io::Result<Self> {
        // The USB interface stays the same when Windows regenerates an endpoint.
        // Never return the old endpoint's map to a newly enumerated graph.
        static VIEW: Mutex<(String, Weak<Mapping>)> = Mutex::new((String::new(), Weak::new()));
        let sid = option_env!("LILT_CAPTURE_OWNER").ok_or(io::ErrorKind::PermissionDenied)?;
        if ks.is_empty()
            || !option_env!("LILT_CAPTURE_KS")
                .is_some_and(|expected| ks.eq_ignore_ascii_case(expected))
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let mut slot = VIEW
            .lock()
            .map_err(|_| io::Error::from(io::ErrorKind::Other))?;
        let cached = slot.1.upgrade().filter(|_| slot.0.eq_ignore_ascii_case(id));
        let map = if let Some(m) = cached {
            m
        } else {
            let m = Arc::new(Mapping::device_create(id, sid)?);
            *slot = (id.to_owned(), Arc::downgrade(&m));
            m
        };
        Self::new(map, rate, mode)
    }
    fn new(map: Arc<Mapping>, rate: u32, mode: u32) -> io::Result<Self> {
        if !(8000..=192000).contains(&rate) || !matches!(mode, 1 | 2 | 4 | 8) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let source_id = match map.source() {
            Some(source) => source.allocate_id()?,
            None => 0,
        };
        Ok(Self {
            map,
            rate: rate as usize,
            mode,
            state: 0,
            phase: 0,
            missed: false,
            source_id,
        })
    }
    /// Only the armed universal reader can send pre-mute input upstream.
    /// Each mode has an independent cursor for synthesized output.
    #[inline]
    pub fn process(&mut self, pcm: &mut [f32], channels: usize) {
        if channels == 0 || pcm.is_empty() || !pcm.len().is_multiple_of(channels) {
            return;
        }
        let state = self.map.page().state.load(Acquire);
        let now = mapping::ms();
        let expired = now.saturating_sub(self.map.page().heartbeat.load(Acquire)) >= TTL
            || !self.map.session_valid();
        if expired || state & 3 == OFF {
            if expired && state & 3 == HELD {
                if let Some(source) = self.map.source() {
                    source.expire(state);
                }
            }
            self.state = 0;
        } else if state & 3 == PLAY {
            self.mix(pcm, channels, state, now);
        } else {
            self.state = state;
            if state & 3 == HELD {
                if let Some(source) = self.map.source() {
                    source.push(self, state, now, pcm, channels);
                }
            }
        }
        // Even unity gain, invalid ring metadata and the final playback
        // block pass through a last state check before returning to Windows.
        self.commit(pcm, state, now);
    }

    fn commit(&self, pcm: &mut [f32], before: u64, now: u64) {
        let p = self.map.page();
        let after = p.state.load(Acquire);
        let fresh = now.saturating_sub(p.heartbeat.load(Acquire)) < TTL && self.map.session_valid();
        let mode = self.mode.trailing_zeros() as usize;
        let held = fresh && after & 3 == HELD;
        // On cancellation the mixed samples cannot be unmixed losslessly.
        // Discard only this in-flight block. Never leak a half-held block.
        if held || (fresh && before & 3 == HELD) || (before & 3 == PLAY && before != after) {
            pcm.fill(0.);
        }
        if held {
            p.muted[mode].store(after, Release);
        }
        p.completed[mode].store(now, Release);
        p.callbacks.fetch_add(1, Release);
    }

    fn mix(&mut self, pcm: &mut [f32], channels: usize, state: u64, now: u64) {
        let p = self.map.page();
        let n = p.total.load(Acquire) as usize;
        let end = p.published.load(Acquire) as usize;
        if end > n || n > MAX || end == 0 {
            return;
        }
        let elapsed = now.saturating_sub(p.start.load(Acquire));
        if elapsed > 46_000 {
            return;
        }
        let at = (elapsed * 48) as usize;
        let frames = self.map.frames();
        if self.state != state {
            let history = if frames.len() == CAP {
                HZ / 12
            } else {
                frames.len() - DUPLEX_LEAD
            };
            self.phase = if at > history {
                at as u64 * self.rate as u64
            } else {
                0
            };
            self.state = state;
            self.missed = false;
        }
        let rate = self.rate as u64;
        let pos = (self.phase / rate) as usize;
        if pos >= n {
            return;
        }
        if pos < end.saturating_sub(frames.len()) {
            self.phase = at as u64 * rate;
            p.overruns.fetch_add(1, Relaxed);
        }
        for frame in pcm.chunks_exact_mut(channels) {
            let i = (self.phase / rate) as usize;
            if i >= n {
                break;
            }
            let rem = self.phase % rate;
            let j = if rem != 0 && i + 1 < n { i + 1 } else { i };
            let a = frames[i % frames.len()].load(Relaxed);
            let b = if j == i {
                a
            } else {
                frames[j % frames.len()].load(Relaxed)
            };
            if j >= end || (a >> 32) as usize != i + 1 || (b >> 32) as usize != j + 1 {
                if !self.missed {
                    p.overruns.fetch_add(1, Relaxed);
                    self.missed = true;
                }
                break;
            }
            let a = f32::from_bits(a as u32);
            let b = f32::from_bits(b as u32);
            let x = if rem == 0 {
                a
            } else {
                a + (b - a) * (rem as f32 / rate as f32)
            };
            if x.is_finite() && x.abs() <= 1. {
                for v in frame {
                    *v = (*v + x).clamp(-1., 1.);
                }
            }
            self.phase += HZ as u64;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    // Each synthetic endpoint owns a pinned view. The device build shares a
    // single view across modes and never increases the process lock quota.
    pub(super) static SINGLE_ENDPOINT: Mutex<()> = Mutex::new(());
    pub(super) fn token() -> String {
        static INDEX: AtomicU32 = AtomicU32::new(0);
        format!(
            "{:08x}{:016x}{:08x}",
            std::process::id(),
            mapping::ms(),
            INDEX.fetch_add(1, Relaxed)
        )
    }
    fn fixture() -> (Controller, Reader, Reader) {
        let id = token();
        let ctl = Controller::lab(&id).unwrap();
        let view = Arc::new(Mapping::lab_read(&id).unwrap());
        assert!(Controller::lab(&id).is_err());
        (
            ctl,
            Reader::new(view.clone(), 48000, 1).unwrap(),
            Reader::new(view, 16000, 2).unwrap(),
        )
    }
    #[test]
    fn simultaneous_modes_independent_rates_and_press() {
        let _serial = SINGLE_ENDPOINT.lock().unwrap();
        let (mut c, mut a, mut b) = fixture();
        let mut pcm = [0.25; 12];
        a.process(&mut pcm, 1);
        assert_eq!(pcm, [0.25; 12]);
        let old = c.ticket();
        assert!(c.hold(true));
        a.process(&mut pcm, 1);
        assert_eq!(pcm, [0.; 12]);
        assert!(c.hold(false));
        assert!(!c.voice(old, vec![0.2; 12]));
        assert!(!c.voice(c.ticket(), vec![f32::NAN]));
        let voice: Vec<f32> = (0..12).map(|i| i as f32 / 16.).collect();
        assert!(c.voice(c.ticket(), voice.clone()));
        let mut slow = [0.; 4];
        b.process(&mut slow, 1);
        a.process(&mut pcm, 1);
        assert_eq!(pcm, voice[..]);
        assert_eq!(slow, [0., 3. / 16., 6. / 16., 9. / 16.]);
        c.hold(true);
        a.process(&mut pcm, 1);
        assert_eq!(pcm, [0.; 12]);
        drop(c);
        pcm.fill(0.5);
        a.process(&mut pcm, 1);
        assert_eq!(pcm, [0.5; 12]);
    }
    #[test]
    fn closing_endpoint_clears_voice_before_releasing_ownership() {
        let _serial = SINGLE_ENDPOINT.lock().unwrap();
        let (mut c, mut a, _) = fixture();
        assert!(c.voice(c.ticket(), vec![0.75; 500]));
        let mut pcm = [0.; 8];
        a.process(&mut pcm, 1);
        assert_eq!(pcm, [0.75; 8]);
        c.off();
        let p = c.map.page();
        assert_eq!(p.state.load(Acquire) & (3 | RETIRING), OFF);
        assert_eq!(p.published.load(Acquire), 0);
        assert!(c.map.frames().iter().all(|x| x.load(Relaxed) == 0));
        pcm.fill(0.25);
        a.process(&mut pcm, 1);
        assert_eq!(pcm, [0.25; 8]);
    }
    #[test]
    fn commit_blocks_racing_presses_and_cancelled_audio() {
        let _serial = SINGLE_ENDPOINT.lock().unwrap();
        let (mut c, a, mut b) = fixture();
        let mut pcm = [0.4; 8];
        let before = c.state;
        assert_eq!(c.mode_mask(), 0);
        c.hold(true);
        assert_eq!(c.held_modes(), 0);
        a.commit(&mut pcm, before, mapping::ms());
        assert_eq!(pcm, [0.; 8]);
        assert_eq!(c.held_modes(), 1);
        b.process(&mut pcm, 1);
        assert_eq!(c.held_modes(), 3);
        c.cancel();
        assert_eq!(c.held_modes(), 0);
        c.hold(false);
        assert!(c.voice(c.ticket(), vec![0.25; 8]));
        let play = c.state;
        pcm.fill(0.25);
        c.cancel();
        a.commit(&mut pcm, play, mapping::ms());
        assert_eq!(pcm, [0.; 8]);
        let page = c.map.page();
        page.completed[1].store(mapping::ms().saturating_sub(500), Release);
        assert_eq!(c.mode_mask(), 1);
    }
    #[test]
    fn garbage_frames_are_never_followed_or_amplified() {
        let _serial = SINGLE_ENDPOINT.lock().unwrap();
        let (mut c, mut a, _) = fixture();
        assert!(c.voice(c.ticket(), vec![0.5; 100]));
        c.map.page().published.store(u32::MAX, Release);
        let mut pcm = [0.25; 30];
        a.process(&mut pcm, 1);
        assert_eq!(pcm, [0.25; 30]);
        c.map.page().published.store(100, Release);
        c.map.frames()[0].store((1u64 << 32) | f32::NAN.to_bits() as u64, Release);
        a.process(&mut pcm, 2);
        assert_eq!(pcm[0], 0.25);
        assert_eq!(pcm[2], 0.75);
    }

    pub(super) fn duplex() -> (Controller, Reader, Reader, Reader) {
        let token = token();
        let controller = Controller::lab_universal(&token).unwrap();
        let a = Reader::lab_universal(&token, 48_000, 1).unwrap();
        let b = Reader::lab_universal(&token, 16_000, 2).unwrap();
        let c = Reader::lab_universal(&token, 44_100, 1).unwrap();
        assert!(Arc::ptr_eq(&a.map, &c.map) && Arc::ptr_eq(&b.map, &c.map));
        (controller, a, b, c)
    }
    #[test]
    fn single_publisher_and_independent_output_with_mixed_rates() {
        let _serial = SINGLE_ENDPOINT.lock().unwrap();
        let (mut c, mut a, mut b, mut duplicate) = duplex();
        a.process(&mut [0.9; 200], 1);
        b.process(&mut [0.95; 400], 1);
        assert!(c.set_source(true));
        assert_eq!(c.mode_mask(), 3);
        assert!(c.hold(true));
        let mut ignored = [0.8; 300];
        b.process(&mut ignored, 1);
        assert_eq!(ignored, [0.; 300]);
        let mut original = [0., 0.5, -0.25, -0.75, f32::NAN, 1.];
        a.process(&mut original, 2);
        assert_eq!(original, [0.; 6]);
        duplicate.process(&mut [0.77; 48], 1);
        assert!(c.tick());
        assert_eq!(c.held_modes(), 3);
        assert_eq!(c.source_level(), 50);
        assert_eq!(c.take_source(), Ok(None));
        a.process(&mut [0.125; 1], 1);
        assert!(c.stop_source());
        a.process(&mut [0.87; 240], 1); // mute tail: no more source samples
        assert!(c.hold(false));
        assert_eq!(
            c.take_source(),
            Ok(Some((vec![0.25, -0.5, 0.5, 0.125], 48_000)))
        );
        assert_eq!(c.take_source(), Ok(None));
        assert!(c.voice(c.ticket(), vec![0.25; 24]));
        a.process(&mut original, 2);
        assert_eq!(original, [0.25; 6]);
        let mut mono = [0.; 4];
        b.process(&mut mono, 1);
        assert_eq!(mono, [0.25; 4]);
        assert!(c.hold(true));
        a.process(&mut [0.75; 8], 1);
        assert!(c.hold(false));
        assert_eq!(c.take_source(), Ok(Some((vec![0.75; 8], 48_000))));
    }
    #[test]
    fn v1_and_v2_namespaces_and_legacy_layout_are_independent() {
        let _serial = SINGLE_ENDPOINT.lock().unwrap();
        assert_eq!(std::mem::size_of::<Page>(), 82_048);
        assert_eq!(std::mem::offset_of!(Page, frames), 120);
        let key = token();
        let mut old = Controller::lab(&key).unwrap();
        assert!(!old.set_source(true));
        assert!(old.map.source().is_none());
        assert!(Reader::lab_universal(&key, 48000, 1).is_err());
        let mut new = Controller::lab_universal(&key).unwrap();
        assert!(old.hold(true));
        assert!(new.set_source(true));
        assert_eq!(new.state & 3, LIVE);
        assert!(old.hold(false));
        assert_eq!(old.take_source(), Ok(None));
    }
    #[test]
    fn unselected_devices_never_publish_and_two_mics_are_independent() {
        let _serial = SINGLE_ENDPOINT.lock().unwrap();
        let (mut a, mut r1, _, _) = duplex();
        let (mut b, mut r2, _, _) = duplex();
        assert!(a.set_source(true));
        assert!(a.hold(true) && b.hold(true));
        r1.process(&mut [0.2; 100], 1);
        r2.process(&mut [0.8; 100], 1);
        assert!(!b.set_source(true));
        assert!(a.hold(false) && b.hold(false));
        assert_eq!(a.take_source(), Ok(Some((vec![0.2; 100], 48000))));
        assert_eq!(b.take_source(), Ok(None));
        assert!(a.set_source(false) && b.set_source(true));
        assert!(a.hold(true) && b.hold(true));
        r1.process(&mut [0.4; 100], 1);
        r2.process(&mut [0.7; 100], 1);
        assert!(a.hold(false) && b.hold(false));
        assert_eq!(a.take_source(), Ok(None));
        assert_eq!(b.take_source(), Ok(Some((vec![0.7; 100], 48000))));
    }
    #[test]
    fn cancel_and_rapid_repress_never_replay_old_audio() {
        let _serial = SINGLE_ENDPOINT.lock().unwrap();
        let (mut c, mut a, _, _) = duplex();
        assert!(c.set_source(true));
        assert!(c.hold(true));
        a.process(&mut [0.5; 6], 1);
        assert!(c.tick() && c.cancel());
        let mut ignored = [0.2; 9];
        a.process(&mut ignored, 1);
        assert_eq!(ignored, [0.; 9]);
        assert!(c.hold(true));
        a.process(&mut [0.3; 9], 1);
        assert!(c.hold(false));
        assert_eq!(c.take_source(), Ok(Some((vec![0.3; 9], 48_000))));
        assert!(c.hold(true));
        a.process(&mut [0.6; 9], 1);
        assert!(c.set_source(false));
        assert!(c.hold(false));
        assert_eq!(c.take_source(), Ok(None));
    }
    #[test]
    fn ring_wrap_overrun_and_recovery() {
        let _serial = SINGLE_ENDPOINT.lock().unwrap();
        let (mut c, mut a, _, _) = duplex();
        assert!(c.set_source(true));
        assert!(c.hold(true));
        let mut expected = Vec::new();
        for block in 1..=24 {
            let mut frame = [block as f32 / 32.; 481];
            expected.extend_from_slice(&frame);
            a.process(&mut frame, 1);
            assert!(c.tick());
        }
        assert!(c.hold(false));
        assert_eq!(c.take_source(), Ok(Some((expected, 48000))));
        assert!(c.hold(true));
        for _ in 0..20 {
            let mut frame = [0.25; 480];
            a.process(&mut frame, 1);
            assert_eq!(frame, [0.; 480]);
        }
        assert!(c.tick() && c.hold(false));
        assert!(c.take_source().is_err());
        assert_eq!(c.take_source(), Ok(None));
        assert!(c.hold(true));
        a.process(&mut [0.5; 100], 1);
        assert!(c.hold(false));
        assert_eq!(c.take_source(), Ok(Some((vec![0.5; 100], 48000))));
    }
    #[test]
    fn compact_playback_wraps_and_late_joiners_do_not_replay_a_stale_prefix() {
        let _serial = SINGLE_ENDPOINT.lock().unwrap();
        let (mut c, mut a, mut b, mut late) = duplex();
        let english: Vec<_> = (0..48_000).map(|i| (i % 113) as f32 / 128.).collect();
        assert!(c.voice(c.ticket(), english.clone()));
        for packet in 0..100 {
            let frame = packet * 480;
            // Service the controller only every third packet. A 64 ms
            // lead must bridge 30 ms polling with room for an audio callback.
            if packet % 3 == 0 {
                c.fill(frame);
            }
            let now = c.start + packet as u64 * 10;
            let mut full = [0.; 480];
            a.mix(&mut full, 1, c.state, now);
            assert_eq!(full, english[frame..frame + 480]);
            let mut slow = [0.; 160];
            b.mix(&mut slow, 1, c.state, now);
            assert!(slow
                .iter()
                .enumerate()
                .all(|(i, y)| *y == english[frame + 3 * i]));
            if packet >= 6 {
                let mut resampled = [0.; 441];
                late.mix(&mut resampled, 1, c.state, now);
                assert_eq!(resampled[0], english[frame]);
            }
        }
        assert_eq!(c.overruns(), 0);
        assert!(c.hold(true));
        let mut block = [0.6; 480];
        a.process(&mut block, 1);
        assert_eq!(block, [0.; 480]);
    }
}
