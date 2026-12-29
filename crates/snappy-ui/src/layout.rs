use snappy_core::{ColumnConfig, SortColumn};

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
    fn build(area: RectF, show_path_strip: bool, col_configs: &[ColumnConfig], scroll_x: f32) -> Self {
        let strip_h = if show_path_strip { PANE_STRIP_H } else { 0.0 };
        let path_strip = RectF::new(area.x, area.y, area.w, strip_h);
        let header_y = area.y + strip_h;
        let header = RectF::new(area.x, header_y, area.w, LIST_HEADER_H);

        let sb_track_w = 12.0;
        let mut columns = Vec::with_capacity(col_configs.len());
        let mut col_x = area.x - scroll_x;
        let mut total_columns_w = 0.0f32;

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

        let vp_y = header_y + LIST_HEADER_H;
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
    pub btn_back: RectF,
    pub btn_forward: RectF,
    pub btn_up: RectF,
    pub btn_refresh: RectF,
    pub address_bar: RectF,
    pub crumbs: Vec<CrumbRect>,
    pub filter_box: RectF,
    pub btn_new_folder: RectF,
    pub btn_dual_toggle: RectF,
    pub btn_preview_toggle: RectF,
    pub btn_theme_toggle: RectF,

    pub sidebar: RectF,
    pub sidebar_splitter: RectF,
    pub place_rects: Vec<RectF>,
    pub drive_rects: Vec<RectF>,

    pub panes_region: RectF,
    pub primary_pane: PaneLayout,
    pub dual_splitter: RectF,
    pub secondary_pane: Option<PaneLayout>,

    pub preview_splitter: RectF,
    pub preview_panel: RectF,
    pub preview_header: RectF,
    pub preview_body: RectF,
    pub pdf_pager_bar: RectF,
    pub pdf_prev_btn: RectF,
    pub pdf_next_btn: RectF,

    pub status_bar: RectF,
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
        drive_count: usize,
        sidebar_width: f32,
        dual_pane: bool,
        dual_split_ratio: f32,
        show_preview: bool,
        preview_width: f32,
        col_configs: &[ColumnConfig],
        primary_scroll_x: f32,
        secondary_scroll_x: f32,
    ) -> Self {
        let w = width.max(480.0);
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
        let btn_back = RectF::new(10.0, by, 28.0, 28.0);
        let btn_forward = RectF::new(42.0, by, 28.0, 28.0);
        let btn_up = RectF::new(74.0, by, 28.0, 28.0);
        let btn_refresh = RectF::new(106.0, by, 28.0, 28.0);

        // Right-side clean utility buttons (Theme, Preview, Split, New Folder, Filter)
        let btn_theme_toggle = RectF::new(w - 38.0, by, 28.0, 28.0);
        let btn_preview_toggle = RectF::new(btn_theme_toggle.x - 76.0, by, 70.0, 28.0);
        let btn_dual_toggle = RectF::new(btn_preview_toggle.x - 58.0, by, 52.0, 28.0);
        let btn_new_folder = RectF::new(btn_dual_toggle.x - 34.0, by, 28.0, 28.0);
        let filter_w = (w * 0.17).clamp(130.0, 220.0);
        let filter_box = RectF::new(btn_new_folder.x - filter_w - 8.0, by, filter_w, 28.0);

        let addr_x = btn_refresh.right() + 10.0;
        let addr_w = (filter_box.x - addr_x - 8.0).max(120.0);
        let address_bar = RectF::new(addr_x, by, addr_w, 28.0);

        let mut crumbs = Vec::with_capacity(crumb_labels.len());
        let mut cx = address_bar.x + 8.0;
        for (i, label) in crumb_labels.iter().enumerate() {
            let est_w = (label.chars().count() as f32 * 7.6 + 16.0).clamp(28.0, 160.0);
            if cx + est_w > address_bar.right() - 8.0 {
                break;
            }
            crumbs.push(CrumbRect {
                index: i,
                label: label.clone(),
                rect: RectF::new(cx, address_bar.y + 3.0, est_w, 22.0),
            });
            cx += est_w + 10.0;
        }

        // 3. Main body (Sidebar + 1 or 2 Panes + Optional Preview Panel)
        let body_y = TAB_BAR_H + TOOLBAR_H;
        let body_h = (h - body_y - STATUS_BAR_H).max(100.0);

        let sb_w = sidebar_width.clamp(160.0, 320.0);
        let sidebar = RectF::new(0.0, body_y, sb_w, body_h);
        let sidebar_splitter = RectF::new(sb_w - 2.0, body_y, SPLITTER_W, body_h);

        let mut place_rects = Vec::with_capacity(place_count);
        let mut sy = body_y + 30.0;
        for _ in 0..place_count {
            place_rects.push(RectF::new(8.0, sy, sb_w - 16.0, SIDEBAR_ITEM_H));
            sy += SIDEBAR_ITEM_H + 2.0;
        }

        sy += 28.0;
        let mut drive_rects = Vec::with_capacity(drive_count);
        for _ in 0..drive_count {
            drive_rects.push(RectF::new(8.0, sy, sb_w - 16.0, DRIVE_ITEM_H));
            sy += DRIVE_ITEM_H + 4.0;
        }

        let min_panes_w = if dual_pane { 440.0 } else { 280.0 };
        let eff_preview_w = if show_preview && w > sb_w + min_panes_w + 220.0 {
            preview_width.clamp(240.0, (w - sb_w - min_panes_w).max(240.0))
        } else {
            0.0
        };

        let panes_x = sb_w;
        let panes_w = (w - sb_w - eff_preview_w).max(200.0);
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
                PaneLayout::build(left_area, true, col_configs, primary_scroll_x),
                splitter,
                Some(PaneLayout::build(
                    right_area,
                    true,
                    col_configs,
                    secondary_scroll_x,
                )),
            )
        } else {
            (
                PaneLayout::build(panes_region, false, col_configs, primary_scroll_x),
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
            RectF::new(pdf_pager_bar.x + 14.0, pdf_pager_bar.y + 7.0, 66.0, 26.0)
        } else {
            RectF::default()
        };
        let pdf_next_btn = if eff_preview_w > 0.0 {
            RectF::new(
                pdf_pager_bar.right() - 80.0,
                pdf_pager_bar.y + 7.0,
                66.0,
                26.0,
            )
        } else {
            RectF::default()
        };

        let status_bar = RectF::new(0.0, h - STATUS_BAR_H, w, STATUS_BAR_H);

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
            btn_back,
            btn_forward,
            btn_up,
            btn_refresh,
            address_bar,
            crumbs,
            filter_box,
            btn_new_folder,
            btn_dual_toggle,
            btn_preview_toggle,
            btn_theme_toggle,
            sidebar,
            sidebar_splitter,
            place_rects,
            drive_rects,
            panes_region,
            primary_pane,
            dual_splitter,
            secondary_pane,
            preview_splitter,
            preview_panel,
            preview_header,
            preview_body,
            pdf_pager_bar,
            pdf_prev_btn,
            pdf_next_btn,
            status_bar,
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
