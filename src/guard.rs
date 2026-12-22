//! Capture defaults only. A file lock protects the durable per-session
//! journal against another instance and an old watchdog racing a new one.
use super::*;
use std::{
    fs::{File, OpenOptions},
    io::Write,
    os::windows::process::CommandExt,
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::System::Com::CoCreateGuid;

const WATCH: &str = "--lilt-mic-watch";
const NO_RECORD: &str = "无法验证原麦克风记录，已保留当前设置";
const SWITCHED: &str = "系统输入已更改，zhiyin 已停止接管，保留你的新选择";
const NO_SOURCE: &str = "没有可确认的实体麦克风，请连接原来的麦克风";

pub struct GlobalPlan {
    pub mic_id: String,
    pub mic_name: String,
    pub cable_id: String,
    original: [String; 3],
}
pub struct GlobalRoute {
    record: Record,
    file: PathBuf,
    lease: Option<File>,
    watch: std::sync::Mutex<Child>,
    mic_id: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
struct Record {
    session: String,
    cable: String,
    original: [String; 3],
}

fn path() -> Result<PathBuf, String> {
    Ok(record_path()
        .ok_or("无法找到音频恢复目录")?
        .with_file_name("global-input.json"))
}

fn lock_file(file: &Path) -> Result<File, String> {
    fs::create_dir_all(file.parent().ok_or(NO_RECORD)?).map_err(|_| "无法创建音频恢复目录")?;
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(file.with_extension("lock"))
        .map_err(|_| "无法打开麦克风恢复锁".into())
}

fn acquire(file: &Path) -> Result<File, String> {
    let lock = lock_file(file)?;
    // A watcher of the previous session might be wrapping up its last check.
    let end = Instant::now() + Duration::from_millis(700);
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(lock),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < end => {
                thread::sleep(Duration::from_millis(25))
            }
            Err(_) => return Err("另一个 zhiyin 会话正在使用麦克风，请稍后重试".into()),
        }
    }
}

fn valid_capture_id(id: &str) -> bool {
    id.starts_with("{0.0.1.")
        && id.len() <= 256
        && id.ends_with('}')
        && id
            .bytes()
            .all(|c| c.is_ascii_hexdigit() || b"{}.-".contains(&c))
}
fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}
fn is_standard_mic(d: &Endpoint) -> bool {
    if d.flow != eCapture || !d.cable {
        return false;
    }
    let n = d
        .name
        .to_ascii_lowercase()
        .split_whitespace()
        .collect::<String>();
    !n.contains("16ch")
}

fn inputs(sys: &System) -> Result<[String; 3], String> {
    let mut current = [String::new(), String::new(), String::new()];
    for (slot, (role, _)) in current.iter_mut().zip(ROLES) {
        *slot = sys
            .default(eCapture, role)
            .ok_or("没有可用的默认录音设备")?
            .id
            .clone();
        if !valid_capture_id(slot) {
            return Err("录音端口标识不受支持，未更改默认设备".into());
        }
    }
    Ok(current)
}

fn source<'a>(
    devices: &'a [Endpoint],
    original: &[String; 3],
    saved: &Saved,
) -> Option<&'a Endpoint> {
    let hardware = |id: &str| {
        devices
            .iter()
            .find(|d| d.flow == eCapture && d.physical && !d.cable && same(&d.id, id))
    };
    if let Some(d) = hardware(&original[0]) {
        return Some(d);
    }
    if devices.iter().any(|d| same(&d.id, &original[0]) && d.cable) {
        if let Some(d) = saved.get("input.console").and_then(|id| hardware(id)) {
            return Some(d);
        }
    }
    // When the system's ordinary endpoint is a virtual line an explicitly
    // selected real communications endpoint is preferable to guessing by name.
    [2, 1].into_iter().find_map(|i| hardware(&original[i]))
}

/// Read only. Open the physical source and the paired virtual render stream
/// before consuming this plan. No Windows input preference is changed here.
pub fn prepare_global() -> Result<GlobalPlan, String> {
    let sys = System::open()?;
    let original = inputs(&sys)?;
    let mic = source(&sys.all, &original, &previous()).ok_or(NO_SOURCE)?;
    let mut lines = sys.all.iter().filter(|d| is_standard_mic(d));
    let line = lines.next().ok_or("找不到标准 VB-CABLE 虚拟麦克风")?;
    if lines.next().is_some() || !valid_capture_id(&line.id) {
        return Err("无法唯一确认 VB-CABLE 录音端口".into());
    }
    // CPAL 0.16 looks up the input by its display name. Fail closed when two
    // devices share a name, even if the device IDs would be unambiguous.
    if sys
        .all
        .iter()
        .filter(|d| d.flow == eCapture && same(&d.name, &mic.name))
        .count()
        != 1
    {
        return Err("存在同名麦克风，无法安全识别实体设备".into());
    }
    Ok(GlobalPlan {
        mic_id: mic.id.clone(),
        mic_name: mic.name.clone(),
        cable_id: line.id.clone(),
        original,
    })
}

impl Record {
    fn create(plan: &GlobalPlan) -> Result<Self, String> {
        let guid = unsafe { CoCreateGuid() }.map_err(|_| "无法创建麦克风恢复标识")?;
        Ok(Self {
            session: format!("{:032x}", guid.to_u128()),
            cable: plan.cable_id.clone(),
            original: plan.original.clone(),
        })
    }
    fn save(&self, file: &Path) -> Result<(), String> {
        let data =
            json!({"schema":1,"session":self.session,"cable":self.cable,"original":self.original});
        let temp = file.with_extension("tmp");
        let result = (|| -> std::io::Result<()> {
            let mut f = File::create(&temp)?;
            f.write_all(data.to_string().as_bytes())?;
            f.sync_all()?;
            drop(f);
            fs::rename(temp, file)
        })();
        result.map_err(|_| "无法备份默认麦克风，已取消切换".into())
    }
    fn load(file: &Path) -> Result<Self, String> {
        if fs::metadata(file).map_err(|_| NO_RECORD)?.len() > 4096 {
            return Err(NO_RECORD.into());
        }
        let data: Value = serde_json::from_slice(&fs::read(file).map_err(|_| NO_RECORD)?)
            .map_err(|_| NO_RECORD)?;
        let session = data["session"].as_str().ok_or(NO_RECORD)?;
        let cable = data["cable"].as_str().ok_or(NO_RECORD)?;
        let original: [String; 3] =
            serde_json::from_value(data["original"].clone()).map_err(|_| NO_RECORD)?;
        if data["schema"] != 1
            || session.len() != 32
            || !session.bytes().all(|b| b.is_ascii_hexdigit())
            || !valid_capture_id(cable)
            || !original.iter().all(|id| valid_capture_id(id))
        {
            return Err(NO_RECORD.into());
        }
        Ok(Self {
            session: session.into(),
            cable: cable.into(),
            original,
        })
    }
    fn owns(&self, role_index: usize, now: &str) -> bool {
        same(now, &self.cable) && !same(&self.original[role_index], &self.cable)
    }
}

fn policy() -> Result<Policy, String> {
    unsafe {
        CoCreateInstance(
            &GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9),
            None,
            CLSCTX_ALL,
        )
    }
    .map_err(|_| "此 Windows 版本暂不支持切换默认输入设备".into())
}
fn set_input(p: &Policy, role: ERole, target: &Endpoint) -> Result<(), String> {
    if target.flow != eCapture || !valid_capture_id(&target.id) {
        return Err(NO_RECORD.into());
    }
    let id = HSTRING::from(target.id.as_str());
    unsafe { (p.vtable().set_default)(p.as_raw(), PCWSTR(id.as_ptr()), role) }
        .ok()
        .map_err(|e| format!("Windows 无法切换默认麦克风（{}）", e.code()))
}

/// Caller owns the per-user lock. Restore only an exact VB-CABLE ID that this
/// transaction selected and whose previous endpoint is still present.
fn rollback(file: &Path, expected: Option<&str>) -> Result<(), String> {
    if !file.try_exists().map_err(|_| NO_RECORD)? {
        return Ok(());
    }
    let old = Record::load(file)?;
    if expected.is_some_and(|s| old.session != s) {
        return Ok(());
    }
    let sys = System::open()?;
    let initial = inputs(&sys)?;
    let mut failed = None;
    let mut config = None;
    for (i, (role, _)) in ROLES.iter().copied().enumerate() {
        if !old.owns(i, &initial[i]) {
            continue;
        }
        let Some(current) = sys.default(eCapture, role) else {
            failed = Some(NO_SOURCE.to_owned());
            continue;
        };
        if !old.owns(i, &current.id) {
            continue;
        }
        if !is_standard_mic(current) {
            failed = Some(NO_RECORD.to_owned());
            continue;
        }
        let Some(target) = sys.find(eCapture, &old.original[i]) else {
            failed = Some("原输入设备已断开，重新连接后请重试恢复".into());
            continue;
        };
        if config.is_none() {
            config = Some(policy()?)
        }
        if let Err(e) = set_input(config.as_ref().unwrap(), role, target) {
            failed = Some(e)
        }
    }
    let final_ids = inputs(&sys)?;
    if (0..3).any(|i| old.owns(i, &final_ids[i])) {
        return Err(failed.unwrap_or_else(|| "系统尚未恢复原麦克风，请稍后重试".into()));
    }
    fs::remove_file(file).map_err(|_| "麦克风已还原，但恢复记录未清除".into())
}

/// Call once after obtaining the application singleton and before inspecting
/// default devices. A live route owns the lock, so a second app cannot undo it.
pub fn recover_global() -> Result<(), String> {
    let file = path()?;
    if !file.try_exists().map_err(|_| NO_RECORD)? {
        return Ok(());
    }
    let _lease = acquire(&file)?;
    rollback(&file, None)
}

fn watch(file: &Path, session: &str) -> Result<Child, String> {
    let ready = file.with_extension(format!("{session}.ready"));
    let mut child = Command::new(std::env::current_exe().map_err(|_| "找不到当前程序")?)
        .args([WATCH, session])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000)
        .spawn()
        .map_err(|_| "无法启动麦克风恢复助手")?;
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        if ready.is_file() {
            let _ = fs::remove_file(&ready);
            return Ok(child);
        }
        if !matches!(child.try_wait(), Ok(None)) || Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            let _ = fs::remove_file(&ready);
            return Err("麦克风恢复助手无法启动，未改变系统输入".into());
        }
        thread::sleep(Duration::from_millis(15))
    }
}

fn watchdog(session: &str) -> Result<(), String> {
    let file = path()?;
    let current = Record::load(&file)?;
    if current.session != session {
        return Ok(());
    }
    let lease = lock_file(&file)?;
    let ready = file.with_extension(format!("{session}.ready"));
    File::create_new(&ready).map_err(|_| "看护进程无法确认启动")?;
    // File locks are released by Windows even after forced process exit.
    // No polling, network or audio streams live in the child.
    lease.lock().map_err(|_| "麦克风恢复锁已失效")?;
    let _ = fs::remove_file(ready);
    for _ in 0..3 {
        if rollback(&file, Some(session)).is_ok() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(140));
    }
    Err("无法还原麦克风，保留记录以便下次启动重试".into())
}

/// Run before constructing a GUI or acquiring the single-instance mutex.
pub fn watchdog_entry() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(WATCH)) {
        return false;
    }
    if let Some(session) = args.next().and_then(|s| s.into_string().ok()) {
        let _ = watchdog(&session);
    }
    true
}

impl GlobalPlan {
    pub fn activate(self) -> Result<GlobalRoute, String> {
        let file = path()?;
        let lease = acquire(&file)?;
        if file.try_exists().map_err(|_| NO_RECORD)? {
            rollback(&file, None)?
        }
        let sys = System::open()?;
        let live = inputs(&sys)?;
        if live != self.original {
            return Err(SWITCHED.into());
        }
        if !sys
            .find(eCapture, &self.mic_id)
            .is_some_and(|d| d.physical && d.name == self.mic_name)
        {
            return Err(NO_SOURCE.into());
        }
        let line = sys
            .find(eCapture, &self.cable_id)
            .filter(|d| is_standard_mic(d))
            .ok_or("虚拟麦克风已断开")?;
        let config = policy()?;
        let record = Record::create(&self)?;
        record.save(&file)?;
        let watch = match watch(&file, &record.session) {
            Ok(w) => w,
            Err(e) => {
                let _ = fs::remove_file(file);
                return Err(e);
            }
        };
        let route = GlobalRoute {
            record,
            file,
            lease: Some(lease),
            watch: std::sync::Mutex::new(watch),
            mic_id: self.mic_id,
        };
        // From this point the guard rolls back partial changes on any error.
        for (i, (role, _)) in ROLES.into_iter().enumerate() {
            let now = sys.default(eCapture, role).ok_or(NO_SOURCE)?;
            if same(&now.id, &line.id) {
                continue;
            }
            if !same(&now.id, &route.record.original[i]) {
                return Err(SWITCHED.into());
            }
            set_input(&config, role, line)?;
        }
        route.check()?;
        Ok(route)
    }
}
impl GlobalRoute {
    pub fn check(&self) -> Result<(), String> {
        if self.lease.is_none()
            || !self
                .watch
                .lock()
                .is_ok_and(|mut w| matches!(w.try_wait(), Ok(None)))
        {
            return Err("麦克风恢复助手已退出，请重新开启".into());
        }
        let sys = System::open()?;
        if !sys.find(eCapture, &self.mic_id).is_some_and(|d| d.physical) {
            return Err(NO_SOURCE.into());
        }
        if !sys
            .find(eCapture, &self.record.cable)
            .is_some_and(is_standard_mic)
        {
            return Err("虚拟麦克风已断开".into());
        }
        if inputs(&sys)?.iter().any(|id| !same(id, &self.record.cable)) {
            return Err(SWITCHED.into());
        }
        Ok(())
    }
    pub fn restore(&mut self) -> Result<(), String> {
        if self.lease.is_none() {
            return Ok(());
        }
        let result = rollback(&self.file, Some(&self.record.session));
        self.lease.take();
        result
    }
}
impl Drop for GlobalRoute {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(id: &str, physical: bool, cable: bool) -> Endpoint {
        Endpoint {
            id: id.into(),
            name: id.into(),
            flow: eCapture,
            physical,
            cable,
        }
    }
    fn fixture() -> Record {
        let id = |n| format!("{{0.0.1.00000000}}.{{00000000-0000-0000-0000-{n:012}}}");
        Record {
            session: "1".repeat(32),
            cable: id(3),
            original: [id(1), id(2), id(3)],
        }
    }
    #[test]
    fn never_restore_an_existing_cable_or_manual_change() {
        let r = fixture();
        assert!(r.owns(0, &r.cable));
        assert!(r.owns(1, &r.cable));
        assert!(!r.owns(2, &r.cable));
        assert!(!r.owns(0, &r.original[1]));
        assert!(!valid_capture_id(
            &r.original[0].replacen("{0.0.1.", "{0.0.0.", 1)
        ));
        assert!(!valid_capture_id("not a device"));
    }
    #[test]
    fn exact_physical_source_and_virtual_guard() {
        let a = endpoint("a", true, false);
        let b = endpoint("b", true, false);
        let line = endpoint("line", false, true);
        let digital = endpoint("digital", false, false);
        let set = [a, b, line, digital];
        let mut saved = Saved::new();
        saved.insert("input.console".into(), "b".into());
        let ids = ["a".into(), "line".into(), "b".into()];
        assert_eq!(source(&set, &ids, &saved).unwrap().id, "a");
        let cable = ["line".into(), "line".into(), "line".into()];
        assert_eq!(source(&set, &cable, &saved).unwrap().id, "b");
        assert!(source(&set, &cable, &Saved::new()).is_none());
        saved.insert("input.console".into(), "digital".into());
        assert!(source(&set, &cable, &saved).is_none());
        assert!(!is_standard_mic(&endpoint("CABLE Out 16 Ch", false, true)));
        assert!(is_standard_mic(&endpoint("CABLE Output", false, true)));
        assert!(!is_standard_mic(&endpoint("CABLE Output", true, false)));
    }
    #[test]
    fn lease_and_journal_reject_stale_recovery() {
        let root = std::env::temp_dir().join(format!(
            "lilt-previous-{:032x}",
            unsafe { CoCreateGuid() }.unwrap().to_u128()
        ));
        let file = root.join("global-input.json");
        let lock = acquire(&file).unwrap();
        assert!(lock_file(&file).unwrap().try_lock().is_err());
        let r = fixture();
        r.save(&file).unwrap();
        assert_eq!(Record::load(&file).unwrap(), r);
        rollback(&file, Some("nonmatching-session")).unwrap();
        assert!(file.exists());
        fs::write(&file, b"{}").unwrap();
        assert_eq!(Record::load(&file).unwrap_err(), NO_RECORD);
        drop(lock);
        drop(acquire(&file).unwrap());
        fs::remove_file(&file).unwrap();
        fs::remove_file(file.with_extension("lock")).unwrap();
        fs::remove_dir(root).unwrap();
    }
    #[test]
    #[ignore = "requires physical microphone and installed VB-CABLE, read-only"]
    fn validate_plan_without_switching() {
        let current = prepare_global().unwrap();
        assert!(!same(&current.mic_id, &current.cable_id));
        assert_eq!(hardware(&current.mic_id), (false, true));
        assert_eq!(hardware(&current.cable_id), (true, false));
        eprintln!("Global source: {}", current.mic_name);
    }
    #[test]
    fn watcher_simulation_child() {
        if let Ok(token) = std::env::var("LILT_TEST_STALE_WATCHER") {
            assert_eq!(token, fixture().session);
            // This child will only observe a newer nonmatching transaction.
            watchdog(&token).unwrap();
        }
    }
    #[test]
    fn stale_watchdog_cannot_revert_a_new_session() {
        let root = std::env::temp_dir().join(format!(
            "lilt-watcher-{:032x}",
            unsafe { CoCreateGuid() }.unwrap().to_u128()
        ));
        let file = root.join("Lilt").join("global-input.json");
        let lock = acquire(&file).unwrap();
        let mut r = fixture();
        r.save(&file).unwrap();
        let ready = file.with_extension(format!("{}.ready", r.session));
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "defaults::guard::tests::watcher_simulation_child",
            ])
            .env("LOCALAPPDATA", &root)
            .env("LILT_TEST_STALE_WATCHER", &r.session)
            .stdout(Stdio::null())
            .creation_flags(0x0800_0000)
            .spawn()
            .unwrap();
        let begin = Instant::now();
        while !ready.exists() && begin.elapsed() < Duration::from_secs(4) {
            thread::sleep(Duration::from_millis(15));
        }
        assert!(ready.exists(), "child should start and wait for the lease");
        assert!(child.try_wait().unwrap().is_none());
        // Emulate a new owner winning the lock before the old watcher.
        r.session = "2".repeat(32);
        r.save(&file).unwrap();
        drop(lock);
        assert!(child.wait().unwrap().success());
        assert_eq!(Record::load(&file).unwrap(), r);
        assert!(!ready.exists());
        fs::remove_file(&file).unwrap();
        fs::remove_file(file.with_extension("lock")).unwrap();
        fs::remove_dir(file.parent().unwrap()).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
