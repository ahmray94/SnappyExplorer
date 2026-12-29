use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=snappy.rc");
    println!("cargo:rerun-if-changed=snappy.manifest");
    println!("cargo:rerun-if-changed=../../assets/snappy-explorer.ico");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let rc_path = manifest_dir.join("snappy.rc");

    if target_env == "gnu" {
        let obj_path = out_dir.join("snappy_res.o");
        let status = Command::new("windres")
            .current_dir(&manifest_dir)
            .args([
                "-DTARGET_GNU",
                rc_path.to_str().unwrap(),
                "-O",
                "coff",
                "-o",
                obj_path.to_str().unwrap(),
            ])
            .status();

        if let Ok(s) = status {
            if s.success() {
                println!("cargo:rustc-link-arg-bin=snappy-explorer={}", obj_path.display());
            } else {
                println!("cargo:warning=windres exited with status {s}; building without embedded resources");
            }
        }
    } else if target_env == "msvc" {
        let res_path = out_dir.join("snappy_res.res");
        if let Some(rc_exe) = find_msvc_rc() {
            let status = Command::new(rc_exe)
                .current_dir(&manifest_dir)
                .args([
                    "/nologo",
                    "/fo",
                    res_path.to_str().unwrap(),
                    rc_path.to_str().unwrap(),
                ])
                .status();

            if let Ok(s) = status {
                if s.success() {
                    println!("cargo:rustc-link-arg-bin=snappy-explorer={}", res_path.display());
                } else {
                    println!("cargo:warning=rc.exe exited with status {s}; building without embedded resources");
                }
            }
        }
    }
}

fn find_msvc_rc() -> Option<PathBuf> {
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }
    let kits = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = std::fs::read_dir(kits) {
        let mut versions: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path().join("x64").join("rc.exe"))
            .filter(|p| p.exists())
            .collect();
        versions.sort();
        return versions.pop();
    }
    None
}
