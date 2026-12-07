use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=tom.manifest");
    println!("cargo:rerun-if-changed=tom.rc");
    println!("cargo:rerun-if-changed=assets/tom.ico");

    // 1. Embed ComCtl32 v6 + PerMonitorV2 application manifest.
    let manifest = Path::new("tom.manifest")
        .canonicalize()
        .expect("tom.manifest must exist");
    let manifest_str = manifest.to_string_lossy();
    let clean_manifest = manifest_str.strip_prefix(r"\\?\").unwrap_or(&manifest_str);
    println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg=/MANIFESTINPUT:{clean_manifest}");

    // 2. Compile and embed Win32 icon + VERSIONINFO resource via Windows SDK rc.exe.
    if let Some(rc_exe) = find_rc_exe() {
        let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR not set"));
        let res_path = out_dir.join("tom.res");
        let status = Command::new(&rc_exe)
            .args(["/nologo", "/fo"])
            .arg(&res_path)
            .arg("tom.rc")
            .status()
            .expect("failed to execute rc.exe");
        assert!(status.success(), "rc.exe failed to compile tom.rc");
        println!("cargo:rustc-link-arg={}", res_path.display());
    } else {
        panic!("Windows SDK rc.exe not found; cannot embed icon resource");
    }
}

fn find_rc_exe() -> Option<PathBuf> {
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }
    let kits_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(kits_bin)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path().join("x64").join("rc.exe")))
        .filter(|p| p.is_file())
        .collect();
    candidates.sort();
    candidates.pop()
}
