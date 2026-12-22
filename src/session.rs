//! A physical source feeds the local translator. The selected build delivers
//! its audio to provisioned capture effects or the legacy cable backend.
#[cfg(feature = "universal")]
use crate::personal::{Source, Stage};
#[cfg(not(feature = "universal"))]
use crate::voice;
use crate::{audio, bridge::Event, routing, speech, UiEvent};
#[cfg(not(feature = "star-pilot"))]
use crate::{bridge::Bridge, defaults, health, setup};
#[cfg(feature = "star-pilot")]
use crate::{
    endpoint::EndpointBridge as Bridge,
    endpoint_raw::{self, RawCapture},
};
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering::*},
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
use tao::event_loop::EventLoopProxy;
use windows::Win32::UI::{
    Input::KeyboardAndMouse::GetAsyncKeyState, WindowsAndMessaging::GetForegroundWindow,
};
#[cfg(feature = "universal")]
mod downloads;
#[cfg(feature = "universal")]
mod enrollment;
#[cfg(feature = "universal")]
use enrollment::{Enrollment, SavedVoice};

pub enum Command {
    #[cfg(feature = "universal")]
    PackProgress(u64, u8),
    #[cfg(feature = "universal")]
    PackDone(u64, Result<(), String>),
    #[cfg(feature = "universal")]
    DevicesChanged,
    #[cfg(feature = "universal")]
    DeviceProgress(String),
    #[cfg(feature = "universal")]
    InventoryReady(u64, crate::adaptive::Inventory),
    #[cfg(feature = "universal")]
    DeviceDone(Result<Value, String>),
    Ui(String),
    #[cfg(feature = "universal")]
    VoiceProgress(u64, Stage),
    #[cfg(feature = "universal")]
    AuditionStarted(u64),
    Ready(u64, Rendered),
    Done(u64, Result<(), String>),
    #[cfg(feature = "star-pilot")]
    TrialOpened(u64, Result<RawCapture, String>),
    #[cfg(not(feature = "star-pilot"))]
    Setup(Result<(), String>),
    Exit,
}

pub(crate) struct Rendered {
    text: String,
    samples: Vec<f32>,
    rate: u32,
    #[cfg(feature = "universal")]
    source: Source,
}

struct Live {
    audio: Bridge,
    #[cfg(not(feature = "star-pilot"))]
    route: defaults::GlobalRoute,
}
#[derive(PartialEq, Eq, Clone, Copy)]
enum Mode {
    Off,
    Test,
    Global,
}

enum Phrase {
    Captured(Vec<f32>),
    Demo,
}

#[cfg(not(feature = "star-pilot"))]
#[derive(Default)]
struct CableSession {
    available: bool,
    error: String,
    recovery: String,
    installing: bool,
    recording: Option<audio::Recording>,
    pressed: bool,
    pointer: bool,
}
#[cfg(feature = "star-pilot")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Trigger {
    Button,
    Shortcut,
    #[cfg(feature = "universal")]
    Enrollment,
}
#[cfg(feature = "star-pilot")]
enum Trial {
    Opening(Trigger),
    Listening(Trigger, RawCapture),
    Draining(RawCapture),
}

// The first foreground sample establishes a baseline. A shortcut already
// held while entering the sheet or switching windows is not a new press.
#[cfg(feature = "star-pilot")]
fn key_edge(last: &mut Option<bool>, down: bool) -> Option<bool> {
    last.replace(down)
        .filter(|prev| *prev != down)
        .map(|_| down)
}

struct Session {
    #[cfg(feature = "universal")]
    downloads: downloads::Downloads,
    #[cfg(feature = "universal")]
    enrollment: Option<Enrollment>,
    #[cfg(feature = "universal")]
    maintenance: Maintenance,
    #[cfg(feature = "universal")]
    output: OutputSettings,
    hwnd: isize,
    #[cfg(feature = "star-pilot")]
    trial: Option<Trial>,
    #[cfg(feature = "star-pilot")]
    last_key: Option<bool>,
    proxy: EventLoopProxy<UiEvent>,
    tx: Sender<Command>,
    #[cfg(not(feature = "star-pilot"))]
    cable: CableSession,
    mode: Mode,
    live: Option<Live>,
    connected: Vec<String>,
    bypass: Vec<String>,
    check_error: String,
    devices: Value,
    key: i32,
    engine: bool,
    last_meter: Instant,
    since: Instant,
    job: u64,
    active: Arc<AtomicBool>,
    phase: &'static str,
    text: String,
    last_scan: Instant,
    mic: String,
    error: String,
    #[cfg(feature = "star-pilot")]
    endpoint_issue: String,
}
fn preference() -> Option<std::path::PathBuf> {
    Some(
        std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("Lilt")
            .join("key.txt"),
    )
}
fn configured_key() -> i32 {
    match preference()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .as_deref()
    {
        Some("F8") => 0x77,
        Some("M5") => 6,
        _ => 5,
    }
}

fn valid_job(id: u64, current: u64, enabled: bool, held: bool) -> bool {
    id == current && enabled && !held
}
pub fn start(
    hwnd: isize,
    proxy: EventLoopProxy<UiEvent>,
) -> (Sender<Command>, thread::JoinHandle<()>) {
    let (tx, rx) = mpsc::channel();
    let to_worker = tx.clone();
    let handle = thread::spawn(move || {
        let mut s = Session {
            #[cfg(feature = "universal")]
            downloads: downloads::Downloads::new(),
            #[cfg(feature = "universal")]
            enrollment: None,
            #[cfg(feature = "universal")]
            maintenance: Maintenance::default(),
            #[cfg(feature = "universal")]
            output: OutputSettings::read(),
            proxy,
            tx: to_worker,
            #[cfg(not(feature = "star-pilot"))]
            cable: CableSession::default(),
            hwnd,
            #[cfg(feature = "star-pilot")]
            trial: None,
            #[cfg(feature = "star-pilot")]
            last_key: None,
            mode: Mode::Off,
            live: None,
            connected: vec![],
            bypass: vec![],
            check_error: String::new(),
            key: configured_key(),
            engine: false,
            devices: Value::Null,
            job: 0,
            active: Arc::new(AtomicBool::new(false)),
            phase: "idle",
            text: String::new(),
            last_scan: Instant::now(),
            last_meter: Instant::now(),
            since: Instant::now(),
            mic: String::new(),
            error: String::new(),
            #[cfg(feature = "star-pilot")]
            endpoint_issue: String::new(),
        };
        #[cfg(not(feature = "star-pilot"))]
        if !cfg!(feature = "preview") {
            s.recover();
            if s.cable.recovery.is_empty() {
                if let Err(e) = health::finish_install() {
                    s.error = e;
                }
            }
        }
        s.scan();
        #[cfg(not(feature = "star-pilot"))]
        let auto_start = s.cable.available && s.cable.recovery.is_empty();
        #[cfg(feature = "star-pilot")]
        let auto_start = true;
        if auto_start && !cfg!(feature = "preview") && s.error.is_empty() {
            s.activate(false)
        }
        s.update();
        s.run(rx)
    });
    (tx, handle)
}
impl Session {
    #[cfg(not(feature = "star-pilot"))]
    fn recover(&mut self) {
        self.cable.recovery = defaults::recover_global()
            .and_then(|_| routing::recover())
            .err()
            .unwrap_or_default();
    }
    #[cfg(feature = "star-pilot")]
    fn scan(&mut self) {
        // The pilot never changes or restores Windows audio settings and
        // never tries to repair a virtual cable installation.
        use cpal::traits::{DeviceTrait, HostTrait};
        self.engine = speech::ready();
        #[cfg(feature = "universal")]
        {
            self.mic = crate::endpoint::devices::label();
        }
        #[cfg(not(feature = "universal"))]
        {
            self.mic = "Star Y360".into();
        }
        let player = cpal::default_host()
            .default_output_device()
            .and_then(|p| p.name().ok())
            .filter(|n| routing::cable_render_pin(n).is_none())
            .unwrap_or_else(|| "本机播放不可用".into());
        self.devices = json!({"player":player});
        self.last_scan = Instant::now();
    }
    #[cfg(not(feature = "star-pilot"))]
    fn scan(&mut self) {
        self.engine = speech::ready();
        self.devices = defaults::report().unwrap_or_else(|e| json!({"error":e}));
        if !health::needs_repair(&self.devices)
            && self.devices["error"].is_null()
            && !cfg!(feature = "preview")
        {
            defaults::remember();
        }
        let ports = audio::check_cable_output();
        self.cable.available = routing::cable_available() && ports.is_ok();
        self.cable.error = if !self.cable.available && health::cable_present(&self.devices) {
            ports
                .err()
                .unwrap_or_else(|| "虚拟麦克风未就绪，请检查连接或重启电脑".into())
        } else {
            String::new()
        };
        self.mic = audio::microphone().unwrap_or_else(|e| e);
        self.last_scan = Instant::now()
    }
    fn emit(&self, v: Value) {
        let _ = self.proxy.send_event(UiEvent::State(v.to_string()));
    }
    fn update(&self) {
        #[cfg(not(feature = "star-pilot"))]
        let (repair, player, issue) = (
            self.mode == Mode::Off && health::needs_repair(&self.devices),
            health::player(&self.devices),
            "",
        );
        #[cfg(feature = "star-pilot")]
        let (repair, player, issue) = (
            false,
            self.devices["player"].as_str().unwrap_or("本机播放不可用"),
            self.endpoint_issue.as_str(),
        );
        let state = json!({
            "mode": match self.mode { Mode::Off => "off", Mode::Test => "test", Mode::Global => "global" },
            "phase": self.phase, "text": self.text, "key": self.key, "engine": self.engine,
            "pilot": cfg!(feature = "star-pilot"), "endpointIssue": issue,
            "universal":cfg!(feature = "universal"),
            "mic": self.mic, "player": player, "error": self.error,
            "needsRepair": repair, "bypass": self.bypass, "connected": self.connected,
            "checkError": self.check_error, "audio": if repair {Some(&self.devices)} else {None}
        });
        #[cfg(not(feature = "star-pilot"))]
        let state = {
            let mut state = state;
            state["recovery"] = json!(self.cable.recovery);
            state["cable"] = json!(self.cable.available);
            state["portError"] = json!(self.cable.error);
            state["installing"] = json!(self.cable.installing);
            state
        };
        #[cfg(feature = "star-pilot")]
        let state = {
            let mut state = state;
            #[cfg(not(feature = "universal"))]
            {
                state["inputCount"] = json!(self.live.as_ref().map_or(0, |l| l.audio.ids().len()));
            }
            #[cfg(feature = "universal")]
            {
                let (count, waiting, revision) = self
                    .live
                    .as_ref()
                    .map(|l| l.audio.input_state())
                    .unwrap_or_default();
                state["inputCount"] = json!(count);
                state["waitingCount"] = json!(waiting);
                state["inputRevision"] = json!(revision);
                state["inputMuted"] = json!(self
                    .live
                    .as_ref()
                    .is_some_and(|l| l.audio.source_muted.get()));
                state["pairedOutputFailed"] = json!(self
                    .live
                    .as_ref()
                    .is_some_and(|l| l.audio.phone_output() == 2));
                state["personalReady"] = json!(self.output.available);
                self.downloads.describe(&mut state, self.output.pair.to);
                state["from"] = json!(self.output.pair.from);
                state["to"] = json!(self.output.pair.to);
                state["personal"] = json!(self.output.personal);
                self.profile_state(&mut state);
                state["gameTerms"] = json!(self.output.terms);
                state["termsReady"] = json!(self.output.terms_available);
                state["outputError"] = json!(self.output.message);
                state["voice"] = self.output.stage.report(self.output.demo);
                state["pttKey"] = json!(crate::delivery::label(self.output.ptt));
                state["deviceBusy"] = json!(self.maintenance.task.is_some());
                state["deviceMessage"] = json!(self.maintenance.message);
                state["reconnecting"] = json!(self.maintenance.reconnect.waiting);
                state["retryPaused"] = json!(self.maintenance.reconnect.exhausted());
            }
            state
        };
        self.emit(state);
    }
    // Invalidate pending translation without touching the audio gate. Pressed
    // arrives after the input callback already started capturing the NEW clip.
    fn invalidate(&mut self) {
        #[cfg(feature = "universal")]
        {
            self.output.waiting = None;
            self.output.gate = None;
            self.output.clear_voice();
            self.output.callout = None;
            self.output.renderer = None;
        }
        self.active.store(false, Release);
        self.job = self.job.wrapping_add(1);
        #[cfg(feature = "star-pilot")]
        drop(self.trial.take());
        #[cfg(not(feature = "star-pilot"))]
        {
            self.cable.recording = None;
            self.cable.pointer = false;
        }
        self.phase = "idle";
        self.text.clear();
        self.error.clear();
    }
    fn cancel(&mut self) {
        self.invalidate();
        if let Some(l) = &self.live {
            l.audio.cancel()
        }
    }
    fn stop(&mut self) {
        self.cancel();
        #[cfg(feature = "star-pilot")]
        drop(self.live.take());
        #[cfg(not(feature = "star-pilot"))]
        if let Some(mut live) = self.live.take() {
            // Stop emitting audio before giving back the three Windows roles.
            drop(live.audio);
            if let Err(e) = live.route.restore() {
                self.cable.recovery = e;
            }
        }
        self.bypass.clear();
        self.connected.clear();
        self.check_error.clear();
        self.mode = Mode::Off;
        self.scan();
    }
    fn failed(&mut self, e: String) {
        #[cfg(feature = "universal")]
        if self.mode == Mode::Global && !cfg!(feature = "preview") {
            self.maintenance.reconnect.lost();
        }
        #[cfg(feature = "star-pilot")]
        if self.mode == Mode::Global {
            self.endpoint_issue = e.clone();
        }
        self.stop();
        self.error = e;
        self.update();
    }
    fn monitor(&mut self) {
        let Some(live) = &self.live else { return };
        self.last_scan = Instant::now();
        #[cfg(not(feature = "star-pilot"))]
        if let Err(e) = live.route.check().and_then(|_| routing::check_writer()) {
            self.failed(e);
            return;
        }
        #[cfg(feature = "universal")]
        match live.audio.check_inputs() {
            Ok(true) => self.update(),
            Ok(false) => {}
            Err(e) => {
                self.failed(e);
                return;
            }
        }
        #[cfg(not(feature = "star-pilot"))]
        let apps = routing::capture_apps();
        #[cfg(feature = "star-pilot")]
        let apps = routing::endpoint_apps(&live.audio.ids());
        let (names, connected, error) = match apps {
            Ok(n) => (n.bypass, n.connected, String::new()),
            Err(e) => (vec![], vec![], e),
        };
        if names != self.bypass || connected != self.connected || error != self.check_error {
            self.bypass = names;
            self.connected = connected;
            self.check_error = error;
            self.update();
        }
    }
    #[cfg(feature = "star-pilot")]
    fn activate(&mut self, _interactive: bool) {
        self.cancel();
        self.scan();
        self.endpoint_issue.clear();
        let attempt = if cfg!(feature = "preview") {
            Err("界面预览不连接实体麦克风".into())
        } else if !self.engine {
            Err("离线模型缺失，请重新解压完整应用".into())
        } else {
            Bridge::start(self.key)
        };
        match attempt {
            Ok(audio) => {
                #[cfg(feature = "universal")]
                self.maintenance.reconnect.reset();
                self.mic = audio.source();
                self.live = Some(Live { audio });
                self.mode = Mode::Global;
                self.monitor();
            }
            Err(e) => {
                self.endpoint_issue = e.clone();
                self.error = e;
            }
        }
    }
    #[cfg(not(feature = "star-pilot"))]
    fn attach(&mut self) -> Result<(), String> {
        if cfg!(feature = "preview") {
            return Err("界面预览不接管麦克风".into());
        }
        routing::check_writer()?;
        let plan = defaults::prepare_global()?;
        let mic = plan.mic_name.clone();
        // Resolve and open the physical microphone *before* changing the
        // input. Opening the default after that point would feed back.
        let audio = Bridge::start(&mic, self.key)?;
        let mut route = plan.activate()?;
        if let Err(e) = route.check() {
            route.restore()?;
            return Err(e);
        }
        self.mic = mic;
        self.live = Some(Live { audio, route });
        self.mode = Mode::Global;
        self.monitor();
        Ok(())
    }
    #[cfg(not(feature = "star-pilot"))]
    fn activate(&mut self, interactive: bool) {
        self.cancel();
        if !self.cable.recovery.is_empty() {
            self.recover()
        }
        self.scan();
        if !self.cable.recovery.is_empty() {
            return;
        }
        if let Some(msg) = self.devices["error"].as_str() {
            self.error = msg.into();
            return;
        }
        if !self.engine {
            self.error = "离线模型缺失，请重新解压完整应用".into();
            return;
        }
        if !self.cable.error.is_empty() {
            self.error = self.cable.error.clone();
            return;
        }
        if !self.cable.available {
            if interactive {
                self.emit(json!({"show":"setup"}))
            }
            return;
        }
        let output_is_line = self.devices["defaults"].as_array().is_some_and(|r| {
            r.iter()
                .any(|x| x["flow"] == "output" && x["cable"] == true)
        });
        if output_is_line {
            self.error = "扬声器指向虚拟线，请先恢复播放设备".into();
        } else if let Err(e) = self.attach() {
            self.error = e;
        }
        if self.live.is_none() && interactive && health::needs_repair(&self.devices) {
            self.update();
            self.emit(json!({"show":"repair"}));
        }
    }
    fn preview_focus(&self) -> bool {
        unsafe { GetForegroundWindow().0 as isize == self.hwnd }
    }

    #[cfg(feature = "star-pilot")]
    fn trial_error(&mut self, reason: impl Into<String>) {
        self.invalidate();
        self.error = reason.into();
        self.update();
    }

    #[cfg(feature = "star-pilot")]
    fn trial_blur(&mut self) {
        self.last_key = None;
        if self.mode == Mode::Test && self.phase != "idle" {
            self.invalidate();
            #[cfg(feature = "universal")]
            if self.enrollment.is_some() {
                self.error = "切换窗口后已停止录制或试听".into();
            }
            self.update();
        }
    }

    #[cfg(feature = "star-pilot")]
    fn begin_trial(&mut self, trigger: Trigger) {
        if self.mode != Mode::Test || self.phase != "idle" || !self.preview_focus() {
            return;
        }
        if cfg!(feature = "preview") {
            return self.trial_error("界面预览不会打开麦克风");
        }
        if !self.engine {
            return self.trial_error("离线模型缺失，请重新解压完整应用");
        }
        self.invalidate();
        self.trial = Some(Trial::Opening(trigger));
        self.phase = "opening";
        self.since = Instant::now();
        self.active = Arc::new(AtomicBool::new(true));
        self.update();

        // Opening WASAPI can take several seconds. Keep the session responsive
        // to key-up, window blur and cancellation. The RAW worker discards
        // packets until this session explicitly arms it after a second check.
        let (tx, job, active, hwnd) = (self.tx.clone(), self.job, self.active.clone(), self.hwnd);
        #[cfg(feature = "universal")]
        let shown_input = self
            .enrollment
            .as_ref()
            .and_then(|setup| setup.input_id.clone());
        let opening = thread::Builder::new()
            .name("Lilt preview".into())
            .spawn(move || {
                #[cfg(feature = "universal")]
                let source = if trigger == Trigger::Enrollment {
                    endpoint_raw::audit::idle()
                        .map_err(|_| enrollment::capture_conflict())
                        .and_then(|_| {
                            shown_input.ok_or_else(|| "录音设备已变化，请重试".to_owned())
                        })
                } else {
                    crate::endpoint::devices::preview_id()
                };
                #[cfg(not(feature = "universal"))]
                let source = endpoint_raw::source_id();
                let result = source.and_then(|id| {
                    if !active.load(Acquire) || unsafe { GetForegroundWindow().0 as isize } != hwnd
                    {
                        return Err("试听已取消".into());
                    }
                    #[cfg(feature = "universal")]
                    return if trigger == Trigger::Enrollment {
                        RawCapture::enroll(&id)
                    } else {
                        RawCapture::preview(&id)
                    };
                    #[cfg(not(feature = "universal"))]
                    RawCapture::start(&id)
                });
                if active.load(Acquire) {
                    let _ = tx.send(Command::TrialOpened(job, result));
                }
            });
        if opening.is_err() {
            self.trial_error("无法启动本机试听");
        }
    }

    #[cfg(feature = "star-pilot")]
    fn trial_opened(&mut self, job: u64, result: Result<RawCapture, String>) {
        if self.mode != Mode::Test || job != self.job || !self.active.load(Acquire) {
            return;
        }
        let Some(Trial::Opening(trigger)) = self.trial.as_ref() else {
            return;
        };
        let trigger = *trigger;
        if !self.preview_focus() {
            return self.trial_blur();
        }
        if trigger == Trigger::Shortcut && !self.key_down() {
            return self.end_trial(trigger);
        }
        match result {
            Ok(raw) => {
                #[cfg(feature = "universal")]
                if trigger == Trigger::Enrollment {
                    if let Err(reason) = self.check_sample_stream() {
                        return self.trial_error(reason);
                    }
                    self.last_scan = Instant::now();
                }
                raw.set_held(true);
                self.trial = Some(Trial::Listening(trigger, raw));
                #[cfg(feature = "universal")]
                if self.enrollment.is_none() {
                    self.output.prime();
                }
                self.since = Instant::now();
                self.phase = "listening";
                self.update();
            }
            Err(e) => self.trial_error(e),
        }
    }

    #[cfg(feature = "star-pilot")]
    fn end_trial(&mut self, trigger: Trigger) {
        if self.mode != Mode::Test || !self.preview_focus() {
            return self.trial_blur();
        }
        match self.trial.take() {
            Some(Trial::Opening(owner)) if owner == trigger => {
                self.trial_error("请按住直到显示“正在聆听”，再开始说话");
            }
            Some(Trial::Listening(owner, raw)) if owner == trigger => {
                raw.set_held(false);
                #[cfg(feature = "universal")]
                if trigger == Trigger::Enrollment {
                    if let Err(reason) = self.check_sample_stream() {
                        return self.trial_error(reason);
                    }
                }
                self.trial = Some(Trial::Draining(raw));
                self.since = Instant::now();
                self.phase = "finishing";
                self.update();
            }
            other => self.trial = other,
        }
    }

    #[cfg(feature = "star-pilot")]
    fn tick_trial(&mut self) {
        if !self.preview_focus() {
            return self.trial_blur();
        }
        if cfg!(feature = "preview") {
            return;
        }
        #[cfg(feature = "universal")]
        let enrolling = self.enrollment.is_some();
        #[cfg(not(feature = "universal"))]
        let enrolling = false;
        if !enrolling {
            let down = self.key_down();
            match key_edge(&mut self.last_key, down) {
                Some(true) => self.begin_trial(Trigger::Shortcut),
                Some(false) => self.end_trial(Trigger::Shortcut),
                None => {}
            }
        }

        let Some(trial) = self.trial.as_ref() else {
            return;
        };
        let elapsed = self.since.elapsed();
        let result = match trial {
            Trial::Opening(_) => {
                if elapsed >= Duration::from_secs(6) {
                    self.trial_error("麦克风打开超时，请重试");
                }
                return;
            }
            Trial::Listening(_, raw) => {
                #[cfg(feature = "universal")]
                if enrolling {
                    if elapsed >= Duration::from_secs(10) {
                        return self.end_trial(Trigger::Enrollment);
                    }
                    if self.last_scan.elapsed() >= Duration::from_millis(500) {
                        self.last_scan = Instant::now();
                        if let Err(reason) = self.check_sample_stream() {
                            return self.trial_error(reason);
                        }
                    }
                }
                if elapsed >= Duration::from_secs(15) {
                    return self.trial_error(endpoint_raw::TOO_LONG);
                }
                raw.poll()
            }
            Trial::Draining(raw) => {
                if elapsed >= Duration::from_secs(1) {
                    return self.trial_error("未收到完整录音，请重试");
                }
                raw.poll()
            }
        };
        if let Some(result) = result {
            // Close the capture client before starting inference or playback.
            drop(self.trial.take());
            if !self.preview_focus() {
                return self.trial_blur();
            }
            match result {
                #[cfg(feature = "universal")]
                Ok(data) if enrolling && self.phase == "finishing" => self.finish_sample(data),
                Ok(data) if self.phase == "finishing" => self.process(Phrase::Captured(data)),
                Ok(_) => self.trial_error("录音提前结束，请重试"),
                Err(e) => self.trial_error(e),
            }
        }
    }
    #[cfg(not(feature = "star-pilot"))]
    fn begin(&mut self) {
        if self.mode != Mode::Test || !self.preview_focus() || self.cable.recording.is_some() {
            return;
        }
        self.invalidate();
        match audio::Recording::begin() {
            Ok(rec) => {
                self.cable.recording = Some(rec);
                self.phase = "listening";
                self.since = Instant::now();
            }
            Err(e) => self.error = e,
        }
        self.update();
    }
    #[cfg(not(feature = "star-pilot"))]
    fn end(&mut self) {
        if let Some(rec) = self.cable.recording.take() {
            match rec.finish() {
                Ok(v) => self.process(Phrase::Captured(v)),
                Err(e) => {
                    self.invalidate();
                    self.error = e;
                    self.update();
                }
            }
        }
    }
    fn process(&mut self, input: Phrase) {
        #[cfg(feature = "universal")]
        let (callout, prepared) = (self.output.callout.take(), self.output.renderer.take());
        self.invalidate();
        #[cfg(feature = "universal")]
        {
            self.output.demo = matches!(input, Phrase::Demo);
        }
        self.phase = "thinking";
        self.active = Arc::new(AtomicBool::new(true));
        self.update();
        let (tx, id, token) = (self.tx.clone(), self.job, self.active.clone());
        #[cfg(feature = "universal")]
        let pair = self.output.pair;
        #[cfg(feature = "universal")]
        let personal = self.output.use_personal();
        thread::spawn(move || {
            #[cfg(feature = "universal")]
            let renderer = if personal {
                Some(
                    prepared
                        .map(Ok)
                        .unwrap_or_else(|| crate::personal::Pending::prepare_for(pair.to)),
                )
            } else {
                None
            };
            // Keep native synthesis and all inference off the session and capture threads.
            let samples = match input {
                Phrase::Captured(data) => Ok(data),
                #[cfg(feature = "universal")]
                Phrase::Demo => pair.demo(|| token.load(Acquire)),
                #[cfg(not(feature = "universal"))]
                Phrase::Demo => audio::demo(),
            };
            let out = samples.and_then(|mut data| {
                #[cfg(feature = "universal")]
                let short =
                    callout.and_then(|worker| worker.translate(&data, || token.load(Acquire)));
                #[cfg(not(feature = "universal"))]
                let short: Option<String> = None;
                let translated = match short {
                    Some(text) => Ok(text),
                    #[cfg(feature = "universal")]
                    None => pair.translate(&data, || token.load(Acquire)),
                    #[cfg(not(feature = "universal"))]
                    None => speech::translate_while(&data, || token.load(Acquire)),
                };
                let result = translated.and_then(|text| {
                    if !token.load(Acquire) {
                        return Err(String::new());
                    }
                    #[cfg(feature = "universal")]
                    let (samples, rate, source) = {
                        let report = |stage| {
                            let _ = tx.send(Command::VoiceProgress(id, stage));
                        };
                        if let Some(renderer) = renderer {
                            crate::personal::saved_voice(
                                pair.to,
                                renderer,
                                &text,
                                || token.load(Acquire),
                                report,
                            )?
                        } else {
                            report(Stage::System);
                            let (samples, rate) =
                                crate::language_voice::synthesize_while(pair.to, &text, || {
                                    token.load(Acquire)
                                })?;
                            (samples, rate, Source::System)
                        }
                    };
                    #[cfg(not(feature = "universal"))]
                    let (samples, rate) = voice::synthesize(&text)?;
                    Ok(Command::Ready(
                        id,
                        Rendered {
                            text,
                            samples,
                            rate,
                            #[cfg(feature = "universal")]
                            source,
                        },
                    ))
                });
                data.fill(0.0);
                result
            });
            let _ = tx.send(out.unwrap_or_else(|e| Command::Done(id, Err(e))));
        });
    }

    fn can_start(&self) -> bool {
        #[cfg(feature = "universal")]
        if self.maintenance.task.is_some() {
            return false;
        }
        #[cfg(not(feature = "star-pilot"))]
        if self.cable.installing {
            return false;
        }
        self.mode == Mode::Off
    }

    fn ui(&mut self, cmd: &str) {
        #[cfg(feature = "universal")]
        if self.pack_command(cmd) {
            self.update();
            return;
        }
        #[cfg(feature = "universal")]
        if self.maintenance.task.is_some() {
            if matches!(cmd, "cancel-device" | "stop") {
                if let Some(task) = &self.maintenance.task {
                    task.stop.store(true, Release);
                }
                self.maintenance.message = "正在安全结束检测…".into();
            }
            self.update();
            return;
        }
        #[cfg(feature = "universal")]
        if self.enrollment.is_some() {
            self.profile_action(cmd);
            return;
        }
        match cmd {
            #[cfg(feature = "universal")]
            value if value.starts_with("languages:") && self.phase == "idle" => {
                if let Some(pair) = value["languages:".len()..]
                    .split_once(':')
                    .and_then(|(from, to)| crate::languages::Pair::parse(from, to))
                {
                    self.select_language(pair);
                }
            }
            #[cfg(feature = "universal")]
            "profile:open" if self.phase == "idle" => {
                self.open_profile();
                return;
            }
            #[cfg(feature = "universal")]
            "device-inspect" => {
                self.inspect_devices();
                return;
            }
            #[cfg(feature = "universal")]
            "voice:system" | "voice:personal" if self.phase == "idle" => {
                let requested = cmd == "voice:personal";
                self.output.refresh_model();
                #[cfg(not(feature = "preview"))]
                if requested {
                    self.output.set_profile(SavedVoice::read());
                }
                if requested && !self.output.available {
                    self.request_voice_pack();
                } else if requested && !self.output.saved.usable() {
                    self.open_profile();
                    return;
                } else {
                    self.output.personal = requested;
                    self.output.save();
                }
            }
            #[cfg(feature = "universal")]
            value if value.starts_with("ptt:") && self.phase == "idle" => {
                if let Some(key) = crate::delivery::key(&value[4..]) {
                    self.output.ptt = key;
                    self.output.save();
                }
            }
            #[cfg(feature = "universal")]
            "terms:on" | "terms:off" if self.phase == "idle" => {
                self.output.terms_available = crate::personal::callouts::available();
                if cmd == "terms:on" && !self.output.terms_available {
                    self.output.message = "未找到中文报点模型".into();
                } else {
                    self.output.terms = cmd == "terms:on";
                    self.output.save();
                }
            }
            #[cfg(feature = "universal")]
            "device-verify" => self.device_task(crate::adaptive::Action::Verify),
            #[cfg(feature = "universal")]
            "device-attach" => self.device_task(crate::adaptive::Action::Attach),
            #[cfg(feature = "universal")]
            "device-detach" => self.device_task(crate::adaptive::Action::Detach),
            "sync" => {
                #[cfg(feature = "universal")]
                self.refresh_packs();
                if self.can_start() {
                    self.scan()
                }
            }
            #[cfg(feature = "universal")]
            "inspect-inputs" => {
                if self.mode == Mode::Global {
                    self.monitor();
                }
                #[cfg(feature = "preview")]
                let data = crate::preview::inputs();
                #[cfg(not(feature = "preview"))]
                let data = crate::endpoint::devices::overview_with_output(
                    &self
                        .live
                        .as_ref()
                        .map(|l| l.audio.ids())
                        .unwrap_or_default(),
                    self.live.as_ref().map_or(0, |l| l.audio.phone_output()),
                );
                self.emit(json!({"inventory":data}));
                return;
            }
            "enable" if self.can_start() => {
                #[cfg(feature = "universal")]
                self.maintenance.reconnect.reset();
                self.activate(true);
                #[cfg(feature = "universal")]
                if self.live.is_none() {
                    self.update();
                    self.emit(json!({"show":"devices"}));
                    return;
                }
            }
            #[cfg(not(feature = "star-pilot"))]
            line if line.starts_with("repair:")
                && self.mode == Mode::Off
                && !self.cable.installing
                && health::needs_repair(&self.devices) =>
            {
                self.error.clear();
                match health::manual(&line[7..]) {
                    Ok(_) => {
                        self.scan();
                        if health::needs_repair(&self.devices) {
                            self.error = "仍有默认设备指向虚拟线，请检查物理设备是否已连接".into();
                        } else {
                            defaults::remember();
                            self.emit(json!({"repaired":true}));
                            self.activate(true);
                        }
                    }
                    Err(e) => {
                        self.scan();
                        self.error = e;
                    }
                }
            }
            "trial" if self.can_start() => {
                #[cfg(feature = "universal")]
                self.maintenance.reconnect.reset();
                self.cancel();
                self.mode = Mode::Test;
                #[cfg(feature = "star-pilot")]
                {
                    self.last_key = None;
                }
                #[cfg(not(feature = "star-pilot"))]
                {
                    self.cable.pressed = self.key_down();
                }
            }
            "stop" => {
                #[cfg(feature = "universal")]
                self.maintenance.reconnect.reset();
                self.stop()
            }
            "cancel" => self.cancel(),
            #[cfg(feature = "star-pilot")]
            "preview-blur" if self.mode == Mode::Test => self.trial_blur(),
            #[cfg(feature = "star-pilot")]
            "press" if self.mode == Mode::Test => self.begin_trial(Trigger::Button),
            #[cfg(feature = "star-pilot")]
            "release" if self.mode == Mode::Test => self.end_trial(Trigger::Button),
            #[cfg(not(feature = "star-pilot"))]
            "press" if self.mode == Mode::Test => {
                self.begin();
                self.cable.pointer = self.cable.recording.is_some();
            }
            #[cfg(not(feature = "star-pilot"))]
            "release" if self.cable.pointer => {
                self.cable.pointer = false;
                self.end()
            }
            "demo" if self.mode == Mode::Test && self.phase == "idle" => self.process(Phrase::Demo),
            #[cfg(not(feature = "star-pilot"))]
            "install"
                if !self.cable.installing && self.mode == Mode::Off && !self.cable.available =>
            {
                if let Err(e) = health::start_install() {
                    self.error = e;
                    self.scan();
                    self.update();
                    return;
                }
                self.cable.installing = true;
                self.error.clear();
                let tx = self.tx.clone();
                thread::spawn(move || {
                    let result = setup::prepare_cable();
                    if result.is_ok() {
                        thread::sleep(Duration::from_millis(800))
                    }
                    let restored = health::finish_install();
                    if result.is_err() {
                        health::forget_install();
                    }
                    let _ = tx.send(Command::Setup(result.and(restored.map(|_| ()))));
                });
            }

            "key:5" | "key:6" | "key:119" if self.phase == "idle" => {
                self.key = cmd[4..].parse().unwrap_or(5);
                #[cfg(feature = "star-pilot")]
                {
                    self.last_key = None;
                }
                if let Some(live) = &self.live {
                    live.audio.set_key(self.key)
                }
                #[cfg(not(feature = "star-pilot"))]
                {
                    self.cable.pressed = self.key_down();
                }
                if let Some(p) = preference() {
                    let _ = std::fs::create_dir_all(p.parent().unwrap());
                    let _ = std::fs::write(
                        p,
                        match self.key {
                            119 => "F8",
                            6 => "M5",
                            _ => "M4",
                        },
                    );
                }
            }
            _ => {}
        }
        self.update();
    }
    fn key_down(&self) -> bool {
        unsafe { GetAsyncKeyState(self.key) < 0 }
    }
    fn events(&mut self) {
        while let Some(e) = self.live.as_ref().and_then(|l| l.audio.poll()) {
            match e {
                #[cfg(feature = "universal")]
                Event::InputsChanged => {
                    let interrupted = self.phase != "idle";
                    // A recorder closing after playback must not erase the result
                    // before the user can see which voice was used.
                    if interrupted || !matches!(self.output.stage, Stage::Ready(_)) {
                        self.invalidate();
                    }
                    if interrupted {
                        self.error = "录音应用已切换，本句已取消，请重新按住说话".into();
                    }
                    if let Some(l) = &self.live {
                        self.mic = l.audio.source();
                    }
                    self.last_scan = Instant::now() - Duration::from_secs(1);
                    self.update();
                }
                Event::Pressed => {
                    self.invalidate();
                    #[cfg(feature = "universal")]
                    {
                        self.output.origin = unsafe { GetForegroundWindow().0 as isize };
                        self.output.prime();
                    }
                    self.since = Instant::now();
                    self.phase = "listening";
                    self.update();
                }
                Event::Released(data) => self.process(Phrase::Captured(data)),
                #[cfg(feature = "star-pilot")]
                Event::PlaybackStarted => {
                    self.phase = "speaking";
                    self.update();
                }
                #[cfg(feature = "star-pilot")]
                Event::PlaybackSkipped => {
                    self.invalidate();
                    self.error = "本句已过期，未发送".into();
                    self.update();
                }
                Event::Finished => {
                    if self.phase == "speaking"
                        && self.live.as_ref().is_some_and(|l| !l.audio.is_playing())
                    {
                        #[cfg(feature = "universal")]
                        {
                            self.output.gate = None;
                        }
                        self.phase = "idle";
                        self.update();
                    }
                }
                #[cfg(feature = "star-pilot")]
                Event::Rejected(message) => {
                    self.invalidate();
                    self.error = message;
                    self.update();
                }
                Event::Limit => {
                    self.invalidate();
                    self.error = "单次最多 15 秒，请松开按键后重试".into();
                    self.update()
                }
                Event::Error(e) => {
                    self.failed(e);
                    break;
                }
            }
        }
    }
    fn tick(&mut self) {
        match self.mode {
            Mode::Off => {
                #[cfg(feature = "universal")]
                self.try_reconnect();
                #[cfg(not(feature = "star-pilot"))]
                if self.last_scan.elapsed() >= Duration::from_secs(3) {
                    self.last_scan = Instant::now();
                    let prior = self.cable.recovery.clone();
                    if !self.cable.installing && !cfg!(feature = "preview") {
                        self.recover()
                    }
                    if prior != self.cable.recovery {
                        self.update()
                    }
                }
                return;
            }
            Mode::Global => {
                self.events();
                #[cfg(feature = "universal")]
                self.ptt_tick();
                if self.last_scan.elapsed() >= Duration::from_millis(850) {
                    self.monitor()
                }
            }
            #[cfg(feature = "star-pilot")]
            Mode::Test => self.tick_trial(),
            #[cfg(not(feature = "star-pilot"))]
            Mode::Test => {
                if self.cable.recording.is_some() && !self.preview_focus() {
                    self.cancel();
                    self.update()
                }
                let down = self.key_down();
                if down && !self.cable.pressed && !self.cable.pointer {
                    self.begin()
                }
                if !down && self.cable.pressed && !self.cable.pointer {
                    self.end()
                }
                self.cable.pressed = down;
                if let Some(rec) = &self.cable.recording {
                    if rec.failed() {
                        self.failed("麦克风连接中断".into());
                        return;
                    }
                    if rec.since.elapsed().as_secs() >= audio::LIMIT as u64 {
                        self.cancel();
                        self.error = "单次最长 15 秒，请分成短句".into();
                        self.update()
                    }
                }
            }
        }
        if self.phase == "listening" && self.last_meter.elapsed() >= Duration::from_millis(45) {
            let level = self.live.as_ref().map(|l| l.audio.level());
            #[cfg(not(feature = "star-pilot"))]
            let level = level.or_else(|| self.cable.recording.as_ref().map(|rec| rec.level()));
            #[cfg(feature = "star-pilot")]
            let level = level.or_else(|| match self.trial.as_ref() {
                Some(Trial::Listening(_, raw)) => Some(raw.level()),
                _ => None,
            });
            let level = level.unwrap_or_default();
            self.emit(json!({"level":level,"ms":self.since.elapsed().as_millis()}));
            self.last_meter = Instant::now()
        }
    }
    fn current_job(&mut self, id: u64) -> bool {
        self.events();
        valid_job(
            id,
            self.job,
            self.active.load(Acquire),
            self.live.as_ref().is_some_and(|l| l.audio.held()),
        )
    }
    fn deliver(&mut self, id: u64, clip: Rendered) {
        if !self.current_job(id) {
            return;
        }
        #[cfg(feature = "universal")]
        {
            self.output.stage = Stage::Ready(clip.source);
        }
        let Rendered {
            text,
            samples: s,
            rate: r,
            ..
        } = clip;
        if let Some(live) = &self.live {
            #[cfg(not(feature = "star-pilot"))]
            if let Err(e) = live.route.check().and_then(|_| routing::check_writer()) {
                self.failed(e);
                return;
            }
            #[cfg(feature = "universal")]
            if let Err(e) = live.audio.check_inputs() {
                self.failed(e);
                return;
            }
            if let Err(e) = live.audio.play(s, r) {
                self.invalidate();
                self.error = e;
                self.update();
                return;
            }
            // Enqueuing a command does not mean the endpoint accepted it. Keep
            // the current phase until a matching playback acknowledgement.
            #[cfg(feature = "star-pilot")]
            {
                self.text = text;
                self.update();
                return;
            }
        } else if self.mode == Mode::Test {
            #[cfg(feature = "star-pilot")]
            if !self.preview_focus() {
                return self.trial_blur();
            }
            let (tx, token) = (self.tx.clone(), self.active.clone());
            thread::spawn(move || {
                #[cfg(feature = "preview")]
                let s = vec![0.; s.len()];
                let result = audio::play(s, r, false, || token.load(Acquire));
                let _ = tx.send(Command::Done(id, result));
            });
        } else {
            return;
        }
        self.text = text;
        self.phase = "speaking";
        self.update();
    }
    fn run(&mut self, rx: Receiver<Command>) {
        #[cfg(feature = "universal")]
        let watcher = if cfg!(feature = "preview") {
            None
        } else {
            crate::endpoint::notify::Watch::start(self.tx.clone())
        };
        #[cfg(feature = "universal")]
        let mut last_change = Instant::now() - Duration::from_secs(1);
        loop {
            #[cfg(feature = "universal")]
            let reconnecting = self.maintenance.reconnect.waiting;
            #[cfg(not(feature = "universal"))]
            let reconnecting = false;
            let timeout = if self.mode == Mode::Off && reconnecting {
                Duration::from_millis(450)
            } else if self.mode == Mode::Off {
                Duration::from_secs(3)
            } else {
                Duration::from_millis(14)
            };
            match rx.recv_timeout(timeout) {
                Ok(Command::Exit) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    #[cfg(feature = "universal")]
                    self.downloads.cancel();
                    #[cfg(feature = "universal")]
                    if let Some(task) = self.maintenance.task.take() {
                        task.close();
                    }
                    self.stop();
                    break;
                }
                Ok(Command::Ui(cmd)) => self.ui(&cmd),
                #[cfg(feature = "universal")]
                Ok(Command::PackProgress(id, pct)) => {
                    if self.downloads.progress(id, pct) {
                        self.update();
                    }
                }
                #[cfg(feature = "universal")]
                Ok(Command::PackDone(id, result)) => self.finish_pack(id, result),
                #[cfg(feature = "universal")]
                Ok(Command::DevicesChanged) => {
                    if watcher.as_ref().is_some_and(|w| w.consumed())
                        && self.maintenance.task.is_none()
                    {
                        self.emit(json!({"deviceListChanged":true}));
                    }
                    // Back-to-back property notifications can cover one physical replug.
                    // The periodic scan below remains a fallback for missed notifications.
                    if self.maintenance.task.is_none()
                        && last_change.elapsed() >= Duration::from_millis(140)
                    {
                        last_change = Instant::now();
                        if self.mode == Mode::Global {
                            self.monitor();
                        } else if self.mode == Mode::Off && self.maintenance.reconnect.waiting {
                            self.last_scan = Instant::now() - Duration::from_secs(1);
                        }
                    }
                }
                #[cfg(feature = "universal")]
                Ok(Command::InventoryReady(id, plan)) => {
                    if id == self.maintenance.revision && self.maintenance.task.is_none() {
                        self.maintenance.inspecting = false;
                        if std::mem::take(&mut self.maintenance.rescan) {
                            self.inspect_devices();
                        } else {
                            self.emit(json!({"adapter":plan.summary}));
                            self.maintenance.inventory = Some(plan);
                        }
                    }
                }
                #[cfg(feature = "universal")]
                Ok(Command::DeviceProgress(s)) => {
                    if self.maintenance.task.is_some() {
                        self.maintenance.message = s;
                        self.update();
                    }
                }
                #[cfg(feature = "universal")]
                Ok(Command::DeviceDone(result)) => self.device_done(result),
                #[cfg(feature = "star-pilot")]
                Ok(Command::TrialOpened(job, result)) => self.trial_opened(job, result),
                #[cfg(feature = "universal")]
                Ok(Command::AuditionStarted(id))
                    if self.enrollment.is_some()
                        && id == self.job
                        && self.active.load(Acquire)
                        && self.phase == "audition" =>
                {
                    self.phase = "english";
                    self.update();
                }
                #[cfg(feature = "universal")]
                Ok(Command::VoiceProgress(id, stage)) => {
                    if self.current_job(id) && self.phase == "thinking" {
                        self.output.stage = stage;
                        self.update();
                    }
                }
                #[cfg(feature = "universal")]
                Ok(Command::Ready(id, clip))
                    if self.output.ptt != 0 && self.mode == Mode::Global =>
                {
                    if self.current_job(id) && self.live.is_some() {
                        self.output.stage = Stage::Ready(clip.source);
                        self.text = clip.text.clone();
                        self.output.waiting = Some((id, clip));
                        self.output.gate = Some(crate::delivery::Gate::new(
                            self.output.origin,
                            Instant::now(),
                        ));
                        self.phase = "waiting";
                        self.update();
                    }
                }
                Ok(Command::Ready(id, clip)) => self.deliver(id, clip),
                Ok(Command::Done(id, result)) if id == self.job => {
                    self.phase = "idle";
                    if let Err(e) = result {
                        #[cfg(feature = "universal")]
                        self.output.clear_voice();
                        self.error = e;
                    }
                    self.update();
                }
                #[cfg(not(feature = "star-pilot"))]
                Ok(Command::Setup(result)) => {
                    self.cable.installing = false;
                    self.scan();
                    self.error = result.err().unwrap_or_default();
                    self.emit(
                        json!({"setupDone":true,"found":self.cable.available,"error":self.error}),
                    );
                    self.update()
                }
                _ => {}
            }
            self.tick()
        }
    }
}
#[cfg(feature = "universal")]
struct OutputSettings {
    pair: crate::languages::Pair,
    personal: bool,
    saved: SavedVoice,
    available: bool,
    terms: bool,
    terms_available: bool,
    stage: Stage,
    demo: bool,
    message: String,
    renderer: Option<crate::personal::Pending>,
    callout: Option<crate::personal::callouts::Callout>,
    ptt: i32,
    origin: isize,
    waiting: Option<(u64, Rendered)>,
    gate: Option<crate::delivery::Gate>,
}
#[cfg(feature = "universal")]
impl OutputSettings {
    fn read() -> Self {
        let pref: Value = preference()
            .and_then(|p| std::fs::read(p.with_file_name("delivery.json")).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut settings = Self::from_value(
            &pref,
            crate::personal::available() || crate::personal::available_for("es"),
            crate::personal::callouts::available(),
        );
        settings.refresh_model();
        settings.set_profile(SavedVoice::read());
        settings
    }
    fn from_value(pref: &Value, available: bool, terms_available: bool) -> Self {
        Self {
            pair: crate::languages::Pair::parse(
                pref["from"].as_str().unwrap_or_default(),
                pref["to"].as_str().unwrap_or_default(),
            )
            .unwrap_or_default(),
            personal: available && pref["personal"] == true,
            saved: SavedVoice::Empty,
            available,
            ptt: pref["ptt"]
                .as_str()
                .and_then(crate::delivery::key)
                .unwrap_or(0),
            terms_available,
            terms: terms_available && pref["terms"] == true,
            stage: Stage::Idle,
            demo: false,
            callout: None,
            renderer: None,
            message: String::new(),
            origin: 0,
            waiting: None,
            gate: None,
        }
    }
    fn clear_voice(&mut self) {
        self.stage = Stage::Idle;
        self.demo = false;
    }
    fn set_profile(&mut self, saved: SavedVoice) {
        self.saved = saved;
        self.personal &= saved.usable();
    }
    fn audition_language(&self) -> &'static str {
        if self.pair.to == "es" {
            "es"
        } else {
            "en"
        }
    }
    fn refresh_model(&mut self) {
        self.available = crate::personal::available_for(self.audition_language());
    }
    fn use_personal(&self) -> bool {
        self.personal && matches!(self.pair.to, "en" | "es")
    }
    fn prime(&mut self) {
        if cfg!(feature = "preview") {
            return;
        }
        if self.terms && self.pair == crate::languages::Pair::default() {
            self.callout = crate::personal::callouts::Callout::prepare();
        }
        if self.use_personal() {
            self.renderer = crate::personal::Pending::prepare_for(self.pair.to).ok();
        }
    }
    fn preferences(&self) -> Value {
        let mut value = json!({"personal":self.personal,"terms":self.terms,"ptt":crate::delivery::label(self.ptt)});
        if self.pair != crate::languages::Pair::default() {
            value["from"] = json!(self.pair.from);
            value["to"] = json!(self.pair.to);
        }
        value
    }
    fn save(&mut self) {
        self.message.clear();
        if cfg!(feature = "preview") {
            return;
        }
        let saved = (|| {
            let path = preference()?.with_file_name("delivery.json");
            std::fs::create_dir_all(path.parent()?).ok()?;
            std::fs::write(path, self.preferences().to_string()).ok()
        })();
        if saved.is_none() {
            self.message = "本次更改已生效，但无法保存到下次启动".into();
        }
    }
}

#[cfg(feature = "universal")]
#[derive(Default)]
struct Maintenance {
    inventory: Option<crate::adaptive::Inventory>,
    revision: u64,
    inspecting: bool,
    rescan: bool,
    task: Option<crate::adaptive::Task>,
    reconnect: crate::adaptive::Reconnect,
    message: String,
}
#[cfg(feature = "universal")]
impl Session {
    fn ptt_tick(&mut self) {
        use crate::delivery::Decision;
        if self.output.ptt == 0 {
            return;
        }
        let window = unsafe { GetForegroundWindow().0 as isize };
        if matches!(self.phase, "listening" | "thinking")
            && (self.output.origin == 0 || self.output.origin != window)
        {
            // A foreground change while still holding must not unmute the current
            // phrase early. Let the endpoint finish the held interval and discard.
            self.output.origin = 0;
            if self.phase == "thinking" {
                self.cancel();
                self.error = "前台窗口已切换，已取消这句译音".into();
                self.update();
            }
            return;
        }
        let Some(gate) = &mut self.output.gate else {
            return;
        };
        let down = self.output.ptt != 0 && unsafe { GetAsyncKeyState(self.output.ptt) < 0 };
        match gate.step(Instant::now(), window, down) {
            Decision::Wait => {}
            Decision::Deliver => {
                if let Some((id, clip)) = self.output.waiting.take() {
                    self.deliver(id, clip);
                }
            }
            Decision::Cancel(message) => {
                self.cancel();
                self.error = message.into();
                self.update();
            }
        }
    }
    fn try_reconnect(&mut self) {
        if !self.maintenance.reconnect.waiting
            || self.maintenance.task.is_some()
            || self.last_scan.elapsed() < Duration::from_millis(720)
        {
            return;
        }
        self.last_scan = Instant::now();
        let ids = crate::endpoint::devices::audit_ids().unwrap_or_default();
        let key = self.key_down();
        let exhausted = self.maintenance.reconnect.exhausted();
        if self.maintenance.reconnect.observe(ids, key) {
            self.activate(false);
            self.update();
        } else if exhausted != self.maintenance.reconnect.exhausted() {
            self.update();
        }
    }
    fn inspect_devices(&mut self) {
        if cfg!(feature = "preview") {
            return;
        }
        if self.maintenance.inspecting {
            self.maintenance.rescan = true;
            return;
        }
        self.maintenance.inspecting = true;
        self.emit(json!({"adapterPending":true}));
        self.maintenance.inventory = None;
        self.maintenance.revision = self.maintenance.revision.wrapping_add(1);
        let id = self.maintenance.revision;
        let tx = self.tx.clone();
        thread::spawn(move || {
            let _ = tx.send(Command::InventoryReady(id, crate::adaptive::scan()));
        });
    }
    fn device_task(&mut self, action: crate::adaptive::Action) {
        use crate::adaptive::{Action, Task};
        if cfg!(feature = "preview")
            || self.phase != "idle"
            || self.mode == Mode::Test
            || self.key_down()
            || self
                .live
                .as_ref()
                .is_some_and(|l| l.audio.held() || l.audio.is_playing())
        {
            self.emit(json!({"deviceResult":{"error":"请等待当前发言结束后再检测"}}));
            return;
        }
        let Some(plan) = self.maintenance.inventory.clone() else {
            self.emit(json!({"deviceResult":{"error":"请先刷新设备"}}));
            return;
        };
        let resume = self.mode == Mode::Global && action != Action::Detach;
        self.maintenance.reconnect.reset();
        self.stop();
        self.endpoint_issue.clear();
        let stop = Arc::new(AtomicBool::new(false));
        let token = stop.clone();
        let tx = self.tx.clone();
        self.maintenance.message = "正在核实麦克风状态…".into();
        let personal = self.output.personal;
        let worker = thread::Builder::new()
            .name("Lilt device check".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    plan.work(action, &token, personal, |message| {
                        let _ = tx.send(Command::DeviceProgress(message));
                    })
                }))
                .unwrap_or_else(|_| Err("检测异常中断，请核对设备状态".into()));
                let _ = tx.send(Command::DeviceDone(result));
            });
        match worker {
            Ok(worker) => {
                self.maintenance.task = Some(Task {
                    stop,
                    worker,
                    resume,
                    action,
                })
            }
            Err(_) => {
                self.emit(json!({"deviceResult":{"error":"无法启动检测"}}));
                if resume {
                    self.activate(false);
                }
            }
        }
    }
    fn device_done(&mut self, result: Result<Value, String>) {
        let Some(task) = self.maintenance.task.take() else {
            return;
        };
        let resume =
            task.resume || (result.is_ok() && task.action == crate::adaptive::Action::Attach);
        let cancelled = task.stop.load(Acquire);
        let task_action = task.action;
        task.close();
        self.maintenance.message.clear();
        self.scan();
        let response = match result {
            Ok(v) => v,
            Err(e) => json!({"error":e}),
        };
        // Re-open only a freshly enumerated set. No pending utterance survives
        // inspection. Never silently resume after a failed audio check.
        if resume
            && (response["error"].is_null()
                || (cancelled && task_action == crate::adaptive::Action::Verify))
        {
            self.activate(false);
        } else if let Some(message) = response["error"].as_str() {
            self.error = message.into();
        }
        self.inspect_devices();
        self.update();
        self.emit(json!({"deviceResult":response}));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "star-pilot")]
    #[test]
    fn trial_shortcut_requires_a_fresh_foreground_press() {
        let mut last = None;
        assert_eq!(key_edge(&mut last, true), None);
        assert_eq!(key_edge(&mut last, true), None);
        assert_eq!(key_edge(&mut last, false), Some(false));
        assert_eq!(key_edge(&mut last, true), Some(true));
        assert_eq!(key_edge(&mut last, true), None);
        last = None; // lost focus with the key down
        assert_eq!(key_edge(&mut last, true), None);
        assert_eq!(key_edge(&mut last, false), Some(false));
        assert_eq!(key_edge(&mut last, false), None);
    }
    #[cfg(feature = "universal")]
    #[test]
    fn language_directions_save_and_restore() {
        for from in ["zh", "es", "en"] {
            for to in ["zh", "es", "en"] {
                let settings =
                    OutputSettings::from_value(&json!({"from":from,"to":to}), true, true);
                let saved = OutputSettings::from_value(&settings.preferences(), true, true);
                if from == to {
                    assert_eq!(saved.pair, crate::languages::Pair::default());
                } else {
                    assert_eq!((saved.pair.from, saved.pair.to), (from, to));
                }
            }
        }
    }
    #[cfg(feature = "universal")]
    #[test]
    fn last_voice_is_separate_from_the_switch_and_is_never_persisted() {
        let mut out = OutputSettings::from_value(&json!({"personal":true}), true, true);
        out.stage = Stage::Ready(Source::Fallback(crate::personal::Fallback::SilentRender));
        assert_eq!(out.stage.report(false)["source"], "fallback");
        assert_eq!(
            out.preferences(),
            json!({"personal":true,"terms":false,"ptt":"off"})
        );
        out.personal = false;
        assert_eq!(out.stage.report(false)["source"], "fallback");
        out.demo = true;
        out.clear_voice();
        assert_eq!(out.stage, Stage::Idle);
        assert!(!out.demo);
        assert!(!out.personal);
    }
    #[cfg(feature = "universal")]
    #[test]
    fn output_options_never_store_audio_or_reactivate_missing_models() {
        let prefs = json!({"personal":true,"terms":true,"ptt":"V","audio":"not a preference","text":"private"});
        let output = OutputSettings::from_value(&prefs, true, true);
        assert_eq!(
            output.preferences(),
            json!({"personal":true,"terms":true,"ptt":"V"})
        );
        let output = OutputSettings::from_value(&prefs, false, false);
        assert_eq!(
            output.preferences(),
            json!({"personal":false,"terms":false,"ptt":"V"})
        );
        let output = OutputSettings::from_value(
            &json!({"ptt":"F8","personal":"true","terms":1}),
            true,
            true,
        );
        assert_eq!(
            output.preferences(),
            json!({"personal":false,"terms":false,"ptt":"off"})
        );
    }
    #[test]
    #[cfg(feature = "universal")]
    fn one_profile_follows_english_and_spanish_but_not_chinese() {
        let mut out = OutputSettings::from_value(&json!({"personal":true}), true, true);
        out.set_profile(SavedVoice::Ready(80000));
        for (from, to) in [("zh", "es"), ("es", "zh"), ("zh", "en"), ("en", "es")] {
            out.pair = crate::languages::Pair::parse(from, to).unwrap();
            assert_eq!(out.use_personal(), to != "zh");
            assert_eq!(
                out.audition_language(),
                if to == "es" { "es" } else { "en" }
            );
            assert!(out.preferences()["personal"].as_bool().unwrap());
        }
    }
    #[test]
    fn reject_stale_translation_after_cancel_or_new_press() {
        assert!(valid_job(3, 3, true, false));
        assert!(!valid_job(3, 4, true, false));
        assert!(!valid_job(3, 3, false, false));
        assert!(!valid_job(3, 3, true, true));
    }
}
