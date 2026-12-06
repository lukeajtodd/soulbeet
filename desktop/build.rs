use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=../web/assets/favicon.ico");
    println!("cargo:rerun-if-changed=build.rs");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let icon_path = manifest_dir
        .join("..")
        .join("web")
        .join("assets")
        .join("favicon.ico")
        .canonicalize()
        .expect("missing ../web/assets/favicon.ico");
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let rc_path = out_dir.join("soulbeet.rc");
    let res_path = out_dir.join("soulbeet.res");

    // Strip Windows extended-length prefix \\?\ if canonicalize added it; rc.exe dislikes it.
    let icon_str = icon_path.to_string_lossy().replace('\\', "/");
    let icon_str = icon_str.strip_prefix("//?/").unwrap_or(&icon_str);
    fs::write(&rc_path, format!("1 ICON \"{icon_str}\"\n")).expect("write soulbeet.rc");

    let status = Command::new("rc.exe")
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .status()
        .expect("failed to execute rc.exe (ensure MSVC Developer Command Prompt is active)");
    assert!(status.success(), "rc.exe failed with status {status}");

    println!("cargo:rustc-link-arg-bin=desktop={}", res_path.display());
}
