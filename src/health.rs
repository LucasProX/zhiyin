//! Protect installation separately from ordinary game routing. An installer
//! transaction is single-use and cannot restore settings on ordinary startup.
use crate::defaults;
use serde_json::{json, Value};
use std::{fs, path::PathBuf, time::Duration};

fn ticket() -> Result<PathBuf, String> {
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("找不到本地配置目录")?)
            .join("Lilt")
            .join("install-audio.json"),
    )
}
fn roles(r: &Value) -> impl Iterator<Item = &Value> {
    r["defaults"].as_array().into_iter().flatten()
}
pub fn cable_present(r: &Value) -> bool {
    r["devices"]
        .as_array()
        .is_some_and(|a| a.iter().any(|e| e["cable"] == true))
}
pub fn needs_repair(r: &Value) -> bool {
    roles(r).any(|e| e["cable"] == true)
}
pub fn player(r: &Value) -> &str {
    roles(r)
        .find(|e| e["flow"] == "output" && e["role"] == "console")
        .and_then(|e| e["name"].as_str())
        .unwrap_or("未检测到播放设备")
}
fn snapshot(r: &Value) -> Value {
    // Only the hardware actually active immediately before this installation.
    let original: Vec<Value> = roles(r)
        .filter(|e| e["physical"] == true && e["cable"] == false && e["id"] == e["known"])
        .map(|e| json!([e["flow"], e["role"], e["id"]]))
        .collect();
    Value::Array(original)
}
pub fn start_install() -> Result<(), String> {
    defaults::remember();
    let r = defaults::report()?;
    if cable_present(&r) || needs_repair(&r) {
        return Err("已检测到虚拟线，请检查接入状态，无需重复安装".into());
    }
    let p = ticket()?;
    fs::create_dir_all(p.parent().unwrap()).map_err(|_| "无法创建音频备份目录")?;
    fs::write(p, snapshot(&r).to_string())
        .map_err(|_| "未能备份当前音频设备，已取消安装".to_string())
}
pub fn forget_install() {
    if let Ok(p) = ticket() {
        let _ = fs::remove_file(p);
    }
}
fn matches_snapshot(r: &Value, saved: &Value) -> bool {
    let Some(saved) = saved.as_array() else {
        return false;
    };
    roles(r).filter(|e| e["cable"] == true).all(|e| {
        e["known"].is_string() && saved.contains(&json!([e["flow"], e["role"], e["known"]]))
    })
}
pub fn finish_install() -> Result<usize, String> {
    let p = ticket()?;
    if !p.exists() {
        return Ok(0);
    }
    if !p
        .metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < Duration::from_secs(24 * 3600))
    {
        forget_install();
        return Ok(0);
    }
    let r = defaults::report()?;
    if !cable_present(&r) {
        return Ok(0);
    }
    let data: Value =
        serde_json::from_slice(&fs::read(&p).map_err(|_| "无法读取安装前的设备记录")?)
            .map_err(|_| "无法核实安装前的设备记录")?;
    // Remove BEFORE attempting the write, so no later unrelated change can
    // re-arm automatic repair. On failure the repair sheet remains available.
    fs::remove_file(p).map_err(|_| "无法核实本次安装状态")?;
    if !needs_repair(&r) || !matches_snapshot(&r, &data) {
        return Ok(0);
    }
    defaults::restore_known()
}

/// An arbitrary device ID from the frontend is never trusted. 'repair' also
/// re-checks each live role and each destination against Plug and Play.
pub fn manual(args: &str) -> Result<usize, String> {
    let j: Value = serde_json::from_str(args).map_err(|_| "无法读取设备选项")?;
    if j["known"] == true {
        return defaults::restore_known();
    }
    let input = j["input"].as_str();
    let output = j["output"].as_str();
    if input.is_none() && output.is_none() {
        return Err("请连接物理麦克风或扬声器".into());
    }
    defaults::repair(input, output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_exact_previous_hardware_after_install() {
        let before = json!({"defaults":[
            {"flow":"input","role":"console","physical":true,"cable":false,"id":"mic1","known":"mic1"},
            {"flow":"output","role":"media","physical":true,"cable":false,"id":"spk","known":"spk"},
            {"flow":"input","role":"communications","physical":false,"cable":false,"id":"virtual","known":"old"}
        ]});
        let mut after = json!({"defaults":[
            {"flow":"input","role":"console","cable":true,"known":"mic1"},
            {"flow":"output","role":"media","cable":false,"known":"changed"}
        ]});
        let saved = snapshot(&before);
        assert_eq!(saved.as_array().unwrap().len(), 2);
        assert!(!needs_repair(&before));
        assert!(needs_repair(&after));
        assert!(matches_snapshot(&after, &saved));
        after["defaults"][0]["known"] = json!("mic2");
        assert!(!matches_snapshot(&after, &saved));
        after["defaults"][0]["known"] = json!("old");
        after["defaults"][0]["role"] = json!("communications");
        assert!(!matches_snapshot(&after, &saved));
    }
    #[test]
    fn bad_manual_request_does_not_invoke_policy() {
        assert!(manual("{}").is_err());
        assert!(manual("oops").is_err());
    }
}
