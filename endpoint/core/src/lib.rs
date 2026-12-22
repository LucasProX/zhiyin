//! In-process verification of the endpoint path. One processor per channel
//! group. An unattached effect is a bit-for-bit pass-through.
//!
//! Non-real-time side: hold / heartbeat / take / queue_for, one controller.
//! Real-time side: process, one Windows capture endpoint. It never allocates,
//! waits, queries a key, calls into the language engine, or locks a mutex.
//! This in-process processor is separate from the Windows wire transport.
//! Wire v1 carries synthesized output only. Wire v2 also carries pre-mute
//! input from one authorized endpoint during a press. See wire/source.rs.
#[cfg(windows)]
pub mod binding;
#[cfg(windows)]
mod mapping;
#[cfg(windows)]
pub mod wire;
use std::sync::{
    atomic::{
        AtomicU32, AtomicU64,
        Ordering::{AcqRel, Acquire, Relaxed, Release},
    },
    Arc,
};
const EMPTY: u64 = 0;
fn token(id: u32, n: usize) -> u64 {
    ((id as u64) << 32) | n as u32 as u64
}
fn unpack(v: u64) -> (u32, usize) {
    ((v >> 32) as u32, v as u32 as usize)
}
fn allocate(n: usize) -> Box<[AtomicU32]> {
    (0..n).map(|_| AtomicU32::new(0)).collect()
}

pub struct Shared {
    rate: u32,
    // One bit for key state, remaining bits change on each press. Epoch
    // zero is reserved so that a zero-length clip cannot alias an empty slot.
    key: AtomicU64,
    heartbeat: AtomicU64,
    clip: Box<[AtomicU32]>,
    clip_ready: AtomicU64,
    voice: Box<[AtomicU32]>,
    voice_ready: AtomicU64,
    overrun: AtomicU32,
}

impl Shared {
    pub fn new(rate: u32) -> Self {
        assert!((8_000..=192_000).contains(&rate));
        Self {
            rate,
            key: AtomicU64::new(2),
            heartbeat: AtomicU64::new(1),
            clip: allocate(rate as usize * 15),
            clip_ready: AtomicU64::new(EMPTY),
            voice: allocate(rate as usize * 45),
            voice_ready: AtomicU64::new(EMPTY),
            overrun: AtomicU32::new(0),
        }
    }
    pub fn rate(&self) -> u32 {
        self.rate
    }
    pub fn heartbeat(&self) {
        self.heartbeat.fetch_add(1, Release);
    }
    pub fn hold(&self, down: bool) {
        let old = self.key.load(Acquire);
        if (old & 1 != 0) != down {
            let new = if down {
                let next = ((old >> 1) as u32).wrapping_add(1).max(1);
                ((next as u64) << 1) | 1
            } else {
                old & !1
            };
            self.key.store(new, Release);
        }
        self.heartbeat();
    }
    /// Read a complete held phrase only once, outside the callback.
    pub fn take(&self) -> Option<(u32, Vec<f32>)> {
        let tag = self.clip_ready.load(Acquire);
        if tag == EMPTY {
            return None;
        }
        let (seq, n) = unpack(tag);
        let expected = (seq as u64) << 1;
        if self.key.load(Acquire) != expected || n == 0 || n > self.clip.len() {
            return None;
        }
        let out = self.clip[..n]
            .iter()
            .map(|v| f32::from_bits(v.load(Relaxed)))
            .collect();
        self.clip_ready
            .compare_exchange(tag, EMPTY, AcqRel, Acquire)
            .ok()?;
        (self.key.load(Acquire) == expected).then_some((seq, out))
    }
    pub fn exceeded_limit(&self) -> bool {
        self.overrun.load(Acquire) as u64 == self.key.load(Acquire) >> 1
    }
    /// Intended for the single controller's worker completion event. Reject
    /// a stale translation after a new press, even if its synthesis was slow.
    pub fn queue_for(&self, seq: u32, mono: &[f32]) -> usize {
        let expected = (seq as u64) << 1;
        if self.key.load(Acquire) != expected
            || mono.is_empty()
            || mono.len() > self.voice.len()
            || self.voice_ready.load(Acquire) >> 32 == seq as u64
            || mono.iter().any(|x| !x.is_finite())
        {
            return 0;
        }
        for (d, v) in self.voice.iter().zip(mono) {
            d.store(v.clamp(-1., 1.).to_bits(), Relaxed);
        }
        if self.key.load(Acquire) != expected {
            return 0;
        }
        self.voice_ready.store(token(seq, mono.len()), Release);
        mono.len()
    }
    /// Immediate synthesis and test hosts. Use queue_for for async engines.
    pub fn queue(&self, mono: &[f32]) -> usize {
        self.queue_for((self.key.load(Acquire) >> 1) as u32, mono)
    }
}

#[derive(Default)]
pub struct Processor {
    shared: Option<Arc<Shared>>,
    last_beat: u64,
    elapsed: usize,
    seq: u32,
    captured: usize,
    held: bool,
    invalid: bool,
    cursor: usize,
    expired: u32,
}
impl Processor {
    /// Setup only. No reference-count changes during process().
    pub fn attach(&mut self, shared: Arc<Shared>) {
        *self = Self {
            shared: Some(shared),
            ..Default::default()
        };
    }
    pub fn detach(&mut self) {
        *self = Self::default();
    }
    /// Interleaved channel-preserving capture, prior to the Windows tee.
    /// If the owner has vanished, discard stale speech and restore pass-through.
    pub fn process(&mut self, pcm: &mut [f32], channels: usize) {
        let Some(s) = &self.shared else { return };
        if channels == 0 || pcm.is_empty() || !pcm.len().is_multiple_of(channels) {
            return;
        }
        let beat = s.heartbeat.load(Acquire);
        if beat != self.last_beat {
            self.elapsed = 0;
            self.last_beat = beat;
        }
        let key = s.key.load(Acquire);
        let seq = (key >> 1) as u32;
        if self.elapsed >= s.rate as usize / 2 {
            self.expired = seq;
            self.held = false;
            s.clip_ready.store(EMPTY, Release);
            return;
        }
        self.elapsed = self.elapsed.saturating_add(pcm.len() / channels);
        if self.expired == seq {
            return;
        }
        if self.seq != seq {
            self.seq = seq;
            self.held = false;
            self.cursor = 0;
            self.invalid = false;
            self.captured = 0;
            s.clip_ready.store(EMPTY, Release);
        }
        if key & 1 != 0 {
            self.held = true;
            for f in pcm.chunks_exact_mut(channels) {
                if let Some(d) = s.clip.get(self.captured) {
                    let v =
                        f.iter().copied().filter(|x| x.is_finite()).sum::<f32>() / channels as f32;
                    d.store(v.clamp(-1., 1.).to_bits(), Relaxed);
                    self.captured += 1;
                } else if !self.invalid {
                    self.invalid = true;
                    s.overrun.store(seq, Release);
                }
                f.fill(0.);
            }
            return;
        }
        if self.held {
            self.held = false;
            if !self.invalid && self.captured != 0 {
                s.clip_ready.store(token(seq, self.captured), Release);
            }
        }
        let (which, n) = unpack(s.voice_ready.load(Acquire));
        if which != seq || self.cursor >= n || n > s.voice.len() {
            return;
        }
        for frame in pcm.chunks_exact_mut(channels).take(n - self.cursor) {
            let v = f32::from_bits(s.voice[self.cursor].load(Relaxed));
            self.cursor += 1;
            for ch in frame {
                *ch = (*ch + v).clamp(-1., 1.);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (Arc<Shared>, Processor) {
        let s = Arc::new(Shared::new(8_000));
        let mut p = Processor::default();
        p.attach(s.clone());
        (s, p)
    }
    #[test]
    fn unchanged_unless_held_or_injecting() {
        let (s, mut p) = fixture();
        let mut v = [0.125, -0.25, 0.25, 0.5];
        p.process(&mut v, 2);
        assert_eq!(v, [0.125, -0.25, 0.25, 0.5]);
        s.hold(true);
        p.process(&mut v, 2);
        assert_eq!(v, [0.; 4]);
        assert!(s.take().is_none());
        s.hold(false);
        let mut y = [0.3, -0.2];
        p.process(&mut y, 2);
        assert_eq!(y, [0.3, -0.2]);
        let (epoch, x) = s.take().unwrap();
        assert_eq!(x, [-0.0625, 0.375]);
        assert!(s.take().is_none());
        assert_eq!(s.queue_for(epoch, &[0.25, -0.75]), 2);
        let mut result = [0.125, -0.25, 0.25, -0.5, 0.75, 0.25];
        p.process(&mut result, 2);
        assert_eq!(result, [0.375, 0., -0.5, -1., 0.75, 0.25]);
        p.process(&mut result, 2);
        assert_eq!(result, [0.375, 0., -0.5, -1., 0.75, 0.25]);
    }
    #[test]
    fn unresponsive_owner_resumes_original_and_drops_pending_audio() {
        let (s, mut p) = fixture();
        s.hold(true);
        let mut block = [0.5; 80];
        for _ in 0..50 {
            block.fill(0.5);
            p.process(&mut block, 1);
            assert_eq!(block, [0.; 80]);
        }
        block.fill(0.5);
        p.process(&mut block, 1);
        assert_eq!(block, [0.5; 80]);
        s.hold(false);
        p.process(&mut block, 1);
        assert!(s.take().is_none());
        s.hold(true);
        p.process(&mut block, 1);
        assert_eq!(block, [0.; 80]);
    }
    #[test]
    fn next_press_invalidates_output_and_old_work() {
        let (s, mut p) = fixture();
        s.hold(true);
        p.process(&mut [0.5; 80], 1);
        s.hold(false);
        p.process(&mut [0.; 80], 1);
        let (e, _) = s.take().unwrap();
        assert_eq!(s.queue_for(e, &[0.2; 160]), 160);
        let mut x = [0.; 80];
        p.process(&mut x, 1);
        assert_eq!(x, [0.2; 80]);
        s.hold(true);
        p.process(&mut x, 1);
        assert_eq!(x, [0.; 80]);
        s.hold(false);
        p.process(&mut x, 1);
        assert_eq!(x, [0.; 80]);
        assert_eq!(s.queue_for(e, &[0.4; 32]), 0);
        let (e2, _) = s.take().unwrap();
        assert_ne!(e, e2);
        assert_eq!(s.queue_for(e2, &[0.3; 20]), 20);
    }
    #[test]
    fn over_limit_never_releases_original() {
        let (s, mut p) = fixture();
        s.hold(true);
        for _ in 0..151 {
            let mut x = [0.6; 800];
            s.heartbeat();
            p.process(&mut x, 1);
            assert_eq!(x, [0.; 800]);
        }
        assert!(s.exceeded_limit());
        s.hold(false);
        p.process(&mut [0.; 80], 1);
        assert!(s.take().is_none());
        s.hold(true);
        assert!(!s.exceeded_limit());
    }
}
