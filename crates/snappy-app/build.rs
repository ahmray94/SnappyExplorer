use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=../../Cargo.toml");
    println!("cargo:rerun-if-changed=../../assets/snappy-explorer.ico");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.2.1".to_string());
    let mut parts = version.split('.');
    let maj: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let min: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(2);
    let pat: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(1);

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let icon_abs = manifest_dir
        .join("../../assets/snappy-explorer.ico")
        .canonicalize()
        .unwrap_or_else(|_| manifest_dir.join("../../assets/snappy-explorer.ico"));
    let icon_escaped = icon_abs
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('\\', "\\\\");

    let manifest_path = out_dir.join("snappy.manifest");
    let manifest_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="{maj}.{min}.{pat}.0" processorArchitecture="amd64" name="SnappyExplorer" type="win32"/>
  <description>SnappyExplorer — Ultra-fast Windows 11 File Explorer alternative</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    </windowsSettings>
  </application>
</assembly>
"#
    );
    let _ = std::fs::write(&manifest_path, manifest_xml);

    let manifest_line = if target_env == "gnu" {
        String::new()
    } else {
        "1 24 \"snappy.manifest\"".to_string()
    };

    let rc_content = format!(
        r#"1 ICON "{icon_escaped}"
{manifest_line}

1 VERSIONINFO
FILEVERSION {maj},{min},{pat},0
PRODUCTVERSION {maj},{min},{pat},0
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "SnappyExplorer Contributors\0"
            VALUE "FileDescription", "SnappyExplorer - Fast, Low-Resource Windows 11 File Explorer\0"
            VALUE "FileVersion", "{maj}.{min}.{pat}.0\0"
            VALUE "InternalName", "snappy-explorer.exe\0"
            VALUE "LegalCopyright", "Copyright (c) 2026 SnappyExplorer Contributors\0"
            VALUE "OriginalFilename", "snappy-explorer.exe\0"
            VALUE "ProductName", "SnappyExplorer\0"
            VALUE "ProductVersion", "{maj}.{min}.{pat}\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
    );

    let rc_path = out_dir.join("snappy_gen.rc");
    let _ = std::fs::write(&rc_path, rc_content);

    if target_env == "gnu" {
        let obj_path = out_dir.join("snappy_res.o");
        let status = Command::new("windres")
            .current_dir(&out_dir)
            .args([
                rc_path.to_str().unwrap(),
                "-O",
                "coff",
                "-o",
                obj_path.to_str().unwrap(),
            ])
            .status();

        if let Ok(s) = status {
            if s.success() {
                println!(
                    "cargo:rustc-link-arg-bin=snappy-explorer={}",
                    obj_path.display()
                );
            }
        }
    } else if target_env == "msvc" {
        let res_path = out_dir.join("snappy_res.res");
        if let Some(rc_exe) = find_msvc_rc() {
            let status = Command::new(rc_exe)
                .current_dir(&out_dir)
                .args([
                    "/nologo",
                    "/fo",
                    res_path.to_str().unwrap(),
                    rc_path.to_str().unwrap(),
                ])
                .status();

            if let Ok(s) = status {
                if s.success() {
                    println!(
                        "cargo:rustc-link-arg-bin=snappy-explorer={}",
                        res_path.display()
                    );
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
