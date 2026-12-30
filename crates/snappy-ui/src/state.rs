use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use snappy_archive::{ArchiveJob, ArchiveWorker};
use snappy_core::{
    sort_entries, split_breadcrumbs, AppConfig, DriveInfo, FileEntry, FolderFormat, QuickIcon,
    QuickPlace, SortColumn, SortDirection, ThemeMode, ThemePalette, ViewMode,
};
use snappy_fs::worker::DirLoadRequest;
use snappy_fs::{enumerate_drives, known_places, DirWatcher, FsWorker};
use snappy_index::{FolderSizeRequest, FolderSizeWorker, IndexMode, SearchRequest, SearchWorker};
use snappy_preview::{
    is_thumb_image_ext, PdfPageBitmap, PreviewContent, PreviewData, PreviewEvent, PreviewJob,
    PreviewWorker, ThumbRequest, ThumbResult, ThumbWorker,
};
use snappy_shell::{UpdateEvent, UpdateInfo, UpdateWorker};
use snappy_tools::{
    compare_folders, evaluate_rules, preview_batch_rename, DuplicateReport, DuplicateWorker,
    FileHashes, FolderDiffReport, GitDirStatus, GitStatusWorker, HashWorker, RenamePreviewItem,
    RenameRule, RuleRunReport, RuleStore, TagColor, TagStore, TreemapData, TreemapWorker,
};
use snappy_transfer::{TransferKind, TransferStatus, TransferWorker};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::input_edit::TextEditState;
use crate::layout::{RectF, UiLayout, GRID_CELL_H, GRID_PAD, ROW_H};
use crate::palette::PaletteState;

pub const WM_APP_FS_DONE: u32 = 0x8001;
pub const WM_APP_PREVIEW_DONE: u32 = 0x8002;
pub const WM_APP_WATCH_PRIMARY: u32 = 0x8003;
pub const WM_APP_WATCH_SECONDARY: u32 = 0x8004;
pub const WM_APP_THUMB_DONE: u32 = 0x8005;
pub const WM_APP_UPDATE_EVENT: u32 = 0x8006;
pub const WM_APP_SEARCH_DONE: u32 = 0x8007;
pub const WM_APP_SIZES_DONE: u32 = 0x8008;
pub const WM_APP_TOOL_DONE: u32 = 0x8009;
pub const WM_APP_TRANSFER_EVENT: u32 = 0x800A;
pub const WM_APP_GIT_DONE: u32 = 0x800B;
pub const WM_APP_ARCHIVE_DONE: u32 = 0x800C;

#[derive(Debug, Clone)]
pub enum UndoOp {
    Rename { from: PathBuf, to: PathBuf },
    BatchRename { pairs: Vec<(PathBuf, PathBuf)> },
    CreateFolder { path: PathBuf },
    CreateFile { path: PathBuf },
    Move { pairs: Vec<(PathBuf, PathBuf)> },
}

pub const SECONDARY_TAB_ID: u64 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneId {
    Primary,
    Secondary,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputMode {
    None,
    AddressBar,
    FilterBox,
    RecursiveSearch,
    Rename(PathBuf),
    NewFolder,
    NewFile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchRenameField {
    Find,
    Replace,
    Prefix,
    Suffix,
}

impl BatchRenameField {
    pub fn next(self) -> Self {
        match self {
            Self::Find => Self::Replace,
            Self::Replace => Self::Prefix,
            Self::Prefix => Self::Suffix,
            Self::Suffix => Self::Find,
        }
    }
}

#[derive(Debug, Clone)]
pub enum ToolModal {
    None,
    BatchRename {
        paths: Vec<PathBuf>,
        rule: RenameRule,
        active_field: BatchRenameField,
        previews: Vec<RenamePreviewItem>,
        scroll_y: f32,
        last_undo: Vec<(PathBuf, PathBuf)>,
    },
    Hashes {
        loading: bool,
        path: PathBuf,
        result: Option<Result<FileHashes, String>>,
        compare_buf: String,
        compare_focused: bool,
    },
    Duplicates {
        loading: bool,
        root: PathBuf,
        report: Option<DuplicateReport>,
        scroll_y: f32,
        marked: HashSet<PathBuf>,
    },
    Treemap {
        loading: bool,
        root: PathBuf,
        data: Option<TreemapData>,
        hovered: Option<usize>,
    },
    FolderDiff {
        loading: bool,
        left: PathBuf,
        right: PathBuf,
        report: Option<FolderDiffReport>,
        scroll_y: f32,
    },
    FolderRules {
        report: Option<RuleRunReport>,
        scroll_y: f32,
    },
    Settings,
    Shortcuts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextAction {
    Open,
    OpenContainingFolder,
    TogglePreview,
    ExtractHere,
    ExtractToFolder,
    CompressToZip,
    Copy,
    Cut,
    Paste,
    CopyToOtherPane,
    MoveToOtherPane,
    Rename,
    BatchRename,
    ComputeHashes,
    DiskTreemap,
    FindDuplicates,
    ConvertImagePng,
    ConvertImageWebp,
    ConvertImageJpeg,
    ResizeImage1920,
    LabelColor(TagColor),
    CopyPath,
    CopyWslPath,
    CopyPosixPath,
    CopyRelativePath,
    OpenTerminal,
    RevealInExplorer,
    ClassicShellMenu,
    PinToSidebar,
    UnpinFromSidebar(usize),
    DuplicateTab(usize),
    CloseTab(usize),
    CloseOtherTabs(usize),
    Properties,
    NewFolder,
    NewFile,
    DeleteRecycle,
}

#[derive(Debug, Clone)]
pub struct ContextMenuItem {
    pub label: &'static str,
    pub shortcut: &'static str,
    pub action: ContextAction,
    pub danger: bool,
    pub separator_before: bool,
}

#[derive(Debug, Clone)]
pub struct ContextMenu {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub items: Vec<ContextMenuItem>,
    pub hovered: Option<usize>,
}

impl ContextMenu {
    pub const ITEM_H: f32 = 28.0;

    pub fn height(&self) -> f32 {
        let sep_count = self.items.iter().filter(|i| i.separator_before).count();
        self.items.len() as f32 * Self::ITEM_H + sep_count as f32 * 7.0 + 10.0
    }

    pub fn rect(&self) -> RectF {
        RectF::new(self.x, self.y, self.width, self.height())
    }

    pub fn item_rect(&self, index: usize) -> RectF {
        let mut y = self.y + 5.0;
        for (i, item) in self.items.iter().enumerate() {
            if item.separator_before {
                y += 7.0;
            }
            if i == index {
                return RectF::new(self.x + 5.0, y, self.width - 10.0, Self::ITEM_H);
            }
            y += Self::ITEM_H;
        }
        RectF::default()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DropTarget {
    FolderItem {
        pane: PaneId,
        row: usize,
        path: PathBuf,
        label: String,
    },
    PaneRoot {
        pane: PaneId,
        path: PathBuf,
        label: String,
    },
    SidebarPlace {
        index: usize,
        path: PathBuf,
        label: String,
    },
    SidebarPinned {
        index: usize,
        path: PathBuf,
        label: String,
    },
    SidebarDrive {
        index: usize,
        path: PathBuf,
        label: String,
    },
    Tab {
        index: usize,
        path: PathBuf,
        label: String,
    },
}

impl DropTarget {
    pub fn dest_path(&self) -> &Path {
        match self {
            Self::FolderItem { path, .. }
            | Self::PaneRoot { path, .. }
            | Self::SidebarPlace { path, .. }
            | Self::SidebarPinned { path, .. }
            | Self::SidebarDrive { path, .. }
            | Self::Tab { path, .. } => path,
        }
    }

    pub fn label(&self) -> &str {
        match self {
            Self::FolderItem { label, .. }
            | Self::PaneRoot { label, .. }
            | Self::SidebarPlace { label, .. }
            | Self::SidebarPinned { label, .. }
            | Self::SidebarDrive { label, .. }
            | Self::Tab { label, .. } => label,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DragMode {
    None,
    SidebarSplit,
    DualSplit,
    PreviewSplit,
    Scrollbar(PaneId),
    PreviewScrollbar,
    PreviewPan {
        last_x: f32,
        last_y: f32,
    },
    ColumnResize {
        col_idx: usize,
        start_x: f32,
        start_width: f32,
    },
    ColumnHeaderPending {
        pane: PaneId,
        col_idx: usize,
        start_x: f32,
        grab_offset_x: f32,
    },
    ColumnReorder {
        pane: PaneId,
        col_idx: usize,
        current_x: f32,
        grab_offset_x: f32,
        drop_slot: usize,
    },
    FileDragPending {
        pane: PaneId,
        start_x: f32,
        start_y: f32,
        paths: Vec<PathBuf>,
    },
    FileDrag {
        source_pane: PaneId,
        paths: Vec<PathBuf>,
        current_x: f32,
        current_y: f32,
    },
    MarqueeSelect {
        pane: PaneId,
        start_x: f32,
        start_y: f32,
        current_x: f32,
        current_y: f32,
        additive: bool,
    },
}

pub struct Tab {
    pub id: u64,
    pub title: String,
    pub path: PathBuf,
    pub history: Vec<PathBuf>,
    pub history_idx: usize,
    pub entries: Vec<FileEntry>,
    pub filtered: Vec<usize>,
    pub selected: HashSet<usize>,
    pub focused_row: Option<usize>,
    pub anchor_row: Option<usize>,
    pub filter_text: String,
    pub sort_col: SortColumn,
    pub sort_dir: SortDirection,
    pub scroll_x: f32,
    pub scroll_y: f32,
    pub load_ms: f64,
    pub loading: bool,
    pub error: Option<String>,
    pub generation: u64,
    pub index_mode: Option<IndexMode>,
    pub search_query: String,
    pub search_scanned: usize,
    pub search_truncated: bool,
    pub folder_sizes: HashMap<PathBuf, u64>,
    pub max_item_size: u64,
}

impl Tab {
    pub fn new(id: u64, path: PathBuf) -> Self {
        let title = tab_title_for(&path);
        Self {
            id,
            title,
            history: vec![path.clone()],
            history_idx: 0,
            path,
            entries: Vec::new(),
            filtered: Vec::new(),
            selected: HashSet::new(),
            focused_row: None,
            anchor_row: None,
            filter_text: String::new(),
            sort_col: SortColumn::Name,
            sort_dir: SortDirection::Ascending,
            scroll_x: 0.0,
            scroll_y: 0.0,
            load_ms: 0.0,
            loading: true,
            error: None,
            generation: 0,
            index_mode: None,
            search_query: String::new(),
            search_scanned: 0,
            search_truncated: false,
            folder_sizes: HashMap::new(),
            max_item_size: 0,
        }
    }

    pub fn recompute_max_size(&mut self) {
        self.max_item_size = self.entries.iter().map(|e| e.size).max().unwrap_or(0);
    }

    pub fn apply_sort_and_filter(&mut self) {
        let prev_selected_paths: HashSet<PathBuf> = self
            .selected
            .iter()
            .filter_map(|&idx| self.entries.get(idx).map(|e| e.path.clone()))
            .collect();

        sort_entries(&mut self.entries, self.sort_col, self.sort_dir);

        self.selected.clear();
        if !prev_selected_paths.is_empty() {
            for (idx, e) in self.entries.iter().enumerate() {
                if prev_selected_paths.contains(&e.path) {
                    self.selected.insert(idx);
                }
            }
        }

        self.rebuild_filter();
    }

    pub fn rebuild_filter(&mut self) {
        let q = self.filter_text.trim().to_ascii_lowercase();
        self.filtered.clear();
        if q.is_empty() {
            self.filtered.extend(0..self.entries.len());
        } else {
            let terms: Vec<&str> = q.split_whitespace().collect();
            for (idx, e) in self.entries.iter().enumerate() {
                if terms.iter().all(|t| e.name_lower.contains(t)) {
                    self.filtered.push(idx);
                }
            }
        }
        if let Some(row) = self.focused_row {
            if row >= self.filtered.len() {
                self.focused_row = if self.filtered.is_empty() {
                    None
                } else {
                    Some(self.filtered.len() - 1)
                };
            }
        }
    }

    pub fn clamp_scroll_for(&mut self, content_h: f32, viewport_h: f32) {
        let max_scroll = (content_h - viewport_h).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
    }

    pub fn clamp_scroll(&mut self, viewport_h: f32) {
        let content_h = self.filtered.len() as f32 * ROW_H;
        self.clamp_scroll_for(content_h, viewport_h);
    }

    pub fn clamp_scroll_x(&mut self, total_cols_w: f32, viewport_w: f32) {
        let max_x = (total_cols_w - viewport_w).max(0.0);
        self.scroll_x = self.scroll_x.clamp(0.0, max_x);
    }

    pub fn ensure_item_visible(
        &mut self,
        item: usize,
        mode: ViewMode,
        cols: usize,
        viewport_h: f32,
    ) {
        let (top, bottom, content_h) = match mode {
            ViewMode::Details | ViewMode::Columns => {
                let top = item as f32 * ROW_H;
                (top, top + ROW_H, self.filtered.len() as f32 * ROW_H)
            }
            ViewMode::Grid => {
                let c = cols.max(1);
                let r = item / c;
                let total_rows = self.filtered.len().div_ceil(c);
                let top = GRID_PAD + r as f32 * GRID_CELL_H;
                (
                    top,
                    top + GRID_CELL_H,
                    total_rows as f32 * GRID_CELL_H + GRID_PAD * 2.0,
                )
            }
        };
        if top < self.scroll_y {
            self.scroll_y = top;
        } else if bottom > self.scroll_y + viewport_h {
            self.scroll_y = (bottom - viewport_h).max(0.0);
        }
        self.clamp_scroll_for(content_h, viewport_h);
    }

    pub fn selected_entries(&self) -> Vec<&FileEntry> {
        let mut out: Vec<&FileEntry> = self
            .filtered
            .iter()
            .filter_map(|&idx| {
                if self.selected.contains(&idx) {
                    self.entries.get(idx)
                } else {
                    None
                }
            })
            .collect();
        if out.is_empty() {
            if let Some(row) = self.focused_row {
                if let Some(&idx) = self.filtered.get(row) {
                    if let Some(e) = self.entries.get(idx) {
                        out.push(e);
                    }
                }
            }
        }
        out
    }

    pub fn focused_entry(&self) -> Option<&FileEntry> {
        let row = self.focused_row?;
        let &idx = self.filtered.get(row)?;
        self.entries.get(idx)
    }
}

pub fn tab_title_for(path: &Path) -> String {
    if let Some(name) = path.file_name() {
        let s = name.to_string_lossy();
        if !s.is_empty() {
            return s.into_owned();
        }
    }
    let s = path.display().to_string();
    s.trim_end_matches('\\').to_string()
}

pub struct AppState {
    pub hwnd: HWND,
    pub is_elevated: bool,
    pub dpi: f32,
    pub width: f32,
    pub height: f32,
    pub config: AppConfig,
    pub palette: ThemePalette,

    pub places: Vec<QuickPlace>,
    pub drives: Vec<DriveInfo>,
    pub tabs: Vec<Tab>,
    pub active_tab: usize,
    pub closed_tabs: Vec<PathBuf>,
    pub next_tab_id: u64,

    pub active_pane: PaneId,
    pub secondary_tab: Tab,

    pub fs_worker: FsWorker,
    pub search_worker: SearchWorker,
    pub size_worker: FolderSizeWorker,
    pub primary_watcher: Option<DirWatcher>,
    pub secondary_watcher: Option<DirWatcher>,

    pub preview_worker: PreviewWorker,
    pub preview_gen: u64,
    pub preview_data_gen: u64,
    pub preview_target_path: Option<PathBuf>,
    pub preview_data: Option<PreviewData>,
    pub preview_loading: bool,
    pub preview_scroll_y: f32,
    pub preview_pdf_page: usize,
    pub preview_pdf_total_h: f32,
    pub preview_zoom: f32,
    pub preview_pan_x: f32,
    pub preview_pan_y: f32,
    pub pdf_pages_ready: Vec<PdfPageBitmap>,
    pub pdf_pages_requested: HashSet<(u64, usize)>,
    pub pdf_clear_gpu_cache: bool,

    pub thumb_worker: ThumbWorker,
    pub thumb_requested: HashSet<PathBuf>,
    pub thumb_ready: Vec<ThumbResult>,
    pub drop_target: Option<DropTarget>,

    pub input_mode: InputMode,
    pub input_buf: String,
    pub cmd_palette: PaletteState,

    pub hover_row: Option<(PaneId, usize)>,
    pub hover_place: Option<usize>,
    pub hover_pinned: Option<usize>,
    pub hover_drive: Option<usize>,
    pub hover_tab: Option<usize>,
    pub hover_col_header: Option<(PaneId, usize)>,
    pub hover_col_divider: Option<(PaneId, usize)>,
    pub hover_pos: (f32, f32),

    pub drag_mode: DragMode,
    pub context_menu: Option<ContextMenu>,
    pub toast: Option<(String, Instant)>,
    pub toast_undoable: bool,
    pub input_edit: TextEditState,
    pub typeahead_buf: String,
    pub typeahead_at: Instant,

    pub preview_rotation_deg: i32,
    pub preview_fit_page: bool,
    pub preview_find_open: bool,
    pub preview_find_edit: TextEditState,
    pub preview_find_match_idx: usize,

    pub archive_worker: ArchiveWorker,

    pub ram_mb: f64,
    pub last_render_ms: f64,

    pub update_worker: Option<UpdateWorker>,
    pub update_available: Option<UpdateInfo>,
    pub update_installing: bool,

    pub tag_store: TagStore,
    pub hash_worker: HashWorker,
    pub dup_worker: DuplicateWorker,
    pub treemap_worker: TreemapWorker,
    pub tool_gen: u64,
    pub tool_modal: ToolModal,

    // v1.0 upgrades state
    pub hwnd_shared: Arc<AtomicIsize>,
    pub transfer_worker: TransferWorker,
    pub show_transfer_queue: bool,
    pub transfer_apply_all_conflict: bool,
    pub completed_transfer_ids: HashSet<u64>,

    pub git_worker: GitStatusWorker,
    pub git_status: GitDirStatus,

    pub rule_store: RuleStore,
    pub undo_stack: Vec<UndoOp>,
    pub redo_stack: Vec<UndoOp>,

    pub miller_parent_path: Option<PathBuf>,
    pub miller_parent_entries: Vec<FileEntry>,
    pub miller_child_path: Option<PathBuf>,
    pub miller_child_entries: Vec<FileEntry>,
}

impl AppState {
    pub fn new(initial_path: Option<PathBuf>) -> Self {
        let is_elevated = snappy_shell::is_process_elevated();
        let mut config = AppConfig::load();
        if config.columns.len() < 4 {
            config.columns = snappy_core::default_columns();
        }
        let palette = ThemePalette::from_mode(config.theme);
        let mut places = known_places();
        for wsl in snappy_network::discover_wsl_distros() {
            if !places.iter().any(|p| p.path == wsl.path) {
                places.push(wsl);
            }
        }
        for bm in &config.network_bookmarks {
            let p = PathBuf::from(&bm.path);
            if !places.iter().any(|ex| ex.path == p) {
                places.push(QuickPlace {
                    name: bm.name.clone(),
                    path: p,
                    icon: QuickIcon::Folder,
                });
            }
        }
        let drives = enumerate_drives();

        let fallback_path = places
            .first()
            .map(|p| p.path.clone())
            .or_else(|| drives.first().map(|d| d.root.clone()))
            .unwrap_or_else(|| PathBuf::from(r"C:\"));

        // Restore saved session tabs (or open explicit CLI path).
        let mut tabs = Vec::new();
        let mut next_tab_id = 1u64;
        if let Some(cli) = initial_path.filter(|p| p.exists()) {
            tabs.push(Tab::new(next_tab_id, cli));
            next_tab_id += 1;
        } else {
            for p in &config.session_tabs {
                if p.exists() {
                    tabs.push(Tab::new(next_tab_id, p.clone()));
                    next_tab_id += 1;
                }
            }
            if tabs.is_empty() {
                tabs.push(Tab::new(next_tab_id, fallback_path.clone()));
                next_tab_id += 1;
            }
        }

        let active_tab = config.session_active_tab.min(tabs.len() - 1);

        let sec_path = config
            .secondary_path
            .clone()
            .filter(|p| p.exists())
            .or_else(|| places.get(2).map(|p| p.path.clone()))
            .unwrap_or_else(|| fallback_path.clone());
        let secondary_tab = Tab::new(SECONDARY_TAB_ID, sec_path);

        Self {
            hwnd: HWND::default(),
            is_elevated,
            dpi: 96.0,
            width: config.window_width as f32,
            height: config.window_height as f32,
            config,
            palette,
            places,
            drives,
            tabs,
            active_tab,
            closed_tabs: Vec::new(),
            next_tab_id,
            active_pane: PaneId::Primary,
            secondary_tab,
            fs_worker: FsWorker::spawn(),
            search_worker: SearchWorker::spawn(),
            size_worker: FolderSizeWorker::spawn(),
            primary_watcher: None,
            secondary_watcher: None,
            preview_worker: PreviewWorker::spawn(),
            preview_gen: 0,
            preview_data_gen: 0,
            preview_target_path: None,
            preview_data: None,
            preview_loading: false,
            preview_scroll_y: 0.0,
            preview_pdf_page: 0,
            preview_pdf_total_h: 0.0,
            preview_zoom: 1.0,
            preview_pan_x: 0.0,
            preview_pan_y: 0.0,
            pdf_pages_ready: Vec::new(),
            pdf_pages_requested: HashSet::new(),
            pdf_clear_gpu_cache: false,
            thumb_worker: ThumbWorker::spawn(),
            thumb_requested: HashSet::new(),
            thumb_ready: Vec::new(),
            drop_target: None,
            input_mode: InputMode::None,
            input_buf: String::new(),
            cmd_palette: PaletteState::default(),
            hover_row: None,
            hover_place: None,
            hover_pinned: None,
            hover_drive: None,
            hover_tab: None,
            hover_col_header: None,
            hover_col_divider: None,
            hover_pos: (-1.0, -1.0),
            drag_mode: DragMode::None,
            context_menu: None,
            toast: None,
            toast_undoable: false,
            input_edit: TextEditState::new(),
            typeahead_buf: String::new(),
            typeahead_at: Instant::now(),

            preview_rotation_deg: 0,
            preview_fit_page: false,
            preview_find_open: false,
            preview_find_edit: TextEditState::new(),
            preview_find_match_idx: 0,

            archive_worker: ArchiveWorker::spawn(),
            ram_mb: snappy_shell::current_process_ram_mb(),
            last_render_ms: 0.0,
            update_worker: None,
            update_available: None,
            update_installing: false,
            tag_store: TagStore::load(),
            hash_worker: HashWorker::spawn(),
            dup_worker: DuplicateWorker::spawn(),
            treemap_worker: TreemapWorker::spawn(),
            tool_gen: 0,
            tool_modal: ToolModal::None,

            hwnd_shared: Arc::new(AtomicIsize::new(0)),
            transfer_worker: TransferWorker::spawn(|| {}),
            show_transfer_queue: false,
            transfer_apply_all_conflict: false,
            completed_transfer_ids: HashSet::new(),

            git_worker: GitStatusWorker::spawn(),
            git_status: GitDirStatus::default(),

            rule_store: RuleStore::load(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),

            miller_parent_path: None,
            miller_parent_entries: Vec::new(),
            miller_child_path: None,
            miller_child_entries: Vec::new(),
        }
    }

    pub fn init_transfer_worker(&mut self, hwnd: HWND) {
        self.hwnd_shared.store(hwnd.0 as isize, Ordering::Relaxed);
        let hwnd_ref = Arc::clone(&self.hwnd_shared);
        self.transfer_worker = TransferWorker::spawn(move || {
            let raw = hwnd_ref.load(Ordering::Relaxed);
            if raw != 0 {
                unsafe {
                    let _ = PostMessageW(
                        HWND(raw as *mut _),
                        WM_APP_TRANSFER_EVENT,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        });
    }

    pub fn enqueue_transfer(
        &mut self,
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
        kind: TransferKind,
    ) {
        if sources.is_empty() {
            return;
        }
        if snappy_archive::parse_virtual_path(&dest_dir).is_some() {
            self.show_toast("Direct copy into archives isn't supported yet — extract first.");
            return;
        }
        let verify = self.config.verify_transfers_blake3;
        self.transfer_worker
            .enqueue(sources, dest_dir, kind, verify);
        self.show_transfer_queue = true;
    }

    pub fn drain_transfer_events(&mut self) -> bool {
        let snaps = self.transfer_worker.snapshots();
        let mut newly_done = false;
        for j in snaps {
            if matches!(
                j.status,
                TransferStatus::Completed | TransferStatus::Failed | TransferStatus::Cancelled
            ) && self.completed_transfer_ids.insert(j.id)
            {
                newly_done = true;
                if j.status == TransferStatus::Completed && !j.moved_pairs.is_empty() {
                    self.push_undo(UndoOp::Move {
                        pairs: j.moved_pairs.clone(),
                    });
                }
                if j.status == TransferStatus::Completed {
                    let v = if j.verified_ok == Some(true) {
                        " (BLAKE3 verified ✓)"
                    } else {
                        ""
                    };
                    if !j.moved_pairs.is_empty() {
                        self.show_undo_toast(format!("Moved {} file(s){v}", j.files_done));
                    } else {
                        self.show_toast(format!("Transfer complete: {} file(s){v}", j.files_done));
                    }
                } else if j.status == TransferStatus::Failed {
                    self.show_toast(
                        j.error
                            .unwrap_or_else(|| "Transfer finished with errors.".to_string()),
                    );
                }
            }
        }
        if newly_done {
            self.trigger_load_visible();
        }
        true
    }

    pub fn push_undo(&mut self, op: UndoOp) {
        self.undo_stack.push(op);
        if self.undo_stack.len() > 50 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    pub fn perform_undo(&mut self) {
        let Some(op) = self.undo_stack.pop() else {
            self.show_toast("Nothing to undo.");
            return;
        };
        let msg = match &op {
            UndoOp::Rename { from, to } => match std::fs::rename(to, from) {
                Ok(()) => "Undid rename",
                Err(e) => {
                    self.show_toast(format!("Undo rename failed: {e}"));
                    return;
                }
            },
            UndoOp::BatchRename { pairs } => match snappy_tools::undo_batch_rename(pairs) {
                Ok(_) => "Undid batch rename",
                Err(e) => {
                    self.show_toast(format!("Undo batch rename failed: {e}"));
                    return;
                }
            },
            UndoOp::CreateFolder { path } => match std::fs::remove_dir(path) {
                Ok(()) => "Undid new folder",
                Err(e) => {
                    self.show_toast(format!("Undo folder failed (not empty?): {e}"));
                    return;
                }
            },
            UndoOp::CreateFile { path } => match std::fs::remove_file(path) {
                Ok(()) => "Undid new file",
                Err(e) => {
                    self.show_toast(format!("Undo file failed: {e}"));
                    return;
                }
            },
            UndoOp::Move { pairs } => {
                let mut ok_count = 0usize;
                for (orig, moved) in pairs {
                    if let Some(p) = orig.parent() {
                        let _ = std::fs::create_dir_all(p);
                    }
                    if std::fs::rename(moved, orig).is_ok() {
                        ok_count += 1;
                    }
                }
                if ok_count == 0 {
                    self.show_toast("Undo move failed.");
                    return;
                }
                "Undid move"
            }
        };
        self.redo_stack.push(op);
        self.trigger_load_visible();
        self.show_toast(msg);
    }

    pub fn perform_redo(&mut self) {
        let Some(op) = self.redo_stack.pop() else {
            self.show_toast("Nothing to redo.");
            return;
        };
        let msg = match &op {
            UndoOp::Rename { from, to } => match std::fs::rename(from, to) {
                Ok(()) => "Redid rename",
                Err(e) => {
                    self.show_toast(format!("Redo rename failed: {e}"));
                    return;
                }
            },
            UndoOp::BatchRename { pairs } => {
                let mut ok = 0usize;
                for (from, to) in pairs {
                    if std::fs::rename(from, to).is_ok() {
                        ok += 1;
                    }
                }
                if ok == 0 {
                    self.show_toast("Redo batch rename failed.");
                    return;
                }
                "Redid batch rename"
            }
            UndoOp::CreateFolder { path } => match std::fs::create_dir_all(path) {
                Ok(()) => "Redid new folder",
                Err(e) => {
                    self.show_toast(format!("Redo folder failed: {e}"));
                    return;
                }
            },
            UndoOp::CreateFile { path } => match std::fs::File::create(path) {
                Ok(_) => "Redid new file",
                Err(e) => {
                    self.show_toast(format!("Redo file failed: {e}"));
                    return;
                }
            },
            UndoOp::Move { pairs } => {
                let mut ok = 0usize;
                for (orig, moved) in pairs {
                    if let Some(p) = moved.parent() {
                        let _ = std::fs::create_dir_all(p);
                    }
                    if std::fs::rename(orig, moved).is_ok() {
                        ok += 1;
                    }
                }
                if ok == 0 {
                    self.show_toast("Redo move failed.");
                    return;
                }
                "Redid move"
            }
        };
        self.undo_stack.push(op);
        self.trigger_load_visible();
        self.show_toast(msg);
    }

    pub fn request_git_status_if_enabled(&mut self) {
        if !self.config.dev_mode {
            return;
        }
        let dir = self.active().path.clone();
        if snappy_archive::parse_virtual_path(&dir).is_some() {
            self.git_status = GitDirStatus::default();
            return;
        }
        let hwnd_raw = self.hwnd.0 as isize;
        self.git_worker.request(dir, move || {
            if hwnd_raw != 0 {
                unsafe {
                    let _ = PostMessageW(
                        HWND(hwnd_raw as *mut _),
                        WM_APP_GIT_DONE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        });
    }

    pub fn drain_git_events(&mut self) -> bool {
        let mut updated = false;
        while let Some(st) = self.git_worker.try_recv() {
            self.git_status = st;
            updated = true;
        }
        updated
    }

    pub fn refresh_miller_columns(&mut self) {
        if self.config.view_mode != ViewMode::Columns {
            return;
        }
        let cur = self.active().path.clone();
        let parent = snappy_archive::virtual_parent_path(&cur)
            .or_else(|| cur.parent().map(Path::to_path_buf));
        if self.miller_parent_path != parent {
            self.miller_parent_path = parent.clone();
            self.miller_parent_entries = parent
                .and_then(|p| snappy_fs::list_directory(&p, self.config.show_hidden).ok())
                .map(|mut v| {
                    sort_entries(&mut v, SortColumn::Name, SortDirection::Ascending);
                    v.truncate(500);
                    v
                })
                .unwrap_or_default();
        }
        let child = self
            .active()
            .focused_entry()
            .filter(|e| e.is_dir || snappy_archive::is_supported_archive_file(&e.path))
            .map(|e| {
                if e.is_dir {
                    e.path.clone()
                } else {
                    snappy_archive::make_virtual_path(&e.path, "")
                }
            });
        if self.miller_child_path != child {
            self.miller_child_path = child.clone();
            self.miller_child_entries = child
                .and_then(|p| snappy_fs::list_directory(&p, self.config.show_hidden).ok())
                .map(|mut v| {
                    sort_entries(&mut v, SortColumn::Name, SortDirection::Ascending);
                    v.truncate(500);
                    v
                })
                .unwrap_or_default();
        }
    }

    pub fn open_folder_rules_modal(&mut self) {
        let rep = evaluate_rules(&self.rule_store, &mut self.tag_store, true);
        self.tool_modal = ToolModal::FolderRules {
            report: Some(rep),
            scroll_y: 0.0,
        };
    }

    pub fn remember_current_folder_format(&mut self) {
        let tab = self.active();
        let dir = tab.path.clone();
        let fmt = FolderFormat {
            view_mode: self.config.view_mode,
            sort_column: tab.sort_col,
            sort_ascending: tab.sort_dir == SortDirection::Ascending,
        };
        self.config.set_folder_format(&dir, fmt);
        self.show_toast("Remembered view & sort for this folder");
    }

    pub fn reset_current_folder_format(&mut self) {
        let dir = self.active().path.clone();
        self.config.clear_folder_format(&dir);
        self.show_toast("Reset folder format to default");
    }

    pub fn extract_selected_archive(&mut self, into_subfolder: bool) {
        let cur_dir = self.active().path.clone();
        let Some(entry) = self.active().focused_entry().cloned() else {
            self.show_toast("Select an archive to extract.");
            return;
        };
        let (archive_path, inner_prefix, dest_dir) =
            if let Some((arch, inner)) = snappy_archive::parse_virtual_path(&entry.path) {
                let parent = arch
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .to_path_buf();
                let dest = if into_subfolder {
                    let stem = arch
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "Extracted".to_string());
                    parent.join(stem)
                } else {
                    parent
                };
                (
                    arch,
                    if inner.is_empty() { None } else { Some(inner) },
                    dest,
                )
            } else if snappy_archive::is_supported_archive_file(&entry.path) {
                let dest = if into_subfolder {
                    let stem = entry
                        .path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "Extracted".to_string());
                    cur_dir.join(stem.trim_end_matches(".tar"))
                } else {
                    cur_dir.clone()
                };
                (entry.path.clone(), None, dest)
            } else {
                self.show_toast("Selected file is not a supported archive (.zip/.tar/.tar.gz).");
                return;
            };

        let hwnd_raw = self.hwnd.0 as isize;
        self.show_toast("Extracting archive in background…");
        self.archive_worker.submit(ArchiveJob::Extract {
            archive: archive_path,
            dest_dir,
            inner_prefix,
            notify: Box::new(move || {
                if hwnd_raw != 0 {
                    unsafe {
                        let _ = PostMessageW(
                            HWND(hwnd_raw as *mut _),
                            WM_APP_ARCHIVE_DONE,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            }),
        });
    }

    pub fn compress_selected_to_zip(&mut self) {
        let dir = self.active().path.clone();
        if snappy_archive::parse_virtual_path(&dir).is_some() {
            self.show_toast("Cannot compress directly inside an archive.");
            return;
        }
        let sources: Vec<PathBuf> = self
            .active()
            .selected_entries()
            .into_iter()
            .map(|e| e.path.clone())
            .collect();
        if sources.is_empty() {
            self.show_toast("Select one or more items to compress.");
            return;
        }
        let base_stem = if sources.len() == 1 {
            sources[0]
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Archive".to_string())
        } else {
            "Archive".to_string()
        };
        let mut dest_zip = dir.join(format!("{base_stem}.zip"));
        let mut i = 1usize;
        while dest_zip.exists() {
            dest_zip = dir.join(format!("{base_stem} ({i}).zip"));
            i += 1;
        }
        let hwnd_raw = self.hwnd.0 as isize;
        self.show_toast("Compressing to ZIP in background…");
        self.archive_worker.submit(ArchiveJob::CompressZip {
            sources,
            dest_zip,
            notify: Box::new(move || {
                if hwnd_raw != 0 {
                    unsafe {
                        let _ = PostMessageW(
                            HWND(hwnd_raw as *mut _),
                            WM_APP_ARCHIVE_DONE,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            }),
        });
    }

    pub fn run_media_action(&mut self, fmt: snappy_tools::ImageTargetFormat, max_dim: Option<u32>) {
        let imgs: Vec<PathBuf> = self
            .active()
            .selected_entries()
            .into_iter()
            .filter(|e| !e.is_dir && snappy_tools::is_convertible_image(&e.path))
            .map(|e| e.path.clone())
            .collect();
        if imgs.is_empty() {
            self.show_toast("Select one or more image files first.");
            return;
        }
        match snappy_tools::convert_images(&imgs, fmt, max_dim) {
            Ok(out) => {
                self.show_toast(format!("Saved {} processed image(s)", out.len()));
                self.trigger_load_visible();
            }
            Err(e) => self.show_toast(e),
        }
    }

    pub fn close_tool_modal(&mut self) {
        self.dup_worker.cancel();
        self.treemap_worker.cancel();
        self.tool_modal = ToolModal::None;
    }

    pub fn open_batch_rename(&mut self) {
        let paths: Vec<PathBuf> = self
            .active()
            .selected_entries()
            .into_iter()
            .map(|e| e.path.clone())
            .collect();
        let target_paths = if !paths.is_empty() {
            paths
        } else {
            self.active()
                .filtered
                .iter()
                .take(200)
                .filter_map(|&idx| self.active().entries.get(idx).map(|e| e.path.clone()))
                .collect()
        };
        if target_paths.is_empty() {
            self.show_toast("No files to batch rename.");
            return;
        }
        let rule = RenameRule::default();
        let previews = preview_batch_rename(&target_paths, &rule);
        self.tool_modal = ToolModal::BatchRename {
            paths: target_paths,
            rule,
            active_field: BatchRenameField::Find,
            previews,
            scroll_y: 0.0,
            last_undo: Vec::new(),
        };
    }

    pub fn refresh_batch_rename_preview(&mut self) {
        if let ToolModal::BatchRename {
            paths,
            rule,
            previews,
            ..
        } = &mut self.tool_modal
        {
            *previews = preview_batch_rename(paths, rule);
        }
    }

    pub fn open_hash_tool(&mut self) {
        let Some(entry) = self.active().focused_entry() else {
            self.show_toast("Select a file to compute checksums.");
            return;
        };
        if entry.is_dir {
            self.show_toast("Select a file (not a folder) to compute checksums.");
            return;
        }
        let path = entry.path.clone();
        self.tool_gen = self.tool_gen.wrapping_add(1);
        let gen = self.tool_gen;
        let hwnd_val = self.hwnd.0 as isize;
        self.tool_modal = ToolModal::Hashes {
            loading: true,
            path: path.clone(),
            result: None,
            compare_buf: String::new(),
            compare_focused: false,
        };
        self.hash_worker
            .request(gen, path, hwnd_val, WM_APP_TOOL_DONE);
    }

    pub fn open_treemap(&mut self, root: PathBuf) {
        self.tool_gen = self.tool_gen.wrapping_add(1);
        let gen = self.tool_gen;
        let hwnd_val = self.hwnd.0 as isize;
        let show_hidden = self.config.show_hidden;
        self.tool_modal = ToolModal::Treemap {
            loading: true,
            root: root.clone(),
            data: None,
            hovered: None,
        };
        self.treemap_worker
            .request(gen, root, show_hidden, hwnd_val, WM_APP_TOOL_DONE);
    }

    pub fn open_duplicates(&mut self, root: PathBuf) {
        self.tool_gen = self.tool_gen.wrapping_add(1);
        let gen = self.tool_gen;
        let hwnd_val = self.hwnd.0 as isize;
        let show_hidden = self.config.show_hidden;
        self.tool_modal = ToolModal::Duplicates {
            loading: true,
            root: root.clone(),
            report: None,
            scroll_y: 0.0,
            marked: HashSet::new(),
        };
        self.dup_worker
            .request(gen, root, show_hidden, hwnd_val, WM_APP_TOOL_DONE);
    }

    pub fn open_folder_diff(&mut self) {
        let left = self.tabs[self.active_tab].path.clone();
        let right = self.secondary_tab.path.clone();
        let report = compare_folders(&left, &right, self.config.show_hidden);
        self.tool_modal = ToolModal::FolderDiff {
            loading: false,
            left,
            right,
            report: Some(report),
            scroll_y: 0.0,
        };
    }

    pub fn set_selected_tag_color(&mut self, color: TagColor) {
        let paths: Vec<PathBuf> = self
            .active()
            .selected_entries()
            .into_iter()
            .map(|e| e.path.clone())
            .collect();
        if paths.is_empty() {
            self.show_toast("Select one or more items to label.");
            return;
        }
        for p in &paths {
            self.tag_store.set(p, color);
        }
        self.tag_store.save();
        if color == TagColor::None {
            self.show_toast(format!("Cleared label on {} item(s)", paths.len()));
        } else {
            self.show_toast(format!("Labeled {} item(s) {}", paths.len(), color.label()));
        }
    }

    pub fn drain_tool_events(&mut self) -> bool {
        let mut updated = false;
        while let Some((gen, res)) = self.hash_worker.try_recv() {
            if gen == self.tool_gen {
                if let ToolModal::Hashes {
                    loading, result, ..
                } = &mut self.tool_modal
                {
                    *loading = false;
                    *result = Some(res);
                    updated = true;
                }
            }
        }
        while let Some((gen, report)) = self.dup_worker.try_recv() {
            if gen == self.tool_gen {
                if let ToolModal::Duplicates {
                    loading,
                    report: slot,
                    marked,
                    ..
                } = &mut self.tool_modal
                {
                    *loading = false;
                    marked.clear();
                    *slot = Some(report);
                    updated = true;
                }
            }
        }
        while let Some((gen, data)) = self.treemap_worker.try_recv() {
            if gen == self.tool_gen {
                if let ToolModal::Treemap {
                    loading,
                    data: slot,
                    hovered,
                    ..
                } = &mut self.tool_modal
                {
                    *loading = false;
                    *hovered = None;
                    *slot = Some(data);
                    updated = true;
                }
            }
        }
        updated
    }

    pub fn init_updater(&mut self, hwnd: HWND) {
        let worker = UpdateWorker::spawn(hwnd, WM_APP_UPDATE_EVENT);
        if self.config.auto_check_updates {
            worker.check(false);
        }
        self.update_worker = Some(worker);
    }

    pub fn check_for_updates_manual(&mut self) {
        self.show_toast("Checking GitHub Releases for updates…");
        if let Some(w) = &self.update_worker {
            w.check(true);
        }
    }

    pub fn start_update_install(&mut self) {
        if self.update_installing {
            return;
        }
        let Some(info) = self.update_available.clone() else {
            self.check_for_updates_manual();
            return;
        };
        self.update_installing = true;
        self.show_toast(format!("Downloading SnappyExplorer {}…", info.tag));
        if let Some(w) = &self.update_worker {
            w.install(info);
        }
    }

    /// Returns `true` if the installer was launched and the window should close cleanly.
    pub fn drain_update_events(&mut self) -> (bool, bool) {
        let mut updated = false;
        let mut should_exit = false;
        let mut events = Vec::new();
        if let Some(w) = &self.update_worker {
            while let Some(ev) = w.try_recv() {
                events.push(ev);
            }
        }
        for ev in events {
            updated = true;
            match ev {
                UpdateEvent::Available(info) => {
                    self.update_installing = false;
                    self.show_toast(format!(
                        "Update {} available — click the status bar pill to install",
                        info.tag
                    ));
                    self.update_available = Some(info);
                }
                UpdateEvent::UpToDate { manual } => {
                    if manual {
                        self.show_toast(format!(
                            "You're on the latest version (v{})",
                            snappy_shell::APP_VERSION
                        ));
                    }
                }
                UpdateEvent::InstallLaunched => {
                    self.update_installing = false;
                    should_exit = true;
                }
                UpdateEvent::OpenedReleasePage => {
                    self.update_installing = false;
                    self.show_toast("Opened GitHub Releases in your browser");
                }
                UpdateEvent::Error { manual, message } => {
                    self.update_installing = false;
                    if manual {
                        self.show_toast(format!("Update check failed: {message}"));
                    }
                }
            }
        }
        (updated, should_exit)
    }

    pub fn init_watchers(&mut self, hwnd: HWND) {
        self.primary_watcher = Some(DirWatcher::spawn(hwnd, WM_APP_WATCH_PRIMARY));
        self.secondary_watcher = Some(DirWatcher::spawn(hwnd, WM_APP_WATCH_SECONDARY));
        self.sync_watchers();
    }

    pub fn sync_watchers(&self) {
        if let Some(w) = &self.primary_watcher {
            let p = &self.tabs[self.active_tab].path;
            if snappy_archive::parse_virtual_path(p).is_none() {
                w.watch(p.clone());
            }
        }
        if self.config.dual_pane {
            if let Some(w) = &self.secondary_watcher {
                let p = &self.secondary_tab.path;
                if snappy_archive::parse_virtual_path(p).is_none() {
                    w.watch(p.clone());
                }
            }
        }
    }

    pub fn save_session(&mut self) {
        self.config.session_tabs = self.tabs.iter().map(|t| t.path.clone()).collect();
        self.config.session_active_tab = self.active_tab;
        self.config.secondary_path = Some(self.secondary_tab.path.clone());
        self.config.save();
    }

    pub fn pane(&self, id: PaneId) -> &Tab {
        match id {
            PaneId::Primary => &self.tabs[self.active_tab],
            PaneId::Secondary => &self.secondary_tab,
        }
    }

    pub fn pane_mut(&mut self, id: PaneId) -> &mut Tab {
        match id {
            PaneId::Primary => &mut self.tabs[self.active_tab],
            PaneId::Secondary => &mut self.secondary_tab,
        }
    }

    pub fn active(&self) -> &Tab {
        self.pane(self.active_pane)
    }

    pub fn active_mut(&mut self) -> &mut Tab {
        self.pane_mut(self.active_pane)
    }

    pub fn opposite_pane_id(&self) -> PaneId {
        match self.active_pane {
            PaneId::Primary => PaneId::Secondary,
            PaneId::Secondary => PaneId::Primary,
        }
    }

    pub fn compute_layout(&self) -> UiLayout {
        let crumbs = split_breadcrumbs(&self.active().path);
        let labels: Vec<String> = crumbs.into_iter().map(|(l, _)| l).collect();
        UiLayout::compute(
            self.width,
            self.height,
            self.tabs.len(),
            &labels,
            self.places.len(),
            self.config.pinned_paths.len(),
            self.drives.len(),
            self.config.show_sidebar,
            self.config.sidebar_width,
            self.config.dual_pane,
            self.config.dual_split_ratio,
            self.tabs[self.active_tab].index_mode.is_some(),
            self.secondary_tab.index_mode.is_some(),
            self.config.view_mode,
            self.config.show_preview_panel,
            self.config.preview_width,
            &self.config.columns,
            self.tabs[self.active_tab].scroll_x,
            self.secondary_tab.scroll_x,
        )
    }

    pub fn set_view_mode(&mut self, mode: ViewMode) {
        if self.config.view_mode != mode {
            self.config.view_mode = mode;
            self.pane_mut(PaneId::Primary).scroll_y = 0.0;
            self.pane_mut(PaneId::Secondary).scroll_y = 0.0;
            if mode == ViewMode::Columns {
                self.miller_parent_path = None;
                self.miller_child_path = None;
                self.refresh_miller_columns();
            }
            self.config.save();
        }
    }

    pub fn toggle_view_mode(&mut self) {
        let next = match self.config.view_mode {
            ViewMode::Details => ViewMode::Grid,
            ViewMode::Grid => ViewMode::Columns,
            ViewMode::Columns => ViewMode::Details,
        };
        self.set_view_mode(next);
    }

    pub fn request_thumbnail_if_needed(&mut self, path: &Path, ext: &str) {
        if !is_thumb_image_ext(ext) || self.thumb_requested.contains(path) {
            return;
        }
        if self.thumb_requested.len() > 2000 {
            self.thumb_requested.clear();
        }
        let pb = path.to_path_buf();
        self.thumb_requested.insert(pb.clone());
        let hwnd_raw = self.hwnd.0 as isize;
        self.thumb_worker.request(ThumbRequest {
            path: pb,
            notify: if hwnd_raw != 0 {
                Some(Box::new(move || unsafe {
                    let _ = PostMessageW(
                        HWND(hwnd_raw as *mut _),
                        WM_APP_THUMB_DONE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }))
            } else {
                None
            },
        });
    }

    pub fn drain_thumb_results(&mut self) -> bool {
        let mut got = false;
        while let Some(res) = self.thumb_worker.try_recv() {
            self.thumb_ready.push(res);
            got = true;
        }
        got
    }

    pub fn resolve_drop_target(&self, layout: &UiLayout, x: f32, y: f32) -> Option<DropTarget> {
        for (i, r) in layout.place_rects.iter().enumerate() {
            if r.contains(x, y) {
                let p = &self.places[i];
                return Some(DropTarget::SidebarPlace {
                    index: i,
                    path: p.path.clone(),
                    label: p.name.clone(),
                });
            }
        }
        for (i, r) in layout.pinned_rects.iter().enumerate() {
            if r.contains(x, y) {
                if let Some(p) = self.config.pinned_paths.get(i) {
                    let label = p
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| p.display().to_string());
                    return Some(DropTarget::SidebarPinned {
                        index: i,
                        path: p.clone(),
                        label,
                    });
                }
            }
        }
        for (i, r) in layout.drive_rects.iter().enumerate() {
            if r.contains(x, y) {
                let d = &self.drives[i];
                return Some(DropTarget::SidebarDrive {
                    index: i,
                    path: d.root.clone(),
                    label: format!("{} ({})", d.label, d.letter),
                });
            }
        }
        for t in &layout.tabs {
            if t.rect.contains(x, y) {
                let tab = &self.tabs[t.index];
                return Some(DropTarget::Tab {
                    index: t.index,
                    path: tab.path.clone(),
                    label: tab.title.clone(),
                });
            }
        }

        let check_panes: [(PaneId, Option<&crate::layout::PaneLayout>); 2] = [
            (PaneId::Primary, Some(&layout.primary_pane)),
            (PaneId::Secondary, layout.secondary_pane.as_ref()),
        ];
        for (pid, maybe_pl) in check_panes {
            let Some(pl) = maybe_pl else { continue };
            if !pl.area.contains(x, y) {
                continue;
            }
            let tab = self.pane(pid);
            if let Some(hit) = pl.item_hit_test(
                self.config.view_mode,
                x,
                y,
                tab.scroll_y,
                tab.filtered.len(),
            ) {
                let entry = &tab.entries[tab.filtered[hit]];
                if entry.is_dir {
                    return Some(DropTarget::FolderItem {
                        pane: pid,
                        row: hit,
                        path: entry.path.clone(),
                        label: entry.name.clone(),
                    });
                }
            }
            return Some(DropTarget::PaneRoot {
                pane: pid,
                path: tab.path.clone(),
                label: tab.title.clone(),
            });
        }
        None
    }

    pub fn reorder_column(&mut self, from_idx: usize, drop_slot: usize) {
        let len = self.config.columns.len();
        if from_idx >= len || drop_slot > len {
            return;
        }
        let target = if drop_slot > from_idx {
            drop_slot - 1
        } else {
            drop_slot
        };
        if target == from_idx || target >= len {
            return;
        }
        let col = self.config.columns.remove(from_idx);
        self.config.columns.insert(target, col);
        self.config.save();
    }

    pub fn autofit_column(&mut self, col_idx: usize, pane: PaneId) {
        let Some(cfg) = self.config.columns.get(col_idx) else {
            return;
        };
        let kind = cfg.kind;
        let tab = self.pane(pane);
        let mut max_chars = match kind {
            SortColumn::Name => 12usize,
            SortColumn::Modified => 16usize,
            SortColumn::Type => 10usize,
            SortColumn::Size => 8usize,
        };
        for &entry_idx in tab.filtered.iter().take(500) {
            if let Some(e) = tab.entries.get(entry_idx) {
                let len = match kind {
                    SortColumn::Name => e.name.chars().count(),
                    SortColumn::Modified => e.modified_str.chars().count(),
                    SortColumn::Type => e.type_label.chars().count(),
                    SortColumn::Size => {
                        if e.is_dir {
                            0
                        } else {
                            snappy_core::format_bytes(e.size).chars().count()
                        }
                    }
                };
                max_chars = max_chars.max(len);
            }
        }
        let extra = match kind {
            SortColumn::Name => 56.0,
            _ => 28.0,
        };
        let ideal = (max_chars as f32 * 7.4 + extra).clamp(crate::layout::MIN_COL_W, 640.0);
        if let Some(c) = self.config.columns.get_mut(col_idx) {
            c.width = ideal;
            self.config.save();
        }
    }

    pub fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
        self.toast_undoable = false;
    }

    pub fn show_undo_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
        self.toast_undoable = true;
    }

    pub fn expire_toast(&mut self) -> bool {
        if let Some((_, at)) = &self.toast {
            let dur = if self.toast_undoable {
                Duration::from_secs(5)
            } else {
                Duration::from_secs(3)
            };
            if at.elapsed() >= dur {
                self.toast = None;
                self.toast_undoable = false;
                return true;
            }
        }
        false
    }

    pub fn drain_archive_events(&mut self) -> bool {
        let mut updated = false;
        while let Some(ev) = self.archive_worker.try_recv() {
            self.show_toast(ev.summary);
            if ev.ok {
                self.trigger_load_visible();
            }
            updated = true;
        }
        updated
    }

    pub fn rotate_preview_90(&mut self) {
        self.preview_rotation_deg = (self.preview_rotation_deg + 90) % 360;
    }

    pub fn toggle_preview_fit(&mut self) {
        self.preview_fit_page = !self.preview_fit_page;
        self.preview_pan_x = 0.0;
        self.preview_pan_y = 0.0;
        self.show_toast(if self.preview_fit_page {
            "Preview: Fit to Page"
        } else {
            "Preview: Fit to Width"
        });
    }

    pub fn typeahead_jump(&mut self, ch: char, layout: &UiLayout) {
        if self.typeahead_at.elapsed() > Duration::from_millis(1100) {
            self.typeahead_buf.clear();
        }
        self.typeahead_at = Instant::now();
        self.typeahead_buf.push(ch.to_ascii_lowercase());

        let q = self.typeahead_buf.clone();
        let mode = self.config.view_mode;
        let pl = match self.active_pane {
            PaneId::Primary => &layout.primary_pane,
            PaneId::Secondary => layout
                .secondary_pane
                .as_ref()
                .unwrap_or(&layout.primary_pane),
        };
        let cols = if mode == ViewMode::Grid {
            pl.grid_cols()
        } else {
            1
        };
        let vp_h = pl.viewport.h;

        let tab = self.active_mut();
        let found = tab
            .filtered
            .iter()
            .position(|&idx| {
                tab.entries
                    .get(idx)
                    .is_some_and(|e| e.name_lower.starts_with(&q))
            })
            .or_else(|| {
                tab.filtered.iter().position(|&idx| {
                    tab.entries
                        .get(idx)
                        .is_some_and(|e| e.name_lower.contains(&q))
                })
            });
        if let Some(row) = found {
            tab.focused_row = Some(row);
            tab.anchor_row = Some(row);
            tab.selected.clear();
            if let Some(&idx) = tab.filtered.get(row) {
                tab.selected.insert(idx);
            }
            tab.ensure_item_visible(row, mode, cols, vp_h);
            self.request_preview_for_focused();
        }
    }

    pub fn open_tab_context_menu(&mut self, tab_idx: usize, x: f32, y: f32) {
        let mut items = vec![ContextMenuItem {
            label: "Duplicate Tab",
            shortcut: "",
            action: ContextAction::DuplicateTab(tab_idx),
            danger: false,
            separator_before: false,
        }];
        if self.tabs.len() > 1 {
            items.push(ContextMenuItem {
                label: "Close Tab",
                shortcut: "Ctrl+W",
                action: ContextAction::CloseTab(tab_idx),
                danger: false,
                separator_before: false,
            });
            items.push(ContextMenuItem {
                label: "Close Other Tabs",
                shortcut: "",
                action: ContextAction::CloseOtherTabs(tab_idx),
                danger: false,
                separator_before: false,
            });
        }
        let width = 188.0;
        let mut menu = ContextMenu {
            x,
            y,
            width,
            items,
            hovered: None,
        };
        if menu.x + width > self.width - 8.0 {
            menu.x = (self.width - width - 8.0).max(8.0);
        }
        self.context_menu = Some(menu);
    }

    pub fn open_pinned_context_menu(&mut self, pinned_idx: usize, x: f32, y: f32) {
        let items = vec![ContextMenuItem {
            label: "Unpin from Sidebar",
            shortcut: "",
            action: ContextAction::UnpinFromSidebar(pinned_idx),
            danger: true,
            separator_before: false,
        }];
        self.context_menu = Some(ContextMenu {
            x,
            y,
            width: 196.0,
            items,
            hovered: None,
        });
    }

    pub fn trigger_load_pane(&mut self, pane: PaneId) {
        let show_hidden = self.config.show_hidden;
        let hwnd_val = self.hwnd.0 as isize;
        let tab = self.pane_mut(pane);
        tab.generation = tab.generation.wrapping_add(1);
        tab.loading = true;
        tab.error = None;
        tab.index_mode = None;
        tab.search_query.clear();
        tab.folder_sizes.clear();
        tab.max_item_size = 0;
        let req = DirLoadRequest {
            tab_id: tab.id,
            generation: tab.generation,
            path: tab.path.clone(),
            show_hidden,
            notify_hwnd: hwnd_val,
            notify_msg: WM_APP_FS_DONE,
        };
        self.fs_worker.request(req);
    }

    pub fn start_recursive_search(&mut self, query: String) {
        let trimmed = query.trim().to_string();
        if trimmed.is_empty() {
            self.exit_index_mode();
            return;
        }
        let pane = self.active_pane;
        let show_hidden = self.config.show_hidden;
        let hwnd_val = self.hwnd.0 as isize;
        let req = {
            let tab = self.pane_mut(pane);
            tab.generation = tab.generation.wrapping_add(1);
            tab.loading = true;
            tab.error = None;
            tab.index_mode = Some(IndexMode::RecursiveSearch);
            tab.search_query = trimmed.clone();
            tab.search_scanned = 0;
            tab.search_truncated = false;
            tab.scroll_y = 0.0;
            tab.selected.clear();
            tab.focused_row = None;

            SearchRequest {
                tab_id: tab.id,
                generation: tab.generation,
                root: tab.path.clone(),
                query: trimmed,
                mode: IndexMode::RecursiveSearch,
                show_hidden,
                notify_hwnd: hwnd_val,
                notify_msg: WM_APP_SEARCH_DONE,
            }
        };
        self.search_worker.request(req);
    }

    pub fn toggle_flat_view(&mut self) {
        let pane = self.active_pane;
        if self.pane(pane).index_mode == Some(IndexMode::FlatView) {
            self.exit_index_mode();
            return;
        }
        let show_hidden = self.config.show_hidden;
        let hwnd_val = self.hwnd.0 as isize;
        let req = {
            let tab = self.pane_mut(pane);
            tab.generation = tab.generation.wrapping_add(1);
            tab.loading = true;
            tab.error = None;
            tab.index_mode = Some(IndexMode::FlatView);
            tab.search_query.clear();
            tab.search_scanned = 0;
            tab.search_truncated = false;
            tab.scroll_y = 0.0;
            tab.selected.clear();
            tab.focused_row = None;

            SearchRequest {
                tab_id: tab.id,
                generation: tab.generation,
                root: tab.path.clone(),
                query: String::new(),
                mode: IndexMode::FlatView,
                show_hidden,
                notify_hwnd: hwnd_val,
                notify_msg: WM_APP_SEARCH_DONE,
            }
        };
        self.search_worker.request(req);
    }

    pub fn exit_index_mode(&mut self) {
        self.search_worker.cancel();
        let pane = self.active_pane;
        self.trigger_load_pane(pane);
    }

    pub fn toggle_folder_sizes(&mut self) {
        self.config.show_folder_sizes = !self.config.show_folder_sizes;
        self.config.save();
        if self.config.show_folder_sizes {
            self.show_toast("Inline folder sizes enabled — calculating…");
            self.request_folder_sizes_for_pane(self.active_pane);
        } else {
            self.size_worker.cancel();
            for tab in &mut self.tabs {
                tab.folder_sizes.clear();
                for e in &mut tab.entries {
                    if e.is_dir {
                        e.size = 0;
                    }
                }
                tab.recompute_max_size();
            }
            self.secondary_tab.folder_sizes.clear();
            for e in &mut self.secondary_tab.entries {
                if e.is_dir {
                    e.size = 0;
                }
            }
            self.secondary_tab.recompute_max_size();
            self.show_toast("Inline folder sizes disabled");
        }
    }

    pub fn request_folder_sizes_for_pane(&mut self, pane: PaneId) {
        if !self.config.show_folder_sizes {
            return;
        }
        let hwnd_val = self.hwnd.0 as isize;
        let tab = self.pane(pane);
        if tab.index_mode.is_some() {
            return;
        }
        let folders: Vec<PathBuf> = tab
            .entries
            .iter()
            .filter(|e| e.is_dir && !e.is_symlink)
            .map(|e| e.path.clone())
            .collect();
        if folders.is_empty() {
            return;
        }
        self.size_worker.request(FolderSizeRequest {
            tab_id: tab.id,
            generation: tab.generation,
            folders,
            notify_hwnd: hwnd_val,
            notify_msg: WM_APP_SIZES_DONE,
        });
    }

    pub fn trigger_load_active(&mut self) {
        self.trigger_load_pane(self.active_pane);
    }

    pub fn trigger_load_visible(&mut self) {
        self.trigger_load_pane(PaneId::Primary);
        if self.config.dual_pane {
            self.trigger_load_pane(PaneId::Secondary);
        }
        self.sync_watchers();
    }

    pub fn navigate_to(&mut self, target: PathBuf, record_history: bool) {
        let is_virtual = snappy_archive::parse_virtual_path(&target).is_some();
        if !is_virtual && !target.exists() {
            self.show_toast(format!("Path not found: {}", target.display()));
            return;
        }
        if !is_virtual {
            self.config.record_recent_folder(&target);
        }
        let saved_fmt = self.config.get_folder_format(&target);
        if let Some(fmt) = saved_fmt {
            self.config.view_mode = fmt.view_mode;
        }
        let pane = self.active_pane;
        let tab = self.pane_mut(pane);
        if let Some(fmt) = saved_fmt {
            tab.sort_col = fmt.sort_column;
            tab.sort_dir = if fmt.sort_ascending {
                SortDirection::Ascending
            } else {
                SortDirection::Descending
            };
        }
        if record_history && tab.path != target {
            tab.history.truncate(tab.history_idx + 1);
            tab.history.push(target.clone());
            tab.history_idx = tab.history.len() - 1;
        }
        tab.path = target.clone();
        tab.title = if is_virtual {
            let (arch, inner) = snappy_archive::parse_virtual_path(&target).unwrap_or_default();
            if inner.is_empty() {
                format!(
                    "{} [zip]",
                    arch.file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default()
                )
            } else {
                inner.rsplit('/').next().unwrap_or(&inner).to_string()
            }
        } else {
            tab_title_for(&target)
        };
        tab.selected.clear();
        tab.focused_row = None;
        tab.anchor_row = None;
        tab.scroll_y = 0.0;
        tab.filter_text.clear();
        if self.input_mode == InputMode::FilterBox {
            self.input_mode = InputMode::None;
            self.input_buf.clear();
        }
        self.trigger_load_pane(pane);
        self.sync_watchers();
        self.request_git_status_if_enabled();
    }

    pub fn go_back(&mut self) {
        let next = {
            let tab = self.active_mut();
            if tab.history_idx > 0 {
                tab.history_idx -= 1;
                Some(tab.history[tab.history_idx].clone())
            } else {
                None
            }
        };
        if let Some(p) = next {
            self.navigate_to(p, false);
        }
    }

    pub fn go_forward(&mut self) {
        let next = {
            let tab = self.active_mut();
            if tab.history_idx + 1 < tab.history.len() {
                tab.history_idx += 1;
                Some(tab.history[tab.history_idx].clone())
            } else {
                None
            }
        };
        if let Some(p) = next {
            self.navigate_to(p, false);
        }
    }

    pub fn go_up(&mut self) {
        let cur = self.active().path.clone();
        if let Some(vparent) = snappy_archive::virtual_parent_path(&cur) {
            self.navigate_to(vparent, true);
            return;
        }
        if let Some(parent) = cur.parent().map(|p| p.to_path_buf()) {
            if parent != cur {
                self.navigate_to(parent, true);
            }
        }
    }

    pub fn new_tab(&mut self, path: Option<PathBuf>) {
        let p = path.unwrap_or_else(|| self.active().path.clone());
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(Tab::new(id, p));
        self.active_tab = self.tabs.len() - 1;
        self.active_pane = PaneId::Primary;
        self.trigger_load_pane(PaneId::Primary);
        self.sync_watchers();
        self.save_session();
    }

    pub fn close_tab(&mut self, idx: usize) {
        if self.tabs.len() <= 1 || idx >= self.tabs.len() {
            return;
        }
        let removed = self.tabs.remove(idx);
        self.closed_tabs.push(removed.path);
        if self.closed_tabs.len() > 25 {
            self.closed_tabs.remove(0);
        }
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }
        if self.tabs[self.active_tab].entries.is_empty() && !self.tabs[self.active_tab].loading {
            self.trigger_load_pane(PaneId::Primary);
        }
        self.sync_watchers();
        self.request_preview_for_focused();
        self.save_session();
    }

    pub fn reopen_closed_tab(&mut self) {
        while let Some(path) = self.closed_tabs.pop() {
            if path.exists() {
                self.new_tab(Some(path));
                self.show_toast("Reopened closed tab");
                return;
            }
        }
        self.show_toast("No recently closed tabs");
    }

    pub fn toggle_dual_pane(&mut self) {
        self.config.dual_pane = !self.config.dual_pane;
        if self.config.dual_pane {
            self.trigger_load_pane(PaneId::Secondary);
            self.sync_watchers();
        } else {
            self.active_pane = PaneId::Primary;
        }
        self.save_session();
    }

    pub fn swap_panes(&mut self) {
        if !self.config.dual_pane {
            return;
        }
        let left_path = self.tabs[self.active_tab].path.clone();
        let right_path = self.secondary_tab.path.clone();
        self.tabs[self.active_tab].path = right_path.clone();
        self.tabs[self.active_tab].title = tab_title_for(&right_path);
        self.secondary_tab.path = left_path.clone();
        self.secondary_tab.title = tab_title_for(&left_path);
        self.trigger_load_visible();
        self.show_toast("Swapped panes");
    }

    pub fn toggle_theme(&mut self) {
        self.config.theme = match self.config.theme {
            ThemeMode::Dark => ThemeMode::Light,
            ThemeMode::Light => ThemeMode::Dark,
        };
        self.palette = ThemePalette::from_mode(self.config.theme);
        self.config.save();
    }

    pub fn toggle_sidebar(&mut self) {
        self.config.show_sidebar = !self.config.show_sidebar;
        self.config.save();
    }

    pub fn toggle_preview(&mut self) {
        self.config.show_preview_panel = !self.config.show_preview_panel;
        self.config.save();
        if self.config.show_preview_panel {
            self.request_preview_for_focused();
        }
    }

    pub fn force_refresh_preview(&mut self) {
        self.preview_target_path = None;
        self.request_preview_for_focused();
    }

    pub fn request_preview_for_focused(&mut self) {
        if !self.config.show_preview_panel {
            return;
        }
        let target = self.active().focused_entry().map(|e| e.path.clone());
        let Some(path) = target else {
            self.preview_gen = self.preview_gen.wrapping_add(1);
            self.preview_data_gen = 0;
            self.preview_target_path = None;
            self.preview_data = None;
            self.preview_loading = false;
            self.preview_pdf_page = 0;
            self.preview_pdf_total_h = 0.0;
            self.pdf_pages_ready.clear();
            self.pdf_pages_requested.clear();
            self.pdf_clear_gpu_cache = true;
            return;
        };

        if self.preview_target_path.as_ref() == Some(&path) {
            return;
        }

        self.preview_target_path = Some(path.clone());
        self.preview_data = None;
        self.preview_data_gen = 0;
        self.preview_pdf_page = 0;
        self.preview_pdf_total_h = 0.0;
        self.preview_zoom = 1.0;
        self.preview_rotation_deg = 0;
        self.preview_find_match_idx = 0;
        self.preview_pan_x = 0.0;
        self.preview_pan_y = 0.0;
        self.pdf_pages_ready.clear();
        self.pdf_pages_requested.clear();
        self.pdf_clear_gpu_cache = true;
        self.dispatch_open_preview(path, 1.0);
    }

    pub fn pdf_page_rects(
        page_dims: &[(f32, f32)],
        canvas_w: f32,
        zoom: f32,
    ) -> (Vec<(f32, f32, f32)>, f32) {
        const PAD: f32 = 12.0;
        const GAP: f32 = 12.0;
        const SB_W: f32 = 10.0;
        let base_w = (canvas_w - PAD * 2.0 - SB_W).max(120.0);
        let draw_w = base_w * zoom;
        let mut out = Vec::with_capacity(page_dims.len());
        let mut y = PAD;
        for &(pw, ph) in page_dims {
            let draw_h = (draw_w * (ph / pw.max(1.0))).max(40.0);
            out.push((y, draw_w, draw_h));
            y += draw_h + GAP;
        }
        (out, y)
    }

    pub fn preview_step_pdf_page(&mut self, delta: isize, canvas_w: f32, canvas_h: f32) {
        let Some(existing) = &self.preview_data else {
            return;
        };
        let PreviewContent::PdfDocument {
            page_dimensions, ..
        } = &existing.content
        else {
            return;
        };
        let total_pages = page_dimensions.len();
        if total_pages <= 1 {
            return;
        }
        let next =
            (self.preview_pdf_page as isize + delta).clamp(0, (total_pages - 1) as isize) as usize;
        let (rects, total_h) = Self::pdf_page_rects(page_dimensions, canvas_w, self.preview_zoom);
        if let Some(&(y_top, _, _)) = rects.get(next) {
            let max_scroll = (total_h - canvas_h).max(0.0);
            self.preview_scroll_y = (y_top - 10.0).clamp(0.0, max_scroll);
            self.preview_pdf_page = next;
        }
    }

    pub fn adjust_preview_zoom(&mut self, delta: f32) {
        let is_zoomable = self.preview_data.as_ref().is_some_and(|p| {
            matches!(
                p.content,
                PreviewContent::PdfDocument { .. } | PreviewContent::Image { .. }
            )
        });
        if !is_zoomable {
            return;
        }
        let old = self.preview_zoom;
        let next = (old + delta).clamp(0.5, 3.0);
        if (next - old).abs() < 0.01 {
            return;
        }
        self.preview_zoom = next;
        if next <= 1.01 {
            self.preview_pan_x = 0.0;
            self.preview_pan_y = 0.0;
        }
        // Keep approximate scroll position proportional when zooming a scrollable PDF.
        if self
            .preview_data
            .as_ref()
            .is_some_and(|p| matches!(p.content, PreviewContent::PdfDocument { .. }))
        {
            self.preview_scroll_y = (self.preview_scroll_y * (next / old)).max(0.0);
            if (next > 1.35 && old <= 1.35) || (next <= 1.35 && old > 1.35) {
                // Re-rasterize visible pages at sharper DPI cleanly.
                self.pdf_pages_requested.clear();
                self.pdf_clear_gpu_cache = true;
            }
        }
    }

    pub fn reset_preview_zoom(&mut self) {
        let old = self.preview_zoom;
        self.preview_zoom = 1.0;
        self.preview_pan_x = 0.0;
        self.preview_pan_y = 0.0;
        if self
            .preview_data
            .as_ref()
            .is_some_and(|p| matches!(p.content, PreviewContent::PdfDocument { .. }))
        {
            if old > 0.1 {
                self.preview_scroll_y = (self.preview_scroll_y / old).max(0.0);
            }
            if old > 1.35 {
                self.pdf_pages_requested.clear();
                self.pdf_clear_gpu_cache = true;
            }
        }
    }

    pub fn request_pdf_page_if_needed(&mut self, page_index: usize) {
        if self.preview_loading || self.preview_data_gen != self.preview_gen {
            return;
        }
        let doc_gen = self.preview_data_gen;
        let key = (doc_gen, page_index);
        if self.pdf_pages_requested.contains(&key) {
            return;
        }
        let Some(path) = self.preview_data.as_ref().map(|p| p.meta.path.clone()) else {
            return;
        };
        if self.preview_target_path.as_deref() != Some(path.as_path()) {
            return;
        }
        self.pdf_pages_requested.insert(key);
        let hwnd_raw = self.hwnd.0 as isize;
        self.preview_worker.send(PreviewJob::RenderPdfPage {
            doc_gen,
            path,
            page_index,
            zoom: self.preview_zoom,
            notify: if hwnd_raw != 0 {
                Some(Box::new(move || unsafe {
                    let _ = PostMessageW(
                        HWND(hwnd_raw as *mut _),
                        WM_APP_PREVIEW_DONE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }))
            } else {
                None
            },
        });
    }

    fn dispatch_open_preview(&mut self, path: PathBuf, zoom: f32) {
        self.preview_gen = self.preview_gen.wrapping_add(1);
        self.preview_loading = true;
        self.preview_scroll_y = 0.0;

        let hwnd_raw = self.hwnd.0 as isize;
        self.preview_worker.send(PreviewJob::OpenFile {
            generation: self.preview_gen,
            path,
            zoom,
            notify: if hwnd_raw != 0 {
                Some(Box::new(move || unsafe {
                    let _ = PostMessageW(
                        HWND(hwnd_raw as *mut _),
                        WM_APP_PREVIEW_DONE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }))
            } else {
                None
            },
        });
    }

    pub fn drain_fs_results(&mut self) -> bool {
        let mut updated = false;
        let mut loaded_panes = Vec::new();
        while let Some(res) = self.fs_worker.try_recv() {
            let target_tab = if res.tab_id == SECONDARY_TAB_ID {
                Some((PaneId::Secondary, &mut self.secondary_tab))
            } else {
                self.tabs
                    .iter_mut()
                    .find(|t| t.id == res.tab_id)
                    .map(|t| (PaneId::Primary, t))
            };

            if let Some((pid, tab)) = target_tab {
                if res.generation == tab.generation {
                    tab.loading = false;
                    tab.load_ms = res.elapsed_ms;
                    match res.entries {
                        Ok(entries) => {
                            tab.entries = entries;
                            tab.error = None;
                            tab.recompute_max_size();
                            tab.apply_sort_and_filter();
                            if !tab.filtered.is_empty() && tab.focused_row.is_none() {
                                tab.focused_row = Some(0);
                            }
                            loaded_panes.push(pid);
                        }
                        Err(e) => {
                            tab.entries.clear();
                            tab.filtered.clear();
                            tab.max_item_size = 0;
                            tab.error = Some(e);
                        }
                    }
                    updated = true;
                }
            }
        }
        if updated {
            if self.config.show_folder_sizes {
                if let Some(&pid) = loaded_panes.last() {
                    self.request_folder_sizes_for_pane(pid);
                }
            }
            self.request_git_status_if_enabled();
            self.refresh_miller_columns();
            self.request_preview_for_focused();
        }
        updated
    }

    pub fn drain_search_results(&mut self) -> bool {
        let mut updated = false;
        while let Some(res) = self.search_worker.try_recv() {
            let target_tab = if res.tab_id == SECONDARY_TAB_ID {
                Some(&mut self.secondary_tab)
            } else {
                self.tabs.iter_mut().find(|t| t.id == res.tab_id)
            };
            if let Some(tab) = target_tab {
                if res.generation == tab.generation {
                    tab.loading = false;
                    tab.load_ms = res.elapsed_ms;
                    tab.entries = res.entries;
                    tab.search_scanned = res.scanned_items;
                    tab.search_truncated = res.truncated;
                    tab.index_mode = Some(res.mode);
                    tab.error = None;
                    tab.recompute_max_size();
                    tab.apply_sort_and_filter();
                    tab.focused_row = if tab.filtered.is_empty() {
                        None
                    } else {
                        Some(0)
                    };
                    updated = true;
                }
            }
        }
        if updated {
            self.request_preview_for_focused();
        }
        updated
    }

    pub fn drain_size_results(&mut self) -> bool {
        let mut updated = false;
        while let Some(batch) = self.size_worker.try_recv() {
            let target_tab = if batch.tab_id == SECONDARY_TAB_ID {
                Some(&mut self.secondary_tab)
            } else {
                self.tabs.iter_mut().find(|t| t.id == batch.tab_id)
            };
            if let Some(tab) = target_tab {
                if batch.generation == tab.generation && tab.index_mode.is_none() {
                    for (path, bytes) in batch.updates {
                        tab.folder_sizes.insert(path.clone(), bytes);
                        if let Some(entry) = tab.entries.iter_mut().find(|e| e.path == path) {
                            entry.size = bytes;
                        }
                    }
                    tab.recompute_max_size();
                    if tab.sort_col == SortColumn::Size {
                        tab.apply_sort_and_filter();
                    }
                    updated = true;
                }
            }
        }
        updated
    }

    pub fn drain_preview_results(&mut self) -> bool {
        let mut updated = false;
        while let Some(ev) = self.preview_worker.try_recv() {
            match ev {
                PreviewEvent::FileLoaded {
                    generation,
                    mut data,
                } => {
                    let target_matches =
                        self.preview_target_path.as_deref() == Some(data.meta.path.as_path());
                    if generation == self.preview_gen && target_matches {
                        if let PreviewContent::PdfDocument {
                            ref mut first_page, ..
                        } = data.content
                        {
                            if let Some(fp) = first_page.take() {
                                if fp.doc_gen == generation && fp.path == data.meta.path {
                                    self.pdf_pages_requested.insert((fp.doc_gen, fp.page_index));
                                    self.pdf_pages_ready.push(fp);
                                }
                            }
                        }
                        self.preview_data_gen = generation;
                        self.preview_data = Some(data);
                        self.preview_loading = false;
                        self.preview_scroll_y = 0.0;
                        self.preview_pdf_page = 0;
                        updated = true;
                    }
                }
                PreviewEvent::PdfPageReady(bmp) => {
                    let matches_active = bmp.doc_gen == self.preview_gen
                        && self.preview_data_gen == self.preview_gen
                        && self
                            .preview_data
                            .as_ref()
                            .is_some_and(|d| d.meta.path == bmp.path);
                    if matches_active {
                        self.pdf_pages_ready.push(bmp);
                        updated = true;
                    }
                }
            }
        }
        updated
    }

    pub fn open_context_menu(&mut self, x: f32, y: f32, has_selection: bool) {
        let mut items = Vec::new();
        if has_selection {
            items.push(ContextMenuItem {
                label: "Open",
                shortcut: "Enter",
                action: ContextAction::Open,
                danger: false,
                separator_before: false,
            });
            if self.active().index_mode.is_some() {
                items.push(ContextMenuItem {
                    label: "Open Containing Folder",
                    shortcut: "",
                    action: ContextAction::OpenContainingFolder,
                    danger: false,
                    separator_before: false,
                });
            }
            items.push(ContextMenuItem {
                label: "Toggle Preview",
                shortcut: "Space",
                action: ContextAction::TogglePreview,
                danger: false,
                separator_before: false,
            });
            items.push(ContextMenuItem {
                label: "Copy",
                shortcut: "Ctrl+C",
                action: ContextAction::Copy,
                danger: false,
                separator_before: true,
            });
            items.push(ContextMenuItem {
                label: "Cut",
                shortcut: "Ctrl+X",
                action: ContextAction::Cut,
                danger: false,
                separator_before: false,
            });
            items.push(ContextMenuItem {
                label: "Paste",
                shortcut: "Ctrl+V",
                action: ContextAction::Paste,
                danger: false,
                separator_before: false,
            });
            if self.config.dual_pane {
                items.push(ContextMenuItem {
                    label: "Copy to Other Pane",
                    shortcut: "F6",
                    action: ContextAction::CopyToOtherPane,
                    danger: false,
                    separator_before: true,
                });
                items.push(ContextMenuItem {
                    label: "Move to Other Pane",
                    shortcut: "Shift+F6",
                    action: ContextAction::MoveToOtherPane,
                    danger: false,
                    separator_before: false,
                });
            }
            items.push(ContextMenuItem {
                label: "Rename",
                shortcut: "F2",
                action: ContextAction::Rename,
                danger: false,
                separator_before: true,
            });
            items.push(ContextMenuItem {
                label: "Batch Rename…",
                shortcut: "Ctrl+R",
                action: ContextAction::BatchRename,
                danger: false,
                separator_before: false,
            });
            items.push(ContextMenuItem {
                label: "Compute Checksums…",
                shortcut: "",
                action: ContextAction::ComputeHashes,
                danger: false,
                separator_before: false,
            });
            items.push(ContextMenuItem {
                label: "Label: Red",
                shortcut: "",
                action: ContextAction::LabelColor(TagColor::Red),
                danger: false,
                separator_before: true,
            });
            items.push(ContextMenuItem {
                label: "Label: Green",
                shortcut: "",
                action: ContextAction::LabelColor(TagColor::Green),
                danger: false,
                separator_before: false,
            });
            items.push(ContextMenuItem {
                label: "Label: Blue",
                shortcut: "",
                action: ContextAction::LabelColor(TagColor::Blue),
                danger: false,
                separator_before: false,
            });
            items.push(ContextMenuItem {
                label: "Clear Label",
                shortcut: "",
                action: ContextAction::LabelColor(TagColor::None),
                danger: false,
                separator_before: false,
            });
            items.push(ContextMenuItem {
                label: "Copy Full Path",
                shortcut: "Ctrl+Shift+C",
                action: ContextAction::CopyPath,
                danger: false,
                separator_before: false,
            });
            if self.config.dev_mode {
                items.push(ContextMenuItem {
                    label: "Copy WSL Path",
                    shortcut: "",
                    action: ContextAction::CopyWslPath,
                    danger: false,
                    separator_before: false,
                });
                items.push(ContextMenuItem {
                    label: "Copy POSIX Path",
                    shortcut: "",
                    action: ContextAction::CopyPosixPath,
                    danger: false,
                    separator_before: false,
                });
            }
            let focused_is_archive = self
                .active()
                .focused_entry()
                .is_some_and(|e| snappy_archive::is_supported_archive_file(&e.path));
            let focused_is_image = self
                .active()
                .focused_entry()
                .is_some_and(|e| !e.is_dir && snappy_tools::is_convertible_image(&e.path));
            if focused_is_archive {
                items.push(ContextMenuItem {
                    label: "Extract Here",
                    shortcut: "",
                    action: ContextAction::ExtractHere,
                    danger: false,
                    separator_before: true,
                });
                items.push(ContextMenuItem {
                    label: "Extract to Subfolder",
                    shortcut: "",
                    action: ContextAction::ExtractToFolder,
                    danger: false,
                    separator_before: false,
                });
            } else {
                items.push(ContextMenuItem {
                    label: "Compress to ZIP",
                    shortcut: "",
                    action: ContextAction::CompressToZip,
                    danger: false,
                    separator_before: true,
                });
            }
            if focused_is_image {
                items.push(ContextMenuItem {
                    label: "Convert → WebP",
                    shortcut: "",
                    action: ContextAction::ConvertImageWebp,
                    danger: false,
                    separator_before: true,
                });
                items.push(ContextMenuItem {
                    label: "Convert → PNG",
                    shortcut: "",
                    action: ContextAction::ConvertImagePng,
                    danger: false,
                    separator_before: false,
                });
                items.push(ContextMenuItem {
                    label: "Resize (Max 1920px)",
                    shortcut: "",
                    action: ContextAction::ResizeImage1920,
                    danger: false,
                    separator_before: false,
                });
            }
            let focused_is_dir = self
                .active()
                .focused_entry()
                .is_some_and(|e| e.is_dir && snappy_archive::parse_virtual_path(&e.path).is_none());
            if focused_is_dir {
                items.push(ContextMenuItem {
                    label: "Pin / Unpin to Sidebar",
                    shortcut: "",
                    action: ContextAction::PinToSidebar,
                    danger: false,
                    separator_before: false,
                });
            }
            items.push(ContextMenuItem {
                label: "Reveal in Windows Explorer",
                shortcut: "",
                action: ContextAction::RevealInExplorer,
                danger: false,
                separator_before: true,
            });
            items.push(ContextMenuItem {
                label: "More Windows Options ▸",
                shortcut: "",
                action: ContextAction::ClassicShellMenu,
                danger: false,
                separator_before: false,
            });
            items.push(ContextMenuItem {
                label: "Properties",
                shortcut: "Alt+Enter",
                action: ContextAction::Properties,
                danger: false,
                separator_before: false,
            });
            items.push(ContextMenuItem {
                label: "Move to Recycle Bin",
                shortcut: "Del",
                action: ContextAction::DeleteRecycle,
                danger: true,
                separator_before: true,
            });
        } else {
            items.push(ContextMenuItem {
                label: "New Folder",
                shortcut: "Ctrl+Shift+N",
                action: ContextAction::NewFolder,
                danger: false,
                separator_before: false,
            });
            items.push(ContextMenuItem {
                label: "New Text File",
                shortcut: "",
                action: ContextAction::NewFile,
                danger: false,
                separator_before: false,
            });
            items.push(ContextMenuItem {
                label: "Paste",
                shortcut: "Ctrl+V",
                action: ContextAction::Paste,
                danger: false,
                separator_before: true,
            });
            items.push(ContextMenuItem {
                label: "Open in Terminal",
                shortcut: "",
                action: ContextAction::OpenTerminal,
                danger: false,
                separator_before: true,
            });
            items.push(ContextMenuItem {
                label: "Disk Space Treemap…",
                shortcut: "Alt+D",
                action: ContextAction::DiskTreemap,
                danger: false,
                separator_before: false,
            });
            items.push(ContextMenuItem {
                label: "Find Duplicates…",
                shortcut: "",
                action: ContextAction::FindDuplicates,
                danger: false,
                separator_before: false,
            });
            items.push(ContextMenuItem {
                label: "Copy Folder Path",
                shortcut: "",
                action: ContextAction::CopyPath,
                danger: false,
                separator_before: false,
            });
        }

        let width = 232.0f32;
        let mut menu = ContextMenu {
            x,
            y,
            width,
            items,
            hovered: None,
        };
        let mh = menu.height();
        if menu.x + width > self.width - 8.0 {
            menu.x = (self.width - width - 8.0).max(8.0);
        }
        if menu.y + mh > self.height - 8.0 {
            menu.y = (self.height - mh - 8.0).max(8.0);
        }
        self.context_menu = Some(menu);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use snappy_core::FileKind;

    #[test]
    fn tab_empty_filter_sort_and_preview_generation_guards() {
        let mut tab = Tab::new(1, PathBuf::from(r"C:\Empty"));
        assert!(tab.focused_entry().is_none());
        assert!(tab.selected_entries().is_empty());
        tab.rebuild_filter();
        assert!(tab.filtered.is_empty());

        tab.entries.push(FileEntry {
            name: "Report.pdf".to_string(),
            name_lower: "report.pdf".to_string(),
            extension: "pdf".to_string(),
            type_label: "PDF Document".to_string(),
            path: PathBuf::from(r"C:\Docs\Report.pdf"),
            kind: FileKind::Pdf,
            size: 100,
            modified_ft: 0,
            modified_str: String::new(),
            is_dir: false,
            is_hidden: false,
            is_system: false,
            is_symlink: false,
            is_readonly: false,
        });
        tab.entries.push(FileEntry {
            name: "Notes.txt".to_string(),
            name_lower: "notes.txt".to_string(),
            extension: "txt".to_string(),
            type_label: "TXT File".to_string(),
            path: PathBuf::from(r"C:\Docs\Notes.txt"),
            kind: FileKind::Text,
            size: 20,
            modified_ft: 0,
            modified_str: String::new(),
            is_dir: false,
            is_hidden: false,
            is_system: false,
            is_symlink: false,
            is_readonly: false,
        });
        tab.apply_sort_and_filter();
        assert_eq!(tab.filtered.len(), 2);
        tab.filter_text = "rep".to_string();
        tab.rebuild_filter();
        assert_eq!(tab.filtered.len(), 1);
        assert_eq!(tab.entries[tab.filtered[0]].name, "Report.pdf");
    }

    #[test]
    fn resolves_drop_target_on_pinned_sidebar_folder() {
        let mut state = AppState::new(Some(PathBuf::from(r"C:\")));
        let pin_dir = PathBuf::from(r"C:\PinnedTarget");
        state.config.pinned_paths = vec![pin_dir.clone()];
        let labels = vec!["C:".to_string()];
        let layout = UiLayout::compute(
            1000.0,
            640.0,
            state.tabs.len(),
            &labels,
            state.places.len(),
            state.config.pinned_paths.len(),
            state.drives.len(),
            true,
            216.0,
            false,
            0.5,
            false,
            false,
            ViewMode::Details,
            false,
            300.0,
            &state.config.columns,
            0.0,
            0.0,
        );
        assert_eq!(layout.pinned_rects.len(), 1);
        let pr = layout.pinned_rects[0];
        let hit = state.resolve_drop_target(&layout, pr.x + pr.w * 0.5, pr.y + pr.h * 0.5);
        match hit {
            Some(DropTarget::SidebarPinned { index, path, label }) => {
                assert_eq!(index, 0);
                assert_eq!(path, pin_dir);
                assert_eq!(label, "PinnedTarget");
            }
            other => panic!("expected DropTarget::SidebarPinned, got {other:?}"),
        }
    }
}
