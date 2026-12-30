use std::path::PathBuf;

use snappy_core::{DriveInfo, QuickPlace};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteAction {
    ToggleDualPane,
    ToggleViewMode,
    SetViewDetails,
    SetViewGrid,
    SetViewColumns,
    ToggleSidebar,
    ToggleTransferQueue,
    ToggleVerifyTransfers,
    ToggleDevMode,
    RememberFolderFormat,
    ResetFolderFormat,
    ToggleDefaultFileManager,
    RestartAsAdmin,
    CheckIndexServiceStatus,
    EnableIndexService,
    DisableIndexService,
    SnapWindow(crate::snap::SnapZone),
    Undo,
    Redo,
    ExtractHere,
    ExtractToFolder,
    CompressToZip,
    CopyWslPath,
    CopyPosixPath,
    CopyRelativePath,
    ConvertImagePng,
    ConvertImageWebp,
    ConvertImageJpeg,
    ResizeImage1920,
    OpenFolderRules,
    RunFolderRulesNow,
    RevealInExplorer,
    OpenSettings,
    OpenShortcuts,
    TogglePinFolder,
    DuplicateTab,
    CloseOtherTabs,
    CopyPreviewText,
    TogglePreviewFind,
    RotatePreview,
    TogglePreviewFit,
    RecursiveSearch,
    ToggleFlatView,
    ToggleFolderSizes,
    SwapPanes,
    SwitchActivePane,
    CopyToOtherPane,
    MoveToOtherPane,
    TogglePreview,
    ZoomInPreview,
    ZoomOutPreview,
    ResetZoomPreview,
    ToggleTheme,
    ToggleHidden,
    TogglePerfHud,
    NewTab,
    CloseTab,
    ReopenClosedTab,
    NewFolder,
    NewFile,
    RenameSelected,
    CopyPath,
    OpenTerminal,
    Refresh,
    ResetColumns,
    OpenBatchRename,
    OpenHashTool,
    OpenTreemap,
    OpenDuplicates,
    OpenFolderDiff,
    SetTagColor(snappy_tools::TagColor),
    CheckForUpdates,
    InstallAvailableUpdate,
    JumpTo(PathBuf),
}

#[derive(Debug, Clone)]
pub struct PaletteEntry {
    pub title: String,
    pub category: &'static str,
    pub shortcut: &'static str,
    pub action: PaletteAction,
    search_key: String,
}

impl PaletteEntry {
    fn new(
        title: impl Into<String>,
        category: &'static str,
        shortcut: &'static str,
        action: PaletteAction,
    ) -> Self {
        let title = title.into();
        let search_key = format!(
            "{} {}",
            title.to_ascii_lowercase(),
            category.to_ascii_lowercase()
        );
        Self {
            title,
            category,
            shortcut,
            action,
            search_key,
        }
    }
}

#[derive(Default)]
pub struct PaletteState {
    pub open: bool,
    pub query: String,
    pub entries: Vec<PaletteEntry>,
    pub filtered: Vec<usize>,
    pub selected: usize,
    pub hover: Option<usize>,
}

impl PaletteState {
    pub fn open_with(
        &mut self,
        places: &[QuickPlace],
        drives: &[DriveInfo],
        dual_pane: bool,
        available_update: Option<&str>,
        is_elevated: bool,
    ) {
        let mut entries = vec![
            PaletteEntry::new(
                if dual_pane {
                    "Disable Dual-Pane Split"
                } else {
                    "Enable Dual-Pane Split"
                },
                "View",
                "F3",
                PaletteAction::ToggleDualPane,
            ),
            PaletteEntry::new(
                "View: Details (List)",
                "View",
                "Ctrl+1",
                PaletteAction::SetViewDetails,
            ),
            PaletteEntry::new(
                "View: Grid Thumbnails",
                "View",
                "Ctrl+2",
                PaletteAction::SetViewGrid,
            ),
            PaletteEntry::new(
                "View: Miller Columns (Cascading)",
                "View",
                "Ctrl+3",
                PaletteAction::SetViewColumns,
            ),
            PaletteEntry::new(
                "Remember View & Sort for This Folder",
                "Folder Format",
                "",
                PaletteAction::RememberFolderFormat,
            ),
            PaletteEntry::new(
                "Reset Folder Format to Default",
                "Folder Format",
                "",
                PaletteAction::ResetFolderFormat,
            ),
            PaletteEntry::new(
                "Toggle File Transfer Queue",
                "Transfers",
                "Ctrl+J",
                PaletteAction::ToggleTransferQueue,
            ),
            PaletteEntry::new(
                "Toggle BLAKE3 Transfer Verification",
                "Transfers",
                "",
                PaletteAction::ToggleVerifyTransfers,
            ),
            PaletteEntry::new(
                "Undo Last File Action",
                "Edit",
                "Ctrl+Z",
                PaletteAction::Undo,
            ),
            PaletteEntry::new(
                "Redo Last File Action",
                "Edit",
                "Ctrl+Y",
                PaletteAction::Redo,
            ),
            PaletteEntry::new(
                "Extract Archive Here",
                "Archive",
                "",
                PaletteAction::ExtractHere,
            ),
            PaletteEntry::new(
                "Extract Archive to Subfolder",
                "Archive",
                "",
                PaletteAction::ExtractToFolder,
            ),
            PaletteEntry::new(
                "Compress Selected to ZIP",
                "Archive",
                "",
                PaletteAction::CompressToZip,
            ),
            PaletteEntry::new(
                "Toggle Developer Mode (Git Branch & Status Badges)",
                "Developer",
                "",
                PaletteAction::ToggleDevMode,
            ),
            PaletteEntry::new(
                "Copy WSL Path (/mnt/...)",
                "Developer",
                "",
                PaletteAction::CopyWslPath,
            ),
            PaletteEntry::new(
                "Copy POSIX Path (Forward Slashes)",
                "Developer",
                "",
                PaletteAction::CopyPosixPath,
            ),
            PaletteEntry::new(
                "Copy Relative POSIX Path",
                "Developer",
                "",
                PaletteAction::CopyRelativePath,
            ),
            PaletteEntry::new(
                "Convert Image → PNG",
                "Media",
                "",
                PaletteAction::ConvertImagePng,
            ),
            PaletteEntry::new(
                "Convert Image → WebP",
                "Media",
                "",
                PaletteAction::ConvertImageWebp,
            ),
            PaletteEntry::new(
                "Convert Image → JPEG",
                "Media",
                "",
                PaletteAction::ConvertImageJpeg,
            ),
            PaletteEntry::new(
                "Resize Image (Max 1920px)",
                "Media",
                "",
                PaletteAction::ResizeImage1920,
            ),
            PaletteEntry::new(
                "Automated Folder Rules (Auto-Organize)…",
                "Tools",
                "",
                PaletteAction::OpenFolderRules,
            ),
            PaletteEntry::new(
                "Run Folder Rules Now",
                "Tools",
                "",
                PaletteAction::RunFolderRulesNow,
            ),
            PaletteEntry::new(
                "Open Settings & Preferences…",
                "App",
                "Ctrl+,",
                PaletteAction::OpenSettings,
            ),
            PaletteEntry::new(
                "Keyboard Shortcuts Cheatsheet",
                "App",
                "F1 / ?",
                PaletteAction::OpenShortcuts,
            ),
            PaletteEntry::new(
                "Pin / Unpin Current Folder to Sidebar",
                "Navigation",
                "",
                PaletteAction::TogglePinFolder,
            ),
            PaletteEntry::new(
                "Duplicate Current Tab",
                "Tabs",
                "",
                PaletteAction::DuplicateTab,
            ),
            PaletteEntry::new(
                "Close Other Tabs",
                "Tabs",
                "",
                PaletteAction::CloseOtherTabs,
            ),
            PaletteEntry::new(
                "Copy Preview Text to Clipboard",
                "Preview",
                "",
                PaletteAction::CopyPreviewText,
            ),
            PaletteEntry::new(
                "Find in Preview",
                "Preview",
                "",
                PaletteAction::TogglePreviewFind,
            ),
            PaletteEntry::new(
                "Rotate Preview 90° (Image / PDF)",
                "Preview",
                "Ctrl+Shift+R",
                PaletteAction::RotatePreview,
            ),
            PaletteEntry::new(
                "Toggle Fit-to-Width / Fit-to-Page Preview",
                "Preview",
                "",
                PaletteAction::TogglePreviewFit,
            ),
            PaletteEntry::new(
                "Reveal Selected in Windows Explorer",
                "Shell",
                "",
                PaletteAction::RevealInExplorer,
            ),
            PaletteEntry::new(
                if snappy_shell::is_default_file_manager() {
                    "Restore Windows Explorer as Default File Manager"
                } else {
                    "Set SnappyExplorer as Default File Manager (HKCU)"
                },
                "System",
                "",
                PaletteAction::ToggleDefaultFileManager,
            ),
            PaletteEntry::new(
                "Switch Details / Grid Thumbnail View",
                "View",
                "Ctrl+2",
                PaletteAction::ToggleViewMode,
            ),
            PaletteEntry::new(
                "Recursive Search (ext:, size:, content:)",
                "Search",
                "Ctrl+Shift+F",
                PaletteAction::RecursiveSearch,
            ),
            PaletteEntry::new(
                "NTFS Instant Search Service: Check Status",
                "Search",
                "",
                PaletteAction::CheckIndexServiceStatus,
            ),
            PaletteEntry::new(
                "NTFS Instant Search Service: Enable & Start (Admin)",
                "Search",
                "",
                PaletteAction::EnableIndexService,
            ),
            PaletteEntry::new(
                "NTFS Instant Search Service: Stop & Set Manual (Admin)",
                "Search",
                "",
                PaletteAction::DisableIndexService,
            ),
            PaletteEntry::new(
                "Snap Window: Left Half",
                "Window",
                "Ctrl+Alt+←",
                PaletteAction::SnapWindow(crate::snap::SnapZone::LeftHalf),
            ),
            PaletteEntry::new(
                "Snap Window: Right Half",
                "Window",
                "Ctrl+Alt+→",
                PaletteAction::SnapWindow(crate::snap::SnapZone::RightHalf),
            ),
            PaletteEntry::new(
                "Snap Window: Top Half",
                "Window",
                "Ctrl+Alt+↑",
                PaletteAction::SnapWindow(crate::snap::SnapZone::TopHalf),
            ),
            PaletteEntry::new(
                "Snap Window: Bottom Half",
                "Window",
                "Ctrl+Alt+↓",
                PaletteAction::SnapWindow(crate::snap::SnapZone::BottomHalf),
            ),
            PaletteEntry::new(
                "Snap Window: Top-Left Quarter",
                "Window",
                "Ctrl+Alt+1",
                PaletteAction::SnapWindow(crate::snap::SnapZone::TopLeft),
            ),
            PaletteEntry::new(
                "Snap Window: Top-Right Quarter",
                "Window",
                "Ctrl+Alt+2",
                PaletteAction::SnapWindow(crate::snap::SnapZone::TopRight),
            ),
            PaletteEntry::new(
                "Snap Window: Bottom-Left Quarter",
                "Window",
                "Ctrl+Alt+3",
                PaletteAction::SnapWindow(crate::snap::SnapZone::BottomLeft),
            ),
            PaletteEntry::new(
                "Snap Window: Bottom-Right Quarter",
                "Window",
                "Ctrl+Alt+4",
                PaletteAction::SnapWindow(crate::snap::SnapZone::BottomRight),
            ),
            PaletteEntry::new(
                "Snap Window: Center",
                "Window",
                "Ctrl+Alt+C",
                PaletteAction::SnapWindow(crate::snap::SnapZone::Center),
            ),
            PaletteEntry::new(
                "Snap Window: Maximize / Restore",
                "Window",
                "Ctrl+Alt+M",
                PaletteAction::SnapWindow(crate::snap::SnapZone::MaximizeToggle),
            ),
            PaletteEntry::new(
                "Toggle Flat View / Branch View",
                "View",
                "Ctrl+Shift+B",
                PaletteAction::ToggleFlatView,
            ),
            PaletteEntry::new(
                "Toggle Inline Folder Sizes & Size Bars",
                "View",
                "Alt+S",
                PaletteAction::ToggleFolderSizes,
            ),
            PaletteEntry::new(
                "Toggle Left Sidebar",
                "View",
                "Ctrl+B",
                PaletteAction::ToggleSidebar,
            ),
            PaletteEntry::new(
                "Toggle Independent Preview Panel",
                "View",
                "Space",
                PaletteAction::TogglePreview,
            ),
            PaletteEntry::new(
                "Zoom In Preview (PDF / Image)",
                "Preview",
                "Ctrl+Wheel",
                PaletteAction::ZoomInPreview,
            ),
            PaletteEntry::new(
                "Zoom Out Preview (PDF / Image)",
                "Preview",
                "Ctrl+Wheel",
                PaletteAction::ZoomOutPreview,
            ),
            PaletteEntry::new(
                "Reset Preview Zoom (100%)",
                "Preview",
                "",
                PaletteAction::ResetZoomPreview,
            ),
            PaletteEntry::new(
                "Switch Dark / Light Theme",
                "Appearance",
                "",
                PaletteAction::ToggleTheme,
            ),
            PaletteEntry::new(
                "Toggle Hidden & System Files",
                "View",
                "Ctrl+H",
                PaletteAction::ToggleHidden,
            ),
            PaletteEntry::new(
                "Toggle Performance HUD (RAM / Scan / Frame)",
                "View",
                "Ctrl+Shift+F12",
                PaletteAction::TogglePerfHud,
            ),
            PaletteEntry::new("New Tab", "Tabs", "Ctrl+T", PaletteAction::NewTab),
            PaletteEntry::new(
                "Reopen Closed Tab",
                "Tabs",
                "Ctrl+Shift+T",
                PaletteAction::ReopenClosedTab,
            ),
            PaletteEntry::new(
                "Close Current Tab",
                "Tabs",
                "Ctrl+W",
                PaletteAction::CloseTab,
            ),
            PaletteEntry::new(
                "Create New Folder",
                "File",
                "Ctrl+Shift+N",
                PaletteAction::NewFolder,
            ),
            PaletteEntry::new("Create New Text File", "File", "", PaletteAction::NewFile),
            PaletteEntry::new(
                "Rename Selected Item",
                "File",
                "F2",
                PaletteAction::RenameSelected,
            ),
            PaletteEntry::new(
                "Copy Full Path to Clipboard",
                "File",
                "Ctrl+Shift+C",
                PaletteAction::CopyPath,
            ),
            PaletteEntry::new(
                "Batch Rename Selected Files…",
                "Tools",
                "Ctrl+R",
                PaletteAction::OpenBatchRename,
            ),
            PaletteEntry::new(
                "Disk Space Treemap Analyzer…",
                "Tools",
                "Alt+D",
                PaletteAction::OpenTreemap,
            ),
            PaletteEntry::new(
                "Find Duplicate Files (BLAKE3)…",
                "Tools",
                "",
                PaletteAction::OpenDuplicates,
            ),
            PaletteEntry::new(
                "Compute File Checksums (CRC32/MD5/SHA256/BLAKE3)…",
                "Tools",
                "",
                PaletteAction::OpenHashTool,
            ),
            PaletteEntry::new(
                "Compare & Sync Left/Right Folders…",
                "Tools",
                "",
                PaletteAction::OpenFolderDiff,
            ),
            PaletteEntry::new(
                "Open Current Folder in Terminal",
                "Tools",
                "",
                PaletteAction::OpenTerminal,
            ),
            PaletteEntry::new("Refresh Folder", "Navigation", "F5", PaletteAction::Refresh),
            PaletteEntry::new(
                "Reset Column Widths & Order",
                "View",
                "",
                PaletteAction::ResetColumns,
            ),
            PaletteEntry::new(
                "Check for Updates (GitHub Releases)",
                "App",
                "",
                PaletteAction::CheckForUpdates,
            ),
        ];

        if let Some(ver) = available_update {
            entries.insert(
                0,
                PaletteEntry::new(
                    format!("Install Update v{ver} (Download & Upgrade MSI)"),
                    "Update",
                    "",
                    PaletteAction::InstallAvailableUpdate,
                ),
            );
        }

        if dual_pane {
            entries.insert(
                1,
                PaletteEntry::new(
                    "Copy Selected Items to Other Pane",
                    "Dual Pane",
                    "F6",
                    PaletteAction::CopyToOtherPane,
                ),
            );
            entries.insert(
                2,
                PaletteEntry::new(
                    "Move Selected Items to Other Pane",
                    "Dual Pane",
                    "Shift+F6",
                    PaletteAction::MoveToOtherPane,
                ),
            );
            entries.insert(
                3,
                PaletteEntry::new(
                    "Swap Left & Right Panes",
                    "Dual Pane",
                    "",
                    PaletteAction::SwapPanes,
                ),
            );
            entries.insert(
                4,
                PaletteEntry::new(
                    "Switch Active Pane",
                    "Dual Pane",
                    "Tab",
                    PaletteAction::SwitchActivePane,
                ),
            );
        }

        for color in snappy_tools::TagColor::ALL {
            let label = if color == snappy_tools::TagColor::None {
                "Label Selected: Clear Label".to_string()
            } else {
                format!("Label Selected: {}", color.label())
            };
            entries.push(PaletteEntry::new(
                label,
                "Tags",
                "",
                PaletteAction::SetTagColor(color),
            ));
        }

        for p in places {
            entries.push(PaletteEntry::new(
                format!("Go to {}", p.name),
                "Quick Access",
                "",
                PaletteAction::JumpTo(p.path.clone()),
            ));
        }

        for d in drives {
            entries.push(PaletteEntry::new(
                format!("Go to {} ({})", d.label, d.letter),
                "Drives",
                "",
                PaletteAction::JumpTo(d.root.clone()),
            ));
        }

        if !is_elevated {
            entries.push(PaletteEntry::new(
                "Restart SnappyExplorer as Administrator",
                "System",
                "",
                PaletteAction::RestartAsAdmin,
            ));
        }

        self.entries = entries;
        self.query.clear();
        self.selected = 0;
        self.hover = None;
        self.open = true;
        self.rebuild_filter();
    }

    pub fn open_recent_folders(&mut self, recent: &[PathBuf]) {
        let mut entries = Vec::with_capacity(recent.len());
        for p in recent {
            let label = p
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| p.display().to_string());
            entries.push(PaletteEntry::new(
                format!("{label}   —   {}", p.display()),
                "Recent",
                "",
                PaletteAction::JumpTo(p.clone()),
            ));
        }
        self.entries = entries;
        self.query.clear();
        self.selected = 0;
        self.hover = None;
        self.open = true;
        self.rebuild_filter();
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.hover = None;
    }

    pub fn rebuild_filter(&mut self) {
        let q = self.query.trim().to_ascii_lowercase();
        self.filtered.clear();
        if q.is_empty() {
            self.filtered.extend(0..self.entries.len());
        } else {
            let terms: Vec<&str> = q.split_whitespace().collect();
            let mut scored: Vec<(usize, u8)> = Vec::new();
            for (i, e) in self.entries.iter().enumerate() {
                if terms.iter().all(|t| e.search_key.contains(t)) {
                    let rank = if e.title.to_ascii_lowercase().starts_with(&q) {
                        0
                    } else if e.title.to_ascii_lowercase().contains(&q) {
                        1
                    } else {
                        2
                    };
                    scored.push((i, rank));
                }
            }
            scored.sort_by_key(|&(_, r)| r);
            self.filtered.extend(scored.into_iter().map(|(i, _)| i));
        }
        if self.filtered.is_empty() {
            self.selected = 0;
        } else {
            self.selected = self.selected.min(self.filtered.len() - 1);
        }
    }

    pub fn selected_action(&self) -> Option<PaletteAction> {
        let &idx = self.filtered.get(self.selected)?;
        self.entries.get(idx).map(|e| e.action.clone())
    }
}
