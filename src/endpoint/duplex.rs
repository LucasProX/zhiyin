//! Keep a previously verified hands-free transport clocked while a real
//! capture client uses its microphone. No capture client is created here.
//! WASAPI and session enumeration stay off the hotkey and APO threads.
use super::{devices, Indicators};
use crate::endpoint_raw::{audit::private_capture, Apartment};
use lilt_endpoint_core::wire::capture_guid;
use std::{
    path::PathBuf,
    sync::{atomic::Ordering::Release, mpsc, Arc},
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{Interface, HRESULT},
    Win32::{
        Media::Audio::*,
        System::Com::{CoTaskMemFree, CLSCTX_ALL},
    },
};

const BUSY: &str = "无法核实耳麦会话，未保持静音播放";
const BAD_FORMAT: &str = "蓝牙免提播放格式不受支持";
const IDLE: u32 = 0;
const RUNNING: u32 = 1;
const UNAVAILABLE: u32 = 2;

pub(crate) fn valid_render_id(id: &str) -> bool {
    id.strip_prefix("{0.0.0.00000000}.")
        .is_some_and(|tail| capture_guid(&format!("{{0.0.1.00000000}}.{tail}")).is_some())
}

// No product-name search, system default, or fallback to a stereo device.
// The preference carries only the two local endpoint IDs. Every activation
// also verifies the administrative capture binding and the live KS path.
pub(crate) struct Pair {
    capture: String,
    render: String,
}
impl Pair {
    fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        if lines.next()? != "lilt-hfp-duplex-v1" {
            return None;
        }
        let capture = lines.next()?;
        let render = lines.next()?;
        if lines.next().is_some() || capture_guid(capture).is_none() || !valid_render_id(render) {
            return None;
        }
        Some(Self {
            capture: capture.into(),
            render: render.into(),
        })
    }
    pub(crate) fn read() -> Option<Self> {
        let file = PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("Lilt")
            .join("hfp-duplex.txt");
        let info = file.symlink_metadata().ok()?;
        if !info.is_file() || info.len() > 256 {
            return None;
        }
        Self::parse(&std::fs::read_to_string(file).ok()?)
    }
    pub(crate) fn output_for(&self, id: &str) -> Option<&str> {
        self.capture
            .eq_ignore_ascii_case(id)
            .then_some(&self.render)
    }
    fn selected(&self, state: &Indicators) -> bool {
        state
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|d| d.passive && d.duplex && self.output_for(&d.id).is_some())
    }
}

fn external_recorder(manager: &IAudioSessionManager2) -> Result<bool, String> {
    unsafe {
        let sessions = manager.GetSessionEnumerator().map_err(|_| BUSY)?;
        for i in 0..sessions.GetCount().map_err(|_| BUSY)? {
            let s = sessions.GetSession(i).map_err(|_| BUSY)?;
            if s.GetState().map_err(|_| BUSY)? != AudioSessionStateActive {
                continue;
            }
            let ctl: IAudioSessionControl2 = s.cast().map_err(|_| BUSY)?;
            if ctl.IsSystemSoundsSession() != HRESULT(1) {
                continue;
            }
            let mut pid = 0;
            let hr = (ctl.vtable().GetProcessId)(ctl.as_raw(), &mut pid);
            if hr.0 == 0 && pid > 4 && pid != std::process::id() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

pub(crate) struct SilentOutput {
    render: IAudioRenderClient,
    client: IAudioClient2,
    frames: u32,
    stride: usize,
    sessions: IAudioSessionManager2,
}
impl Drop for SilentOutput {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}
impl SilentOutput {
    pub(crate) fn open_exclusive_test(input: &IMMDevice, expected: &str) -> Result<Self, String> {
        Self::open(input, expected, None)
    }
    fn open(
        input: &IMMDevice,
        expected: &str,
        live: Option<&IAudioSessionManager2>,
    ) -> Result<Self, String> {
        let dev = crate::endpoint::devices::paired_headset_render(input, expected)?;
        let sessions: IAudioSessionManager2 =
            unsafe { dev.Activate(CLSCTX_ALL, None) }.map_err(|_| BUSY)?;
        if live.is_none() && private_capture(&sessions)? {
            return Err(BUSY.into());
        }
        let client: IAudioClient2 =
            unsafe { dev.Activate(CLSCTX_ALL, None) }.map_err(|e| e.to_string())?;
        let raw = unsafe { client.GetMixFormat() }.map_err(|e| e.to_string())?;
        if raw.is_null() {
            return Err(BAD_FORMAT.into());
        }
        let stride = usize::from(unsafe { (*raw).nBlockAlign });
        let result = unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_NOPERSIST,
                1_000_000,
                0,
                raw,
                None,
            )
        };
        unsafe { CoTaskMemFree(Some(raw.cast())) };
        result.map_err(|e| e.to_string())?;
        let frames = unsafe { client.GetBufferSize() }.map_err(|e| e.to_string())?;
        if !(1..=128).contains(&stride) || !(1..=192_000).contains(&frames) {
            return Err(BAD_FORMAT.into());
        }
        let render = unsafe { client.GetService() }.map_err(|e| e.to_string())?;
        let output = Self {
            client,
            render,
            frames,
            stride,
            sessions,
        };
        output.poll()?;
        if let Some(manager) = live {
            if !external_recorder(manager)? {
                return Err(BUSY.into());
            }
        }
        unsafe { output.client.Start() }.map_err(|e| e.to_string())?;
        Ok(output)
    }
    pub(crate) fn finish(self) -> Result<(), String> {
        let sessions = self.sessions.clone();
        drop(self);
        let until = Instant::now() + Duration::from_secs(3);
        while private_capture(&sessions)? {
            if Instant::now() >= until {
                return Err("静音播放测试会话未释放".into());
            }
            thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }
    pub(crate) fn poll(&self) -> Result<(), String> {
        let padding = unsafe { self.client.GetCurrentPadding() }.map_err(|e| e.to_string())?;
        let count = self.frames.checked_sub(padding).ok_or(BAD_FORMAT)?;
        if count > 0 {
            unsafe {
                let ptr = self.render.GetBuffer(count).map_err(|e| e.to_string())?;
                if !ptr.is_null() {
                    std::ptr::write_bytes(ptr, 0, count as usize * self.stride);
                }
                self.render
                    .ReleaseBuffer(count, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }
}

struct Call {
    capture_sessions: IAudioSessionManager2,
    output: SilentOutput,
    next_check: Instant,
}
impl Call {
    fn start(pair: &Pair, state: &Indicators) -> Result<Option<Self>, String> {
        let input = devices::bound_headset(&pair.capture)?;
        let m: IAudioSessionManager2 =
            unsafe { input.Activate(CLSCTX_ALL, None) }.map_err(|_| BUSY)?;
        if !external_recorder(&m)? || !pair.selected(state) {
            return Ok(None);
        }
        let output = SilentOutput::open(&input, &pair.render, Some(&m))?;
        Ok(Some(Self {
            capture_sessions: m,
            output,
            next_check: Instant::now(),
        }))
    }
    fn refresh(&mut self) -> Result<bool, String> {
        if Instant::now() >= self.next_check {
            if !external_recorder(&self.capture_sessions)? {
                return Ok(false);
            }
            self.next_check = Instant::now() + Duration::from_millis(45);
        }
        self.output.poll()?;
        Ok(true)
    }
}

pub(super) struct Worker {
    stop: mpsc::Sender<()>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Worker {
    pub(super) fn start(state: Arc<Indicators>) -> Option<Self> {
        if cfg!(feature = "preview") {
            return None;
        }
        let pair = Pair::read()?;
        let (stop, rx) = mpsc::channel();
        let signals = state.clone();
        let thread = thread::Builder::new()
            .name("Lilt HFP playback".into())
            .spawn(move || {
                let Ok(_apt) = Apartment::open() else {
                    signals.phone_output.store(UNAVAILABLE, Release);
                    return;
                };
                let mut call: Option<Call> = None;
                let mut retry = Instant::now();
                loop {
                    let mut status = IDLE;
                    if !pair.selected(&signals) {
                        call = None;
                        retry = Instant::now();
                    } else if Instant::now() < retry {
                        status = UNAVAILABLE;
                    } else {
                        let outcome = (|| -> Result<bool, String> {
                            if call.is_none() {
                                call = Call::start(&pair, &signals)?;
                            }
                            call.as_mut().map_or(Ok(false), Call::refresh)
                        })();
                        match outcome {
                            Ok(true) => status = RUNNING,
                            Ok(false) => call = None,
                            Err(_) => {
                                call = None;
                                retry = Instant::now() + Duration::from_millis(600);
                                status = UNAVAILABLE;
                            }
                        }
                    }
                    signals.phone_output.store(status, Release);
                    let delay = if call.is_some() { 12 } else { 40 };
                    if !matches!(
                        rx.recv_timeout(Duration::from_millis(delay)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                }
                drop(call);
                signals.phone_output.store(IDLE, Release);
            });
        match thread {
            Ok(t) => Some(Self {
                stop,
                thread: Some(t),
            }),
            Err(_) => {
                state.phone_output.store(UNAVAILABLE, Release);
                None
            }
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const MIC: &str = "{0.0.1.00000000}.{01234567-0123-0123-0123-0123456789ab}";
    const OUT: &str = "{0.0.0.00000000}.{76543210-0123-0123-0123-0123456789ab}";
    #[test]
    fn precise_opt_in_rejects_partial_or_ambiguous_settings() {
        let value = format!("lilt-hfp-duplex-v1\n{MIC}\n{OUT}\n");
        let pair = Pair::parse(&value).unwrap();
        assert_eq!(pair.output_for(&MIC.to_uppercase()), Some(OUT));
        assert_eq!(pair.output_for(OUT), None);
        for invalid in [
            format!("{value}extra"),
            value.replace(MIC, OUT),
            value.replace(OUT, MIC),
            value.replace("v1", "v2"),
            value.replace(OUT, ""),
            value.replace(OUT, &format!("{OUT}\0")),
        ] {
            assert!(Pair::parse(&invalid).is_none());
        }
    }
    #[test]
    fn only_the_live_paired_passive_mic_can_arm_playback() {
        let pair = Pair::parse(&format!("lilt-hfp-duplex-v1\n{MIC}\n{OUT}")).unwrap();
        let state = Indicators::default();
        assert!(!pair.selected(&state));
        let check = |id: &str, passive, duplex| {
            *state.active.lock().unwrap() = vec![super::super::Device {
                id: id.into(),
                name: "same".into(),
                passive,
                duplex,
            }];
            pair.selected(&state)
        };
        assert!(!check("another", true, true));
        assert!(!check(MIC, false, true));
        assert!(!check(MIC, true, false));
        assert!(check(MIC, true, true));
        state.active.lock().unwrap().clear();
        assert!(!pair.selected(&state));
    }
}
