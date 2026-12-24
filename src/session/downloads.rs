//! Keep downloads separate from speech jobs so speaking, cancelling a phrase,
//! or changing audio devices never swaps a language halfway through a phrase.
use super::*;
use crate::{
    languages::Pair,
    packs::{self, Component},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    System,
    Ask,
    Loading,
    Failed,
    Ready,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Purpose {
    Direction,
    Personal,
    Callouts,
    Demo,
}
struct Offer {
    pair: Pair,
    purpose: Purpose,
    parts: Vec<Component>,
    phase: Phase,
    pct: u8,
    message: String,
}

impl Offer {
    fn state(&self) -> Value {
        let demo = self.purpose == Purpose::Demo;
        let lang = crate::catalog::name(if demo { self.pair.from } else { self.pair.to });
        if self.phase == Phase::System {
            return json!({"phase":"system","title":format!("添加{lang}系统语音"),
                "message":self.message,"parts":"","pct":0,"mb":0,"demo":false});
        }
        let title = if self.parts == [Component::Recognition] {
            "通用语音识别".into()
        } else if self.purpose == Purpose::Callouts {
            "中文游戏报点".into()
        } else if demo {
            format!("{lang}示例语音")
        } else if self.parts.len() == 1
            && Component::personal(self.pair.to) == self.parts.first().copied()
        {
            format!("{lang}本人音色")
        } else {
            format!("{lang}翻译组件")
        };
        let parts = self
            .parts
            .iter()
            .map(|p| p.label())
            .collect::<Vec<_>>()
            .join("、");
        let bytes = self.parts.iter().map(|p| p.bytes()).sum::<u64>();
        let phase = match self.phase {
            Phase::System => unreachable!(),
            Phase::Ask => "ask",
            Phase::Loading => "loading",
            Phase::Failed => "failed",
            Phase::Ready => "ready",
        };
        let details = self
            .parts
            .iter()
            .map(|p| json!({"name":p.label(),"mb":p.bytes().div_ceil(1_000_000)}))
            .collect::<Vec<_>>();
        json!({"phase":phase,"title":title,"parts":parts,"mb":bytes.div_ceil(1_000_000),"pct":self.pct,"message":self.message,"demo":demo,
            "shared":self.parts.contains(&Component::Recognition), "details":details,
            "callouts":self.purpose == Purpose::Callouts, "personal":self.purpose == Purpose::Personal})
    }
}

struct Transfer {
    token: Arc<AtomicBool>,
    worker: thread::JoinHandle<()>,
}
pub(super) struct Downloads {
    missing: Vec<&'static str>,
    missing_demo: Vec<&'static str>,
    missing_personal: Vec<&'static str>,
    languages: Value,
    changed: std::cell::Cell<bool>,
    runtime: bool,
    recognition_ready: bool,
    generation: u64,
    offer: Option<Offer>,
    task: Option<Transfer>,
}
impl Downloads {
    pub(super) fn new() -> Self {
        let mut state = Self {
            missing: vec![],
            missing_demo: vec![],
            missing_personal: vec![],
            languages: Value::Null,
            changed: std::cell::Cell::new(false),
            runtime: false,
            recognition_ready: false,
            generation: 0,
            offer: None,
            task: None,
        };
        state.scan();
        state
    }
    fn scan(&mut self) {
        let codes = || {
            crate::catalog::ALL
                .iter()
                .map(|l| l.code)
                .filter(|code| crate::catalog::output(code))
        };
        self.missing = codes()
            .filter(|to| !packs::missing(to, false).is_empty())
            .collect();
        self.missing_demo = codes()
            .filter(|lang| Component::voice(lang).is_some_and(|v| v.path().is_none()))
            .collect();
        self.missing_personal = codes()
            .filter(|lang| Component::personal(lang).is_some_and(|v| v.path().is_none()))
            .collect();
        self.languages = crate::catalog::describe(&crate::windows_voice::installed());
        self.changed.set(true);
        self.runtime = packs::runtime_ready();
        self.recognition_ready = Component::Recognition.path().is_some();
    }
    pub(super) fn describe(&self, state: &mut Value, to: &str) {
        state["pack"] = self.offer.as_ref().map_or(Value::Null, Offer::state);
        state["missing"] = json!(self.missing);
        state["recognitionReady"] = json!(self.recognition_ready);
        state["missingDemo"] = json!(self.missing_demo);
        state["missingPersonal"] = json!(self.missing_personal);
        state["version"] = json!(env!("CARGO_PKG_VERSION"));
        if self.changed.replace(false) {
            state["languages"] = self.languages.clone();
        }
        state["personalDownload"] = json!(
            self.runtime && Component::personal(to).is_some() && state["personalReady"] != true
        );
    }
    fn ask(&mut self, pair: Pair, purpose: Purpose, parts: Vec<Component>) {
        if !parts.is_empty() && self.task.is_none() {
            self.offer = Some(Offer {
                pair,
                purpose,
                parts,
                phase: Phase::Ask,
                pct: 0,
                message: String::new(),
            });
        }
    }
    pub(super) fn cancel(&mut self) {
        self.offer = None;
        if let Some(task) = self.task.take() {
            task.token.store(false, Release);
            // Invalidate late progress before accepting another request.
            self.generation = self.generation.wrapping_add(1);
            let _ = task.worker.join();
        }
    }
    fn start(&mut self, tx: Sender<Command>) {
        let Some(offer) = self.offer.as_mut() else {
            return;
        };
        if self.task.is_some() || !matches!(offer.phase, Phase::Ask | Phase::Failed) {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        let id = self.generation;
        let token = Arc::new(AtomicBool::new(true));
        let running = token.clone();
        let parts = offer.parts.clone();
        offer.phase = Phase::Loading;
        offer.pct = 0;
        offer.message.clear();
        let worker = thread::spawn(move || {
            let result = packs::install(&parts, &|| running.load(Acquire), &mut |pct| {
                let _ = tx.send(Command::PackProgress(id, pct));
            });
            let _ = tx.send(Command::PackDone(id, result));
        });
        self.task = Some(Transfer { token, worker });
    }
    pub(super) fn progress(&mut self, id: u64, pct: u8) -> bool {
        if self.generation != id {
            return false;
        }
        if let Some(o) = self
            .offer
            .as_mut()
            .filter(|o| o.phase == Phase::Loading && pct > o.pct)
        {
            o.pct = pct.min(100);
            return true;
        }
        false
    }
}
impl Session {
    pub(super) fn refresh_packs(&mut self) {
        self.downloads.scan();
        self.output.refresh_model();
        self.output.terms_available = crate::personal::callouts::available();
    }
    // Recording a source language needs only Whisper. The sample button
    // separately offers the speaker for generating its source utterance.
    pub(super) fn request_demo_voice(&mut self) -> bool {
        let pair = self.output.pair;
        if let Some(voice) = Component::voice(pair.from).filter(|v| v.path().is_none()) {
            self.downloads.ask(pair, Purpose::Demo, vec![voice]);
            return true;
        }
        false
    }
    pub(super) fn request_voice_pack(&mut self) {
        let pair = self.output.pair;
        if self.downloads.runtime {
            if let Some(model) = Component::personal(pair.to).filter(|m| m.path().is_none()) {
                self.downloads.ask(pair, Purpose::Personal, vec![model]);
                return;
            }
        }
        self.output.message = "本机语音引擎不完整，请修复安装".into();
    }
    pub(super) fn request_callouts(&mut self) {
        if self.output.pair == Pair::default() && self.downloads.runtime {
            self.downloads.ask(
                self.output.pair,
                Purpose::Callouts,
                vec![Component::Callouts],
            );
        } else {
            self.output.message = "中文游戏报点需要中文转英语和完整的语音引擎".into();
        }
    }
    pub(super) fn select_language(&mut self, pair: Pair) {
        // Input selection alone must not prompt for a target the user is
        // about to change. All inputs share the same recognition model.
        if self.mode == Mode::Off
            && pair.to == self.output.pair.to
            && pair.from != self.output.pair.from
        {
            self.apply_language(pair);
            return;
        }
        if crate::catalog::system(pair.to) && !crate::language_voice::ready(pair.to) {
            self.downloads.offer = Some(Offer {
                pair,
                purpose: Purpose::Direction,
                parts: vec![],
                phase: Phase::System,
                pct: 0,
                message: format!(
                    "请在 Windows「语音」设置里添加{}语音，安装完成后返回这里重新检测。",
                    crate::catalog::name(pair.to)
                ),
            });
            return;
        }
        // Selecting a language only requires its default voice. The separate
        // voice switch is the user's opt-in for a new personal model download.
        let parts = packs::missing(pair.to, false);
        if !parts.is_empty() {
            self.downloads.ask(pair, Purpose::Direction, parts);
            return;
        }
        if !pair.ready() {
            self.error = "本机翻译引擎不完整，请修复安装".into();
            return;
        }
        self.apply_language(pair);
    }
    fn apply_language(&mut self, pair: Pair) {
        self.output.pair = pair;
        self.output.refresh_model();
        self.output.callout = None;
        self.output.renderer = None;
        self.output.clear_voice();
        self.text.clear();
        self.error.clear();
        self.output.save();
    }
    fn pack_idle(&self) -> bool {
        self.phase == "idle" && self.enrollment.is_none()
    }
    pub(super) fn pack_command(&mut self, cmd: &str) -> bool {
        match cmd {
            "pack:settings" => {
                if let Some(o) = self
                    .downloads
                    .offer
                    .as_mut()
                    .filter(|o| o.phase == Phase::System)
                {
                    if !cfg!(feature = "preview") {
                        if let Err(reason) = crate::windows_voice::settings() {
                            o.message = reason;
                        }
                    }
                }
            }
            "pack:retry" => {
                if self.pack_idle()
                    && self
                        .downloads
                        .offer
                        .as_ref()
                        .is_some_and(|o| o.phase == Phase::System)
                {
                    let old = self.downloads.offer.take().unwrap();
                    self.refresh_packs();
                    self.select_language(old.pair);
                }
            }
            "pack:cancel" => {
                self.downloads.cancel();
                self.refresh_packs();
            }
            "pack:install" => {
                if self.pack_idle() && !cfg!(feature = "preview") {
                    self.downloads.start(self.tx.clone());
                }
            }
            "pack:apply" => self.apply_pack(),
            _ => {
                return self.downloads.offer.is_some()
                    && (cmd.starts_with("languages:")
                        || cmd.starts_with("voice:")
                        || matches!(
                            cmd,
                            "profile:open" | "demo" | "enable" | "trial" | "terms:on"
                        ))
            }
        }
        true
    }
    pub(super) fn finish_pack(&mut self, id: u64, result: Result<(), String>) {
        if id != self.downloads.generation {
            return;
        }
        let Some(task) = self.downloads.task.take() else {
            return;
        };
        let _ = task.worker.join();
        self.refresh_packs();
        let Some(offer) = self.downloads.offer.as_mut() else {
            return;
        };
        let remaining: Vec<_> = offer
            .parts
            .iter()
            .copied()
            .filter(|p| p.path().is_none())
            .collect();
        if !remaining.is_empty() {
            offer.parts = remaining;
            offer.phase = Phase::Failed;
            offer.message = result
                .err()
                .unwrap_or_else(|| "组件未能加载，请重新下载".into());
        } else {
            offer.pct = 100;
            offer.phase = Phase::Ready;
            self.apply_pack();
        }
        self.update();
    }
    fn apply_pack(&mut self) {
        if !self.pack_idle()
            || !self
                .downloads
                .offer
                .as_ref()
                .is_some_and(|o| o.phase == Phase::Ready)
        {
            return;
        }
        let Some(o) = self.downloads.offer.take() else {
            return;
        };
        match o.purpose {
            Purpose::Personal => self.ui("voice:personal"),
            Purpose::Callouts => self.ui("terms:on"),
            Purpose::Direction => self.select_language(o.pair),
            Purpose::Demo => {} // Never play sound automatically after a download.
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_confirmed_download_can_start_and_late_messages_are_ignored() {
        let mut d = Downloads {
            missing: vec!["es"],
            missing_demo: vec!["ru"],
            missing_personal: vec![],
            languages: Value::Null,
            changed: std::cell::Cell::new(false),
            runtime: true,
            recognition_ready: true,
            generation: 3,
            offer: None,
            task: None,
        };
        let pair = Pair::parse("zh", "es").unwrap();
        d.ask(
            pair,
            Purpose::Direction,
            vec![Component::SpanishText, Component::SpanishVoice],
        );
        let mut state = json!({"personalReady":false});
        d.describe(&mut state, "es");
        assert_eq!(state["pack"]["phase"], "ask");
        assert_eq!(state["pack"]["mb"], 109);
        assert_eq!(state["personalDownload"], true);
        assert!(d.task.is_none());
        assert!(!d.progress(3, 25));
        d.offer.as_mut().unwrap().phase = Phase::Loading;
        assert!(!d.progress(2, 80));
        assert!(d.progress(3, 42));
        assert!(!d.progress(3, 20));
        d.cancel();
        assert!(!d.progress(3, 100));
        assert!(d.offer.is_none());
        let pair = Pair::parse("ru", "en").unwrap();
        d.ask(pair, Purpose::Demo, vec![Component::RussianVoice]);
        d.describe(&mut state, "en");
        assert_eq!(state["missingDemo"], json!(["ru"]));
        assert_eq!(state["pack"]["demo"], true);
        assert_eq!(state["pack"]["title"], "俄语示例语音");
        assert_eq!(state["pack"]["mb"], 22);
        assert!(d.task.is_none());
        d.ask(pair, Purpose::Direction, vec![Component::Recognition]);
        d.describe(&mut state, "en");
        assert_eq!(state["pack"]["mb"], 191);
        assert_eq!(state["pack"]["shared"], true);
        assert_eq!(state["pack"]["details"][0]["name"], "通用语音识别");
        d.ask(
            Pair::default(),
            Purpose::Callouts,
            vec![Component::Callouts],
        );
        d.describe(&mut state, "en");
        assert_eq!(state["pack"]["callouts"], true);
        assert_eq!(state["pack"]["shared"], false);
        assert_eq!(state["pack"]["mb"], 164);
    }
}
