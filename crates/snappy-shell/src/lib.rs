pub mod clipboard;
pub mod default_fm;
pub mod memory;
pub mod ops;
pub mod single_instance;
pub mod updater;

pub use clipboard::{
    copy_files_to_clipboard, copy_text_to_clipboard, paste_files_from_clipboard,
    read_clipboard_files, read_clipboard_text,
};
pub use default_fm::{
    is_default_file_manager, restore_windows_explorer_default, set_as_default_file_manager,
};
pub use memory::current_process_ram_mb;
pub use ops::{
    create_empty_file, create_folder, delete_files, is_process_elevated,
    manage_index_service_elevated, open_in_terminal, open_item, open_properties,
    relaunch_as_administrator, rename_item, reveal_in_explorer, show_classic_shell_menu,
    transfer_files,
};
pub use single_instance::{
    decode_copydata_path, try_forward_to_existing_instance, COPYDATA_OPEN_PATH,
};
pub use updater::{UpdateEvent, UpdateInfo, UpdateWorker, APP_VERSION};
