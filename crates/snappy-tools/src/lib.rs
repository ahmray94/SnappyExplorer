pub mod duplicates;
pub mod git;
pub mod hash;
pub mod media;
pub mod rename;
pub mod rules;
pub mod sync;
pub mod tags;
pub mod treemap;

pub use duplicates::{find_duplicates, DuplicateGroup, DuplicateReport, DuplicateWorker};
pub use git::{
    find_git_root, inspect_git_dir, read_git_branch, GitBadge, GitDirStatus, GitStatusWorker,
};
pub use hash::{compute_file_hashes, FileHashes, HashWorker};
pub use media::{convert_images, is_convertible_image, ImageTargetFormat};
pub use rename::{
    apply_batch_rename, preview_batch_rename, undo_batch_rename, CaseMode, RenamePreviewItem,
    RenameRule,
};
pub use rules::{evaluate_rules, FolderRule, RuleAction, RuleMatch, RuleRunReport, RuleStore};
pub use sync::{compare_folders, sync_left_to_right, DiffStatus, FolderDiffItem, FolderDiffReport};
pub use tags::{TagColor, TagStore};
pub use treemap::{squarify, TreemapData, TreemapItem, TreemapRect, TreemapWorker};
