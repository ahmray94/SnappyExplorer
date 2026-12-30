pub mod d2d;
pub mod input_edit;
pub mod layout;
pub mod palette;
pub mod render;
pub mod settings_modal;
pub mod snap;
pub mod state;
pub mod tool_modal;
pub mod transfer_ui;
pub mod window;

use std::path::PathBuf;

pub fn run_app(initial_path: Option<PathBuf>, force_new_instance: bool) -> Result<(), String> {
    window::run_main_window(initial_path, force_new_instance)
}
