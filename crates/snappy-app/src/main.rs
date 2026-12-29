#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;

fn main() {
    let initial_path = std::env::args_os().nth(1).map(PathBuf::from);
    if let Err(err) = snappy_ui::run_app(initial_path) {
        eprintln!("SnappyExplorer failed to start: {err}");
        std::process::exit(1);
    }
}
