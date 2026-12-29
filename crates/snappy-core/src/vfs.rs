use std::path::Path;

use crate::model::FileEntry;

/// Core Virtual File System abstraction so local NTFS, archives (ZIP/7z),
/// and network mounts (SFTP/WebDAV/SMB) all render through the exact same UI pipeline.
pub trait VfsProvider: Send + Sync {
    fn provider_name(&self) -> &'static str;
    fn can_handle(&self, path: &Path) -> bool;
    fn list_dir(&self, path: &Path, show_hidden: bool) -> Result<Vec<FileEntry>, String>;
}
