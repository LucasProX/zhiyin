//! The desktop process owns all microphone access. The pinned setup host
//! only receives an opaque inventory stamp and the outcome of synthetic tests.
use crate::{endpoint::devices, endpoint_raw::audit};
use serde_json::{json, Value};
use std::{
    fs::{File, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering::Acquire},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};

const HOST: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/device-host.bin"));
const CHANGED: &str = "设备或驱动已变化，请刷新后重试";
const MISSING: &str = "缺少匹配的设备安装助手，已接入的麦克风仍可使用";
const FAILED: &str = "适配未完成，请刷新检查设备状态";
const CANCELLED: &str = "已取消检测";
const UNSIGNED: &str = "当前开发版没有受信任的安装组件，新设备保持原样";

fn host() -> Result<(File, Command), String> {
    if HOST.is_empty() || cfg!(feature = "preview") {
        return Err(MISSING.into());
    }
    let path = std::env::current_exe()
        .map_err(|_| MISSING)?
        .with_file_name(if cfg!(feature = "distribution") {
            "zhiyin.DeviceHost.exe"
        } else {
            "Lilt.DeviceHost.exe"
        });
    let mut lease = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .map_err(|_| MISSING)?;
    if lease.metadata().map_err(|_| MISSING)?.len() != HOST.len() as u64 {
        return Err(MISSING.into());
    }
    let mut data = vec![0; HOST.len()];
    lease.read_exact(&mut data).map_err(|_| MISSING)?;
    if data != HOST {
        return Err(MISSING.into());
    }
    let mut command = Command::new(&path);
    command
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    Ok((lease, command))
}

#[derive(Default, Clone)]
pub(crate) struct Inventory {
    stamp: String,
    ids: Vec<String>,
    eligible: Vec<String>,
    removable: usize,
    trusted: bool,
    pub(crate) summary: Value,
}
fn failure(reason: &str) -> &'static str {
    match reason {
        "SignatureRequired" | "BadPayload" | "PayloadBlocked" => UNSIGNED,
        "Busy" | "Occupied" => "检测到其他录音会话，请等通话或录音结束后重试",
        "ElevationCancelled" | "Cancelled" => CANCELLED,
        "UserMismatch" | "AdminSession" => "请使用当前登录账户正常打开 zhiyin",
        "Changed" | "PlanExpired" | "NoTargets" => CHANGED,
        "AccessDenied" => "Windows 不允许更改这支麦克风的音效，已停止适配",
        "DifferentImage" => "现有安装与当前组件版本不同，未覆盖旧组件",
        "NoCallback" => "Windows 没有启动音效，已撤销本次尝试",
        "ReviewRecovery" | "ImageInUse" | "ImageNeedsReview" => {
            "恢复未完成，请保留组件并检查设备状态"
        }
        "Timeout" | "PeerDisconnected" => "安装助手连接中断，请刷新后核对状态",
        _ => FAILED,
    }
}
fn detail(row: &Value) -> &'static str {
    match row["reason"].as_str().unwrap_or("") {
        "ProtectedStarPilot" => "保留专用组件",
        "IncompletePilotModes" => "专用组件录音模式不完整",
        "PilotIdentityMismatch" => "专用组件与设备或驱动不匹配",
        "PilotRawUnavailable" => "无法确认专用组件的原始录音通道",
        "AudioGraphNotVerified" => "已登记，待回读",
        "LegacyAudioEffects" => "旧式音效，保留原厂设置",
        "CompositeModeInUse" | "ModeInUse" => "原厂音效已占用处理位置",
        "EnhancementsDisabled" => "设备音效已关闭",
        "AlternateEffectSet" | "ExistingEffectPackOrComponent" => "保留系统语音增强设置",
        "HandsFreeProxyMismatch" | "NativeWaveConflict" | "UnverifiedHfpPair" => {
            "蓝牙驱动配置不匹配"
        }
        "ReceiptOrSettingsChanged" => "设备配置有变化，暂停自动处理",
        "DriverIdentityUnavailable" | "DriverIdentityChanged" | "ContainerMismatch" => {
            "无法核实设备身份"
        }
        "UnsupportedBusOrJack" => {
            if row["bus"] == "ROOT" {
                "虚拟输入，不处理"
            } else {
                "此设备暂不支持"
            }
        }
        "MissingEndpointOrFxStore" => "驱动未提供音效设置",
        "PassiveHandsFreeWithMicrosoftProxy" => "原生蓝牙免提，可验证",
        "HeadsetCaptureOnly" => "蓝牙耳麦 · 仅录音端可尝试适配，当前传原声",
        "NeedsVerifiedDllAndLiveTest" if row["strategy"] == "PreserveAdjacentEffects" => {
            "可保留原厂音效试装"
        }
        "NeedsVerifiedDllAndLiveTest" => "可试装通用组件",
        _ => "设备配置不兼容，保留原样",
    }
}
fn rows(data: &Value) -> &[Value] {
    data["devices"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}
fn decode(data: Value, ids: Vec<String>) -> Result<Inventory, String> {
    let stamp = data["stamp"].as_str().ok_or(FAILED)?;
    if stamp.len() != 64
        || !stamp.bytes().all(|b| b.is_ascii_hexdigit())
        || data["inventoryOnly"] != true
        || data["captureStarted"] != false
        || data["graphVerified"] != false
    {
        return Err(FAILED.into());
    }
    let trusted = data["canInstall"] == true;
    if !data["devices"].is_array() || data["defaultsChanged"] == true || rows(&data).len() > 256 {
        return Err(FAILED.into());
    }
    let mut seen = std::collections::HashSet::new();
    let mut eligible = vec![];
    let mut removable = 0;
    let mut details = vec![];
    for row in rows(&data) {
        let id = row["id"].as_str().ok_or(FAILED)?;
        if lilt_endpoint_core::wire::capture_guid(id).is_none()
            || !seen.insert(id.to_ascii_lowercase())
            || (row["candidate"] == true
                && (row["canRemove"] == true || ids.iter().any(|i| i.eq_ignore_ascii_case(id))))
        {
            return Err(FAILED.into());
        }
        if row["candidate"] == true {
            eligible.push(id.to_owned());
        }
        if row["canRemove"] == true {
            removable += 1;
        }
        details.push(json!({"name":row["name"],"bus":row["bus"],"driver":row["driver"],
            "version":row["version"],"strategy":row["strategy"],"reason":row["reason"],"status":detail(row),
            "alreadyAttached":ids.iter().any(|i|i.eq_ignore_ascii_case(id)),"candidate":row["candidate"]}));
    }
    let summary = json!({"trusted":trusted,"candidates":eligible.len(),"removable":removable,
        "attached":ids.len(),"devices":details,"note":if !trusted && !eligible.is_empty(){UNSIGNED}else{""}});
    Ok(Inventory {
        stamp: stamp.into(),
        ids,
        eligible,
        removable,
        trusted,
        summary,
    })
}
pub(crate) fn scan() -> Inventory {
    let ids = devices::audit_ids().unwrap_or_default();
    let result = (|| {
        let (_lease, mut command) = host()?;
        let mut child = command
            .arg("--internal")
            .spawn()
            .map_err(|_| MISSING.to_owned())?;
        let output = child.stdout.take().ok_or(FAILED)?;
        let reader = thread::spawn(move || {
            let mut bytes = Vec::new();
            output
                .take(1024 * 1024 + 1)
                .read_to_end(&mut bytes)
                .map(|_| bytes)
        });
        let until = Instant::now() + Duration::from_secs(8);
        let status = loop {
            match child.try_wait() {
                Ok(Some(code)) => break code,
                Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(12)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("无法在限定时间内读取设备信息".into());
                }
            }
        };
        let bytes = reader.join().ok().and_then(Result::ok).ok_or(FAILED)?;
        if !status.success() || bytes.len() > 1024 * 1024 {
            return Err(FAILED.into());
        }
        decode(
            serde_json::from_slice(&bytes).map_err(|_| FAILED)?,
            ids.clone(),
        )
    })();
    result.unwrap_or_else(|e| Inventory {
        summary: json!({"note":e,"attached":ids.len(),"trusted":false,
        "candidates":0,"removable":0,"devices":[]}),
        ids,
        ..Default::default()
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Verify,
    Attach,
    Detach,
}
impl Inventory {
    fn allowed(&self, action: Action) -> Result<(), String> {
        if action == Action::Verify {
            if self.ids.is_empty() {
                return Err("当前没有可检测的已接入设备".into());
            }
        } else if !self.trusted {
            return Err(UNSIGNED.into());
        } else if (action == Action::Attach && self.eligible.is_empty())
            || (action == Action::Detach && self.removable == 0)
        {
            return Err(CHANGED.into());
        }
        Ok(())
    }
    pub(crate) fn work(
        &self,
        action: Action,
        stop: &AtomicBool,
        personal: bool,
        mut phase: impl FnMut(String),
    ) -> Result<Value, String> {
        self.allowed(action)?;
        if stop.load(Acquire) {
            return Err(CANCELLED.into());
        }
        if action == Action::Verify {
            let ids = devices::audit_ids()?;
            if ids != self.ids {
                return Err(CHANGED.into());
            }
            return audit::run(&ids, stop, personal, phase);
        }
        audit::idle()?;
        let (_lease, mut command) = host()?;
        let verb = if action == Action::Attach {
            "--attach"
        } else {
            "--detach"
        };
        phase("等待 Windows 管理员确认".into());
        let mut child = command
            .args([verb, &self.stamp])
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|_| MISSING)?;
        let mut stdin = child.stdin.take().ok_or(FAILED)?;
        let reader = child.stdout.take().ok_or(FAILED)?;
        let (tx, rx) = mpsc::sync_channel::<String>(4);
        thread::spawn(move || {
            for line in BufReader::new(reader).lines().map_while(Result::ok) {
                if line.len() > 256 * 1024 || tx.send(line).is_err() {
                    break;
                }
            }
        });
        let result = (|| {
            let mut last_error = None;
            let mut attempts = 0;
            let mut passed = 0;
            let mut until = Instant::now() + Duration::from_secs(150);
            loop {
                if stop.load(Acquire) {
                    return Err(CANCELLED.into());
                }
                if Instant::now() > until {
                    return Err(failure("Timeout").into());
                }
                let line = match rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(line) => line,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(_) => return Err(FAILED.into()),
                };
                let reply = if line == "IDLE" {
                    phase("正在检查设备是否空闲".into());
                    if audit::idle().is_ok() {
                        "idle"
                    } else {
                        "busy"
                    }
                } else if let Some(id) = line.strip_prefix("PROBE ") {
                    attempts += 1;
                    if action != Action::Attach
                        || attempts > self.eligible.len() * 2
                        || !self.eligible.iter().any(|i| i.eq_ignore_ascii_case(id))
                    {
                        return Err(CHANGED.into());
                    }
                    match audit::run(&[id.into()], stop, personal, &mut phase) {
                        Ok(_) => {
                            passed += 1;
                            "ok"
                        }
                        Err(_) if stop.load(Acquire) => "cancel",
                        Err(e) if e.contains("未收到音效回调") => {
                            last_error = Some(e);
                            "unloaded"
                        }
                        Err(e) => {
                            last_error = Some(e);
                            "failed"
                        }
                    }
                } else {
                    let data: Value = serde_json::from_str(&line).map_err(|_| FAILED)?;
                    if let Some(reason) = data["error"].as_str() {
                        return Err(failure(reason).into());
                    }
                    let results = data["results"].as_array().ok_or(FAILED)?;
                    let count = if action == Action::Attach {
                        self.eligible.len()
                    } else {
                        self.removable
                    };
                    let completed = results
                        .iter()
                        .filter(|r| match action {
                            Action::Attach => {
                                matches!(r["state"].as_str(), Some("Verified" | "VerifiedWave"))
                            }
                            Action::Detach => r["state"] == "Restored",
                            _ => false,
                        })
                        .count();
                    if completed != count
                        || results.len() != count
                        || (action == Action::Attach && passed != count)
                    {
                        let reason = results
                            .iter()
                            .find_map(|r| {
                                r["state"].as_str().filter(|s| {
                                    !matches!(*s, "Verified" | "VerifiedWave" | "Restored")
                                })
                            })
                            .unwrap_or("");
                        let description = if reason == "Failed" {
                            last_error.as_deref().unwrap_or(FAILED)
                        } else {
                            failure(reason)
                        };
                        return Err(format!("已完成 {completed}/{count}。{description}"));
                    }
                    return Ok(
                        json!({"completed":completed,"restored":action==Action::Detach,"graphVerified":action==Action::Attach}),
                    );
                };
                writeln!(stdin, "{reply}").map_err(|_| FAILED)?;
                stdin.flush().map_err(|_| FAILED)?;
                until = Instant::now() + Duration::from_secs(90);
            }
        })();
        drop(stdin);
        // A closed broker pipe causes its independent elevated journal to
        // unwind. Never terminate an elevated process or the Windows audio engine.
        let until = Instant::now() + Duration::from_secs(4);
        while child.try_wait().ok().flatten().is_none() {
            if Instant::now() > until {
                let _ = child.kill();
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        let _ = child.wait();
        result
    }
}

pub(crate) struct Task {
    pub(crate) stop: Arc<AtomicBool>,
    pub(crate) worker: thread::JoinHandle<()>,
    pub(crate) resume: bool,
    pub(crate) action: Action,
}
impl Task {
    pub(crate) fn close(self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
        let _ = self.worker.join();
    }
}

// Rebuild only after a stable inventory sample. Never replay a partial utterance,
// restart a session after explicit stop, or spin on a permanently broken driver.
#[derive(Default)]
pub(crate) struct Reconnect {
    pub(crate) waiting: bool,
    last: Vec<String>,
    stable: usize,
    tries: usize,
}
impl Reconnect {
    pub(crate) fn exhausted(&self) -> bool {
        self.waiting && self.tries >= 3
    }
    pub(crate) fn lost(&mut self) {
        self.waiting = true;
        self.stable = 0;
    }
    pub(crate) fn observe(&mut self, ids: Vec<String>, down: bool) -> bool {
        if !self.waiting {
            return false;
        }
        if self.last != ids {
            self.last = ids;
            self.stable = 0;
            self.tries = 0;
        }
        if down || self.last.is_empty() {
            self.stable = 0;
            return false;
        }
        self.stable = self.stable.saturating_add(1);
        if self.stable < 2 {
            return false;
        }
        if self.tries >= 3 {
            self.stable = 0;
            return false;
        }
        self.tries += 1;
        self.stable = 0;
        true
    }
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reconnect_needs_stability_and_a_released_key() {
        let mut r = Reconnect::default();
        let a = vec!["a".to_string()];
        assert!(!r.observe(a.clone(), false));
        r.lost();
        assert!(!r.observe(vec![], false));
        assert!(!r.observe(a.clone(), true));
        assert!(!r.observe(a.clone(), false));
        assert!(r.observe(a.clone(), false));
        for _ in 0..2 {
            r.lost();
            assert!(!r.observe(a.clone(), false));
            assert!(r.observe(a.clone(), false));
        }
        assert!(r.exhausted());
        assert!(!r.observe(a.clone(), false));
        assert!(!r.observe(a.clone(), false));
        assert!(!r.observe(vec![], false));
        assert!(!r.exhausted());
        assert!(!r.observe(a.clone(), false));
        assert!(r.observe(a.clone(), false));
        r.reset();
        assert!(!r.observe(a.clone(), false));
        assert!(!r.observe(a, false));
    }
    #[test]
    fn inventory_removes_local_identifiers_and_refuses_unsigned_setup() {
        let id = "{0.0.1.00000000}.{12345678-1234-5678-1234-567812345678}";
        let mut payload = json!({"stamp":"A".repeat(64),"inventoryOnly":true,"graphVerified":false,"captureStarted":false,
            "canInstall":false,"devices":[{"id":id,"name":"USB","candidate":true,"fingerprint":"secret"}]});
        assert!(decode(payload.clone(), vec![id.into()]).is_err());
        let mut duplicate = payload.clone();
        duplicate["devices"]
            .as_array_mut()
            .unwrap()
            .push(payload["devices"][0].clone());
        assert!(decode(duplicate, vec![]).is_err());
        payload["devices"][0]["candidate"] = json!(false);
        let scan = decode(payload.clone(), vec![id.into()]).unwrap();
        assert!(!scan.summary.to_string().contains("12345678"));
        assert!(!scan.summary.to_string().contains("secret"));
        assert!(scan.allowed(Action::Attach).is_err());
        assert!(scan.allowed(Action::Verify).is_ok());
        payload["graphVerified"] = json!(true);
        assert!(decode(payload, vec![]).is_err());
    }
}
