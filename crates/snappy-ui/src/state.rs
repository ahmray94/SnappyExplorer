use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use snappy_core::{
    sort_entries, split_breadcrumbs, AppConfig, DriveInfo, FileEntry, QuickPlace, SortColumn,
    SortDirection, ThemeMode, ThemePalette,
};
use snappy_fs::worker::DirLoadRequest;
use snappy_fs::{enumerate_drives, known_places, DirWatcher, FsWorker};
use snappy_preview::{PreviewData, PreviewRequest, PreviewWorker};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::layout::{RectF, UiLayout, ROW_H};
use crate::palette::PaletteState;

pub const WM_APP_FS_DONE: u32 = 0x8001;
pub const WM_APP_PREVIEW_DONE: u32 = 0x8002;
pub const WM_APP_WATCH_PRIMARY: u32 = 0x8003;
pub const WM_APP_WATCH_SECONDARY: u32 = 0x8004;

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
    Rename(PathBuf),
    NewFolder,
    NewFile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextAction {
    Open,
    TogglePreview,
    Copy,
    Cut,
    Paste,
    CopyToOtherPane,
    MoveToOtherPane,
    Rename,
    CopyPath,
    OpenTerminal,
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DragMode {
    None,
    SidebarSplit,
    DualSplit,
    PreviewSplit,
    Scrollbar(PaneId),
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
        }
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

    pub fn clamp_scroll(&mut self, viewport_h: f32) {
        let content_h = self.filtered.len() as f32 * ROW_H;
        let max_scroll = (content_h - viewport_h).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
    }

    pub fn clamp_scroll_x(&mut self, total_cols_w: f32, viewport_w: f32) {
        let max_x = (total_cols_w - viewport_w).max(0.0);
        self.scroll_x = self.scroll_x.clamp(0.0, max_x);
    }

    pub fn ensure_row_visible(&mut self, row: usize, viewport_h: f32) {
        let top = row as f32 * ROW_H;
        let bottom = top + ROW_H;
        if top < self.scroll_y {
            self.scroll_y = top;
        } else if bottom > self.scroll_y + viewport_h {
            self.scroll_y = (bottom - viewport_h).max(0.0);
        }
        self.clamp_scroll(viewport_h);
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
    pub primary_watcher: Option<DirWatcher>,
    pub secondary_watcher: Option<DirWatcher>,

    pub preview_worker: PreviewWorker,
    pub preview_gen: u64,
    pub preview_data: Option<PreviewData>,
    pub preview_loading: bool,
    pub preview_scroll_y: f32,
    pub preview_pdf_page: usize,

    pub input_mode: InputMode,
    pub input_buf: String,
    pub cmd_palette: PaletteState,

    pub hover_row: Option<(PaneId, usize)>,
    pub hover_place: Option<usize>,
    pub hover_drive: Option<usize>,
    pub hover_tab: Option<usize>,
    pub hover_col_header: Option<(PaneId, usize)>,
    pub hover_col_divider: Option<(PaneId, usize)>,
    pub hover_pos: (f32, f32),

    pub drag_mode: DragMode,
    pub context_menu: Option<ContextMenu>,
    pub toast: Option<(String, Instant)>,

    pub ram_mb: f64,
    pub last_render_ms: f64,
}

impl AppState {
    pub fn new(initial_path: Option<PathBuf>) -> Self {
        let mut config = AppConfig::load();
        if config.columns.len() < 4 {
            config.columns = snappy_core::default_columns();
        }
        let palette = ThemePalette::from_mode(config.theme);
        let places = known_places();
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
            primary_watcher: None,
            secondary_watcher: None,
            preview_worker: PreviewWorker::spawn(),
            preview_gen: 0,
            preview_data: None,
            preview_loading: false,
            preview_scroll_y: 0.0,
            preview_pdf_page: 0,
            input_mode: InputMode::None,
            input_buf: String::new(),
            cmd_palette: PaletteState::default(),
            hover_row: None,
            hover_place: None,
            hover_drive: None,
            hover_tab: None,
            hover_col_header: None,
            hover_col_divider: None,
            hover_pos: (-1.0, -1.0),
            drag_mode: DragMode::None,
            context_menu: None,
            toast: None,
            ram_mb: snappy_shell::current_process_ram_mb(),
            last_render_ms: 0.0,
        }
    }

    pub fn init_watchers(&mut self, hwnd: HWND) {
        self.primary_watcher = Some(DirWatcher::spawn(hwnd, WM_APP_WATCH_PRIMARY));
        self.secondary_watcher = Some(DirWatcher::spawn(hwnd, WM_APP_WATCH_SECONDARY));
        self.sync_watchers();
    }

    pub fn sync_watchers(&self) {
        if let Some(w) = &self.primary_watcher {
            w.watch(self.tabs[self.active_tab].path.clone());
        }
        if self.config.dual_pane {
            if let Some(w) = &self.secondary_watcher {
                w.watch(self.secondary_tab.path.clone());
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
            self.drives.len(),
            self.config.sidebar_width,
            self.config.dual_pane,
            self.config.dual_split_ratio,
            self.config.show_preview_panel,
            self.config.preview_width,
            &self.config.columns,
            self.tabs[self.active_tab].scroll_x,
            self.secondary_tab.scroll_x,
        )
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
    }

    pub fn expire_toast(&mut self) -> bool {
        if let Some((_, at)) = &self.toast {
            if at.elapsed() >= Duration::from_secs(3) {
                self.toast = None;
                return true;
            }
        }
        false
    }

    pub fn trigger_load_pane(&mut self, pane: PaneId) {
        let show_hidden = self.config.show_hidden;
        let hwnd_val = self.hwnd.0 as isize;
        let tab = self.pane_mut(pane);
        tab.generation = tab.generation.wrapping_add(1);
        tab.loading = true;
        tab.error = None;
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
        if !target.exists() {
            self.show_toast(format!("Path not found: {}", target.display()));
            return;
        }
        let pane = self.active_pane;
        let tab = self.pane_mut(pane);
        if record_history && tab.path != target {
            tab.history.truncate(tab.history_idx + 1);
            tab.history.push(target.clone());
            tab.history_idx = tab.history.len() - 1;
        }
        tab.path = target.clone();
        tab.title = tab_title_for(&target);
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
        if let Some(parent) = self.active().path.parent().map(|p| p.to_path_buf()) {
            if parent != self.active().path {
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

    pub fn toggle_preview(&mut self) {
        self.config.show_preview_panel = !self.config.show_preview_panel;
        self.config.save();
        if self.config.show_preview_panel {
            self.request_preview_for_focused();
        }
    }

    pub fn request_preview_for_focused(&mut self) {
        if !self.config.show_preview_panel {
            return;
        }
        let target = self.active().focused_entry().map(|e| e.path.clone());
        let Some(path) = target else {
            self.preview_data = None;
            self.preview_loading = false;
            self.preview_pdf_page = 0;
            return;
        };

        if let Some(existing) = &self.preview_data {
            if existing.meta.path == path {
                return;
            }
        }

        self.preview_pdf_page = 0;
        self.dispatch_preview(path, 0);
    }

    pub fn preview_step_pdf_page(&mut self, delta: isize) {
        let Some(existing) = &self.preview_data else {
            return;
        };
        let snappy_preview::PreviewContent::PdfPage {
            page_index,
            total_pages,
            ..
        } = &existing.content
        else {
            return;
        };
        if *total_pages <= 1 {
            return;
        }
        let next = (*page_index as isize + delta).clamp(0, (*total_pages - 1) as isize) as usize;
        if next == *page_index {
            return;
        }
        let path = existing.meta.path.clone();
        self.preview_pdf_page = next;
        self.dispatch_preview(path, next);
    }

    fn dispatch_preview(&mut self, path: PathBuf, page_index: usize) {
        self.preview_gen = self.preview_gen.wrapping_add(1);
        self.preview_loading = true;
        self.preview_scroll_y = 0.0;

        let hwnd_raw = self.hwnd.0 as isize;
        self.preview_worker.request(PreviewRequest {
            generation: self.preview_gen,
            path,
            page_index,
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
        while let Some(res) = self.fs_worker.try_recv() {
            let target_tab = if res.tab_id == SECONDARY_TAB_ID {
                Some(&mut self.secondary_tab)
            } else {
                self.tabs.iter_mut().find(|t| t.id == res.tab_id)
            };

            if let Some(tab) = target_tab {
                if res.generation == tab.generation {
                    tab.loading = false;
                    tab.load_ms = res.elapsed_ms;
                    match res.entries {
                        Ok(entries) => {
                            tab.entries = entries;
                            tab.error = None;
                            tab.apply_sort_and_filter();
                            if !tab.filtered.is_empty() && tab.focused_row.is_none() {
                                tab.focused_row = Some(0);
                            }
                        }
                        Err(e) => {
                            tab.entries.clear();
                            tab.filtered.clear();
                            tab.error = Some(e);
                        }
                    }
                    updated = true;
                }
            }
        }
        if updated {
            self.request_preview_for_focused();
        }
        updated
    }

    pub fn drain_preview_results(&mut self) -> bool {
        let mut updated = false;
        while let Some(res) = self.preview_worker.try_recv() {
            if res.generation == self.preview_gen {
                self.preview_data = Some(res.data);
                self.preview_loading = false;
                self.preview_scroll_y = 0.0;
                updated = true;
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
                label: "Copy Full Path",
                shortcut: "Ctrl+Shift+C",
                action: ContextAction::CopyPath,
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
