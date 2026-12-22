// Generate a small original waveform app icon at build time. No asset downloads.
use std::{env, fs, path::PathBuf, process::Command};
fn icon(size: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(size * size * 4);
    for y in 0..size {
        for x in 0..size {
            let mut sum = [0u32; 4];
            for k in 0..16 {
                let px = (x as f32 + ((k % 4) as f32 + 0.5) / 4.) / size as f32 - 0.5;
                let py = (y as f32 + ((k / 4) as f32 + 0.5) / 4.) / size as f32 - 0.5;
                if (px.abs() - 0.24).max(0.).hypot((py.abs() - 0.24).max(0.)) > 0.235 {
                    continue;
                }
                let wave = [0.057, 0.148, 0.236, 0.115, 0.18, 0.065]
                    .iter()
                    .enumerate()
                    .any(|(i, &h)| {
                        (px - 0.107 * (i as f32 - 2.5)).hypot((py.abs() - h).max(0.)) < 0.035
                    });
                let f = (px * 0.8 + py * 0.9 + 0.55).clamp(0., 1.);
                let rgb = if wave {
                    [255, 255, 255]
                } else {
                    [(45. + 83. * f) as u32, (185. - 110. * f) as u32, 252]
                };
                for j in 0..3 {
                    sum[j] += rgb[j]
                }
                sum[3] += 1;
            }
            out.extend(sum[..3].iter().map(|v| (v / sum[3].max(1)) as u8));
            out.push((sum[3] * 255 / 16) as u8);
        }
    }
    out
}
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let path = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    // Pin the exact companion at build time. A plain cargo build still supports
    // local tests, but will not run an arbitrary adjacent installation helper.
    println!("cargo:rerun-if-env-changed=LILT_DEVICE_HOST");
    let pinned = path.join("device-host.bin");
    if let Some(host) = env::var_os("LILT_DEVICE_HOST") {
        println!("cargo:rerun-if-changed={}", PathBuf::from(&host).display());
        fs::copy(host, pinned).expect("copy pinned Lilt device host");
    } else {
        fs::write(pinned, []).unwrap();
    }
    let rgba = icon(64);
    fs::write(path.join("icon.rgba"), &rgba).unwrap();
    if !cfg!(windows) {
        return;
    }
    let mut ico = vec![0, 0, 1, 0, 1, 0, 64, 64, 0, 0, 1, 0, 32, 0];
    for n in [
        40u32 + 64 * 64 * 4 + 512,
        22,
        40,
        64,
        128,
        0x200001,
        0,
        64 * 64 * 4,
        0,
        0,
        0,
        0,
    ] {
        ico.extend(n.to_le_bytes());
    }
    for row in rgba.as_chunks::<256>().0.iter().rev() {
        for p in row.as_chunks::<4>().0 {
            ico.extend([p[2], p[1], p[0], p[3]])
        }
    }
    ico.resize(ico.len() + 512, 0);
    fs::write(path.join("lilt.ico"), ico).unwrap();
    fs::write(path.join("app.rc"), "1 ICON \"lilt.ico\"\r\n").unwrap();
    if Command::new("rc.exe")
        .current_dir(&path)
        .args(["/nologo", "app.rc"])
        .status()
        .is_ok_and(|s| s.success())
    {
        println!("cargo:rustc-link-arg={}", path.join("app.res").display());
    }
}
