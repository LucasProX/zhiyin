//! One physical source, one VB-CABLE writer, no changes to Windows endpoint
//! policy. Only applications explicitly listening to CABLE Output receive audio.
use crate::{
    audio,
    bridge::{Bridge, Event},
    capture::{self, PreviewCapture},
    personal::{Source, Stage},
    routing, speech, UiEvent,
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
mod downloads;
mod enrollment;
use enrollment::{Enrollment, SavedVoice};

pub enum Command {
    PackProgress(u64, u8),
    PackDone(u64, Result<(), String>),
    Ui(String),
    VoiceProgress(u64, Stage),
    AuditionStarted(u64),
    Ready(u64, Rendered),
    Done(u64, Result<(), String>),
    TrialOpened(u64, Result<PreviewCapture, String>),
    Exit,
}

pub(crate) struct Rendered {
    text: String,
    samples: Vec<f32>,
    rate: u32,
    source: Source,
}

struct Live {
    audio: Bridge,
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

#[derive(Default)]
struct CableSession {
    name: String,
    error: String,
    available: bool,
}
impl CableSession {
    fn scan() -> Self {
        match routing::cable_label() {
            Ok(name) => {
                let error = audio::check_cable_output().err().unwrap_or_default();
                Self {
                    name,
                    available: error.is_empty(),
                    error,
                }
            }
            Err(reason) => Self {
                name: "CABLE Output (VB-Audio Virtual Cable)".into(),
                available: false,
                error: reason,
            },
        }
    }
}
pub(crate) fn virtual_report() -> Value {
    let cable = CableSession::scan();
    let apps = routing::capture_apps();
    let (connected, bypass) = apps.map(|a| (a.connected, a.bypass)).unwrap_or_default();
    json!({"virtualOnly":true, "captureStarted":false, "defaultsChanged":false,
        "enginePresent":speech::ready(),"cableAvailable":cable.available,
        "recognitionReady":crate::packs::Component::Recognition.path().is_some(),
        "defaultDownloadBytes":crate::packs::missing("en",false).iter().map(|p|p.bytes()).sum::<u64>(),
        "cableName":cable.name, "cableError":cable.error, "microphone":routing::microphone().ok().map(|d|d.1),
        "connected":connected,"bypass":bypass, "writerError":routing::check_writer().err(), "version":env!("CARGO_PKG_VERSION")})
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Trigger {
    Button,
    Shortcut,
    Enrollment,
}
enum Trial {
    Opening(Trigger),
    Listening(Trigger, PreviewCapture),
    Draining(PreviewCapture),
}

// The first foreground sample establishes a baseline. A shortcut already
// held while entering the sheet or switching windows is not a new press.
fn key_edge(last: &mut Option<bool>, down: bool) -> Option<bool> {
    last.replace(down)
        .filter(|prev| *prev != down)
        .map(|_| down)
}

struct Session {
    downloads: downloads::Downloads,
    enrollment: Option<Enrollment>,
    output: OutputSettings,
    hwnd: isize,
    trial: Option<Trial>,
    last_key: Option<bool>,
    proxy: EventLoopProxy<UiEvent>,
    tx: Sender<Command>,
    cable: CableSession,
    mode: Mode,
    live: Option<Live>,
    connected: Vec<String>,
    bypass: Vec<String>,
    check_error: String,
    player: String,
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
            downloads: downloads::Downloads::new(),
            enrollment: None,
            output: OutputSettings::read(),
            proxy,
            tx: to_worker,
            cable: CableSession::default(),
            hwnd,
            trial: None,
            last_key: None,
            mode: Mode::Off,
            live: None,
            connected: vec![],
            bypass: vec![],
            check_error: String::new(),
            key: configured_key(),
            engine: false,
            player: String::new(),
            job: 0,
            active: Arc::new(AtomicBool::new(false)),
            phase: "idle",
            text: String::new(),
            last_scan: Instant::now(),
            last_meter: Instant::now(),
            since: Instant::now(),
            mic: String::new(),
            error: String::new(),
        };
        // Starting the app, checking devices and viewing settings never open the mic.
        s.scan();
        s.update();
        s.run(rx)
    });
    (tx, handle)
}
impl Session {
    fn scan(&mut self) {
        use cpal::traits::{DeviceTrait, HostTrait};
        self.engine = speech::ready();
        self.mic = routing::microphone().map(|d| d.1).unwrap_or_else(|e| e);
        self.cable = CableSession::scan();
        self.player = cpal::default_host()
            .default_output_device()
            .and_then(|d| d.name().ok())
            .filter(|name| routing::cable_render_pin(name).is_none())
            .unwrap_or_else(|| "本机播放不可用".into());
        self.last_scan = Instant::now();
    }
    fn emit(&self, v: Value) {
        let _ = self.proxy.send_event(UiEvent::State(v.to_string()));
    }
    fn update(&self) {
        let mut state = json!({
            "mode":match self.mode {Mode::Off=>"off",Mode::Test=>"test",Mode::Global=>"global"},
            "phase":self.phase, "text":self.text, "key":self.key, "engine":self.engine,
            "universal":true, "virtualMic":true, "cable":self.cable.available,
            "cableName":self.cable.name,"portError":self.cable.error, "error":self.error,
            "mic":self.mic, "player":self.player, "bypass":self.bypass,
            "connected":self.connected, "checkError":self.check_error
        });
        state["personalReady"] = json!(self.output.available);
        self.downloads.describe(&mut state, self.output.pair.to);
        state["from"] = json!(self.output.pair.from);
        state["to"] = json!(self.output.pair.to);
        state["personal"] =
            json!(self.output.personal && crate::catalog::supports_personal(self.output.pair.to));
        self.profile_state(&mut state);
        state["gameTerms"] = json!(self.output.terms);
        state["termsReady"] = json!(self.output.terms_available);
        state["outputError"] = json!(self.output.message);
        state["voice"] = self.output.stage.report(self.output.demo);
        state["pttKey"] = json!(crate::delivery::label(self.output.ptt));
        self.emit(state);
    }
    // Invalidate pending translation without touching the audio gate. Pressed
    // arrives after the input callback already started capturing the NEW clip.
    fn invalidate(&mut self) {
        self.output.waiting = None;
        self.output.gate = None;
        self.output.clear_voice();
        self.output.callout = None;
        self.output.renderer = None;
        self.active.store(false, Release);
        self.job = self.job.wrapping_add(1);
        drop(self.trial.take());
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
        drop(self.live.take());
        self.bypass.clear();
        self.connected.clear();
        self.check_error.clear();
        self.mode = Mode::Off;
        self.scan();
    }
    fn failed(&mut self, e: String) {
        self.stop();
        self.error = e;
        self.update();
    }
    fn monitor(&mut self) {
        if self.live.is_none() {
            return;
        }
        self.last_scan = Instant::now();
        if let Err(e) = routing::check_writer() {
            self.failed(e);
            return;
        }
        let apps = routing::capture_apps();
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
    fn attach(&mut self) -> Result<(), String> {
        if cfg!(feature = "preview") {
            return Err("界面预览不会打开麦克风".into());
        }
        if !self.cable.available {
            return Err(self.cable.error.clone());
        }
        if !self.engine {
            return Err("离线翻译引擎不完整，请修复安装".into());
        }
        if !self.output.pair.ready() {
            return Err("请先下载当前语言需要的翻译组件".into());
        }
        let (_, mic) = routing::microphone()?;
        routing::check_writer()?;
        let audio = Bridge::start(&mic, self.key)?;
        self.mic = mic;
        self.live = Some(Live { audio });
        self.mode = Mode::Global;
        self.monitor();
        Ok(())
    }
    fn activate(&mut self) {
        if self.mode != Mode::Off {
            return;
        }
        self.cancel();
        self.scan();
        if let Err(e) = self.attach() {
            self.error = e;
        }
    }
    fn cable_website(&mut self) {
        if cfg!(feature = "preview") {
            return;
        }
        use windows::{
            core::{w, PCWSTR},
            Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
        };
        // Open only the official fixed link, only after a user click.
        let result = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                w!("https://vb-audio.com/Cable/"),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if result.0 as isize <= 32 {
            self.error = "请在浏览器中访问 vb-audio.com/Cable/".into();
        }
    }
    fn preview_focus(&self) -> bool {
        unsafe { GetForegroundWindow().0 as isize == self.hwnd }
    }

    fn trial_error(&mut self, reason: impl Into<String>) {
        self.invalidate();
        self.error = reason.into();
        self.update();
    }

    fn trial_blur(&mut self) {
        self.last_key = None;
        if self.mode == Mode::Test && self.phase != "idle" {
            self.invalidate();
            if self.enrollment.is_some() {
                self.error = "切换窗口后已停止录制或试听".into();
            }
            self.update();
        }
    }

    fn begin_trial(&mut self, trigger: Trigger) {
        if self.mode != Mode::Test || self.phase != "idle" || !self.preview_focus() {
            return;
        }
        if cfg!(feature = "preview") {
            return self.trial_error("界面预览不会打开麦克风");
        }
        if !self.engine {
            return self.trial_error("语音引擎不完整，请修复安装");
        }
        if trigger != Trigger::Enrollment && !self.output.pair.ready() {
            return self.trial_error("请先下载当前语言需要的翻译组件");
        }
        self.invalidate();
        self.trial = Some(Trial::Opening(trigger));
        self.phase = "opening";
        self.since = Instant::now();
        self.active = Arc::new(AtomicBool::new(true));
        self.update();

        // Opening WASAPI can take several seconds. Keep the session responsive
        // to key-up, window blur and cancellation. The capture worker discards
        // packets until this session explicitly arms it after a second check.
        let (tx, job, active, hwnd) = (self.tx.clone(), self.job, self.active.clone(), self.hwnd);
        let shown_input = self
            .enrollment
            .as_ref()
            .and_then(|setup| setup.input_id.clone());
        let opening = thread::Builder::new()
            .name("Lilt preview".into())
            .spawn(move || {
                let source = if trigger == Trigger::Enrollment {
                    capture::idle()
                        .map_err(|_| enrollment::capture_conflict())
                        .and_then(|_| {
                            shown_input.ok_or_else(|| "录音设备已变化，请重试".to_owned())
                        })
                } else {
                    routing::microphone().map(|(id, _)| id)
                };
                let result = source.and_then(|id| {
                    if !active.load(Acquire) || unsafe { GetForegroundWindow().0 as isize } != hwnd
                    {
                        return Err("试听已取消".into());
                    }
                    if trigger == Trigger::Enrollment {
                        PreviewCapture::enroll(&id)
                    } else {
                        PreviewCapture::preview(&id)
                    }
                });
                if active.load(Acquire) {
                    let _ = tx.send(Command::TrialOpened(job, result));
                }
            });
        if opening.is_err() {
            self.trial_error("无法启动本机试听");
        }
    }

    fn trial_opened(&mut self, job: u64, result: Result<PreviewCapture, String>) {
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
                if trigger == Trigger::Enrollment {
                    if let Err(reason) = self.check_sample_stream() {
                        return self.trial_error(reason);
                    }
                    self.last_scan = Instant::now();
                }
                raw.set_held(true);
                self.trial = Some(Trial::Listening(trigger, raw));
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

    fn tick_trial(&mut self) {
        if !self.preview_focus() {
            return self.trial_blur();
        }
        if cfg!(feature = "preview") {
            return;
        }
        let enrolling = self.enrollment.is_some();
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
                    return self.trial_error(capture::TOO_LONG);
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
                Ok(data) if enrolling && self.phase == "finishing" => self.finish_sample(data),
                Ok(data) if self.phase == "finishing" => self.process(Phrase::Captured(data)),
                Ok(_) => self.trial_error("录音提前结束，请重试"),
                Err(e) => self.trial_error(e),
            }
        }
    }
    fn process(&mut self, input: Phrase) {
        let (callout, prepared) = (self.output.callout.take(), self.output.renderer.take());
        self.invalidate();
        {
            self.output.demo = matches!(input, Phrase::Demo);
        }
        self.phase = "thinking";
        self.active = Arc::new(AtomicBool::new(true));
        self.update();
        let (tx, id, token) = (self.tx.clone(), self.job, self.active.clone());
        let pair = self.output.pair;
        let personal = self.output.use_personal();
        thread::spawn(move || {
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
                Phrase::Demo => pair.demo(|| token.load(Acquire)),
            };
            let out = samples.and_then(|mut data| {
                let short =
                    callout.and_then(|worker| worker.translate(&data, || token.load(Acquire)));
                let translated = match short {
                    Some(text) => Ok(text),
                    None => pair.translate(&data, || token.load(Acquire)),
                };
                let result = translated.and_then(|text| {
                    if !token.load(Acquire) {
                        return Err(String::new());
                    }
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
                    Ok(Command::Ready(
                        id,
                        Rendered {
                            text,
                            samples,
                            rate,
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
        self.mode == Mode::Off
    }

    fn ui(&mut self, cmd: &str) {
        if self.pack_command(cmd) {
            self.update();
            return;
        }
        if self.enrollment.is_some() {
            self.profile_action(cmd);
            return;
        }
        match cmd {
            value if value.starts_with("languages:") && self.phase == "idle" => {
                if let Some(pair) = value["languages:".len()..]
                    .split_once(':')
                    .and_then(|(from, to)| crate::languages::Pair::parse(from, to))
                {
                    self.select_language(pair);
                }
            }
            "profile:open" if self.phase == "idle" => {
                self.open_profile();
                return;
            }
            "voice:system" | "voice:personal" if self.phase == "idle" => {
                if !crate::catalog::supports_personal(self.output.pair.to) {
                    return;
                }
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
            value if value.starts_with("ptt:") && self.phase == "idle" => {
                if let Some(key) = crate::delivery::key(&value[4..]) {
                    self.output.ptt = key;
                    self.output.save();
                }
            }
            "terms:on" | "terms:off" if self.phase == "idle" => {
                self.output.terms_available = crate::personal::callouts::available();
                if cmd == "terms:on" && !self.output.terms_available {
                    self.request_callouts();
                } else {
                    self.output.terms = cmd == "terms:on";
                    self.output.save();
                }
            }
            "cable:website" => self.cable_website(),
            "sync" => {
                self.refresh_packs();
                if self.can_start() {
                    let pending = !self.cable.available;
                    self.scan();
                    if pending && self.cable.available {
                        self.error.clear();
                    }
                } else if self.live.is_some() {
                    self.monitor();
                }
            }
            "enable" | "trial" if self.can_start() && !self.output.pair.ready() => {
                self.select_language(self.output.pair);
            }
            "enable" if self.can_start() => self.activate(),
            "trial" if self.can_start() => {
                self.cancel();
                self.mode = Mode::Test;
                self.last_key = None;
            }
            "stop" => self.stop(),
            "cancel" => self.cancel(),
            "preview-blur" if self.mode == Mode::Test => self.trial_blur(),
            "press" if self.mode == Mode::Test => self.begin_trial(Trigger::Button),
            "release" if self.mode == Mode::Test => self.end_trial(Trigger::Button),
            "demo" if self.mode == Mode::Test && self.phase == "idle" => {
                if self.request_demo_voice() {
                    self.update();
                    return;
                }
                self.process(Phrase::Demo)
            }
            "key:5" | "key:6" | "key:119" if self.phase == "idle" => {
                self.key = cmd[4..].parse().unwrap_or(5);
                self.last_key = None;
                if let Some(live) = &self.live {
                    live.audio.set_key(self.key)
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
                Event::Pressed => {
                    self.invalidate();
                    {
                        self.output.origin = unsafe { GetForegroundWindow().0 as isize };
                        self.output.prime();
                    }
                    self.since = Instant::now();
                    self.phase = "listening";
                    self.update();
                }
                Event::Released(data) => self.process(Phrase::Captured(data)),
                Event::Finished => {
                    if self.phase == "speaking"
                        && self.live.as_ref().is_some_and(|l| !l.audio.is_playing())
                    {
                        {
                            self.output.gate = None;
                        }
                        self.phase = "idle";
                        self.update();
                    }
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
            Mode::Off => return,
            Mode::Global => {
                self.events();
                self.ptt_tick();
                if self.last_scan.elapsed() >= Duration::from_millis(850) {
                    self.monitor()
                }
            }
            Mode::Test => self.tick_trial(),
        }
        if self.phase == "listening" && self.last_meter.elapsed() >= Duration::from_millis(45) {
            let level = self.live.as_ref().map(|l| l.audio.level());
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
            if let Err(e) = routing::check_writer() {
                self.failed(e);
                return;
            }
            if let Err(e) = live.audio.play(s, r) {
                self.invalidate();
                self.error = e;
                self.update();
                return;
            }
        } else if self.mode == Mode::Test {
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
        loop {
            let timeout = if self.mode == Mode::Off {
                Duration::from_secs(3)
            } else {
                Duration::from_millis(14)
            };
            match rx.recv_timeout(timeout) {
                Ok(Command::Exit) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    self.downloads.cancel();
                    self.stop();
                    break;
                }
                Ok(Command::Ui(cmd)) => self.ui(&cmd),
                Ok(Command::PackProgress(id, pct)) => {
                    if self.downloads.progress(id, pct) {
                        self.update();
                    }
                }
                Ok(Command::PackDone(id, result)) => self.finish_pack(id, result),
                Ok(Command::TrialOpened(job, result)) => self.trial_opened(job, result),
                Ok(Command::AuditionStarted(id))
                    if self.enrollment.is_some()
                        && id == self.job
                        && self.active.load(Acquire)
                        && self.phase == "audition" =>
                {
                    self.phase = "english";
                    self.update();
                }
                Ok(Command::VoiceProgress(id, stage)) => {
                    if self.current_job(id) && self.phase == "thinking" {
                        self.output.stage = stage;
                        self.update();
                    }
                }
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
                        self.output.clear_voice();
                        self.error = e;
                    }
                    self.update();
                }
                _ => {}
            }
            self.tick()
        }
    }
}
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
impl OutputSettings {
    fn read() -> Self {
        let pref: Value = preference()
            .and_then(|p| std::fs::read(p.with_file_name("delivery.json")).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut settings = Self::from_value(
            &pref,
            crate::packs::runtime_ready(),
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
        self.pair.to
    }
    fn refresh_model(&mut self) {
        self.available = crate::catalog::supports_personal(self.pair.to)
            && crate::personal::available_for(self.pair.to);
    }
    fn use_personal(&self) -> bool {
        self.personal
            && self.available
            && self.saved.usable()
            && crate::catalog::supports_personal(self.pair.to)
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
            // phrase early. Let the bridge finish the held interval and discard.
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
}
#[cfg(test)]
mod tests {
    use super::*;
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
    #[test]
    fn language_directions_save_and_restore() {
        for from in ["zh", "es", "en", "ru"] {
            for to in ["zh", "es", "en", "ru"] {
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
    fn profile_is_used_only_for_supported_targets() {
        let mut out = OutputSettings::from_value(&json!({"personal":true}), true, true);
        out.set_profile(SavedVoice::Ready(80000));
        for to in crate::catalog::ALL
            .iter()
            .map(|item| item.code)
            .filter(|code| crate::catalog::output(code))
        {
            let from = if to == "zh" { "en" } else { "zh" };
            out.pair = crate::languages::Pair::parse(from, to).unwrap();
            assert_eq!(out.use_personal(), crate::catalog::supports_personal(to));
            if !crate::catalog::supports_personal(to) {
                out.prime();
                assert!(out.renderer.is_none());
            }
            assert_eq!(out.audition_language(), to);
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
