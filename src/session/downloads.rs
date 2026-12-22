//! Keep downloads separate from speech jobs so speaking, cancelling a phrase,
//! or changing audio devices never swaps a language halfway through a phrase.
use super::*;
use crate::{
    languages::Pair,
    packs::{self, Component},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Ask,
    Loading,
    Failed,
    Ready,
}

struct Offer {
    pair: Pair,
    enable_voice: bool,
    parts: Vec<Component>,
    phase: Phase,
    pct: u8,
    message: String,
}

impl Offer {
    fn state(&self) -> Value {
        let lang = match self.pair.to {
            "es" => "西班牙语",
            "zh" => "中文",
            _ => "英语",
        };
        let title = if self.parts.len() == 1
            && Component::personal(self.pair.to) == self.parts.first().copied()
        {
            format!("{lang}本人音色")
        } else {
            format!("{lang}语言包")
        };
        let parts = self
            .parts
            .iter()
            .map(|p| p.label())
            .collect::<Vec<_>>()
            .join("、");
        let bytes = self.parts.iter().map(|p| p.bytes()).sum::<u64>();
        let phase = match self.phase {
            Phase::Ask => "ask",
            Phase::Loading => "loading",
            Phase::Failed => "failed",
            Phase::Ready => "ready",
        };
        json!({"phase":phase,"title":title,"parts":parts,"mb":bytes.div_ceil(1_000_000),"pct":self.pct,"message":self.message})
    }
}

struct Transfer {
    token: Arc<AtomicBool>,
    worker: thread::JoinHandle<()>,
}
pub(super) struct Downloads {
    missing: Vec<&'static str>,
    runtime: bool,
    generation: u64,
    offer: Option<Offer>,
    task: Option<Transfer>,
}
impl Downloads {
    pub(super) fn new() -> Self {
        let mut state = Self {
            missing: vec![],
            runtime: false,
            generation: 0,
            offer: None,
            task: None,
        };
        state.scan();
        state
    }
    fn scan(&mut self) {
        self.missing = ["zh", "es"]
            .into_iter()
            .filter(|to| !packs::missing(to, false).is_empty())
            .collect();
        self.runtime = packs::runtime_ready();
    }
    pub(super) fn describe(&self, state: &mut Value, to: &str) {
        state["pack"] = self.offer.as_ref().map_or(Value::Null, Offer::state);
        state["missing"] = json!(self.missing);
        state["personalDownload"] = json!(
            self.runtime && Component::personal(to).is_some() && state["personalReady"] != true
        );
    }
    fn ask(&mut self, pair: Pair, enable_voice: bool, parts: Vec<Component>) {
        if !parts.is_empty() && self.task.is_none() {
            self.offer = Some(Offer {
                pair,
                enable_voice,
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
    }
    pub(super) fn request_voice_pack(&mut self) {
        let pair = self.output.pair;
        if self.downloads.runtime && Component::personal(pair.to).is_some() {
            let parts = packs::missing(pair.to, true);
            if !parts.is_empty() {
                self.downloads.ask(pair, true, parts);
                return;
            }
        }
        self.output.message = "本机语音引擎不完整，请修复安装".into();
    }
    pub(super) fn select_language(&mut self, pair: Pair) {
        let parts = packs::missing(pair.to, self.output.personal);
        if !parts.is_empty() {
            self.downloads.ask(pair, false, parts);
            return;
        }
        if !pair.ready() {
            self.error = "本机翻译引擎不完整，请修复安装".into();
            return;
        }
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
        self.phase == "idle" && self.enrollment.is_none() && self.maintenance.task.is_none()
    }
    pub(super) fn pack_command(&mut self, cmd: &str) -> bool {
        match cmd {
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
                        || cmd == "profile:open")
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
        if o.enable_voice {
            // Follow the existing recording/consent flow if there is no saved sample.
            self.ui("voice:personal");
        } else {
            self.select_language(o.pair);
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
            runtime: true,
            generation: 3,
            offer: None,
            task: None,
        };
        let pair = Pair::parse("zh", "es").unwrap();
        d.ask(
            pair,
            false,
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
    }
}
