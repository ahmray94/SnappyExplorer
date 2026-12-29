pub mod duplicates;
pub mod hash;
pub mod rename;
pub mod sync;
pub mod tags;
pub mod treemap;

pub use duplicates::{find_duplicates, DuplicateGroup, DuplicateReport, DuplicateWorker};
pub use hash::{compute_file_hashes, FileHashes, HashWorker};
pub use rename::{
    apply_batch_rename, preview_batch_rename, undo_batch_rename, CaseMode, RenamePreviewItem,
    RenameRule,
};
pub use sync::{compare_folders, sync_left_to_right, DiffStatus, FolderDiffItem, FolderDiffReport};
pub use tags::{TagColor, TagStore};
pub use treemap::{squarify, TreemapData, TreemapItem, TreemapRect, TreemapWorker};
