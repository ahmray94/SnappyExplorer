#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::ffi::OsString;
use std::path::PathBuf;

/// Parses command-line arguments (excluding argv[0]), extracting an optional initial folder
/// and whether `--new-instance` was requested.
fn parse_launch_args<I, S>(args: I) -> (Option<PathBuf>, bool)
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let mut initial_path: Option<PathBuf> = None;
    let mut force_new_instance = false;
    for raw in args {
        let os: OsString = raw.into();
        if os == "--new-instance" {
            force_new_instance = true;
        } else if initial_path.is_none() {
            let s = os.to_string_lossy();
            if !s.starts_with("--") {
                initial_path = Some(PathBuf::from(os));
            }
        }
    }
    (initial_path, force_new_instance)
}

fn main() {
    let (initial_path, force_new_instance) = parse_launch_args(std::env::args_os().skip(1));
    if let Err(err) = snappy_ui::run_app(initial_path, force_new_instance) {
        eprintln!("SnappyExplorer failed to start: {err}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_new_instance_and_initial_path() {
        let (p, ni) = parse_launch_args(["--new-instance", r"C:\Windows"]);
        assert!(ni);
        assert_eq!(p, Some(PathBuf::from(r"C:\Windows")));

        let (p2, ni2) = parse_launch_args([r"C:\Temp", "--new-instance"]);
        assert!(ni2);
        assert_eq!(p2, Some(PathBuf::from(r"C:\Temp")));

        let (p3, ni3) = parse_launch_args([r"C:\Users"]);
        assert!(!ni3);
        assert_eq!(p3, Some(PathBuf::from(r"C:\Users")));

        let (p4, ni4) = parse_launch_args(std::iter::empty::<&str>());
        assert!(!ni4);
        assert!(p4.is_none());
    }
}
