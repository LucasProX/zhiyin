//! Audio helpers for local preview and the standalone cable probe. The live
//! microphone path, including its capture gate, is owned by bridge.rs.
#[cfg(not(feature = "star-pilot"))]
use cpal::Stream;
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    Device, SampleFormat,
};
#[cfg(not(feature = "star-pilot"))]
use std::sync::{atomic::AtomicU32, Mutex};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering::*},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

#[cfg(not(feature = "star-pilot"))]
pub const LIMIT: usize = 15;
fn virtual_line(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    crate::routing::cable_render_pin(&n).is_some() || n.trim() == "cable output"
}
fn physical_name(d: &Device) -> Result<String, String> {
    let n = d.name().map_err(|_| "无法识别系统音频设备")?;
    if virtual_line(&n) {
        #[cfg(feature = "star-pilot")]
        return Err("本机试听需要使用扬声器或耳机".into());
        #[cfg(not(feature = "star-pilot"))]
        return Err("当前设备是虚拟线，请在 zhiyin 中恢复音频设备".into());
    }
    Ok(n)
}
#[cfg(not(feature = "star-pilot"))]
pub fn microphone() -> Result<String, String> {
    physical_name(
        &cpal::default_host()
            .default_input_device()
            .ok_or("未检测到麦克风")?,
    )
}
fn output(cable: bool) -> Result<Device, String> {
    if cable {
        #[cfg(not(feature = "star-pilot"))]
        return cable_output();
        #[cfg(feature = "star-pilot")]
        return Err("测试版不支持向虚拟线播放".into());
    }
    let d = cpal::default_host()
        .default_output_device()
        .ok_or("没有可用的扬声器或耳机")?;
    physical_name(&d)?;
    Ok(d)
}
#[cfg(not(feature = "star-pilot"))]
fn cable_output() -> Result<Device, String> {
    let mut lines = cpal::default_host()
        .output_devices()
        .map_err(|_| "无法列出播放设备")?
        .filter(|d| {
            d.name()
                .is_ok_and(|name| crate::routing::cable_render_pin(&name) == Some(true))
        });
    let d = lines.next().ok_or("未找到 VB-CABLE 的播放端口")?;
    if lines.next().is_some() {
        return Err("发现多个虚拟播放端口，已暂停".into());
    }
    Ok(d)
}
#[cfg(not(feature = "star-pilot"))]
pub fn check_cable_output() -> Result<(), String> {
    cable_output()?
        .default_output_config()
        .map(|_| ())
        .map_err(|_| "无法读取虚拟播放端口格式".to_string())
}

/// Resample mono. Downsampling averages the source interval (low-pass box)
/// while upsampling interpolates to avoid sample-and-hold distortion.
pub(crate) fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if x.is_empty() || from == 0 || to == 0 {
        return vec![];
    }
    if from == to {
        return x.to_vec();
    }
    let ratio = from as f64 / to as f64;
    let n = x.len() * to as usize / from as usize;
    (0..n)
        .map(|i| {
            let p = i as f64 * ratio;
            let j = p as usize;
            if from > to {
                let q = (p + ratio).min(x.len() as f64);
                let mut sum = 0.0;
                for (k, &v) in x.iter().enumerate().take(q.ceil() as usize).skip(j) {
                    sum += v * (q.min((k + 1) as f64) - p.max(k as f64)) as f32;
                }
                sum / ratio as f32
            } else {
                let next = x[(j + 1).min(x.len() - 1)];
                x[j] + (next - x[j]) * (p - j as f64) as f32
            }
        })
        .collect()
}

#[cfg(not(feature = "star-pilot"))]
pub struct Recording {
    stream: Stream,
    samples: Arc<Mutex<Vec<f32>>>,
    rate: u32,
    level: Arc<AtomicU32>,
    failed: Arc<AtomicBool>,
    pub since: Instant,
}
#[cfg(not(feature = "star-pilot"))]
impl Recording {
    pub fn begin() -> Result<Self, String> {
        let device = cpal::default_host()
            .default_input_device()
            .ok_or("未检测到麦克风")?;
        physical_name(&device)?;
        let cfg = device
            .default_input_config()
            .map_err(|_| "无法读取麦克风格式")?;
        let channels = cfg.channels() as usize;
        let rate = cfg.sample_rate().0;
        let samples = Arc::new(Mutex::new(Vec::with_capacity(rate as usize * LIMIT)));
        let level = Arc::new(AtomicU32::new(0));
        let failed = Arc::new(AtomicBool::new(false));
        let (buf, amp, bad) = (samples.clone(), level.clone(), failed.clone());
        let err = move |_| bad.store(true, Release);
        macro_rules! input {
            ($t:ty) => {{
                device.build_input_stream(
                    &cfg.clone().into(),
                    move |data: &[$t], _| {
                        let Ok(mut out) = buf.try_lock() else { return };
                        let mut peak = 0.0f32;
                        for frame in data.chunks_exact(channels) {
                            if out.len() >= rate as usize * LIMIT {
                                break;
                            }
                            let v = frame
                                .iter()
                                .map(|s| cpal::Sample::to_sample::<f32>(*s))
                                .sum::<f32>()
                                / channels as f32;
                            peak = peak.max(v.abs());
                            out.push(v);
                        }
                        amp.store((peak.sqrt().min(1.) * 100.) as u32, Relaxed);
                    },
                    err,
                    None,
                )
            }};
        }
        let stream = match cfg.sample_format() {
            SampleFormat::F32 => input!(f32),
            SampleFormat::I16 => input!(i16),
            SampleFormat::I32 => input!(i32),
            SampleFormat::U16 => input!(u16),
            _ => return Err("当前麦克风采样格式暂不支持".into()),
        }
        .map_err(|_| "无法打开麦克风，请检查麦克风权限和占用情况")?;
        stream.play().map_err(|_| "无法启动麦克风")?;
        Ok(Self {
            stream,
            samples,
            rate,
            level,
            failed,
            since: Instant::now(),
        })
    }
    pub fn level(&self) -> u32 {
        self.level.load(Relaxed)
    }
    pub fn failed(&self) -> bool {
        self.failed.load(Acquire)
    }
    pub fn finish(self) -> Result<Vec<f32>, String> {
        drop(self.stream);
        if self.failed.load(Acquire) {
            return Err("麦克风已断开".into());
        }
        let data = self.samples.lock().map_err(|_| "无法读取录音")?;
        Ok(resample(&data, self.rate, 16000))
    }
}

pub fn play(
    data: Vec<f32>,
    rate: u32,
    cable: bool,
    active: impl Fn() -> bool,
) -> Result<(), String> {
    if !active() {
        return Ok(());
    }
    let d = output(cable)?;
    let cfg = d
        .default_output_config()
        .map_err(|_| "无法读取播放设备格式")?;
    let channels = cfg.channels() as usize;
    let rate_out = cfg.sample_rate().0;
    let samples = resample(&data, rate, rate_out);
    if samples.is_empty() {
        return Err("没有可播放的声音".into());
    }
    let timeout = Duration::from_secs_f64(samples.len() as f64 / rate_out as f64 + 3.);
    let done = Arc::new(AtomicBool::new(false));
    let failed = Arc::new(AtomicBool::new(false));
    let (end, bad) = (done.clone(), failed.clone());
    let err = move |_| bad.store(true, Release);
    let mut i = 0;
    let sample_count = samples.len();
    macro_rules! render {
        ($t:ty) => {{
            d.build_output_stream(
                &cfg.clone().into(),
                move |buf: &mut [$t], _| {
                    for frame in buf.chunks_exact_mut(channels) {
                        let s = samples.get(i).copied().unwrap_or(0.).clamp(-1., 1.);
                        frame.fill(cpal::Sample::to_sample::<$t>(s));
                        i += 1;
                    }
                    if i >= sample_count + rate_out as usize / 10 {
                        end.store(true, Release);
                    }
                },
                err,
                None,
            )
        }};
    }
    let stream = match cfg.sample_format() {
        SampleFormat::F32 => render!(f32),
        SampleFormat::I16 => render!(i16),
        SampleFormat::I32 => render!(i32),
        SampleFormat::U16 => render!(u16),
        _ => return Err("当前音频输出格式暂不支持".into()),
    }
    .map_err(|_| "无法打开播放设备")?;
    if !active() {
        return Ok(());
    }
    stream.play().map_err(|_| "无法播放声音")?;
    let start = Instant::now();
    while !done.load(Acquire) && active() {
        if failed.load(Acquire) || start.elapsed() > timeout {
            return Err("音频设备连接中断".into());
        }
        thread::sleep(Duration::from_millis(8));
    }
    drop(stream);
    Ok(())
}

/// Read a fixed synthetic phrase without opening a microphone.
pub fn demo() -> Result<Vec<f32>, String> {
    // Offline, synthetic Mandarin fixture. No desktop Mandarin voice is needed.
    let mut samples = hound::WavReader::new(std::io::Cursor::new(
        &include_bytes!("../assets/demo-zh.wav")[..],
    ))
    .map_err(|_| "内置样例无法读取")?;
    let fmt = samples.spec();
    if fmt.channels != 1
        || fmt.sample_rate != 16000
        || fmt.bits_per_sample != 16
        || fmt.sample_format != hound::SampleFormat::Int
    {
        return Err("内置样例格式错误".into());
    }
    samples
        .samples::<i16>()
        .map(|x| x.map(|v| v as f32 / 32768.0))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "内置样例不完整".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn audio_rates() {
        for r in [8000, 16000, 22050, 44100, 48000, 96000] {
            let a = resample(&vec![0.42; r], r as u32, 16000);
            assert_eq!(a.len(), 16000);
            assert!(a.iter().all(|s| (*s - 0.42).abs() < 0.0001));
        }
        assert!(resample(&[], 48000, 16000).is_empty());
        assert!(resample(&[1., -1., 1., -1.], 32000, 16000)
            .iter()
            .all(|x| x.abs() < 0.01));
    }
    #[test]
    fn never_monitor_to_game() {
        assert!(virtual_line("CABLE Input (VB-Audio Virtual Cable)"));
        assert!(virtual_line("CABLE Output (VB-Audio Virtual Cable)"));
        assert!(!virtual_line("Speakers (USB Audio)"));
    }
    #[test]
    #[ignore = "uses the local engine and English desktop voice, no playback"]
    fn speech_round_trip() {
        let t = Instant::now();
        let en = crate::speech::translate(&demo().unwrap()).unwrap();
        let (a, r) = crate::voice::synthesize(&en).unwrap();
        let out = resample(&a, r, 48000);
        assert!(out.len() > 24000 && out.iter().any(|v| v.abs() > 0.1));
        eprintln!(
            "{en} | {:.2}s audio in {:?}",
            out.len() as f32 / 48000.,
            t.elapsed()
        );
    }
}
