use std::{collections::HashSet, env, fs, path::PathBuf, process::Command};

fn digest(s: &str) -> [u8; 32] {
    assert!(s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()));
    std::array::from_fn(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=launcher.manifest");
    println!("cargo:rerun-if-changed=../../assets/lilt.ico");
    println!("cargo:rerun-if-env-changed=ZHIYIN_BUNDLE_INDEX");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let index = PathBuf::from(
        env::var_os("ZHIYIN_BUNDLE_INDEX")
            .unwrap_or_else(|| "../../target/direct-payload/payload.tsv".into()),
    );
    println!("cargo:rerun-if-changed={}", index.display());
    let data = fs::read_to_string(index)
        .expect("Prepare the EXE payload with tools/package-adaptive.ps1 -Format Payload first.");
    let mut lines = data.lines();
    let [format, version, packed, hash]: [&str; 4] = lines
        .next()
        .unwrap()
        .split('\t')
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    assert_eq!(format, "ZHIYIN1");
    let parts = version
        .split('.')
        .map(|s| s.parse::<u16>().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(parts.len(), 3);
    let archive_size = packed.parse::<u64>().unwrap();
    let _ = digest(hash);
    let mut code=format!("pub const VERSION: &str = {version:?};\npub const KEY: &str = \"{version}-{}\";\nconst PACKED: u64 = {archive_size};\nstatic FILES: &[Entry] = &[\n",&hash[..20]);
    let (mut compressed, mut expanded) = (0u64, 0u64);
    let mut unique = HashSet::new();
    for line in lines {
        let [hash, size, len, path]: [&str; 4] =
            line.split('\t').collect::<Vec<_>>().try_into().unwrap();
        assert!(path.split('\\').all(|s| !s.is_empty()
            && !s.starts_with('.')
            && !s.ends_with('.')
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))));
        assert!(unique.insert(path.to_ascii_lowercase()));
        let size = size.parse::<u64>().unwrap();
        let len = len.parse::<u64>().unwrap();
        assert!(size > 0 && len > 0);
        compressed = compressed.checked_add(len).unwrap();
        expanded = expanded.checked_add(size).unwrap();
        code.push_str(&format!(
            "Entry {{ name:{path:?}, size:{size}, packed:{len}, hash:{:?} }},\n",
            digest(hash)
        ));
    }
    assert!(unique.contains("zhiyin.exe") && unique.contains("engine\\whisper-cli.exe"));
    assert_eq!(compressed, archive_size);
    code.push_str(&format!("];\npub const EXPANDED: u64 = {expanded};\n"));
    fs::write(out.join("package.rs"), code).unwrap();
    fs::copy("../../assets/lilt.ico", out.join("voice.ico")).unwrap();
    fs::copy("launcher.manifest", out.join("launcher.manifest")).unwrap();
    let csv = version.replace('.', ",");
    let rc = format!(
        r#"1 ICON "voice.ico"
1 24 "launcher.manifest"
1 VERSIONINFO
FILEVERSION {csv},0
PRODUCTVERSION {csv},0
FILEOS 0x40004
FILETYPE 1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "zhiyin\0"
      VALUE "FileDescription", "zhiyin - Voice Translation\0"
      VALUE "FileVersion", "{version}.0\0"
      VALUE "OriginalFilename", "zhiyin.exe\0"
      VALUE "ProductName", "zhiyin\0"
      VALUE "ProductVersion", "{version}\0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    fs::write(out.join("launcher.rc"), rc).unwrap();
    assert!(Command::new("rc.exe")
        .current_dir(&out)
        .args(["/nologo", "launcher.rc"])
        .status()
        .expect("Add the Windows SDK x64 bin directory to PATH")
        .success());
    println!(
        "cargo:rustc-link-arg={}",
        out.join("launcher.res").display()
    );
    println!("cargo:rustc-link-arg=/MANIFEST:NO");
}
