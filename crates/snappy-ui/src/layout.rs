use snappy_core::{ColumnConfig, SortColumn, ViewMode};

#[derive(Debug, Clone, Copy, Default)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(self) -> f32 {
        self.y + self.h
    }

    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    pub fn inset(self, dx: f32, dy: f32) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            w: (self.w - dx * 2.0).max(0.0),
            h: (self.h - dy * 2.0).max(0.0),
        }
    }
}

pub const TAB_BAR_H: f32 = 36.0;
pub const TOOLBAR_H: f32 = 44.0;
pub const PANE_STRIP_H: f32 = 26.0;
pub const LIST_HEADER_H: f32 = 30.0;
pub const ROW_H: f32 = 30.0;
pub const STATUS_BAR_H: f32 = 28.0;
pub const SIDEBAR_ITEM_H: f32 = 30.0;
pub const DRIVE_ITEM_H: f32 = 44.0;
pub const SPLITTER_W: f32 = 6.0;
pub const MIN_COL_W: f32 = 64.0;
pub const MAX_COL_W: f32 = 1200.0;
pub const GRID_CELL_W: f32 = 132.0;
pub const GRID_CELL_H: f32 = 128.0;
pub const GRID_PAD: f32 = 10.0;

#[derive(Debug, Clone, Copy)]
pub struct ColumnLayout {
    pub index: usize,
    pub kind: SortColumn,
    pub rect: RectF,
    pub resize_handle: RectF,
}

#[derive(Debug, Clone)]
pub struct TabRect {
    pub index: usize,
    pub rect: RectF,
    pub close_rect: RectF,
}

#[derive(Debug, Clone)]
pub struct CrumbRect {
    pub index: usize,
    pub label: String,
    pub rect: RectF,
}

#[derive(Debug, Clone)]
pub struct PaneLayout {
    pub area: RectF,
    pub path_strip: RectF,
    pub header: RectF,
    pub columns: Vec<ColumnLayout>,
    pub total_columns_w: f32,
    pub viewport: RectF,
    pub scrollbar_track: RectF,
}

impl PaneLayout {
    fn build(
        area: RectF,
        show_path_strip: bool,
        view_mode: ViewMode,
        col_configs: &[ColumnConfig],
        scroll_x: f32,
    ) -> Self {
        let strip_h = if show_path_strip { PANE_STRIP_H } else { 0.0 };
        let path_strip = RectF::new(area.x, area.y, area.w, strip_h);
        let header_y = area.y + strip_h;
        let header_h = if view_mode == ViewMode::Details {
            LIST_HEADER_H
        } else {
            0.0
        };
        let header = RectF::new(area.x, header_y, area.w, header_h);

        let sb_track_w = 12.0;
        let mut columns = Vec::with_capacity(col_configs.len());
        let mut col_x = area.x - scroll_x;
        let mut total_columns_w = 0.0f32;

        if view_mode == ViewMode::Details {
            for (index, cfg) in col_configs.iter().enumerate() {
                let cw = cfg.width.clamp(MIN_COL_W, MAX_COL_W);
                let rect = RectF::new(col_x, header_y, cw, LIST_HEADER_H);
                let resize_handle = RectF::new(rect.right() - 4.0, header_y, 8.0, LIST_HEADER_H);
                columns.push(ColumnLayout {
                    index,
                    kind: cfg.kind,
                    rect,
                    resize_handle,
                });
                col_x += cw;
                total_columns_w += cw;
            }
        }

        let vp_y = header_y + header_h;
        let vp_h = (area.bottom() - vp_y).max(40.0);
        let viewport = RectF::new(area.x, vp_y, (area.w - sb_track_w).max(80.0), vp_h);
        let scrollbar_track = RectF::new(area.right() - sb_track_w, vp_y, sb_track_w, vp_h);

        Self {
            area,
            path_strip,
            header,
            columns,
            total_columns_w,
            viewport,
            scrollbar_track,
        }
    }

    pub fn grid_cols(&self) -> usize {
        (((self.viewport.w - GRID_PAD) / GRID_CELL_W).floor() as usize).max(1)
    }

    pub fn grid_cell_rect(&self, index: usize, scroll_y: f32) -> RectF {
        let cols = self.grid_cols();
        let col = index % cols;
        let row = index / cols;
        let x = self.viewport.x + GRID_PAD + col as f32 * GRID_CELL_W;
        let y = self.viewport.y + GRID_PAD + row as f32 * GRID_CELL_H - scroll_y;
        RectF::new(x, y, GRID_CELL_W - 8.0, GRID_CELL_H - 8.0)
    }

    pub fn item_hit_test(
        &self,
        mode: ViewMode,
        x: f32,
        y: f32,
        scroll_y: f32,
        count: usize,
    ) -> Option<usize> {
        if !self.viewport.contains(x, y) || count == 0 {
            return None;
        }
        match mode {
            ViewMode::Details | ViewMode::Columns => {
                let row = ((y - self.viewport.y + scroll_y) / ROW_H).floor() as isize;
                if row >= 0 && (row as usize) < count {
                    Some(row as usize)
                } else {
                    None
                }
            }
            ViewMode::Grid => {
                let rel_x = x - (self.viewport.x + GRID_PAD);
                let rel_y = y - (self.viewport.y + GRID_PAD) + scroll_y;
                if rel_x < 0.0 || rel_y < 0.0 {
                    return None;
                }
                let cols = self.grid_cols();
                let col = (rel_x / GRID_CELL_W).floor() as usize;
                let row = (rel_y / GRID_CELL_H).floor() as usize;
                if col >= cols {
                    return None;
                }
                let idx = row * cols + col;
                if idx < count && self.grid_cell_rect(idx, scroll_y).contains(x, y) {
                    Some(idx)
                } else {
                    None
                }
            }
        }
    }

    pub fn content_height(&self, mode: ViewMode, count: usize) -> f32 {
        match mode {
            ViewMode::Details | ViewMode::Columns => count as f32 * ROW_H,
            ViewMode::Grid => {
                if count == 0 {
                    0.0
                } else {
                    let cols = self.grid_cols();
                    let rows = count.div_ceil(cols);
                    rows as f32 * GRID_CELL_H + GRID_PAD * 2.0
                }
            }
        }
    }
    /// Splits a pane viewport into 3 balanced Miller columns: `(parent_col, current_col, child_col)`.
    pub fn miller_columns(&self) -> (RectF, RectF, RectF) {
        let w = self.area.w;
        let col1_w = (w * 0.24).clamp(96.0, 240.0);
        let col3_w = (w * 0.32).clamp(110.0, 320.0);
        let col2_w = (w - col1_w - col3_w).max(110.0);
        let y = self.viewport.y;
        let h = self.viewport.h;
        let col3_x = self.area.x + col1_w + col2_w;
        (
            RectF::new(self.area.x, y, col1_w, h),
            RectF::new(self.area.x + col1_w, y, col2_w, h),
            RectF::new(col3_x, y, (self.area.right() - col3_x).max(0.0), h),
        )
    }
}

#[derive(Debug, Clone)]
pub struct PaletteLayout {
    pub modal: RectF,
    pub input: RectF,
    pub list: RectF,
    pub row_h: f32,
    pub max_visible: usize,
}

#[derive(Debug, Clone)]
pub struct UiLayout {
    pub width: f32,
    pub height: f32,

    pub tab_bar: RectF,
    pub tabs: Vec<TabRect>,
    pub new_tab_btn: RectF,

    pub toolbar: RectF,
    pub btn_sidebar_toggle: RectF,
    pub btn_back: RectF,
    pub btn_forward: RectF,
    pub btn_up: RectF,
    pub btn_refresh: RectF,
    pub address_bar: RectF,
    pub crumbs: Vec<CrumbRect>,
    pub filter_box: RectF,
    pub btn_new_folder: RectF,
    pub btn_view_toggle: RectF,
    pub btn_dual_toggle: RectF,
    pub btn_preview_toggle: RectF,
    pub btn_settings: RectF,
    pub btn_theme_toggle: RectF,

    pub sidebar: RectF,
    pub sidebar_splitter: RectF,
    pub place_rects: Vec<RectF>,
    pub pinned_rects: Vec<RectF>,
    pub drive_rects: Vec<RectF>,

    pub panes_region: RectF,
    pub primary_pane: PaneLayout,
    pub dual_splitter: RectF,
    pub secondary_pane: Option<PaneLayout>,

    pub preview_splitter: RectF,
    pub preview_panel: RectF,
    pub preview_header: RectF,
    pub preview_copy_btn: RectF,
    pub preview_find_btn: RectF,
    pub preview_find_bar: RectF,
    pub preview_body: RectF,
    pub pdf_pager_bar: RectF,
    pub pdf_prev_btn: RectF,
    pub pdf_next_btn: RectF,
    pub pdf_rotate_btn: RectF,
    pub pdf_fit_btn: RectF,
    pub pdf_zoom_out_btn: RectF,
    pub pdf_zoom_reset_btn: RectF,
    pub pdf_zoom_in_btn: RectF,

    pub status_bar: RectF,
    pub update_pill: RectF,
    pub palette: PaletteLayout,
}

impl UiLayout {
    #[allow(clippy::too_many_arguments)]
    pub fn compute(
        width: f32,
        height: f32,
        tab_count: usize,
        crumb_labels: &[String],
        place_count: usize,
        pinned_count: usize,
        drive_count: usize,
        show_sidebar: bool,
        sidebar_width: f32,
        dual_pane: bool,
        dual_split_ratio: f32,
        primary_banner: bool,
        secondary_banner: bool,
        view_mode: ViewMode,
        show_preview: bool,
        preview_width: f32,
        col_configs: &[ColumnConfig],
        primary_scroll_x: f32,
        secondary_scroll_x: f32,
    ) -> Self {
        let w = width.max(360.0);
        let h = height.max(320.0);

        // 1. Tab bar
        let tab_bar = RectF::new(0.0, 0.0, w, TAB_BAR_H);
        let max_tab_w = 210.0f32;
        let avail_tabs_w = (w - 48.0).max(120.0);
        let tab_w = (avail_tabs_w / tab_count.max(1) as f32).clamp(96.0, max_tab_w);
        let mut tabs = Vec::with_capacity(tab_count);
        let mut tx = 8.0f32;
        for i in 0..tab_count {
            let rect = RectF::new(tx, 5.0, tab_w - 4.0, TAB_BAR_H - 8.0);
            let close_rect = RectF::new(rect.right() - 24.0, rect.y + 4.0, 20.0, 20.0);
            tabs.push(TabRect {
                index: i,
                rect,
                close_rect,
            });
            tx += tab_w;
        }
        let new_tab_btn = RectF::new(tx + 2.0, 6.0, 26.0, 24.0);

        // 2. Toolbar
        let toolbar = RectF::new(0.0, TAB_BAR_H, w, TOOLBAR_H);
        let by = TAB_BAR_H + 8.0;
        let btn_sidebar_toggle = RectF::new(10.0, by, 28.0, 28.0);
        let btn_back = RectF::new(42.0, by, 28.0, 28.0);
        let btn_forward = RectF::new(74.0, by, 28.0, 28.0);
        let btn_up = RectF::new(106.0, by, 28.0, 28.0);
        let btn_refresh = RectF::new(138.0, by, 28.0, 28.0);

        // Right-side clean utility buttons (responsive widths so narrow snaps never overlap)
        let compact = w < 700.0;
        let ultra_compact = w < 520.0;
        let btn_theme_toggle = RectF::new(w - 34.0, by, 28.0, 28.0);
        let btn_settings = RectF::new(btn_theme_toggle.x - 30.0, by, 28.0, 28.0);
        let gap = if compact { 4.0 } else { 6.0 };
        let (btn_preview_toggle, btn_dual_toggle, view_anchor_x) = if ultra_compact {
            (RectF::default(), RectF::default(), btn_settings.x)
        } else {
            let preview_btn_w = if compact { 54.0 } else { 68.0 };
            let dual_btn_w = if compact { 42.0 } else { 50.0 };
            let pv = RectF::new(
                btn_settings.x - preview_btn_w - gap,
                by,
                preview_btn_w,
                28.0,
            );
            let du = RectF::new(pv.x - dual_btn_w - gap, by, dual_btn_w, 28.0);
            (pv, du, du.x)
        };
        let view_btn_w = if compact { 40.0 } else { 48.0 };
        let btn_view_toggle = RectF::new(view_anchor_x - view_btn_w - gap, by, view_btn_w, 28.0);
        let btn_new_folder = RectF::new(btn_view_toggle.x - 28.0 - gap, by, 28.0, 28.0);
        let addr_x = btn_refresh.right() + 8.0;
        let filter_box = if w >= 600.0 {
            let filter_w = (w * 0.16).clamp(96.0, 210.0);
            let max_filter_w = (btn_new_folder.x - addr_x - 120.0).max(0.0);
            if max_filter_w >= 84.0 {
                let fw = filter_w.min(max_filter_w);
                RectF::new(btn_new_folder.x - fw - 6.0, by, fw, 28.0)
            } else {
                RectF::default()
            }
        } else {
            RectF::default()
        };

        let right_edge = if filter_box.w > 0.0 {
            filter_box.x - 6.0
        } else {
            btn_new_folder.x - 6.0
        };
        let addr_w = (right_edge - addr_x).max(40.0);
        let address_bar = RectF::new(addr_x, by, addr_w, 28.0);

        // Keep TAIL breadcrumb segments so the current folder is ALWAYS visible even on deep paths.
        let avail_w = (address_bar.w - 16.0).max(40.0);
        let widths: Vec<f32> = crumb_labels
            .iter()
            .map(|l| (l.chars().count() as f32 * 7.6 + 16.0).clamp(28.0, 180.0))
            .collect();
        let mut start_idx = crumb_labels.len();
        let mut used = 0.0f32;
        for i in (0..crumb_labels.len()).rev() {
            let sep = if start_idx == crumb_labels.len() {
                0.0
            } else {
                10.0
            };
            let need = widths[i] + sep;
            if start_idx < crumb_labels.len() && used + need > avail_w {
                break;
            }
            used += need;
            start_idx = i;
        }
        let mut crumbs = Vec::with_capacity(crumb_labels.len().saturating_sub(start_idx));
        let mut cx = address_bar.x + 8.0;
        for i in start_idx..crumb_labels.len() {
            let est_w = widths[i].min((address_bar.right() - 8.0 - cx).max(28.0));
            crumbs.push(CrumbRect {
                index: i,
                label: crumb_labels[i].clone(),
                rect: RectF::new(cx, address_bar.y + 3.0, est_w, 22.0),
            });
            cx += est_w + 10.0;
        }

        // 3. Main body (Optional Collapsible Sidebar + 1 or 2 Panes + Wide Expandable Preview Panel)
        let body_y = TAB_BAR_H + TOOLBAR_H;
        let body_h = (h - body_y - STATUS_BAR_H).max(100.0);

        // Auto-compact sidebar & preview cleanly when snapped narrow (without mutating saved config).
        let eff_show_sidebar = show_sidebar && w >= 480.0;
        let sb_w = if eff_show_sidebar {
            if w < 680.0 {
                sidebar_width.clamp(140.0, 168.0)
            } else {
                sidebar_width.clamp(160.0, 320.0)
            }
        } else {
            0.0
        };
        let sidebar = if eff_show_sidebar {
            RectF::new(0.0, body_y, sb_w, body_h)
        } else {
            RectF::default()
        };
        let sidebar_splitter = if eff_show_sidebar {
            RectF::new(sb_w - 2.0, body_y, SPLITTER_W, body_h)
        } else {
            RectF::default()
        };

        let mut place_rects = Vec::new();
        let mut pinned_rects = Vec::new();
        let mut drive_rects = Vec::new();
        if eff_show_sidebar {
            place_rects.reserve(place_count);
            let mut sy = body_y + 30.0;
            for _ in 0..place_count {
                place_rects.push(RectF::new(8.0, sy, sb_w - 16.0, SIDEBAR_ITEM_H));
                sy += SIDEBAR_ITEM_H + 2.0;
            }

            if pinned_count > 0 {
                sy += 24.0;
                pinned_rects.reserve(pinned_count);
                for _ in 0..pinned_count {
                    pinned_rects.push(RectF::new(8.0, sy, sb_w - 16.0, SIDEBAR_ITEM_H));
                    sy += SIDEBAR_ITEM_H + 2.0;
                }
            }

            sy += 28.0;
            drive_rects.reserve(drive_count);
            for _ in 0..drive_count {
                drive_rects.push(RectF::new(8.0, sy, sb_w - 16.0, DRIVE_ITEM_H));
                sy += DRIVE_ITEM_H + 4.0;
            }
        }

        // Allow Preview Panel to expand across most of the window (leaving a usable 150px list strip).
        let min_panes_w = if dual_pane { 260.0 } else { 150.0 };
        let max_preview_w = (w - sb_w - min_panes_w).max(0.0);
        let eff_preview_w = if show_preview && w >= 680.0 && max_preview_w >= 200.0 {
            preview_width.clamp(220.0, max_preview_w)
        } else {
            0.0
        };

        let panes_x = sb_w;
        let panes_w = (w - sb_w - eff_preview_w).max(120.0);
        let panes_region = RectF::new(panes_x, body_y, panes_w, body_h);

        let show_dual = dual_pane && panes_w >= 380.0;
        let (primary_pane, dual_splitter, secondary_pane) = if show_dual {
            let ratio = dual_split_ratio.clamp(0.25, 0.75);
            let left_w = (panes_w * ratio).round();
            let right_w = (panes_w - left_w).max(160.0);
            let left_area = RectF::new(panes_x, body_y, left_w, body_h);
            let right_area = RectF::new(panes_x + left_w, body_y, right_w, body_h);
            let splitter = RectF::new(panes_x + left_w - 3.0, body_y, SPLITTER_W, body_h);
            (
                PaneLayout::build(left_area, true, view_mode, col_configs, primary_scroll_x),
                splitter,
                Some(PaneLayout::build(
                    right_area,
                    true,
                    view_mode,
                    col_configs,
                    secondary_scroll_x,
                )),
            )
        } else {
            let _ = secondary_banner;
            (
                PaneLayout::build(
                    panes_region,
                    primary_banner,
                    view_mode,
                    col_configs,
                    primary_scroll_x,
                ),
                RectF::default(),
                None,
            )
        };

        let preview_panel = if eff_preview_w > 0.0 {
            RectF::new(panes_region.right(), body_y, eff_preview_w, body_h)
        } else {
            RectF::default()
        };
        let preview_splitter = if eff_preview_w > 0.0 {
            RectF::new(preview_panel.x - 3.0, body_y, SPLITTER_W, body_h)
        } else {
            RectF::default()
        };
        let preview_header = if eff_preview_w > 0.0 {
            RectF::new(preview_panel.x, preview_panel.y, preview_panel.w, 60.0)
        } else {
            RectF::default()
        };
        let preview_copy_btn = if eff_preview_w > 0.0 {
            RectF::new(
                preview_header.right() - 56.0,
                preview_header.y + 8.0,
                44.0,
                22.0,
            )
        } else {
            RectF::default()
        };
        let preview_find_btn = if eff_preview_w > 0.0 {
            RectF::new(
                preview_copy_btn.x - 46.0,
                preview_header.y + 8.0,
                42.0,
                22.0,
            )
        } else {
            RectF::default()
        };
        let preview_find_bar = if eff_preview_w > 0.0 {
            RectF::new(
                preview_panel.x,
                preview_panel.y + 60.0,
                preview_panel.w,
                34.0,
            )
        } else {
            RectF::default()
        };
        let preview_body = if eff_preview_w > 0.0 {
            RectF::new(
                preview_panel.x,
                preview_panel.y + 60.0,
                preview_panel.w,
                (preview_panel.h - 60.0).max(40.0),
            )
        } else {
            RectF::default()
        };
        let pdf_pager_bar = if eff_preview_w > 0.0 {
            RectF::new(
                preview_panel.x,
                preview_panel.bottom() - 40.0,
                preview_panel.w,
                40.0,
            )
        } else {
            RectF::default()
        };
        let pdf_prev_btn = if eff_preview_w > 0.0 {
            RectF::new(pdf_pager_bar.x + 8.0, pdf_pager_bar.y + 7.0, 46.0, 26.0)
        } else {
            RectF::default()
        };
        let pdf_next_btn = if eff_preview_w > 0.0 {
            RectF::new(
                pdf_prev_btn.right() + 58.0,
                pdf_pager_bar.y + 7.0,
                46.0,
                26.0,
            )
        } else {
            RectF::default()
        };
        let pdf_zoom_in_btn = if eff_preview_w > 0.0 {
            RectF::new(
                pdf_pager_bar.right() - 32.0,
                pdf_pager_bar.y + 7.0,
                24.0,
                26.0,
            )
        } else {
            RectF::default()
        };
        let pdf_zoom_reset_btn = if eff_preview_w > 0.0 {
            RectF::new(pdf_zoom_in_btn.x - 42.0, pdf_pager_bar.y + 7.0, 38.0, 26.0)
        } else {
            RectF::default()
        };
        let pdf_zoom_out_btn = if eff_preview_w > 0.0 {
            RectF::new(
                pdf_zoom_reset_btn.x - 28.0,
                pdf_pager_bar.y + 7.0,
                24.0,
                26.0,
            )
        } else {
            RectF::default()
        };
        let pdf_fit_btn = if eff_preview_w > 0.0 {
            RectF::new(pdf_zoom_out_btn.x - 42.0, pdf_pager_bar.y + 7.0, 38.0, 26.0)
        } else {
            RectF::default()
        };
        let pdf_rotate_btn = if eff_preview_w > 0.0 {
            RectF::new(pdf_fit_btn.x - 30.0, pdf_pager_bar.y + 7.0, 26.0, 26.0)
        } else {
            RectF::default()
        };

        let status_bar = RectF::new(0.0, h - STATUS_BAR_H, w, STATUS_BAR_H);
        let update_pill = RectF::new((w - 138.0) * 0.5, status_bar.y + 4.0, 138.0, 20.0);

        // Command Palette centered modal geometry
        let pal_w = 540.0f32.min(w - 40.0);
        let pal_row_h = 34.0f32;
        let max_visible = 9usize;
        let pal_h = 56.0 + pal_row_h * max_visible as f32 + 10.0;
        let pal_modal = RectF::new((w - pal_w) * 0.5, TAB_BAR_H + 34.0, pal_w, pal_h);
        let pal_input = RectF::new(pal_modal.x + 12.0, pal_modal.y + 12.0, pal_w - 24.0, 34.0);
        let pal_list = RectF::new(
            pal_modal.x + 6.0,
            pal_modal.y + 54.0,
            pal_w - 12.0,
            pal_row_h * max_visible as f32,
        );

        Self {
            width: w,
            height: h,
            tab_bar,
            tabs,
            new_tab_btn,
            toolbar,
            btn_sidebar_toggle,
            btn_back,
            btn_forward,
            btn_up,
            btn_refresh,
            address_bar,
            crumbs,
            filter_box,
            btn_new_folder,
            btn_view_toggle,
            btn_dual_toggle,
            btn_preview_toggle,
            btn_settings,
            btn_theme_toggle,
            sidebar,
            sidebar_splitter,
            place_rects,
            pinned_rects,
            drive_rects,
            panes_region,
            primary_pane,
            dual_splitter,
            secondary_pane,
            preview_splitter,
            preview_panel,
            preview_header,
            preview_copy_btn,
            preview_find_btn,
            preview_find_bar,
            preview_body,
            pdf_pager_bar,
            pdf_prev_btn,
            pdf_next_btn,
            pdf_rotate_btn,
            pdf_fit_btn,
            pdf_zoom_out_btn,
            pdf_zoom_reset_btn,
            pdf_zoom_in_btn,
            status_bar,
            update_pill,
            palette: PaletteLayout {
                modal: pal_modal,
                input: pal_input,
                list: pal_list,
                row_h: pal_row_h,
                max_visible,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deep_breadcrumbs_keep_current_folder_visible() {
        let labels: Vec<String> = [
            "C:",
            "Users",
            "Developer",
            "AppData",
            "Local",
            "Temp",
            "target_folder",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let layout = UiLayout::compute(
            880.0,
            540.0,
            1,
            &labels,
            6,
            0,
            1,
            true,
            216.0,
            false,
            0.5,
            false,
            false,
            ViewMode::Details,
            true,
            300.0,
            &snappy_core::default_columns(),
            0.0,
            0.0,
        );
        assert!(!layout.crumbs.is_empty());
        assert_eq!(
            layout.crumbs.last().map(|c| c.label.as_str()),
            Some("target_folder")
        );
        assert_eq!(
            layout.crumbs.last().map(|c| c.index),
            Some(labels.len() - 1)
        );
    }

    #[test]
    fn narrow_snapped_layout_has_no_toolbar_overlap() {
        let labels = vec!["C:".to_string(), "Users".to_string()];
        for w in [420.0f32, 560.0, 640.0, 880.0] {
            let layout = UiLayout::compute(
                w,
                520.0,
                1,
                &labels,
                7,
                1,
                2,
                true,
                216.0,
                false,
                0.5,
                false,
                false,
                ViewMode::Details,
                true,
                300.0,
                &snappy_core::default_columns(),
                0.0,
                0.0,
            );
            assert!(
                layout.btn_theme_toggle.right() <= w,
                "theme toggle overflowed at width {w}"
            );
            if layout.filter_box.w > 0.0 {
                assert!(
                    layout.address_bar.right() <= layout.filter_box.x,
                    "address bar overlapped filter box at width {w}"
                );
            } else {
                assert!(
                    layout.address_bar.right() <= layout.btn_new_folder.x,
                    "address bar overlapped new-folder button at width {w}"
                );
            }
            assert!(
                layout.primary_pane.area.w >= 150.0,
                "primary pane too narrow ({}) at width {w}",
                layout.primary_pane.area.w
            );
        }
    }
}
