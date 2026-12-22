//! Physical capture only. A single source feeds the translator. All attached
//! devices acknowledge mute independently and receive the same synthesized PCM.
#[cfg(feature = "universal")]
pub(crate) mod devices;
#[cfg(feature = "universal")]
pub(crate) mod duplex;
mod fleet;
#[cfg(feature = "universal")]
pub(crate) mod notify;
use crate::{
    audio,
    bridge::Event,
    endpoint_raw::{self, Anchor, RawCapture},
};
use fleet::Fleet;
use lilt_endpoint_core::wire::Controller;
use std::{
    cell::RefCell,
    sync::{
        atomic::{
            AtomicBool, AtomicU32,
            Ordering::{Acquire, Release},
        },
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

const COMPONENT: &str = "{DC3B55CB-B040-45E3-8707-2BC829D7B1F4}";
#[cfg(any(not(feature = "universal"), test))]
const NO_EFFECT: &str = "Star Y360 尚未接入 zhiyin 音效组件，系统输入未更改";
const STOPPED: &str = "麦克风音效连接已中断，已停止翻译";
const TAIL: Duration = Duration::from_millis(45);
// A normal packet is about 10 ms. An overdue RAW packet or missing mute
// confirmation must not leave a working microphone silent indefinitely.
const MAX_DRAIN: Duration = Duration::from_millis(300);
const NO_MUTE: &str = "未确认麦克风已静音，本句已放弃，其他应用可能收到原声";
const NO_TAIL: &str = "录音收尾超时，本句已放弃，请重试";
const LOOP: Duration = Duration::from_millis(4);

// Read only the resolved capture endpoint's single MFX registration. This
// is a preflight, never evidence that the graph is actually processing audio.
#[link(name = "advapi32")]
extern "system" {
    fn RegGetValueW(
        key: isize,
        path: *const u16,
        name: *const u16,
        flags: u32,
        ty: *mut u32,
        data: *mut std::ffi::c_void,
        len: *mut u32,
    ) -> i32;
}
pub(crate) fn registered(id: &str) -> bool {
    let Some(guid) = id.strip_prefix("{0.0.1.00000000}.") else {
        return false;
    };
    if guid.len() != 38
        || !guid.starts_with('{')
        || !guid.ends_with('}')
        || !guid[1..37]
            .bytes()
            .all(|b| b.is_ascii_hexdigit() || b == b'-')
    {
        return false;
    }
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let path = wide(&format!(
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Capture\{guid}\FxProperties"
    ));
    let name = wide("{D04E05A6-594B-4FB6-A80D-01AF5EED7D1D},6");
    let mut data = [0u16; 64];
    let mut n = std::mem::size_of_val(&data) as u32;
    let code = unsafe {
        RegGetValueW(
            0x80000002u32 as i32 as isize,
            path.as_ptr(),
            name.as_ptr(),
            2,
            std::ptr::null_mut(),
            data.as_mut_ptr().cast(),
            &mut n,
        )
    };
    code == 0
        && n as usize == (COMPONENT.len() + 1) * 2
        && String::from_utf16_lossy(&data[..COMPONENT.len()]).eq_ignore_ascii_case(COMPONENT)
}

/// Packaging/diagnosis only. Run a locally synthesized phrase through the packaged
/// engine without starting capture, creating a window or touching defaults.
/// A matching registration alone never implies a working audio graph.
pub fn check_installation() {
    let source = endpoint_raw::source_id();
    let present = source.as_ref().is_ok_and(|id| registered(id));
    let engine = crate::speech::ready();
    let fixture = (|| -> Result<String, String> {
        if !engine {
            return Err("本地引擎不完整".into());
        }
        let text = crate::speech::translate(&audio::demo()?)?;
        let (samples, hz) = crate::voice::synthesize(&text)?;
        if hz == 0 || !samples.iter().any(|v| v.is_finite() && v.abs() > 0.01) {
            return Err("本机英语音色不可用".into());
        }
        Ok(text)
    })();
    println!(
        "{}",
        serde_json::json!({
            "profile":"Star Y360",
            "enginePresent":engine,
            "sourceFound":source.is_ok(),
            "effectRegistered":present,
            "sampleTranslation":fixture.as_ref().ok().cloned(),
            "error":fixture.err().or_else(||source.err()),
            "captureStarted":false,
            "graphVerified":false,
        })
    );
}

enum Cmd {
    Cancel(u64),
    Key(i32),
    Play(u64, Vec<f32>),
    #[cfg(feature = "universal")]
    Watch(Vec<Device>),
    #[cfg(all(test, feature = "universal"))]
    Synthetic(Option<Vec<f32>>),
    Stop,
}
#[derive(Default)]
struct Indicators {
    held: AtomicBool,
    playing: AtomicBool,
    level: AtomicU32,
    #[cfg(feature = "universal")]
    active: std::sync::Mutex<Vec<Device>>,
    #[cfg(feature = "universal")]
    phone_output: AtomicU32,
}
struct Notice {
    generation: u64,
    ticket: u64,
    event: Event,
}

// The UI and the gate have separate incoming queues. Mark the cancellation
// synchronously at the UI, so even a release already waiting in that queue
// cannot restart translation. Fatal stream errors always cross the barrier.
#[derive(Default)]
struct Inbox {
    generation: u64,
    delivered: Option<u64>,
    playback: Option<u64>,
}
impl Inbox {
    fn cancel(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.delivered = None;
        self.playback = None;
        self.generation
    }
    fn accept(&mut self, notice: Notice) -> Option<Event> {
        let Notice {
            generation,
            ticket,
            event,
        } = notice;
        if generation != self.generation && !matches!(event, Event::Error(_)) {
            return None;
        }
        match &event {
            Event::PlaybackStarted | Event::PlaybackSkipped | Event::Finished => {
                if self.playback != Some(ticket) {
                    return None;
                }
                if !matches!(event, Event::PlaybackStarted) {
                    self.playback = None;
                }
            }
            Event::Released(_) => {
                self.delivered = Some(ticket);
                self.playback = None;
            }
            _ => {
                self.delivered = None;
                self.playback = None;
            }
        }
        Some(event)
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
struct Device {
    id: String,
    name: String,
    duplex: bool,
    #[cfg(feature = "universal")]
    passive: bool,
}

pub struct EndpointBridge {
    #[cfg(not(feature = "universal"))]
    ids: Vec<String>,
    #[cfg(feature = "universal")]
    attached: Vec<Device>,
    #[cfg(feature = "universal")]
    watch_plan: RefCell<Vec<Device>>,
    #[cfg(feature = "universal")]
    revision: std::cell::Cell<u64>,
    #[cfg(feature = "universal")]
    last_output: std::cell::Cell<u32>,
    #[cfg(feature = "universal")]
    pub(crate) source_muted: std::cell::Cell<bool>,
    #[cfg(not(feature = "universal"))]
    pub(crate) source: String,
    tx: Sender<Cmd>,
    rx: Receiver<Notice>,
    indicators: Arc<Indicators>,
    inbox: RefCell<Inbox>,
    worker: Option<JoinHandle<()>>,
}
impl EndpointBridge {
    pub fn start(key: i32) -> Result<Self, String> {
        #[cfg(feature = "universal")]
        let devices = devices::plan()?;
        #[cfg(not(feature = "universal"))]
        let devices = {
            let id = endpoint_raw::source_id()?;
            if !registered(&id) {
                return Err(NO_EFFECT.into());
            }
            vec![Device {
                id,
                name: "Star Y360".into(),
                duplex: false,
            }]
        };
        Self::start_with(key, devices)
    }
    #[cfg(all(feature = "universal", test))]
    pub(crate) fn passive_trial(id: &str) -> Result<Self, String> {
        let target = devices::plan()?
            .into_iter()
            .find(|d| d.passive && d.id.eq_ignore_ascii_case(id))
            .ok_or("The selected HFP input is unavailable")?;
        // No wired anchors or hotkey for the isolated passive trial.
        Self::start_with(0, vec![target])
    }
    #[cfg(all(test, feature = "universal"))]
    pub(crate) fn synthetic_only(&self, pcm: Option<Vec<f32>>) -> Result<(), String> {
        if self.attached.len() != 1
            || !self.attached[0].passive
            || self.ids().len() != 1
            || self.phone_output() != 1
        {
            return Err("The isolated passive handset is not active".into());
        }
        self.tx
            .send(Cmd::Synthetic(pcm))
            .map_err(|_| STOPPED.to_owned())
    }
    fn start_with(key: i32, devices: Vec<Device>) -> Result<Self, String> {
        #[cfg(not(feature = "universal"))]
        let ids = devices.iter().map(|d| d.id.clone()).collect();
        #[cfg(not(feature = "universal"))]
        let source = devices[0].name.clone();
        #[cfg(feature = "universal")]
        let attached = devices.clone();
        let (tx, actions) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        let (ready, started) = mpsc::sync_channel(1);
        let indicators = Arc::new(Indicators::default());
        let state = indicators.clone();
        let worker = thread::Builder::new()
            .name("Lilt capture".into())
            .spawn(move || {
                let mut ready = Some(ready);
                let result = (|| {
                    #[cfg(feature = "universal")]
                    let wired: Vec<_> = devices.iter().filter(|d| !d.passive).cloned().collect();
                    #[cfg(not(feature = "universal"))]
                    let wired = devices;
                    let anchors = wired
                        .iter()
                        .map(|d| Anchor::start(&d.id))
                        .collect::<Result<Vec<_>, _>>()?;
                    let raw = wired
                        .first()
                        .filter(|d| !d.duplex)
                        .map(|d| RawCapture::start(&d.id))
                        .transpose()?;
                    let mut ctl = Fleet::connect(&wired, &anchors)?;
                    #[cfg(feature = "universal")]
                    {
                        ctl.watch(devices);
                        ctl.follow(false)?;
                        *state.active.lock().unwrap_or_else(|e| e.into_inner()) =
                            ctl.current(&wired);
                    }
                    if ready.take().unwrap().send(Ok(())).is_err() {
                        return Ok(());
                    }
                    let mut gate = Gate::new(key, &state, &events);
                    #[cfg(feature = "universal")]
                    let _phone = duplex::Worker::start(state.clone());
                    let result = gate.run(
                        &mut ctl,
                        raw.as_ref(),
                        &anchors,
                        actions,
                        #[cfg(feature = "universal")]
                        &wired,
                    );
                    ctl.off();
                    if let Some(raw) = raw {
                        raw.cancel();
                    }
                    result
                })();
                if let Err(e) = result {
                    if let Some(reply) = ready {
                        let _ = reply.send(Err(e));
                    } else {
                        let _ = events.send(Notice {
                            generation: 0,
                            ticket: 0,
                            event: Event::Error(e),
                        });
                    }
                }
            })
            .map_err(|_| "无法启动麦克风处理线程")?;
        let result = Self {
            #[cfg(not(feature = "universal"))]
            ids,
            #[cfg(feature = "universal")]
            watch_plan: RefCell::new(attached.clone()),
            #[cfg(feature = "universal")]
            revision: std::cell::Cell::new(1),
            #[cfg(feature = "universal")]
            last_output: std::cell::Cell::new(0),
            #[cfg(feature = "universal")]
            source_muted: std::cell::Cell::new(false),
            #[cfg(feature = "universal")]
            attached,
            #[cfg(not(feature = "universal"))]
            source,
            tx,
            rx,
            worker: Some(worker),
            indicators,
            inbox: RefCell::new(Inbox::default()),
        };
        started
            .recv_timeout(Duration::from_secs(14))
            .map_err(|_| "麦克风连接超时")??;
        Ok(result)
    }
    #[cfg(feature = "universal")]
    pub(crate) fn check_inputs(&self) -> Result<bool, String> {
        let plan = devices::refresh_plan(&self.attached)?;
        let muted = self
            .ids()
            .first()
            .and_then(|id| devices::muted(id))
            .unwrap_or(false);
        let mute_changed = self.source_muted.replace(muted) != muted;
        if mute_changed {
            self.revision.set(self.revision.get().wrapping_add(1));
        }
        if plan == *self.watch_plan.borrow() {
            let output = self.phone_output();
            return Ok(self.last_output.replace(output) != output || mute_changed);
        }
        self.tx
            .send(Cmd::Watch(plan.clone()))
            .map_err(|_| STOPPED.to_owned())?;
        *self.watch_plan.borrow_mut() = plan;
        self.revision.set(self.revision.get().wrapping_add(1));
        Ok(true)
    }
    #[cfg(feature = "universal")]
    pub(crate) fn input_state(&self) -> (usize, usize, u64) {
        let active = self
            .indicators
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let waiting = self
            .watch_plan
            .borrow()
            .iter()
            .filter(|d| d.passive && !active.iter().any(|a| a.id.eq_ignore_ascii_case(&d.id)))
            .count();
        (
            active.len(),
            waiting,
            self.revision.get().wrapping_mul(4) + u64::from(self.phone_output()),
        )
    }
    #[cfg(feature = "universal")]
    pub(crate) fn phone_output(&self) -> u32 {
        self.indicators.phone_output.load(Acquire)
    }
    pub fn ids(&self) -> Vec<String> {
        #[cfg(not(feature = "universal"))]
        {
            self.ids.clone()
        }
        #[cfg(feature = "universal")]
        {
            self.indicators
                .active
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .map(|d| d.id.clone())
                .collect()
        }
    }
    pub(crate) fn source(&self) -> String {
        #[cfg(not(feature = "universal"))]
        {
            self.source.clone()
        }
        #[cfg(feature = "universal")]
        {
            self.indicators
                .active
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .first()
                .map(|d| d.name.clone())
                .unwrap_or_else(|| "等待应用使用蓝牙麦克风".into())
        }
    }
    #[cfg(test)]
    pub fn id(&self) -> String {
        self.ids().into_iter().next().unwrap_or_default()
    }
    pub fn poll(&self) -> Option<Event> {
        loop {
            match self.rx.try_recv() {
                Ok(notice) => {
                    if let Some(event) = self.inbox.borrow_mut().accept(notice) {
                        #[cfg(feature = "universal")]
                        if matches!(&event, Event::InputsChanged) {
                            self.revision.set(self.revision.get().wrapping_add(1));
                        }
                        return Some(event);
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => return Some(Event::Error(STOPPED.into())),
                Err(mpsc::TryRecvError::Empty) => return None,
            }
        }
    }
    pub fn held(&self) -> bool {
        self.indicators.held.load(Acquire)
    }
    pub fn is_playing(&self) -> bool {
        self.indicators.playing.load(Acquire)
    }
    pub fn level(&self) -> u32 {
        self.indicators.level.load(Acquire)
    }
    pub fn cancel(&self) {
        let generation = self.inbox.borrow_mut().cancel();
        let _ = self.tx.send(Cmd::Cancel(generation));
    }
    pub fn set_key(&self, key: i32) {
        let _ = self.tx.send(Cmd::Key(key));
    }
    pub fn play(&self, pcm: Vec<f32>, rate: u32) -> Result<(), String> {
        let ticket = self
            .inbox
            .borrow_mut()
            .delivered
            .take()
            .ok_or("这一句已取消")?;
        if !(8_000..=192_000).contains(&rate)
            || pcm.is_empty()
            || pcm.len() > rate as usize * 45
            || pcm.iter().any(|x| !x.is_finite())
        {
            return Err("英语音频格式异常或超长".into());
        }
        let pcm = audio::resample(&pcm, rate, 48_000);
        self.tx
            .send(Cmd::Play(ticket, pcm))
            .map_err(|_| STOPPED.to_owned())?;
        self.inbox.borrow_mut().playback = Some(ticket);
        Ok(())
    }
}
impl Drop for EndpointBridge {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Stop);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

// Edges are driven here, independently of the UI, SAPI and the model.
// Keep each release's ticket on its event so a delayed UI cannot relabel an
// old translation with the ticket of a phrase that started in the meantime.
enum Capture {
    Discarded,
    Waiting,
    Ready(Vec<f32>),
}
struct Gate<'a> {
    key: i32,
    next_key: i32,
    key_sampled: bool,
    down: bool,
    tail: Option<Instant>,
    capture: Capture,
    mute_deadline: Instant,
    pressed_at: Instant,
    generation: u64,
    state: &'a Indicators,
    events: &'a Sender<Notice>,
}
impl<'a> Gate<'a> {
    fn new(key: i32, state: &'a Indicators, events: &'a Sender<Notice>) -> Self {
        Self {
            key,
            next_key: key,
            key_sampled: false,
            down: false,
            tail: None,
            capture: Capture::Discarded,
            mute_deadline: Instant::now(),
            pressed_at: Instant::now(),
            generation: 0,
            state,
            events,
        }
    }
    fn emit(&self, ticket: u64, event: Event) {
        let _ = self.events.send(Notice {
            generation: self.generation,
            ticket,
            event,
        });
    }
    fn discard(&mut self) {
        if let Capture::Ready(mut clip) = std::mem::replace(&mut self.capture, Capture::Discarded) {
            clip.fill(0.)
        }
        self.state.playing.store(false, Release);
        self.state.level.store(0, Release);
    }
    fn edge(&mut self, ctl: &mut Fleet, down: bool, now: Instant) -> Result<(), String> {
        if self.down == down {
            return Ok(());
        }
        self.down = down;
        if down {
            // A second press during the tail needs its own ticket while
            // remaining muted across the entire transition.
            if self.tail.take().is_some() && !ctl.cancel() || !ctl.hold(true) {
                return Err(STOPPED.into());
            }
            self.discard();
            self.capture = Capture::Waiting;
            self.pressed_at = now;
            self.mute_deadline = now + MAX_DRAIN;
            self.state.held.store(true, Release);
            self.emit(ctl.ticket(), Event::Pressed);
        } else {
            // Stop returning microphone samples on key-up. The output-only
            // mute tail absorbs late packets without extending the phrase.
            if !ctl.stop_source() {
                return Err(STOPPED.into());
            }
            self.tail = Some(now + TAIL);
            self.select_key(self.next_key);
        }
        Ok(())
    }
    fn select_key(&mut self, key: i32) {
        self.next_key = key;
        if !self.down && key != self.key {
            self.key = key;
            self.key_sampled = false;
        }
    }
    fn sample_key(&mut self, ctl: &mut Fleet, raw: Option<&RawCapture>) -> Result<(), String> {
        if ctl.empty() && !self.down {
            self.key_sampled = false;
            return Ok(());
        }
        let down = self.key != 0 && unsafe { GetAsyncKeyState(self.key) < 0 };
        self.sample(ctl, raw, down, Instant::now())
    }
    fn sample(
        &mut self,
        ctl: &mut Fleet,
        raw: Option<&RawCapture>,
        down: bool,
        now: Instant,
    ) -> Result<(), String> {
        if !std::mem::replace(&mut self.key_sampled, true) && down {
            // Already held at startup or after a shortcut change. Mute the
            // outputs but don't accept a phrase until the next fresh press.
            if self.tail.take().is_some() && !ctl.cancel() || !ctl.mute_only() {
                return Err(STOPPED.into());
            }
            self.down = true;
            self.discard();
            if let Some(raw) = raw {
                raw.cancel();
            }
            self.state.held.store(true, Release);
            self.emit(
                ctl.ticket(),
                Event::Rejected("请先松开快捷键，再按住说话".into()),
            );
        } else if down != self.down {
            self.edge(ctl, down, now)?;
            if let Some(raw) = raw.filter(|_| !ctl.duplex && !ctl.empty()) {
                raw.set_held(down);
            }
        }
        Ok(())
    }

    // True requests a RAW reset, keeping timed-out packets out of the next phrase.
    fn flush(&mut self, ctl: &mut Fleet, now: Instant) -> Result<bool, String> {
        let mut reset_raw = false;
        if ctl.duplex
            && !matches!(self.capture, Capture::Discarded)
            && self
                .tail
                .map_or(now, |t| t - TAIL)
                .saturating_duration_since(self.pressed_at)
                > Duration::from_secs(15)
        {
            self.discard();
            if !ctl.cancel() {
                return Err(STOPPED.into());
            }
            self.emit(ctl.ticket(), Event::Limit);
        }
        if !matches!(self.capture, Capture::Discarded) {
            let muted = ctl.muted();
            let expired = self.tail.is_some_and(|up| now >= up + (MAX_DRAIN - TAIL));
            let incomplete = !ctl.duplex && matches!(self.capture, Capture::Waiting);
            if muted {
                self.mute_deadline = now + MAX_DRAIN;
            }
            let no_mute = !muted && (now >= self.mute_deadline || expired);
            if no_mute || (incomplete && expired) {
                self.discard();
                self.emit(
                    ctl.ticket(),
                    Event::Rejected(if muted { NO_TAIL } else { NO_MUTE }.into()),
                );
                if ctl.duplex && !ctl.cancel() {
                    return Err(STOPPED.into());
                }
                reset_raw = true;
            } else if !muted || incomplete {
                return Ok(false);
            }
        }
        if self.tail.is_some_and(|until| now >= until) {
            if !ctl.hold(false) {
                return Err(STOPPED.into());
            }
            self.tail = None;
            self.state.held.store(false, Release);
            #[cfg(feature = "universal")]
            if ctl.duplex && matches!(self.capture, Capture::Waiting) {
                match ctl.finish_source() {
                    Ok(pcm) => self.capture = Capture::Ready(pcm),
                    Err(e) => {
                        self.discard();
                        self.emit(ctl.ticket(), Event::Rejected(e));
                    }
                }
            }
            if let Capture::Ready(clip) = std::mem::replace(&mut self.capture, Capture::Discarded) {
                self.emit(ctl.ticket(), Event::Released(clip))
            }
        }
        Ok(reset_raw)
    }

    fn play(&self, ctl: &mut Fleet, ticket: u64, pcm: Vec<f32>) -> Result<(), String> {
        if self.down || self.tail.is_some() || ticket != ctl.ticket() {
            self.emit(ticket, Event::PlaybackSkipped);
            return Ok(());
        }
        if !ctl.voice(ticket, pcm) {
            return Err("无法送出这句英语，已断开音效组件".into());
        }
        self.state.playing.store(true, Release);
        self.emit(ticket, Event::PlaybackStarted);
        Ok(())
    }
    #[cfg(feature = "universal")]
    fn route_changed(&mut self, ctl: &Fleet, raw: Option<&RawCapture>, wired: &[Device]) {
        self.discard();
        if let Some(raw) = raw {
            raw.cancel();
        }
        *self.state.active.lock().unwrap_or_else(|e| e.into_inner()) = ctl.current(wired);
        self.emit(ctl.ticket(), Event::InputsChanged);
    }
    fn run(
        &mut self,
        ctl: &mut Fleet,
        raw: Option<&RawCapture>,
        anchors: &[Anchor],
        actions: Receiver<Cmd>,
        #[cfg(feature = "universal")] wired: &[Device],
    ) -> Result<(), String> {
        let mut overruns = ctl.overruns();
        loop {
            #[cfg(feature = "universal")]
            if ctl.follow(self.down || self.tail.is_some())? {
                self.route_changed(ctl, raw, wired);
                overruns = ctl.overruns();
            }
            if !ctl.tick() {
                return Err(STOPPED.into());
            }
            if let Some(e) = anchors.iter().find_map(Anchor::poll_error) {
                return Err(e);
            }
            self.sample_key(ctl, raw)?;
            if let Some(result) = raw.and_then(RawCapture::poll) {
                match result {
                    Ok(pcm) if matches!(self.capture, Capture::Waiting) => {
                        self.capture = Capture::Ready(pcm)
                    }
                    Ok(_) => {}
                    Err(e) if e == endpoint_raw::TOO_LONG => {
                        self.discard();
                        self.emit(ctl.ticket(), Event::Limit)
                    }
                    Err(e) if e == endpoint_raw::BAD_TIME || e == endpoint_raw::EMPTY => {
                        self.discard();
                        self.emit(ctl.ticket(), Event::Rejected(e))
                    }
                    Err(e) => return Err(e),
                }
            }
            if self.flush(ctl, Instant::now())? {
                if let Some(raw) = raw {
                    raw.cancel();
                }
            }
            self.state.level.store(ctl.level(raw), Release);
            if ctl.overruns() != overruns {
                overruns = ctl.overruns();
                if !self.down && self.tail.is_none() {
                    if !ctl.cancel() {
                        return Err(STOPPED.into());
                    }
                    self.discard();
                    self.emit(
                        ctl.ticket(),
                        Event::Rejected("音效处理超时，本句译音可能不完整".into()),
                    );
                }
            }
            if !ctl.speaking() && self.state.playing.swap(false, Release) {
                self.emit(ctl.ticket(), Event::Finished);
            }
            match actions.recv_timeout(LOOP) {
                Ok(Cmd::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Ok(Cmd::Key(key)) => self.select_key(key),
                #[cfg(feature = "universal")]
                Ok(Cmd::Watch(devices)) => ctl.watch(devices),
                #[cfg(all(test, feature = "universal"))]
                Ok(Cmd::Synthetic(pcm)) => {
                    if self.key != 0
                        || !wired.is_empty()
                        || !ctl.duplex
                        || ctl.current(wired).len() != 1
                        || ctl.check_before_play(false)?
                        || self.state.phone_output.load(Acquire) != 1
                    {
                        return Err("Unexpected route for the isolated synthetic test".into());
                    }
                    // No press or microphone return. Mute only, release, then
                    // use the normal delivery path for the synthetic phrase.
                    if let Some(voice) = pcm {
                        if !ctl.hold(false) {
                            return Err(STOPPED.into());
                        }
                        self.play(ctl, ctl.ticket(), voice)?;
                    } else if !ctl.mute_only() {
                        return Err(STOPPED.into());
                    }
                }
                Ok(Cmd::Cancel(generation)) => {
                    self.generation = generation;
                    self.discard();
                    if let Some(raw) = raw {
                        raw.cancel();
                    }
                    if !ctl.cancel() {
                        return Err(STOPPED.into());
                    }
                }
                Ok(Cmd::Play(seq, pcm)) => {
                    // A game can reopen HFP between the last poll and the
                    // translator reply. Recheck before publishing any samples.
                    #[cfg(feature = "universal")]
                    if ctl.check_before_play(self.down || self.tail.is_some())? {
                        self.route_changed(ctl, raw, wired);
                        overruns = ctl.overruns();
                    }
                    // Key-down may have raced the wait for this command.
                    self.sample_key(ctl, raw)?;
                    self.play(ctl, seq, pcm)?;
                }
            }
        }
    }
}

#[cfg(all(test, feature = "universal"))]
mod universal_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use lilt_endpoint_core::wire::Reader;
    // The lab reader pins one shared view. Run these fixtures sequentially
    // to stay within the process's default working-set lock quota.
    pub(super) static FIXTURES: std::sync::Mutex<()> = std::sync::Mutex::new(());
    fn fixture() -> (Fleet, Reader) {
        let id = format!(
            "{:032x}",
            unsafe { windows::Win32::System::Com::CoCreateGuid().unwrap() }.to_u128()
        );
        (
            Fleet::lab(vec![Controller::lab(&id).unwrap()], false),
            Reader::lab(&id, 48000).unwrap(),
        )
    }

    #[test]
    fn re_press_during_tail_stays_muted_and_supersedes_old_ticket() {
        let _lock = FIXTURES.lock().unwrap();
        let (mut ctl, mut receiver) = fixture();
        let (tx, rx) = mpsc::channel();
        let state = Indicators::default();
        let mut g = Gate::new(5, &state, &tx);
        let now = Instant::now();
        g.edge(&mut ctl, true, now).unwrap();
        let old = ctl.ticket();
        assert!(matches!(rx.recv().unwrap().event, Event::Pressed));
        g.edge(&mut ctl, false, now).unwrap();
        g.capture = Capture::Ready(vec![0.1; 40]);
        g.flush(&mut ctl, now + TAIL / 2).unwrap();
        assert!(rx.try_recv().is_err());
        let mut pcm = [0.6; 8];
        receiver.process(&mut pcm, 1);
        assert_eq!(pcm, [0.; 8]);
        g.edge(&mut ctl, true, now + TAIL / 2).unwrap();
        assert_ne!(old, ctl.ticket());
        assert!(matches!(rx.recv().unwrap().event, Event::Pressed));
        g.edge(&mut ctl, false, now + TAIL).unwrap();
        g.capture = Capture::Ready(vec![0.2; 50]);
        pcm.fill(0.6);
        receiver.process(&mut pcm, 1);
        assert_eq!(pcm, [0.; 8]);
        g.flush(&mut ctl, now + TAIL * 2).unwrap();
        let Notice {
            ticket: seq,
            event: Event::Released(fresh),
            ..
        } = rx.recv().unwrap()
        else {
            panic!()
        };
        assert_eq!(fresh, vec![0.2; 50]);
        assert_eq!(seq, ctl.ticket());
        assert!(!ctl.voice(old, vec![0.5; 48]));
        pcm.fill(0.6);
        receiver.process(&mut pcm, 1);
        assert_eq!(pcm, [0.6; 8]);
    }
    #[test]
    fn raw_and_mute_ack_are_both_required_before_releasing() {
        let _lock = FIXTURES.lock().unwrap();
        let (mut ctl, mut receiver) = fixture();
        let (tx, rx) = mpsc::channel();
        let state = Indicators::default();
        let mut g = Gate::new(5, &state, &tx);
        let now = Instant::now();
        g.edge(&mut ctl, true, now).unwrap();
        g.edge(&mut ctl, false, now).unwrap();
        assert!(matches!(rx.try_recv().unwrap().event, Event::Pressed));
        let mut packet = [0.4; 16];
        receiver.process(&mut packet, 1);
        assert_eq!(packet, [0.; 16]);
        assert!(!g.flush(&mut ctl, now + TAIL * 2).unwrap());
        assert!(state.held.load(Acquire));
        assert!(rx.try_recv().is_err());
        packet.fill(0.4);
        receiver.process(&mut packet, 1);
        assert_eq!(packet, [0.; 16]);
        g.capture = Capture::Ready(vec![0.25; 240]);
        assert!(!g.flush(&mut ctl, now + TAIL * 3).unwrap());
        assert!(!state.held.load(Acquire));
        assert!(matches!(rx.try_recv().unwrap().event, Event::Released(v) if v.len()==240));
        packet.fill(0.4);
        receiver.process(&mut packet, 1);
        assert_eq!(packet, [0.4; 16]);

        // A complete RAW clip without a new muted callback cannot be sent.
        g.edge(&mut ctl, true, now).unwrap();
        g.edge(&mut ctl, false, now).unwrap();
        assert!(matches!(rx.try_recv().unwrap().event, Event::Pressed));
        g.capture = Capture::Ready(vec![0.5; 240]);
        assert!(!g.flush(&mut ctl, now + TAIL).unwrap());
        assert!(state.held.load(Acquire));
        assert!(g.flush(&mut ctl, now + MAX_DRAIN).unwrap());
        assert!(matches!(rx.try_recv().unwrap().event, Event::Rejected(e) if e == NO_MUTE));
        assert!(!state.held.load(Acquire));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_missing_mute_ack_rejects_once_and_never_unmutes_a_held_key() {
        let _lock = FIXTURES.lock().unwrap();
        let (mut ctl, mut receiver) = fixture();
        let (tx, rx) = mpsc::channel();
        let state = Indicators::default();
        let mut g = Gate::new(5, &state, &tx);
        let now = Instant::now();
        g.edge(&mut ctl, true, now).unwrap();
        assert!(matches!(rx.try_recv().unwrap().event, Event::Pressed));
        assert!(!g.flush(&mut ctl, now + TAIL).unwrap());
        assert!(g.flush(&mut ctl, now + MAX_DRAIN).unwrap());
        assert!(matches!(rx.try_recv().unwrap().event, Event::Rejected(e) if e == NO_MUTE));
        assert!(state.held.load(Acquire));
        let mut packet = [0.7; 8];
        receiver.process(&mut packet, 1);
        assert_eq!(packet, [0.; 8]);
        assert!(!g.flush(&mut ctl, now + MAX_DRAIN * 2).unwrap());
        g.edge(&mut ctl, false, now + MAX_DRAIN * 2).unwrap();
        assert!(!g.flush(&mut ctl, now + MAX_DRAIN * 2 + TAIL).unwrap());
        assert!(!state.held.load(Acquire));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn raw_timeout_drops_only_its_own_phrase_and_reopens_the_mic() {
        let _lock = FIXTURES.lock().unwrap();
        let (mut ctl, mut receiver) = fixture();
        let (tx, rx) = mpsc::channel();
        let state = Indicators::default();
        let mut g = Gate::new(5, &state, &tx);
        let now = Instant::now();
        g.edge(&mut ctl, true, now).unwrap();
        g.edge(&mut ctl, false, now).unwrap();
        assert!(matches!(rx.try_recv().unwrap().event, Event::Pressed));
        let mut packet = [0.3; 8];
        receiver.process(&mut packet, 1);
        assert!(g.flush(&mut ctl, now + MAX_DRAIN).unwrap());
        assert!(matches!(rx.try_recv().unwrap().event, Event::Rejected(e) if e == NO_TAIL));
        assert!(!state.held.load(Acquire));
        packet.fill(0.3);
        receiver.process(&mut packet, 1);
        assert_eq!(packet, [0.3; 8]);
        assert!(!g.flush(&mut ctl, now + MAX_DRAIN * 2).unwrap());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn cancelling_skips_queued_releases_and_stale_playback_but_not_device_errors() {
        let mut inbox = Inbox::default();
        let previous = |event| Notice {
            generation: 0,
            ticket: 12,
            event,
        };
        let generation = inbox.cancel();
        for event in [
            Event::Pressed,
            Event::Released(vec![0.3; 8]),
            Event::PlaybackStarted,
            Event::Finished,
        ] {
            assert!(inbox.accept(previous(event)).is_none());
        }
        assert!(inbox.delivered.is_none());
        let current = |ticket, event| Notice {
            generation,
            ticket,
            event,
        };
        assert!(matches!(
            inbox.accept(current(16, Event::Released(vec![0.3]))),
            Some(Event::Released(_))
        ));
        inbox.playback = inbox.delivered.take();
        assert!(inbox.accept(current(12, Event::PlaybackSkipped)).is_none());
        assert_eq!(inbox.playback, Some(16));
        assert!(matches!(
            inbox.accept(current(16, Event::PlaybackStarted)),
            Some(Event::PlaybackStarted)
        ));
        assert!(matches!(
            inbox.accept(current(16, Event::Finished)),
            Some(Event::Finished)
        ));
        assert!(inbox.playback.is_none());
        assert!(matches!(
            inbox.accept(previous(Event::Error(STOPPED.into()))),
            Some(Event::Error(_))
        ));
    }

    #[test]
    fn every_play_request_gets_an_accept_or_skip_notice() {
        let _lock = FIXTURES.lock().unwrap();
        let (mut ctl, _receiver) = fixture();
        let (tx, rx) = mpsc::channel();
        let state = Indicators::default();
        let g = Gate::new(5, &state, &tx);
        let old = ctl.ticket();
        assert!(ctl.cancel());
        g.play(&mut ctl, old, vec![0.2; 480]).unwrap();
        let skipped = rx.try_recv().unwrap();
        assert!(matches!(skipped.event, Event::PlaybackSkipped));
        assert_eq!(skipped.ticket, old);
        assert!(!state.playing.load(Acquire));
        let current = ctl.ticket();
        g.play(&mut ctl, current, vec![0.2; 480]).unwrap();
        let started = rx.try_recv().unwrap();
        assert!(matches!(started.event, Event::PlaybackStarted));
        assert_eq!(started.ticket, current);
        assert!(state.playing.load(Acquire));
    }

    #[test]
    fn registration_never_accepts_a_speaker_or_alias() {
        assert!(!registered(
            "{0.0.0.00000000}.{01234567-89ab-4cde-8fab-0123456789ab}"
        ));
        assert!(!registered("Star Y360"));
    }
    #[test]
    #[ignore = "only on the original Star Y360, before installation"]
    fn uninstalled_pilot_does_not_start_audio() {
        if std::env::var("LILT_Y360_INIT_ONLY").as_deref() != Ok("1") {
            return;
        }
        let id = endpoint_raw::source_id().unwrap();
        assert!(!registered(&id));
        assert!(matches!(EndpointBridge::start(5),Err(e) if e==NO_EFFECT));
    }
}
