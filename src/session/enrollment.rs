//! Foreground-only enrollment. While this sheet is open the live bridge is
//! detached and the normal PTT and sample commands cannot reach the translator.
use super::*;
use crate::personal::{example, profile, Pending};

// A friendly process list is for diagnosis only. The WASAPI ownership check
// must still reject unknown, brokered and multi-process sessions.
pub(super) fn capture_conflict() -> String {
    if let Ok(apps) = crate::routing::endpoint_apps(&[]) {
        if let Some(name) = apps.bypass.first() {
            let label: String = name.chars().take(18).collect();
            return format!("{label} 正在录音，请先结束录音或通话再重试");
        }
    }
    "暂时无法确认麦克风的使用状态，请稍后重试".into()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum SavedVoice {
    Empty,
    Invalid,
    Ready(usize),
}
impl SavedVoice {
    pub(super) fn read() -> Self {
        if cfg!(feature = "preview") {
            return Self::Empty;
        }
        match profile::load() {
            Ok(Some(mut pcm)) => {
                let len = pcm.len();
                pcm.fill(0.);
                Self::Ready(len)
            }
            Ok(None) => Self::Empty,
            Err(_) => Self::Invalid,
        }
    }
    pub(super) fn usable(self) -> bool {
        matches!(self, Self::Ready(_))
    }
}
struct Sample(Vec<f32>);
impl Drop for Sample {
    fn drop(&mut self) {
        self.0.fill(0.);
    }
}
pub(super) struct Enrollment {
    resume: Mode,
    pub(super) input_id: Option<String>,
    draft: Option<Sample>,
    deleting: bool,
}
impl Session {
    pub(super) fn check_sample_stream(&self) -> Result<(), String> {
        let id = self
            .enrollment
            .as_ref()
            .and_then(|setup| setup.input_id.as_deref())
            .ok_or("录音设备已变化，请重试")?;
        capture::recording_sample(id).map_err(|_| capture_conflict())
    }

    pub(super) fn profile_state(&self, state: &mut Value) {
        let saved = self.output.saved;
        let setup = self.enrollment.as_ref();
        state["profileMs"] = json!(match saved {
            SavedVoice::Ready(n) => n / 16,
            _ => 0,
        });
        state["profileInvalid"] = json!(saved == SavedVoice::Invalid);
        state["enrolling"] = json!(setup.is_some());
        if let Some(setup) = setup {
            state["draftMs"] = json!(setup.draft.as_ref().map_or(0, |d| d.0.len() / 16));
            state["deleting"] = json!(setup.deleting);
            state["pausedLive"] = json!(setup.resume == Mode::Global);
            state["exampleText"] = json!(example(self.output.audition_language()));
        }
    }
    pub(super) fn open_profile(&mut self) {
        if self.phase != "idle" || self.enrollment.is_some() {
            return;
        }
        let resume = self.mode;
        self.output.refresh_model();
        self.stop();
        self.mode = Mode::Test;
        self.last_key = None;
        let input_id = self.profile_input();
        self.enrollment = Some(Enrollment {
            resume,
            input_id,
            draft: None,
            deleting: false,
        });
        #[cfg(not(feature = "preview"))]
        self.output.set_profile(SavedVoice::read());
        self.update();
    }

    fn profile_input(&mut self) -> Option<String> {
        match routing::microphone() {
            Ok((id, name)) => {
                self.mic = name;
                Some(id)
            }
            Err(_) => {
                self.mic = "请连接麦克风".into();
                None
            }
        }
    }

    fn close_profile(&mut self) {
        let Some(setup) = self.enrollment.take() else {
            return;
        };
        let resume = setup.resume;
        drop(setup);
        self.stop();
        self.last_key = None;
        match resume {
            Mode::Global => self.activate(),
            Mode::Test => self.mode = Mode::Test,
            Mode::Off => {}
        }
        self.update();
    }

    pub(super) fn finish_sample(&mut self, mut data: Vec<f32>) {
        let prepared = profile::prepare(&data);
        data.fill(0.);
        self.invalidate();
        if let Some(setup) = self.enrollment.as_mut() {
            match prepared {
                Ok(clip) => setup.draft = Some(Sample(clip)),
                Err(error) => self.error = error,
            }
        }
        self.update();
    }

    fn play_sample(&mut self, translated: bool) -> Result<(), String> {
        if translated && !crate::catalog::supports_personal(self.output.pair.to) {
            return Err("当前语言不支持本人音色".into());
        }
        if cfg!(feature = "preview") || !self.preview_focus() {
            return Err("请在 zhiyin 窗口内试听".into());
        }
        capture::idle().map_err(|_| capture_conflict())?;
        let mut sample = match self.enrollment.as_ref().and_then(|a| a.draft.as_ref()) {
            Some(draft) => Sample(draft.0.clone()),
            None => Sample(profile::load()?.ok_or("请先录制样音")?),
        };
        self.invalidate();
        let lang = self.output.audition_language();
        self.phase = if translated { "audition" } else { "original" };
        self.active = Arc::new(AtomicBool::new(true));
        let (tx, id, token, hwnd) = (self.tx.clone(), self.job, self.active.clone(), self.hwnd);
        thread::spawn(move || {
            let active =
                || token.load(Acquire) && unsafe { GetForegroundWindow().0 as isize } == hwnd;
            let result = (|| {
                if !active() {
                    return Err("试听已停止".into());
                }
                let (pcm, rate) = if translated {
                    // A local timbre demo may never silently play a system voice.
                    let rendered = Pending::prepare_for(lang)?
                        .render(example(lang), &sample.0, active)
                        .map_err(|_| "本人音色试听合成失败，请重试或重新录音".to_owned())?;
                    if !active() {
                        return Err("试听已停止".into());
                    }
                    let _ = tx.send(Command::AuditionStarted(id));
                    rendered
                } else {
                    (std::mem::take(&mut sample.0), 16_000)
                };
                drop(sample);
                audio::play(pcm, rate, false, active)
            })();
            let _ = tx.send(Command::Done(id, result));
        });
        Ok(())
    }

    fn commit_sample(&mut self) -> Result<(), String> {
        let sample = self
            .enrollment
            .as_ref()
            .and_then(|e| e.draft.as_ref())
            .ok_or("请先录制样音")?;
        if !self.output.available
            || !crate::personal::available_for(self.output.audition_language())
        {
            return Err("未找到完整的音色模型，请修复安装后重试".into());
        }
        if !cfg!(feature = "preview") {
            profile::save(&sample.0)?;
        }
        self.output.set_profile(SavedVoice::Ready(sample.0.len()));
        self.output.personal = true;
        self.output.save();
        Ok(())
    }

    fn delete_sample(&mut self) -> Result<(), String> {
        if !cfg!(feature = "preview") {
            profile::delete()?;
        }
        self.output.set_profile(SavedVoice::Empty);
        self.output.save();
        Ok(())
    }

    pub(super) fn profile_action(&mut self, cmd: &str) {
        // No other UI command can enable live delivery during enrollment.
        match cmd {
            "profile:close" | "stop" => return self.close_profile(),
            "preview-blur" => return self.trial_blur(),
            "profile:stop" if self.phase == "listening" => {
                return self.end_trial(Trigger::Enrollment)
            }
            "cancel" | "profile:stop" if self.phase != "idle" => {
                self.invalidate();
                self.update();
                return;
            }
            _ if self.phase != "idle" => return,
            _ => {}
        }
        let Some(setup) = self.enrollment.as_mut() else {
            return;
        };
        if setup.deleting && !matches!(cmd, "profile:keep" | "profile:delete-confirm") {
            return;
        }
        let result = match cmd {
            "profile:record" if self.output.available => {
                let shown = setup.input_id.clone();
                let current = self.profile_input();
                if current.is_none() || current != shown {
                    self.error = if current.is_none() {
                        "未找到可用的麦克风，请连接后重试"
                    } else {
                        "麦克风已变化，请核对下方设备后再点开始录制"
                    }
                    .into();
                    self.enrollment.as_mut().unwrap().input_id = current;
                    self.update();
                    return;
                }
                self.begin_trial(Trigger::Enrollment);
                return;
            }
            #[cfg(feature = "preview")]
            "profile:fixture" => {
                self.finish_sample(audio::demo().expect("synthetic PCM"));
                return;
            }
            "profile:retry" => {
                setup.draft = None;
                self.error.clear();
                Ok(())
            }
            "profile:play" => self.play_sample(false),
            "profile:english" => self.play_sample(true),
            "profile:save" => match self.commit_sample() {
                Ok(()) => return self.close_profile(),
                Err(error) => Err(error),
            },
            "profile:delete" if self.output.saved != SavedVoice::Empty && setup.draft.is_none() => {
                setup.deleting = true;
                self.error.clear();
                Ok(())
            }
            "profile:keep" => {
                setup.deleting = false;
                self.error.clear();
                Ok(())
            }
            "profile:delete-confirm" if setup.deleting => match self.delete_sample() {
                Ok(()) => return self.close_profile(),
                Err(error) => Err(error),
            },
            _ => return,
        };
        if let Err(error) = result {
            self.error = error;
        }
        self.update();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_preferences_never_enroll_or_enable_a_missing_sample() {
        let prefs = json!({"personal":true, "terms":true, "ptt":"V"});
        for reference in [
            SavedVoice::Empty,
            SavedVoice::Invalid,
            SavedVoice::Ready(80000),
        ] {
            let mut out = OutputSettings::from_value(&prefs, true, true);
            out.set_profile(reference);
            assert_eq!(out.personal, reference.usable());
            assert_eq!(out.preferences()["ptt"], "V");
            assert!(out.terms);
            out.set_profile(SavedVoice::Empty);
            assert!(!out.personal);
        }
    }
}
