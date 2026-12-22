//! Authorized anchors discard every packet without reading its samples.
//! The Y360 pilot alone uses a private RAW stream for speech. Foreground
//! preview uses an ordinary capture stream in the universal build.
//! None of these streams changes defaults or falls back on an open error.
use std::{
    mem::size_of,
    sync::{
        atomic::{
            AtomicBool,
            Ordering::{Acquire, Release},
        },
        mpsc::{self, SyncSender},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::{
    core::{Interface, GUID},
    Win32::{
        Devices::FunctionDiscovery::{
            PKEY_Device_BusReportedDeviceDesc, PKEY_Device_HardwareIds, PKEY_Device_Service,
        },
        Foundation::{
            CloseHandle, HANDLE, PROPERTYKEY, RPC_E_CHANGED_MODE, WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        Media::Audio::*,
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
                StructuredStorage::{PropVariantClear, PropVariantToBoolean},
                CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
            },
            Threading::{CreateEventW, WaitForSingleObject},
            Variant::VT_BOOL,
        },
    },
};
#[cfg(feature = "universal")]
#[path = "endpoint_sample_clock.rs"]
mod sample_clock;
const RAW_SUPPORTED: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x8943b373_388c_4395_b557_bc6dbaffafdb),
    pid: 2,
};
const HWID: &str = r"USB\VID_0D8C&PID_0012&REV_0100&MI_00";
const TICKS: u64 = 10_000_000;
const LIMIT: u64 = 15;
const OFFLINE: &str = "麦克风的录音连接已断开";
const BAD_FORMAT: &str = "麦克风的录音格式不受支持";
pub(crate) const BAD_TIME: &str = "麦克风时间戳异常，请松开后重试";
pub(crate) const TOO_LONG: &str = "单次最多 15 秒，请松开按键后重试";
pub(crate) const EMPTY: &str = "没有收到按住期间的声音";

#[link(name = "cfgmgr32")]
extern "system" {
    fn CM_Locate_DevNodeW(node: *mut u32, id: *mut u16, flags: u32) -> u32;
    fn CM_Get_Parent(parent: *mut u32, node: u32, flags: u32) -> u32;
    fn CM_Get_DevNode_PropertyW(
        node: u32,
        key: *const PROPERTYKEY,
        ty: *mut u32,
        buf: *mut u8,
        len: *mut u32,
        flags: u32,
    ) -> u32;
}
#[link(name = "kernel32")]
extern "system" {
    fn QueryPerformanceCounter(counter: *mut i64) -> i32;
    fn QueryPerformanceFrequency(frequency: *mut i64) -> i32;
}

pub(crate) struct Apartment(bool);
impl Apartment {
    pub(crate) fn open() -> Result<Self, String> {
        let r = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if r == RPC_E_CHANGED_MODE {
            return Ok(Self(false));
        }
        r.ok().map_err(|_| "无法初始化 Windows 音频接口")?;
        Ok(Self(true))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() }
        }
    }
}
fn property(node: u32, key: &PROPERTYKEY, expected: u32) -> Option<Vec<String>> {
    let mut buf = [0u16; 1024];
    let mut bytes = std::mem::size_of_val(&buf) as u32;
    let mut ty = 0;
    // Configuration Manager takes a byte length, not a wchar count.
    let rc = unsafe {
        CM_Get_DevNode_PropertyW(node, key, &mut ty, buf.as_mut_ptr().cast(), &mut bytes, 0)
    };
    if rc != 0 || ty != expected || !bytes.is_multiple_of(2) {
        return None;
    }
    let text = buf.get(..bytes as usize / 2)?;
    Some(
        text.split(|x| *x == 0)
            .take_while(|s| !s.is_empty())
            .map(String::from_utf16_lossy)
            .collect(),
    )
}
pub(crate) fn y360(id: &str) -> bool {
    let mut key: Vec<_> = format!(r"SWD\MMDEVAPI\{id}")
        .encode_utf16()
        .chain([0])
        .collect();
    let (mut node, mut usb) = (0, 0);
    if unsafe {
        CM_Locate_DevNodeW(&mut node, key.as_mut_ptr(), 0) != 0
            || CM_Get_Parent(&mut usb, node, 0) != 0
    } {
        return false;
    }
    // VID/PID alone is widely shared by C-Media products. Compare exact
    // revision/interface, bus product and driver. Never match by friendly name.
    property(usb, &PKEY_Device_HardwareIds, 0x2012)
        .is_some_and(|v| v.iter().any(|hw| hw.eq_ignore_ascii_case(HWID)))
        && property(usb, &PKEY_Device_BusReportedDeviceDesc, 18)
            .is_some_and(|v| v.as_slice() == ["Star Y360"])
        && property(usb, &PKEY_Device_Service, 18)
            .is_some_and(|v| v.len() == 1 && v[0].eq_ignore_ascii_case("usbaudio"))
}
pub(crate) fn supported(device: &IMMDevice) -> Result<bool, String> {
    unsafe {
        let store = device
            .OpenPropertyStore(STGM_READ)
            .map_err(|_| "无法读取 Star Y360 属性")?;
        let mut raw = store
            .GetValue(&RAW_SUPPORTED)
            .map_err(|_| "无法核实 Star Y360 的 RAW 能力")?;
        let yes = raw.Anonymous.Anonymous.vt == VT_BOOL
            && PropVariantToBoolean(&raw).is_ok_and(|x| x.as_bool());
        PropVariantClear(&mut raw).map_err(|_| "无法释放设备属性")?;
        Ok(yes)
    }
}
// Caller holds an apartment for the entire lifetime of the returned device.
fn find_device() -> Result<(String, IMMDevice), String> {
    let failed = |_| "无法枚举 Windows 录音设备";
    unsafe {
        let e: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(failed)?;
        let all = e
            .EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)
            .map_err(failed)?;
        let mut selected = None;
        for i in 0..all.GetCount().map_err(failed)? {
            let dev = all.Item(i).map_err(failed)?;
            let raw = dev.GetId().map_err(failed)?;
            let id = raw.to_string();
            CoTaskMemFree(Some(raw.0.cast()));
            let id = id.map_err(|_| "无效的录音设备标识")?;
            if !y360(&id) {
                continue;
            }
            if selected.is_some() {
                return Err("检测到多个 Star Y360 录音端，无法唯一确认设备".into());
            }
            selected = Some((id, dev));
        }
        let (id, dev) = selected.ok_or("未找到匹配的 Star Y360 实体麦克风")?;
        let endpoint: IMMEndpoint = dev.cast().map_err(failed)?;
        if endpoint.GetDataFlow().map_err(failed)? != eCapture
            || dev.GetState().map_err(failed)? != DEVICE_STATE_ACTIVE
        {
            return Err(OFFLINE.into());
        }
        if !supported(&dev)? {
            return Err("Star Y360 未声明支持 RAW，已停止连接".into());
        }
        Ok((id, dev))
    }
}
/// Read-only inventory. Does not activate an audio client or request samples.
pub fn source_id() -> Result<String, String> {
    let _apt = Apartment::open()?;
    find_device().map(|(id, _)| id)
}

#[derive(Clone, Copy)]
struct Format {
    rate: u32,
    channels: usize,
    bytes: usize,
    float: bool,
}
impl Format {
    // GetMixFormat allocates the extension following WAVEFORMATEX when cbSize
    // advertises it. Do not read that extension for short or basic formats.
    unsafe fn read(p: *const WAVEFORMATEX) -> Result<Self, String> {
        if p.is_null() {
            return Err(BAD_FORMAT.into());
        }
        let f = p.read_unaligned();
        let tag = match f.wFormatTag {
            1 | 3 => f.wFormatTag,
            0xfffe
                if f.cbSize as usize
                    >= size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>() =>
            {
                let sub = p.cast::<WAVEFORMATEXTENSIBLE>().read_unaligned().SubFormat;
                if sub == GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71) {
                    3
                } else if sub == GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71) {
                    1
                } else {
                    return Err(BAD_FORMAT.into());
                }
            }
            _ => return Err(BAD_FORMAT.into()),
        };
        let channels = f.nChannels as usize;
        let rate = f.nSamplesPerSec;
        let bytes = f.wBitsPerSample as usize / 8;
        if !matches!((tag, f.wBitsPerSample), (3, 32) | (1, 16 | 24 | 32))
            || !(1..=32).contains(&channels)
            || !(8_000..=192_000).contains(&rate)
            || f.nBlockAlign as usize != bytes * channels
        {
            return Err(BAD_FORMAT.into());
        }
        Ok(Self {
            rate,
            channels,
            bytes,
            float: tag == 3,
        })
    }
    fn mono(self, frame: &[u8]) -> f32 {
        frame
            .chunks_exact(self.bytes)
            .map(|p| {
                let v = match self.bytes {
                    2 => i16::from_le_bytes([p[0], p[1]]) as f32 / 32768.,
                    3 => i32::from_le_bytes([0, p[0], p[1], p[2]]) as f32 / 2147483648.,
                    _ if self.float => f32::from_le_bytes([p[0], p[1], p[2], p[3]]),
                    _ => i32::from_le_bytes([p[0], p[1], p[2], p[3]]) as f32 / 2147483648.,
                };
                if v.is_finite() {
                    v.clamp(-1., 1.)
                } else {
                    0.
                }
            })
            .sum::<f32>()
            / self.channels as f32
    }
}
// WASAPI's packet QPC is already expressed in 100-nanosecond units.
fn now() -> u64 {
    let (mut freq, mut counter) = (0, 0);
    if unsafe {
        QueryPerformanceFrequency(&mut freq) == 0 || QueryPerformanceCounter(&mut counter) == 0
    } || freq <= 0
        || counter <= 0
    {
        return 0;
    }
    (counter as u128 * TICKS as u128 / freq as u128) as u64
}
#[derive(Default)]
struct Gate {
    down: bool,
    start: u64,
    end: Option<u64>,
    audio: Vec<f32>,
    ready: Option<Result<Vec<f32>, String>>,
    level: u32,
    // Never hand off a completed recording until a reliable device position
    // has confirmed the length of any packets with bad clock metadata.
    awaiting_position: bool,
}
impl Gate {
    fn clear(&mut self) {
        self.audio.fill(0.);
        if let Some(Ok(ref mut clip)) = self.ready {
            clip.fill(0.);
        }
        *self = Self::default();
    }
    fn fail(&mut self, why: &str) {
        let held = self.down;
        self.clear();
        self.down = held;
        self.ready = Some(Err(why.into()));
    }
    fn key(&mut self, down: bool, time: u64) {
        if self.down == down {
            return;
        }
        if down {
            self.clear();
            self.start = time;
        } else if self.start != 0 {
            self.end = Some(time)
        }
        self.down = down;
        if time == 0 || time < self.start {
            self.fail(BAD_TIME)
        } else if self.start != 0 && time - self.start > LIMIT * TICKS {
            self.fail(TOO_LONG)
        }
    }
    fn packet(&mut self, fmt: Format, stamp: u64, frames: usize, data: Option<&[u8]>, flags: u32) {
        if self.start == 0 {
            return;
        }
        if stamp == 0
            || flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0
            || (flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0
                && !self.audio.is_empty())
        {
            self.fail(BAD_TIME);
            return;
        }
        let before = |t: u64| {
            ((t.saturating_sub(stamp) as u128 * fmt.rate as u128).div_ceil(TICKS as u128))
                .min(frames as u128) as usize
        };
        let begin = before(self.start);
        let stop = self.end.map_or(frames, before);
        if stop < begin {
            self.fail(BAD_TIME);
            return;
        }
        let cutoff = self.start.saturating_add(LIMIT * TICKS);
        if self.audio.len() + (stop - begin) > LIMIT as usize * fmt.rate as usize
            || (self.end.is_none() && (stamp >= cutoff || before(cutoff) < frames))
        {
            self.fail(TOO_LONG);
            return;
        }
        let bytes = fmt.channels * fmt.bytes;
        let mut peak = 0f32;
        for i in begin..stop {
            let value = data.map_or(0., |p| fmt.mono(&p[i * bytes..(i + 1) * bytes]));
            self.audio.push(value);
            peak = peak.max(value.abs());
        }
        self.level = (peak.sqrt() * 100.) as u32;
        if !self.awaiting_position
            && self.end.is_some_and(|end| {
                stamp.saturating_add(frames as u64 * TICKS / fmt.rate as u64) >= end
            })
        {
            self.ready = Some(if self.audio.is_empty() {
                Err(EMPTY.into())
            } else {
                Ok(std::mem::take(&mut self.audio))
            });
            self.start = 0;
            self.end = None;
            self.level = 0;
        }
    }
}
#[derive(Default)]
struct State {
    stop: AtomicBool,
    gate: Mutex<Gate>,
}
impl State {
    fn lock(&self) -> std::sync::MutexGuard<'_, Gate> {
        self.gate.lock().unwrap_or_else(|g| g.into_inner())
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum StreamKind {
    Raw,
    Anchor,
    #[cfg(feature = "universal")]
    Preview,
    #[cfg(feature = "universal")]
    Enrollment,
    #[cfg(any(test, feature = "universal"))]
    CommunicationsProbe,
}
impl StreamKind {
    fn captures(self) -> bool {
        match self {
            Self::Raw => true,
            #[cfg(feature = "universal")]
            Self::Preview | Self::Enrollment => true,
            _ => false,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Raw => "RAW 录音",
            #[cfg(feature = "universal")]
            Self::Preview => "本机试听",
            #[cfg(feature = "universal")]
            Self::Enrollment => "样音录制",
            Self::Anchor => "普通录音",
            #[cfg(any(test, feature = "universal"))]
            Self::CommunicationsProbe => "通信录音",
        }
    }
    fn properties(self) -> AudioClientProperties {
        AudioClientProperties {
            cbSize: size_of::<AudioClientProperties>() as u32,
            bIsOffload: false.into(),
            eCategory: match self {
                #[cfg(any(test, feature = "universal"))]
                Self::CommunicationsProbe => AudioCategory_Communications,
                _ => AudioCategory_Other,
            },
            Options: match self {
                Self::Raw => AUDCLNT_STREAMOPTIONS_RAW,
                Self::Anchor => AUDCLNT_STREAMOPTIONS_NONE,
                #[cfg(feature = "universal")]
                Self::Preview | Self::Enrollment => AUDCLNT_STREAMOPTIONS_NONE,
                #[cfg(any(test, feature = "universal"))]
                Self::CommunicationsProbe => AUDCLNT_STREAMOPTIONS_NONE,
            },
        }
    }
}
struct Worker {
    state: Arc<State>,
    worker: Option<JoinHandle<()>>,
    errors: mpsc::Receiver<String>,
    rate: u32,
}
impl Worker {
    fn start(id: &str, kind: StreamKind) -> Result<Self, String> {
        let state = Arc::new(State::default());
        let inner = state.clone();
        let (ready, open) = mpsc::sync_channel(1);
        let (tx, errors) = mpsc::channel();
        let id = id.to_owned();
        let worker = thread::Builder::new()
            .name(format!("Lilt {}", kind.label()))
            .spawn(move || {
                let mut startup = Some(ready);
                if let Err(e) = run(&id, kind, &inner, &mut startup) {
                    if let Some(reply) = startup {
                        let _ = reply.send(Err(e));
                    } else {
                        let _ = tx.send(e);
                    }
                }
                inner.lock().clear();
            })
            .map_err(|_| format!("无法创建{}线程", kind.label()))?;
        let rate = match open.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(rate)) => rate,
            Ok(Err(e)) => {
                let _ = worker.join();
                return Err(e);
            }
            Err(_) => {
                state.stop.store(true, Release);
                return Err(format!("麦克风的{}端口未能就绪", kind.label()));
            }
        };
        Ok(Self {
            state,
            worker: Some(worker),
            errors,
            rate,
        })
    }
    fn poll_error(&self) -> Option<String> {
        match self.errors.try_recv() {
            Ok(e) => Some(e),
            Err(mpsc::TryRecvError::Disconnected) => Some(OFFLINE.into()),
            Err(mpsc::TryRecvError::Empty) => None,
        }
    }
}

/// Open an ordinary capture session so Windows instantiates the system
/// effects graph even if no game has opened this endpoint yet. There is
/// deliberately no sample access or push-to-talk API on this handle.
pub struct Anchor(Worker);
impl Anchor {
    pub fn start(id: &str) -> Result<Self, String> {
        Worker::start(id, StreamKind::Anchor).map(Self)
    }
    pub fn poll_error(&self) -> Option<String> {
        self.0.poll_error()
    }
}
pub struct RawCapture(Worker);
impl RawCapture {
    #[cfg(feature = "universal")]
    pub fn enroll(id: &str) -> Result<Self, String> {
        Worker::start(id, StreamKind::Enrollment).map(Self)
    }

    #[cfg(feature = "universal")]
    pub fn preview(id: &str) -> Result<Self, String> {
        Worker::start(id, StreamKind::Preview).map(Self)
    }
    pub fn start(id: &str) -> Result<Self, String> {
        Worker::start(id, StreamKind::Raw).map(Self)
    }
    pub fn set_held(&self, down: bool) {
        self.0.state.lock().key(down, now());
    }
    pub fn cancel(&self) {
        self.0.state.lock().clear();
    }
    pub fn level(&self) -> u32 {
        self.0.state.lock().level
    }
    pub fn poll(&self) -> Option<Result<Vec<f32>, String>> {
        if let Some(e) = self.0.poll_error() {
            return Some(Err(e));
        }
        let clip = self.0.state.lock().ready.take()?;
        Some(clip.map(|mut data| {
            let out = crate::audio::resample(&data, self.0.rate, 16_000);
            data.fill(0.);
            out
        }))
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.state.stop.store(true, Release);
        self.state.lock().clear();
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}
struct Signal(HANDLE);
impl Drop for Signal {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
struct Active<'a>(&'a IAudioClient2);
impl Drop for Active<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.Stop();
        }
    }
}
// Declared in drop order. Release the capture service and client before
// closing the notification event. The caller owns the COM apartment.
struct Prepared {
    input: IAudioCaptureClient,
    client: IAudioClient2,
    signal: Signal,
    fmt: Format,
    size: u32,
}
fn pilot_device(id: &str) -> Result<IMMDevice, String> {
    let (real, device) = find_device()?;
    if !real.eq_ignore_ascii_case(id) {
        return Err("录音设备已变化，请重新连接".into());
    }
    Ok(device)
}
fn prepare(id: &str, kind: StreamKind) -> Result<Prepared, String> {
    #[cfg(feature = "universal")]
    let device = match kind {
        StreamKind::Preview | StreamKind::Enrollment => crate::endpoint::devices::reopen(id, true)?,
        StreamKind::Anchor => crate::endpoint::devices::reopen(id, false)?,
        _ => pilot_device(id)?,
    };
    #[cfg(not(feature = "universal"))]
    let device = pilot_device(id)?;
    // Retain enough shared-mode buffer for transient scheduler stalls while
    // enrolling. The capture thread still drains each available event.
    #[cfg(feature = "universal")]
    if kind == StreamKind::Enrollment {
        return prepare_with_buffer(&device, kind, 1_000_000);
    }
    prepare_device(&device, kind)
}
fn prepare_device(device: &IMMDevice, kind: StreamKind) -> Result<Prepared, String> {
    prepare_with_buffer(device, kind, 0)
}
fn prepare_with_buffer(
    device: &IMMDevice,
    kind: StreamKind,
    duration: i64,
) -> Result<Prepared, String> {
    let signal =
        Signal(unsafe { CreateEventW(None, false, false, None) }.map_err(|_| "无法创建录音事件")?);
    let client: IAudioClient2 = unsafe { device.Activate(CLSCTX_ALL, None) }
        .map_err(|e| format!("无法启用麦克风，检查麦克风访问权限（{}）", e.code()))?;
    unsafe { client.SetClientProperties(&kind.properties()) }
        .map_err(|e| format!("Windows 拒绝了{}模式（{}）", kind.label(), e.code()))?;
    let p = unsafe { client.GetMixFormat() }.map_err(|_| BAD_FORMAT)?;
    let format = unsafe { Format::read(p) }.and_then(|fmt| {
        unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                duration,
                0,
                p,
                None,
            )
        }
        .map_err(|e| format!("麦克风无法启用共享{}模式（{}）", kind.label(), e.code()))?;
        Ok(fmt)
    });
    unsafe { CoTaskMemFree(Some(p.cast())) };
    let fmt = format?;
    let fail = |_| OFFLINE;
    let size = unsafe { client.GetBufferSize() }.map_err(fail)?;
    if size == 0 || size > fmt.rate {
        return Err(BAD_FORMAT.into());
    }
    unsafe { client.SetEventHandle(signal.0) }.map_err(fail)?;
    let input: IAudioCaptureClient = unsafe { client.GetService() }.map_err(fail)?;
    Ok(Prepared {
        input,
        client,
        signal,
        fmt,
        size,
    })
}
fn run(
    id: &str,
    kind: StreamKind,
    state: &State,
    ready: &mut Option<SyncSender<Result<u32, String>>>,
) -> Result<(), String> {
    let _apt = Apartment::open()?;
    let stream = prepare(id, kind)?;
    let (input, fmt, size) = (&stream.input, stream.fmt, stream.size);
    if state.stop.load(Acquire) {
        return Ok(());
    }
    let fail = |_| OFFLINE;
    unsafe { stream.client.Start() }.map_err(fail)?;
    let _running = Active(&stream.client);
    let mut last = Instant::now();
    #[cfg(feature = "universal")]
    let mut sample_clock = sample_clock::SampleClock::default();
    #[cfg(feature = "universal")]
    let opened = last;
    while !state.stop.load(Acquire) {
        if last.elapsed() > Duration::from_secs(2) {
            return Err(format!("麦克风未送出{}音频帧", kind.label()));
        }
        match unsafe { WaitForSingleObject(stream.signal.0, 20) } {
            WAIT_OBJECT_0 => {}
            WAIT_TIMEOUT => continue,
            _ => return Err(OFFLINE.into()),
        }
        while !state.stop.load(Acquire) && unsafe { input.GetNextPacketSize() }.map_err(fail)? != 0
        {
            let (mut frames, mut flags, mut qpc, mut position) = (0, 0, 0, 0);
            let mut data = std::ptr::null_mut();
            unsafe {
                input.GetBuffer(
                    &mut data,
                    &mut frames,
                    &mut flags,
                    Some(&mut position),
                    Some(&mut qpc),
                )
            }
            .map_err(fail)?;
            if frames == 0 {
                break;
            }
            let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
            let valid = frames <= size && (silent || !data.is_null());
            if valid && kind.captures() {
                let mut gate = state.lock();
                #[cfg(feature = "universal")]
                if kind == StreamKind::Enrollment {
                    let pkt = sample_clock::TimingPacket {
                        pos: position,
                        qpc,
                        frames,
                        flags,
                    };
                    qpc = sample_clock.timing(&mut gate, pkt, fmt.rate).unwrap_or(0);
                    // EnrollmentClock already validated the frame sequence.
                    flags &= !(AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32
                        | AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32);
                }
                if gate.start != 0 {
                    let packet = if silent {
                        None
                    } else {
                        // WASAPI owns the bytes until ReleaseBuffer. Use byte
                        // slices to avoid assuming any particular alignment.
                        Some(unsafe {
                            std::slice::from_raw_parts(
                                data,
                                frames as usize * fmt.bytes * fmt.channels,
                            )
                        })
                    };
                    gate.packet(fmt, qpc, frames as usize, packet, flags);
                }
            }
            unsafe { input.ReleaseBuffer(frames) }.map_err(fail)?;
            if !valid {
                return Err(BAD_FORMAT.into());
            }
            last = Instant::now();
            if !kind.captures()
                || (qpc != 0 && flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 == 0)
            {
                if let Some(reply) = ready.take() {
                    if reply.send(Ok(fmt.rate)).is_err() {
                        return Ok(());
                    }
                }
            } else if ready.is_some() {
                #[cfg(feature = "universal")]
                if kind == StreamKind::Enrollment {
                    if opened.elapsed() < Duration::from_secs(2) {
                        continue;
                    }
                    return Err(sample_clock::UNSTABLE.into());
                }
                return Err(BAD_TIME.into());
            }
        }
    }
    Ok(())
}

// Feed the bundled example through the exact RAW packet/timestamp path.
// No COM object, WASAPI stream, key injection or microphone is used here.
#[cfg(test)]
pub(crate) fn fixture_phrase(pcm: &[f32]) -> Result<Vec<f32>, String> {
    const PACKET: usize = 480;
    let fmt = Format {
        rate: 48_000,
        channels: 1,
        bytes: 4,
        float: true,
    };
    let mut gate = Gate::default();
    let start = TICKS;
    let end = start + pcm.len() as u64 * TICKS / fmt.rate as u64;
    gate.key(true, start);
    // Queued before key-down. This packet must be excluded from the phrase.
    gate.packet(fmt, start - 100_000, PACKET, None, 0);
    for (i, chunk) in pcm.chunks(PACKET).enumerate() {
        let time = start + i as u64 * 100_000;
        if (i + 1) * PACKET >= pcm.len() {
            gate.key(false, end);
        }
        let bytes = chunk
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>();
        gate.packet(fmt, time, chunk.len(), Some(&bytes), 0);
    }
    let data = gate.ready.take().ok_or("no RAW phrase")??;
    if data != pcm {
        return Err("RAW sample window mismatch".into());
    }
    Ok(crate::audio::resample(&data, fmt.rate, 16_000))
}

#[cfg(feature = "universal")]
#[path = "endpoint_audit.rs"]
pub(crate) mod audit;

#[cfg(test)]
mod tests {
    use super::*;
    include!("endpoint_live_check.rs");
    include!("endpoint_phrase_check.rs");
    #[cfg(feature = "universal")]
    include!("endpoint_hfp_check.rs");
    #[test]
    fn separate_stream_modes_and_anchor_failure() {
        assert_eq!(
            StreamKind::Raw.properties().Options,
            AUDCLNT_STREAMOPTIONS_RAW
        );
        assert_eq!(
            StreamKind::Anchor.properties().Options,
            AUDCLNT_STREAMOPTIONS_NONE
        );
        let (tx, errors) = mpsc::channel();
        let anchor = Anchor(Worker {
            state: Arc::new(State::default()),
            worker: None,
            errors,
            rate: 48_000,
        });
        assert_eq!(anchor.poll_error(), None);
        tx.send("连接断开".to_owned()).unwrap();
        assert_eq!(anchor.poll_error().as_deref(), Some("连接断开"));
        drop(tx);
        assert_eq!(anchor.poll_error().as_deref(), Some(OFFLINE));
    }
    #[test]
    #[ignore = "explicit Star Y360 WASAPI initialization only; no Start or sample access"]
    fn initialize_both_without_start() -> Result<(), String> {
        if std::env::var("LILT_Y360_INIT_ONLY").as_deref() != Ok("1") {
            return Err("set LILT_Y360_INIT_ONLY=1 to opt into the initialization check".into());
        }
        let _apt = Apartment::open()?;
        let before = default_ids().map_err(|e| e.to_string())?;
        let (id, _) = find_device()?;
        let raw = prepare(&id, StreamKind::Raw)?;
        let ordinary = prepare(&id, StreamKind::Anchor)?;
        eprintln!(
            "Star Y360 initialized concurrently without Start. RAW {} Hz, {} channels, {} frames. Ordinary {} Hz, {} channels, {} frames.",
            raw.fmt.rate, raw.fmt.channels, raw.size,
            ordinary.fmt.rate, ordinary.fmt.channels, ordinary.size
        );
        drop((ordinary, raw));
        let after = default_ids().map_err(|e| e.to_string())?;
        if before != after || before.len() != 6 {
            return Err("Windows default roles changed".into());
        }
        eprintln!("All six Windows default input/output roles are unchanged.");
        Ok(())
    }
    fn stereo() -> Format {
        Format {
            rate: 48_000,
            channels: 2,
            bytes: 4,
            float: true,
        }
    }
    fn frames(n: usize) -> Vec<u8> {
        (0..n)
            .flat_map(|_| [0.25f32, 0.75])
            .flat_map(f32::to_le_bytes)
            .collect()
    }
    #[test]
    fn trims_queued_packets_at_both_key_edges_and_resamples() {
        let (tx, errors) = mpsc::channel();
        let capture = RawCapture(Worker {
            state: Arc::new(State::default()),
            worker: None,
            errors,
            rate: 48_000,
        });
        let packet = frames(480);
        {
            let mut g = capture.0.state.lock();
            g.packet(stereo(), TICKS, 480, Some(&packet), 0);
            assert!(g.audio.is_empty());
            assert!(g.ready.is_none());
            g.key(true, TICKS + 150_000);
            g.packet(stereo(), TICKS + 100_000, 480, Some(&packet), 0);
            assert_eq!(g.audio.len(), 240);
            g.key(false, TICKS + 250_000);
            assert!(g.ready.is_none());
            g.packet(stereo(), TICKS + 200_000, 480, Some(&packet), 0);
            // The following packet must not be retained.
            g.packet(stereo(), TICKS + 300_000, 480, Some(&packet), 0);
        }
        let output = capture.poll().unwrap().unwrap();
        assert_eq!(output.len(), 160);
        assert!(output.iter().all(|x| (*x - 0.5).abs() < 0.00001));
        assert!(capture.poll().is_none());
        tx.send("故障".to_owned()).unwrap();
        assert_eq!(capture.poll().unwrap().unwrap_err(), "故障");
    }
    #[test]
    fn silent_packets_overrun_and_cancellation() {
        let mut g = Gate::default();
        g.key(true, TICKS);
        g.packet(
            stereo(),
            TICKS,
            480,
            None,
            AUDCLNT_BUFFERFLAGS_SILENT.0 as u32,
        );
        assert_eq!(g.audio, vec![0.; 480]);
        g.clear();
        assert_eq!(g.start, 0);
        assert!(g.audio.is_empty() && g.ready.is_none());
        g.key(true, TICKS);
        g.packet(stereo(), TICKS + 15 * TICKS, 480, None, 0);
        assert_eq!(g.ready.take().unwrap().unwrap_err(), TOO_LONG);
        assert!(g.audio.is_empty());
        g.key(true, TICKS + 16 * TICKS);
        g.packet(stereo(), TICKS + 16 * TICKS, 480, None, 0);
        assert!(g.audio.is_empty() && g.ready.is_none());
        g.key(false, TICKS + 17 * TICKS);
        g.key(true, TICKS + 18 * TICKS);
        g.packet(
            stereo(),
            TICKS + 18 * TICKS,
            480,
            None,
            AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32,
        );
        assert_eq!(g.ready.take().unwrap().unwrap_err(), BAD_TIME);
    }
    #[test]
    fn malformed_formats_rejected_and_pcm_downmixed() {
        let mut fmt = WAVEFORMATEX {
            wFormatTag: 0xfffe,
            nChannels: 2,
            nSamplesPerSec: 48000,
            nBlockAlign: 8,
            wBitsPerSample: 32,
            ..Default::default()
        };
        assert!(unsafe { Format::read(&fmt) }.is_err());
        fmt.wFormatTag = 1;
        fmt.wBitsPerSample = 24;
        assert!(unsafe { Format::read(&fmt) }.is_err());
        fmt.nBlockAlign = 6;
        let pcm = unsafe { Format::read(&fmt) }.unwrap();
        assert_eq!(pcm.mono(&[0, 0, 128, 0, 0, 64]), -0.25);
        let input = [f32::NAN, 0.5]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>();
        assert_eq!(stereo().mono(&input), 0.25);
    }
    #[test]
    fn replacement_key_discards_previous_phrase() {
        let mut g = Gate::default();
        g.key(true, TICKS);
        g.key(false, TICKS + 100_000);
        g.packet(stereo(), TICKS, 480, Some(&frames(480)), 0);
        assert!(g.ready.is_some());
        g.key(true, TICKS + 200_000);
        assert!(g.ready.is_none());
        g.packet(stereo(), TICKS + 200_000, 480, None, 0);
        g.packet(
            stereo(),
            TICKS + 300_000,
            480,
            None,
            AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32,
        );
        assert_eq!(g.ready.take().unwrap().unwrap_err(), BAD_TIME);
        assert!(g.audio.is_empty());
    }
}
