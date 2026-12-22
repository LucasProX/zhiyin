//! One physical input and one VB-CABLE render stream for the entire session.
//! Edge detection and muting share the capture callback. No focus, game,
//! language engine or UI round-trip can open the raw path while a key is held.
use crate::{audio, routing};
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    Device, FromSample, Sample, SampleFormat, SizedSample, Stream, SupportedStreamConfig,
};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, AtomicI32, Ordering::*},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

#[path = "bridge_events.rs"]
mod events;
pub use events::Event;

fn down(key: i32) -> bool {
    unsafe { GetAsyncKeyState(key) < 0 }
}

// Do not expose an arbitrary CPAL device as a microphone. The caller resolves
// the PnP-backed physical endpoint first. Reject duplicates and virtual aliases.
fn acceptable_source(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    !n.trim().is_empty()
        && !n.contains("vb-audio")
        && !n.contains("virtual cable")
        && !n.contains("cable output")
        && !n.contains("cable input")
        && !n.contains("loopback")
        && routing::cable_render_pin(name).is_none()
}
fn endpoints(mic: &str) -> Result<(Device, Device), String> {
    if !acceptable_source(mic) {
        return Err("请连接实体麦克风以免产生回声".into());
    }
    let host = cpal::default_host();
    let mut mics = host
        .input_devices()
        .map_err(|_| "无法读取麦克风列表")?
        .filter(|d| d.name().is_ok_and(|name| name == mic));
    let source = mics.next().ok_or("原来的实体麦克风已断开")?;
    if mics.next().is_some() {
        return Err("检测到同名麦克风，无法确认原来的设备".into());
    }
    let mut lines = host
        .output_devices()
        .map_err(|_| "无法读取播放设备列表")?
        .filter(|d| {
            d.name()
                .is_ok_and(|name| routing::cable_render_pin(&name) == Some(true))
        });
    let destination = lines.next().ok_or("未找到 VB-CABLE 播放端口")?;
    if lines.next().is_some() {
        return Err("有多个同名虚拟线，已停止连接".into());
    }
    Ok((source, destination))
}

/// Fixed upper bound on the live queue. Its working depth is about one
/// callback plus a few milliseconds. The small variable ratio compensates for
/// independent USB and virtual-device clocks without an ever-growing delay.
struct Live {
    samples: VecDeque<f32>,
    max: usize,
    rate: usize,
    position: f64,
    primed: bool,
}
impl Live {
    fn new(rate: usize) -> Self {
        let max = rate / 8;
        Self {
            samples: VecDeque::with_capacity(max),
            max,
            rate,
            position: 0.,
            primed: false,
        }
    }
    fn reset(&mut self) {
        self.samples.clear();
        self.position = 0.;
        self.primed = false;
    }
    fn push(&mut self, x: f32) {
        if self.samples.len() >= self.max {
            // A stalled device must never replay a backlog of old speech.
            self.reset();
        }
        self.samples.push_back(x);
    }
    fn step(&mut self, frames: usize, render_rate: usize) -> Option<f64> {
        let ratio = self.rate as f64 / render_rate as f64;
        let target = ((frames as f64 * ratio).ceil() as usize + self.rate / 150).min(self.max / 2);
        if !self.primed {
            if self.samples.len() < target {
                return None;
            }
            self.primed = true;
        }
        let excess = (self.samples.len() as f64 - target as f64) / self.rate as f64;
        // At most 0.25% speed correction, inaudible on normal speech.
        Some(ratio * (1.0 + (excess * 0.08).clamp(-0.0025, 0.0025)))
    }
    fn next(&mut self, step: f64) -> f32 {
        let Some(&first) = self.samples.front() else {
            self.primed = false;
            self.position = 0.;
            return 0.;
        };
        let second = self.samples.get(1).copied().unwrap_or(first);
        let v = first + (second - first) * self.position as f32;
        self.position += step;
        while self.position >= 1. {
            self.position -= 1.;
            self.samples.pop_front();
        }
        v
    }
}

#[derive(PartialEq, Eq, Debug, Copy, Clone)]
enum Gate {
    Open,
    Held,
    Tail(usize),
    Discard,
    Drain(usize),
}

struct Mixer {
    raw: Live,
    render_rate: usize,
    key_state: Gate,
    recorded: Vec<f32>,
    max_clip: usize,
    play: Vec<f32>,
    cursor: usize,
    // Edge flags coalesce if the app thread stalls. A new press always
    // supersedes old audio, including a release not yet received by the UI.
    pressed: bool,
    released: bool,
    finished: bool,
    limit: bool,
    serial: u64,
    delivered: u64,
    level: u32,
    last_capture: Instant,
    last_render: Instant,
}
impl Mixer {
    fn new(mic_hz: usize, render_rate: usize) -> Self {
        let max_clip = mic_hz * audio::LIMIT;
        Self {
            raw: Live::new(mic_hz),
            render_rate,
            key_state: Gate::Open,
            recorded: Vec::with_capacity(max_clip),
            max_clip,
            play: vec![],
            cursor: 0,
            pressed: false,
            released: false,
            finished: false,
            limit: false,
            serial: 0,
            delivered: 0,
            level: 0,
            last_capture: Instant::now(),
            last_render: Instant::now(),
        }
    }
    fn playing(&self) -> bool {
        self.cursor < self.play.len()
    }
    fn held(&self) -> bool {
        self.key_state != Gate::Open
    }
    fn cancel(&mut self) {
        self.serial = self.serial.wrapping_add(1);
        self.pressed = false;
        self.released = false;
        self.finished = false;
        self.limit = false;
        self.cursor = self.play.len();
        self.recorded.clear();
        if self.held() {
            self.key_state = Gate::Discard;
        }
    }
    fn press(&mut self) {
        self.cancel();
        self.pressed = true;
        self.raw.reset();
        self.key_state = Gate::Held;
    }
    fn queue(&mut self, samples: Vec<f32>) -> Result<(), String> {
        if samples.is_empty() {
            return Err("英语语音为空".into());
        }
        if self.held() || self.serial != self.delivered || self.released {
            return Err("上一句已取消".into());
        }
        self.play = samples;
        self.cursor = 0;
        self.finished = false;
        Ok(())
    }

    /// On release the current packet usually contains the end of the held
    /// phrase. Route everything captured before the observed key-up into the
    /// clip, including already-buffered upstream packets. Later samples go
    /// straight back to the live path, even while translation is running.
    fn capture<T: Sample>(&mut self, data: &[T], channels: usize, pressed: bool, lag: usize)
    where
        f32: FromSample<T>,
    {
        self.last_capture = Instant::now();
        let frames = data.len() / channels;
        match (self.key_state, pressed) {
            (Gate::Open | Gate::Tail(_) | Gate::Drain(_), true) => self.press(),
            (Gate::Held, false) => self.key_state = Gate::Tail(lag.max(frames)),
            (Gate::Discard, false) => {
                // Even when a phrase is discarded, the microphone driver may
                // still deliver packets captured before the button came up.
                self.key_state = Gate::Drain(lag.max(frames));
                self.raw.reset();
            }
            _ => {}
        }
        let mut peak = 0f32;
        for frame in data.chunks_exact(channels) {
            let v = frame.iter().map(|s| s.to_sample::<f32>()).sum::<f32>() / channels as f32;
            let v = if v.is_finite() { v.clamp(-1., 1.) } else { 0. };
            peak = peak.max(v.abs());
            match self.key_state {
                Gate::Open => self.raw.push(v),
                Gate::Discard => {}
                Gate::Drain(n) => {
                    self.key_state = if n <= 1 {
                        Gate::Open
                    } else {
                        Gate::Drain(n - 1)
                    };
                }
                Gate::Held | Gate::Tail(_) => {
                    if self.recorded.len() >= self.max_clip {
                        self.cancel();
                        self.limit = true;
                        continue;
                    }
                    self.recorded.push(v);
                    if let Gate::Tail(n) = self.key_state {
                        if n <= 1 {
                            self.key_state = Gate::Open;
                            self.released = true;
                        } else {
                            self.key_state = Gate::Tail(n - 1)
                        }
                    }
                }
            }
        }
        self.level = (peak.sqrt() * 100.) as u32;
    }
    fn render<T: Sample + FromSample<f32>>(
        &mut self,
        data: &mut [T],
        channels: usize,
        key_down: bool,
    ) {
        self.last_render = Instant::now();
        if self.held() || key_down {
            data.fill(0f32.to_sample::<T>());
            return;
        }
        let step = self.raw.step(data.len() / channels, self.render_rate);
        for frame in data.chunks_exact_mut(channels) {
            let raw = step.map_or(0., |ratio| self.raw.next(ratio));
            let value = if self.playing() {
                let voice = self.play[self.cursor];
                self.cursor += 1;
                if !self.playing() {
                    self.finished = true;
                }
                (voice + raw).clamp(-1., 1.)
            } else {
                raw
            };
            frame.fill(value.to_sample::<T>());
        }
    }
    fn poll(&mut self) -> Option<Event> {
        if std::mem::take(&mut self.pressed) {
            return Some(Event::Pressed);
        }
        if std::mem::take(&mut self.limit) {
            return Some(Event::Limit);
        }
        if std::mem::take(&mut self.released) {
            self.delivered = self.serial;
            return Some(Event::Released(std::mem::replace(
                &mut self.recorded,
                Vec::with_capacity(self.max_clip),
            )));
        }
        if std::mem::take(&mut self.finished) {
            return Some(Event::Finished);
        }
        None
    }
}

struct Shared {
    core: Mutex<Mixer>,
    key: AtomicI32,
    next_key: AtomicI32,
    failed: AtomicBool,
    reported: AtomicBool,
    started_in: AtomicBool,
    started_out: AtomicBool,
}
impl Shared {
    fn key_down(&self) -> bool {
        down(self.key.load(Relaxed))
    }
    fn fault(&self) {
        self.failed.store(true, Release)
    }
}
pub struct Bridge {
    shared: Arc<Shared>,
    in_rate: u32,
    out_rate: u32,
    // Ownership of both streams is the lifetime of the bridge. Capture
    // is released before render, and neither stream survives the object.
    _capture: Stream,
    _render: Stream,
}

fn input<T: SizedSample>(
    d: &Device,
    cfg: &SupportedStreamConfig,
    shared: Arc<Shared>,
) -> Result<Stream, String>
where
    f32: FromSample<T>,
{
    let channels = cfg.channels() as usize;
    let rate = cfg.sample_rate().0;
    let fault = shared.clone();
    d.build_input_stream(
        &cfg.config(),
        move |data: &[T], info| {
            if shared.failed.load(Acquire) {
                return;
            }
            let key = shared.key_down();
            let ts = info.timestamp();
            let lag = ts
                .callback
                .duration_since(&ts.capture)
                .filter(|d| *d <= Duration::from_secs(1))
                .map(|d| (d.as_secs_f64() * rate as f64).ceil() as usize)
                .unwrap_or(0);
            if let Ok(mut core) = shared.core.lock() {
                core.capture(data, channels, key, lag);
                if !core.held() {
                    shared.key.store(shared.next_key.load(Acquire), Release);
                }
                shared.started_in.store(true, Release);
            } else {
                shared.fault()
            }
        },
        move |_| fault.fault(),
        None,
    )
    .map_err(|_| "无法打开实体麦克风，请检查权限或占用情况".into())
}
fn output<T: SizedSample + FromSample<f32>>(
    d: &Device,
    cfg: &SupportedStreamConfig,
    shared: Arc<Shared>,
) -> Result<Stream, String> {
    let channels = cfg.channels() as usize;
    let fault = shared.clone();
    d.build_output_stream(
        &cfg.config(),
        move |data: &mut [T], _| {
            let key = shared.key_down();
            if !shared.failed.load(Acquire) {
                if let Ok(mut core) = shared.core.lock() {
                    core.render(data, channels, key);
                    shared.started_out.store(true, Release);
                    return;
                }
                shared.fault();
            }
            data.fill(0f32.to_sample::<T>());
        },
        move |_| fault.fault(),
        None,
    )
    .map_err(|_| "无法打开虚拟麦克风播放端口".into())
}
impl Bridge {
    pub fn start(mic_name: &str, key: i32) -> Result<Self, String> {
        let (mic, line) = endpoints(mic_name)?;
        let inc = mic
            .default_input_config()
            .map_err(|_| "无法读取当前麦克风的格式")?;
        let out = line
            .default_output_config()
            .map_err(|_| "无法读取虚拟线的格式")?;
        for c in [&inc, &out] {
            if c.channels() == 0 || !(8000..=384000).contains(&c.sample_rate().0) {
                return Err("暂不支持此音频格式".into());
            }
        }
        let in_rate = inc.sample_rate().0;
        let out_rate = out.sample_rate().0;
        let shared = Arc::new(Shared {
            key: AtomicI32::new(key),
            next_key: AtomicI32::new(key),
            failed: AtomicBool::new(false),
            reported: AtomicBool::new(false),
            started_in: AtomicBool::new(false),
            started_out: AtomicBool::new(false),
            core: Mutex::new(Mixer::new(in_rate as usize, out_rate as usize)),
        });
        macro_rules! stream {
            ($fn:ident,$d:ident,$cfg:ident) => {{
                match $cfg.sample_format() {
                    SampleFormat::F32 => $fn::<f32>(&$d, &$cfg, shared.clone()),
                    SampleFormat::I16 => $fn::<i16>(&$d, &$cfg, shared.clone()),
                    SampleFormat::I32 => $fn::<i32>(&$d, &$cfg, shared.clone()),
                    SampleFormat::U16 => $fn::<u16>(&$d, &$cfg, shared.clone()),
                    _ => Err("当前音频采样格式暂不支持".into()),
                }?
            }};
        }
        let capture = stream!(input, mic, inc);
        let render = stream!(output, line, out);
        render.play().map_err(|_| "无法启用 VB-CABLE")?;
        capture.play().map_err(|_| "无法启用实体麦克风")?;
        let start = Instant::now();
        while !shared.started_in.load(Acquire) || !shared.started_out.load(Acquire) {
            if shared.failed.load(Acquire) || start.elapsed() > Duration::from_secs(2) {
                shared.fault();
                return Err("麦克风或虚拟线没有响应，请检查设备连接".into());
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        Ok(Self {
            shared,
            in_rate,
            out_rate,
            _capture: capture,
            _render: render,
        })
    }
    pub fn held(&self) -> bool {
        self.shared.core.lock().is_ok_and(|m| m.held())
    }
    pub fn is_playing(&self) -> bool {
        self.shared.core.lock().is_ok_and(|m| m.playing())
    }
    pub fn level(&self) -> u32 {
        self.shared.core.lock().map_or(0, |m| m.level)
    }
    pub fn set_key(&self, key: i32) {
        self.shared.next_key.store(key, Release);
        if !self.held() {
            self.shared.key.store(key, Release);
        }
    }
    pub fn cancel(&self) {
        if let Ok(mut m) = self.shared.core.lock() {
            m.cancel()
        }
    }
    pub fn play(&self, samples: Vec<f32>, rate: u32) -> Result<(), String> {
        let out = if rate == self.out_rate {
            samples
        } else {
            audio::resample(&samples, rate, self.out_rate)
        };
        let mut m = self.shared.core.lock().map_err(|_| "设备连接中断")?;
        m.queue(out)
    }
    pub fn poll(&self) -> Option<Event> {
        let next = if let Ok(mut m) = self.shared.core.lock() {
            if m.last_capture.elapsed() > Duration::from_secs(2)
                || m.last_render.elapsed() > Duration::from_secs(2)
            {
                self.shared.fault();
            }
            m.poll()
        } else {
            self.shared.fault();
            None
        };
        if self.shared.failed.load(Acquire) {
            if !self.shared.reported.swap(true, AcqRel) {
                return Some(Event::Error("麦克风或虚拟线已断开，语音桥接已停止".into()));
            }
            return None;
        }
        if let Some(Event::Released(clip)) = next {
            return Some(Event::Released(audio::resample(&clip, self.in_rate, 16000)));
        }
        next
    }
}
impl Drop for Bridge {
    fn drop(&mut self) {
        self.shared.fault();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No device opens. Feed synthetic frames through the exact callback
    /// logic, and use disjoint sample amplitudes to identify any raw leakage.
    #[test]
    fn synthetic_microphone_path() {
        let mut m = Mixer::new(48000, 48000);
        let mut buf = [0f32; 960];
        m.capture(&[0.12f32; 960], 1, false, 0);
        m.render(&mut buf, 2, false);
        assert!(buf.iter().all(|s| (*s - 0.12).abs() < 1e-5));
        m.render(&mut buf, 2, true);
        assert!(buf.iter().all(|&s| s == 0.));
        for _ in 0..30 {
            m.capture(&[0.71f32; 480], 1, true, 480);
            m.render(&mut buf, 2, true);
            assert!(buf.iter().all(|&s| s == 0.));
        }
        assert!(matches!(m.poll(), Some(Event::Pressed)));
        // One packet was waiting in the device when the button came up.
        m.capture(&[0.71f32; 480], 1, false, 480);
        m.render(&mut buf, 2, false);
        assert!(buf.iter().all(|&s| s == 0.));
        let Some(Event::Released(clip)) = m.poll() else {
            panic!("missing held clip")
        };
        assert_eq!(clip.len(), 31 * 480);
        let translated_input = audio::resample(&clip, 48000, 16000);
        assert_eq!(translated_input.len(), 4960);
        assert!(translated_input.iter().all(|&s| (s - 0.71).abs() < 1e-5));
        // Speech is normal again even while the offline engine is busy.
        m.capture(&[0.15f32; 960], 1, false, 0);
        m.render(&mut buf, 2, false);
        assert!(buf.iter().all(|s| (*s - 0.15).abs() < 1e-5));
        m.queue(vec![0.27; 480]).unwrap();
        m.capture(&[0.15f32; 480], 1, false, 0);
        m.render(&mut buf, 2, false);
        assert!(buf.iter().all(|s| (*s - 0.42).abs() < 1e-5));
        assert!(matches!(m.poll(), Some(Event::Finished)));
        m.capture(&[0.15f32; 480], 1, false, 0);
        m.render(&mut buf, 2, false);
        assert!(buf.iter().all(|s| (*s - 0.15).abs() < 1e-5));
        assert!(m.poll().is_none());
    }
    #[test]
    fn buffered_tail_and_interruption() {
        let mut m = Mixer::new(48000, 48000);
        m.capture(&[0.5f32; 480], 1, true, 480);
        m.capture(&[0.5f32; 480], 1, false, 912);
        assert!(m.held());
        m.capture(&[0.5f32; 480], 1, false, 480);
        assert_eq!(m.raw.samples.len(), 48);
        assert!(matches!(m.poll(), Some(Event::Pressed)));
        let Some(Event::Released(clip)) = m.poll() else {
            panic!()
        };
        assert_eq!(clip.len(), 480 + 912);
        m.queue(vec![0.6; 12000]).unwrap();
        m.capture(&[0.8f32; 480], 1, true, 480);
        assert!(!m.playing());
        assert!(m.queue(vec![0.9; 500]).is_err());
        m.cancel();
        for _ in 0..3 {
            m.capture(&[0.5f32; 480], 1, true, 480);
        }
        m.capture(&[0.5f32; 480], 1, false, 480);
        assert!(m.raw.samples.is_empty());
        assert!(m.poll().is_none());
    }
    #[test]
    fn timeout_keeps_muting_until_key_up() {
        let mut m = Mixer::new(8000, 48000);
        m.max_clip = 100;
        m.capture(&[0.8f32; 190], 1, true, 190);
        assert!(matches!(m.poll(), Some(Event::Limit)));
        assert!(m.held());
        m.capture(&[0.8f32; 190], 1, true, 190);
        assert!(m.raw.samples.is_empty());
        m.capture(&[0.8f32; 190], 1, false, 190);
        assert!(!m.held());
        assert!(m.raw.samples.is_empty());
        assert!(m.poll().is_none());
    }
    #[test]
    fn live_resampling_does_not_build_up_delay() {
        for rate in [8000, 16000, 44100, 48000, 96000] {
            let mut m = Mixer::new(rate, 48000);
            let mut buf = [0f32; 960];
            let block = vec![0.125f32; rate / 100];
            for i in 0..1000 {
                m.capture(&block, 1, false, 0);
                m.render(&mut buf, 2, false);
                if i > 2 {
                    assert!(buf.iter().all(|s| (*s - 0.125).abs() < 1e-5));
                }
                assert!(m.raw.samples.len() < rate / 25);
            }
        }
    }
    #[test]
    fn reject_virtual_sources() {
        for invalid in [
            "CABLE Output",
            "CABLE In 16 Ch (VB-Audio Virtual Cable)",
            "VB-Audio",
            "CABLE Input",
            "",
        ] {
            assert!(!acceptable_source(invalid));
        }
        assert!(acceptable_source("麦克风 (Star Y360)"));
    }
    #[test]
    fn cancelled_phrase_never_enters_live_path_on_delayed_input() {
        let mut m = Mixer::new(48000, 48000);
        m.capture(&[0.55f32; 480], 1, true, 480);
        m.cancel();
        m.capture(&[0.55f32; 480], 1, false, 1440);
        m.capture(&[0.55f32; 480], 1, false, 1440);
        m.capture(&[0.55f32; 480], 1, false, 1440);
        assert!(!m.held());
        assert!(m.raw.samples.is_empty());
        assert!(m.poll().is_none());
    }
    include!("bridge_virtual_test.rs");
}
