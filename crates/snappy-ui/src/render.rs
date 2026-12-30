use std::path::PathBuf;
use std::time::Instant;

use snappy_core::{format_bytes, format_count, SortColumn, SortDirection, ThemeMode, ViewMode};
use snappy_preview::PreviewContent;
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE;

use crate::d2d::{to_d2d_color, to_d2d_rect, D2dContext};
use crate::layout::{PaneLayout, RectF, UiLayout, GRID_CELL_H, GRID_PAD, ROW_H};
use crate::state::{AppState, DragMode, DropTarget, InputMode, PaneId};

pub fn paint(d2d: &mut D2dContext, state: &mut AppState, layout: &UiLayout) -> bool {
    let started = Instant::now();

    // Upload any newly decoded Grid thumbnails into the bounded GPU bitmap cache.
    for thumb in state.thumb_ready.drain(..) {
        d2d.upload_thumbnail(thumb.path, thumb.width, thumb.height, &thumb.bgra);
    }

    // Upload any newly rasterized PDF pages into the bounded GPU PDF page cache.
    if state.pdf_clear_gpu_cache {
        d2d.clear_all_pdf_pages();
        d2d.preview_bitmap = None;
        state.pdf_clear_gpu_cache = false;
    } else {
        d2d.clear_pdf_pages_except(state.preview_data_gen);
    }
    let active_data_path = state.preview_data.as_ref().map(|p| p.meta.path.as_path());
    for page_bmp in state.pdf_pages_ready.drain(..) {
        if page_bmp.doc_gen == state.preview_gen
            && state.preview_data_gen == state.preview_gen
            && active_data_path == Some(page_bmp.path.as_path())
        {
            d2d.upload_pdf_page(
                page_bmp.doc_gen,
                page_bmp.page_index,
                page_bmp.width,
                page_bmp.height,
                &page_bmp.bgra,
            );
        }
    }

    // Ensure GPU preview bitmap is uploaded only for the currently loaded matching generation.
    if state.preview_data_gen == state.preview_gen {
        if let Some(preview) = &state.preview_data {
            if let PreviewContent::Image {
                rgba,
                width,
                height,
                ..
            } = &preview.content
            {
                d2d.upload_preview_bitmap(state.preview_data_gen, *width, *height, rgba);
            }
        }
    }

    let Some(rt) = d2d.target.clone() else {
        return false;
    };

    let pal = state.palette;
    d2d.sync_syntax_palette(&pal);

    // Collect visible Grid image thumbnails & PDF pages that need async decoding/rasterization.
    let mut thumbs_to_request: Vec<(PathBuf, String)> = Vec::new();
    let mut pdf_pages_to_request: Vec<usize> = Vec::new();
    let mut observed_pdf_page: Option<(usize, f32)> = None;

    unsafe {
        rt.BeginDraw();
        rt.Clear(Some(&to_d2d_color(pal.window_bg)));
    }

    draw_tab_bar(d2d, state, layout);
    draw_toolbar(d2d, state, layout);
    if layout.sidebar.w > 0.0 {
        draw_sidebar(d2d, state, layout);
    }

    draw_pane(
        d2d,
        state,
        &layout.primary_pane,
        PaneId::Primary,
        &mut thumbs_to_request,
    );
    if let Some(sec) = &layout.secondary_pane {
        draw_pane(d2d, state, sec, PaneId::Secondary, &mut thumbs_to_request);
        let split_x = sec.area.x + 0.5;
        let split_active = state.drag_mode == DragMode::DualSplit
            || layout
                .dual_splitter
                .contains(state.hover_pos.0, state.hover_pos.1);
        d2d.draw_line(
            split_x,
            sec.area.y,
            split_x,
            sec.area.bottom(),
            if split_active { 2.0 } else { 1.0 },
            if split_active {
                pal.accent
            } else {
                pal.border_subtle
            },
        );
    }

    if layout.preview_panel.w > 0.0 {
        draw_preview_panel(
            d2d,
            state,
            layout,
            &mut pdf_pages_to_request,
            &mut observed_pdf_page,
        );
    }
    draw_status_bar(d2d, state, layout);

    if matches!(
        state.input_mode,
        InputMode::Rename(_)
            | InputMode::NewFolder
            | InputMode::NewFile
            | InputMode::RecursiveSearch
    ) {
        draw_inline_modal(d2d, state, layout);
    }

    if let Some(menu) = &state.context_menu {
        draw_context_menu(d2d, state, menu);
    }

    if state.cmd_palette.open {
        draw_command_palette(d2d, state, layout);
    }

    crate::transfer_ui::draw_transfer_overlay(d2d, state, layout);

    if !matches!(state.tool_modal, crate::state::ToolModal::None) {
        crate::tool_modal::draw_tool_modal(d2d, state, layout);
    }

    if let DragMode::FileDrag {
        paths,
        current_x,
        current_y,
        ..
    } = &state.drag_mode
    {
        draw_file_drag_badge(d2d, state, layout, paths.len(), *current_x, *current_y);
    }

    if let Some((msg, _)) = &state.toast {
        draw_toast(d2d, state, layout, msg);
    }

    let end_res = unsafe { rt.EndDraw(None, None) };
    state.last_render_ms = started.elapsed().as_secs_f64() * 1000.0;

    for (path, ext) in thumbs_to_request {
        state.request_thumbnail_if_needed(&path, &ext);
    }
    if let Some((cur_page, total_h)) = observed_pdf_page {
        state.preview_pdf_page = cur_page;
        state.preview_pdf_total_h = total_h;
    }
    for page_idx in pdf_pages_to_request {
        state.request_pdf_page_if_needed(page_idx);
    }

    if end_res.is_err() {
        d2d.discard_device_resources();
        return false;
    }
    true
}

fn draw_tab_bar(d2d: &D2dContext, state: &AppState, layout: &UiLayout) {
    let pal = state.palette;
    d2d.fill_rect(layout.tab_bar, pal.sidebar_bg);
    d2d.draw_line(
        0.0,
        layout.tab_bar.bottom() - 0.5,
        layout.width,
        layout.tab_bar.bottom() - 0.5,
        1.0,
        pal.border_subtle,
    );

    for t in &layout.tabs {
        let is_active = t.index == state.active_tab;
        let is_hover = state.hover_tab == Some(t.index);
        let is_drop =
            matches!(state.drop_target, Some(DropTarget::Tab { index, .. }) if index == t.index);

        if is_drop {
            d2d.fill_rounded(t.rect, 6.0, pal.accent_soft);
            d2d.stroke_rounded(t.rect, 6.0, 1.5, pal.accent);
        } else if is_active {
            d2d.fill_rounded(t.rect, 6.0, pal.tab_active_bg);
            d2d.stroke_rounded(t.rect, 6.0, 1.0, pal.border_subtle);
            d2d.fill_rounded(
                RectF::new(t.rect.x + 12.0, t.rect.bottom() - 2.5, t.rect.w - 24.0, 2.5),
                1.2,
                pal.accent,
            );
        } else if is_hover {
            d2d.fill_rounded(t.rect, 6.0, pal.tab_hover_bg);
        }

        let title = &state.tabs[t.index].title;
        let title_rect = RectF::new(
            t.rect.x + 10.0,
            t.rect.y,
            (t.rect.w - 34.0).max(20.0),
            t.rect.h,
        );
        d2d.draw_text(
            title,
            title_rect,
            if is_active {
                &d2d.font_ui_bold
            } else {
                &d2d.font_ui
            },
            if is_active {
                pal.text_primary
            } else {
                pal.text_secondary
            },
        );

        if state.tabs.len() > 1 {
            let close_hover = t.close_rect.contains(state.hover_pos.0, state.hover_pos.1);
            if close_hover {
                d2d.fill_rounded(t.close_rect, 4.0, pal.row_hover_bg);
            }
            d2d.draw_text(
                "×",
                t.close_rect,
                &d2d.font_ui_center,
                if close_hover {
                    pal.text_primary
                } else {
                    pal.text_muted
                },
            );
        }
    }

    let plus_hover = layout
        .new_tab_btn
        .contains(state.hover_pos.0, state.hover_pos.1);
    if plus_hover {
        d2d.fill_rounded(layout.new_tab_btn, 6.0, pal.tab_hover_bg);
    }
    d2d.draw_text(
        "+",
        layout.new_tab_btn,
        &d2d.font_ui_center,
        pal.text_secondary,
    );
}

fn draw_toolbar(d2d: &D2dContext, state: &AppState, layout: &UiLayout) {
    let pal = state.palette;
    d2d.fill_rect(layout.toolbar, pal.toolbar_bg);
    d2d.draw_line(
        0.0,
        layout.toolbar.bottom() - 0.5,
        layout.width,
        layout.toolbar.bottom() - 0.5,
        1.0,
        pal.border_subtle,
    );

    let tab = state.active();
    let can_back = tab.history_idx > 0;
    let can_fwd = tab.history_idx + 1 < tab.history.len();
    let can_up =
        snappy_archive::virtual_parent_path(&tab.path).is_some() || tab.path.parent().is_some();

    draw_toggle_pill(
        d2d,
        state,
        layout.btn_sidebar_toggle,
        "☰",
        state.config.show_sidebar,
    );
    draw_icon_btn(d2d, state, layout.btn_back, "←", can_back);
    draw_icon_btn(d2d, state, layout.btn_forward, "→", can_fwd);
    draw_icon_btn(d2d, state, layout.btn_up, "↑", can_up);
    draw_icon_btn(d2d, state, layout.btn_refresh, "↻", true);

    let addr_focused = state.input_mode == InputMode::AddressBar;
    d2d.fill_rounded(layout.address_bar, 6.0, pal.input_bg);
    d2d.stroke_rounded(
        layout.address_bar,
        6.0,
        if addr_focused { 1.4 } else { 1.0 },
        if addr_focused {
            pal.accent
        } else {
            pal.border_subtle
        },
    );

    if addr_focused {
        let display = state.input_edit.display_string();
        d2d.draw_text(
            &display,
            layout.address_bar.inset(10.0, 0.0),
            &d2d.font_ui,
            pal.text_primary,
        );
    } else {
        for (idx, c) in layout.crumbs.iter().enumerate() {
            let hovered = c.rect.contains(state.hover_pos.0, state.hover_pos.1);
            if hovered {
                d2d.fill_rounded(c.rect, 4.0, pal.row_hover_bg);
            }
            let is_last = idx + 1 == layout.crumbs.len();
            d2d.draw_text(
                &c.label,
                c.rect.inset(4.0, 0.0),
                if is_last {
                    &d2d.font_ui_bold
                } else {
                    &d2d.font_ui
                },
                if is_last {
                    pal.text_primary
                } else {
                    pal.text_secondary
                },
            );
            if !is_last {
                let sep = RectF::new(c.rect.right(), c.rect.y, 10.0, c.rect.h);
                d2d.draw_text("›", sep, &d2d.font_small, pal.text_muted);
            }
        }
    }

    if layout.filter_box.w >= 20.0 {
        let filter_focused = state.input_mode == InputMode::FilterBox;
        d2d.fill_rounded(layout.filter_box, 6.0, pal.input_bg);
        d2d.stroke_rounded(
            layout.filter_box,
            6.0,
            if filter_focused { 1.4 } else { 1.0 },
            if filter_focused {
                pal.accent
            } else {
                pal.border_subtle
            },
        );
        let filter_str = if filter_focused {
            state.input_edit.display_string()
        } else if !tab.filter_text.is_empty() {
            tab.filter_text.clone()
        } else {
            "Filter (/)…".to_string()
        };
        let filter_color = if filter_focused || !tab.filter_text.is_empty() {
            pal.text_primary
        } else {
            pal.text_muted
        };
        d2d.draw_text(
            &filter_str,
            layout.filter_box.inset(10.0, 0.0),
            &d2d.font_ui,
            filter_color,
        );
    }

    draw_icon_btn(d2d, state, layout.btn_new_folder, "+📁", true);
    let mode_label = match state.config.view_mode {
        ViewMode::Details => "List",
        ViewMode::Grid => "Grid",
        ViewMode::Columns => "Cols",
    };
    draw_toggle_pill(
        d2d,
        state,
        layout.btn_view_toggle,
        mode_label,
        state.config.view_mode != ViewMode::Details,
    );
    if layout.btn_dual_toggle.w >= 1.0 {
        draw_toggle_pill(
            d2d,
            state,
            layout.btn_dual_toggle,
            "Split",
            state.config.dual_pane,
        );
    }
    if layout.btn_preview_toggle.w >= 1.0 {
        draw_toggle_pill(
            d2d,
            state,
            layout.btn_preview_toggle,
            "Preview",
            state.config.show_preview_panel,
        );
    }

    draw_icon_btn(d2d, state, layout.btn_settings, "⚙", true);
    draw_theme_toggle_btn(d2d, state, layout.btn_theme_toggle);
}

fn draw_theme_toggle_btn(d2d: &D2dContext, state: &AppState, rect: RectF) {
    let pal = state.palette;
    let hovered = rect.contains(state.hover_pos.0, state.hover_pos.1);
    if hovered {
        d2d.fill_rounded(rect, 6.0, pal.row_hover_bg);
    }
    let color = if hovered {
        pal.text_primary
    } else {
        pal.text_secondary
    };
    let cx = rect.x + rect.w * 0.5;
    let cy = rect.y + rect.h * 0.5;
    match state.config.theme {
        ThemeMode::Dark => {
            // Vector Sun icon (click switches to Light theme)
            d2d.fill_ellipse(cx, cy, 3.6, 3.6, color);
            for i in 0..8 {
                let angle = (i as f32) * std::f32::consts::FRAC_PI_4;
                let (sin_a, cos_a) = angle.sin_cos();
                d2d.draw_line(
                    cx + cos_a * 5.6,
                    cy + sin_a * 5.6,
                    cx + cos_a * 7.7,
                    cy + sin_a * 7.7,
                    1.5,
                    color,
                );
            }
        }
        ThemeMode::Light => {
            // Vector Crescent Moon icon (click switches to Dark theme)
            let cutout_bg = if hovered {
                pal.row_hover_bg
            } else {
                pal.toolbar_bg
            };
            d2d.fill_ellipse(cx, cy, 6.2, 6.2, color);
            d2d.fill_ellipse(cx + 2.8, cy - 1.8, 5.3, 5.3, cutout_bg);
        }
    }
}

fn draw_toggle_pill(d2d: &D2dContext, state: &AppState, rect: RectF, label: &str, active: bool) {
    let pal = state.palette;
    let hovered = rect.contains(state.hover_pos.0, state.hover_pos.1);
    let bg = if active {
        pal.accent_soft
    } else if hovered {
        pal.row_hover_bg
    } else {
        [0.0, 0.0, 0.0, 0.0]
    };
    d2d.fill_rounded(rect, 6.0, bg);
    d2d.stroke_rounded(
        rect,
        6.0,
        1.0,
        if active {
            pal.accent
        } else {
            pal.border_subtle
        },
    );
    d2d.draw_text(
        label,
        rect,
        &d2d.font_ui_center,
        if active {
            pal.accent
        } else {
            pal.text_secondary
        },
    );
}

fn draw_icon_btn(d2d: &D2dContext, state: &AppState, rect: RectF, glyph: &str, enabled: bool) {
    let pal = state.palette;
    let hovered = enabled && rect.contains(state.hover_pos.0, state.hover_pos.1);
    if hovered {
        d2d.fill_rounded(rect, 6.0, pal.row_hover_bg);
    }
    let color = if !enabled {
        pal.text_muted
    } else if hovered {
        pal.text_primary
    } else {
        pal.text_secondary
    };
    d2d.draw_text(glyph, rect, &d2d.font_ui_center, color);
}

fn draw_sidebar(d2d: &D2dContext, state: &AppState, layout: &UiLayout) {
    let pal = state.palette;
    d2d.fill_rect(layout.sidebar, pal.sidebar_bg);
    d2d.draw_line(
        layout.sidebar.right() - 0.5,
        layout.sidebar.y,
        layout.sidebar.right() - 0.5,
        layout.sidebar.bottom(),
        1.0,
        pal.border_subtle,
    );

    d2d.draw_text(
        "QUICK ACCESS",
        RectF::new(14.0, layout.sidebar.y + 8.0, layout.sidebar.w - 24.0, 20.0),
        &d2d.font_small,
        pal.text_muted,
    );

    let current_path = &state.active().path;
    for (i, place) in state.places.iter().enumerate() {
        let Some(&rect) = layout.place_rects.get(i) else {
            continue;
        };
        let active = *current_path == place.path;
        let hovered = state.hover_place == Some(i);
        let is_drop =
            matches!(state.drop_target, Some(DropTarget::SidebarPlace { index, .. }) if index == i);

        if is_drop {
            d2d.fill_rounded(rect, 6.0, pal.accent_soft);
            d2d.stroke_rounded(rect, 6.0, 1.5, pal.accent);
        } else if active {
            d2d.fill_rounded(rect, 6.0, pal.accent_soft);
            d2d.fill_rounded(
                RectF::new(rect.x + 2.0, rect.y + 6.0, 3.0, rect.h - 12.0),
                1.5,
                pal.accent,
            );
        } else if hovered {
            d2d.fill_rounded(rect, 6.0, pal.row_hover_bg);
        }

        d2d.draw_file_icon(
            rect.x + 10.0,
            rect.y + 7.0,
            16.0,
            snappy_core::FileKind::Folder,
            if active || is_drop {
                pal.accent
            } else {
                pal.icon_color(snappy_core::FileKind::Folder)
            },
            pal.sidebar_bg,
        );

        d2d.draw_text(
            &place.name,
            RectF::new(rect.x + 34.0, rect.y, rect.w - 40.0, rect.h),
            if active {
                &d2d.font_ui_bold
            } else {
                &d2d.font_ui
            },
            if active || is_drop {
                pal.text_primary
            } else {
                pal.text_secondary
            },
        );
    }

    if let Some(first_pin_rect) = layout.pinned_rects.first() {
        d2d.draw_text(
            "PINNED",
            RectF::new(14.0, first_pin_rect.y - 20.0, layout.sidebar.w - 24.0, 18.0),
            &d2d.font_small,
            pal.text_muted,
        );
    }

    for (i, pin_path) in state.config.pinned_paths.iter().enumerate() {
        let Some(&rect) = layout.pinned_rects.get(i) else {
            continue;
        };
        let active = *current_path == *pin_path;
        let hovered = state.hover_pinned == Some(i);
        let is_drop = matches!(state.drop_target, Some(DropTarget::SidebarPinned { index, .. }) if index == i);
        if is_drop {
            d2d.fill_rounded(rect, 6.0, pal.accent_soft);
            d2d.stroke_rounded(rect, 6.0, 1.5, pal.accent);
        } else if active {
            d2d.fill_rounded(rect, 6.0, pal.accent_soft);
            d2d.fill_rounded(
                RectF::new(rect.x + 2.0, rect.y + 6.0, 3.0, rect.h - 12.0),
                1.5,
                pal.accent,
            );
        } else if hovered {
            d2d.fill_rounded(rect, 6.0, pal.row_hover_bg);
        }
        d2d.draw_file_icon(
            rect.x + 10.0,
            rect.y + 7.0,
            16.0,
            snappy_core::FileKind::Folder,
            if active {
                pal.accent
            } else {
                [0.96, 0.78, 0.28, 1.0]
            },
            pal.sidebar_bg,
        );
        let label = pin_path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| pin_path.display().to_string());
        d2d.draw_text(
            &label,
            RectF::new(rect.x + 34.0, rect.y, rect.w - 40.0, rect.h),
            if active {
                &d2d.font_ui_bold
            } else {
                &d2d.font_ui
            },
            if active {
                pal.text_primary
            } else {
                pal.text_secondary
            },
        );
    }

    if let Some(first_drive_rect) = layout.drive_rects.first() {
        d2d.draw_text(
            "DRIVES",
            RectF::new(
                14.0,
                first_drive_rect.y - 22.0,
                layout.sidebar.w - 24.0,
                18.0,
            ),
            &d2d.font_small,
            pal.text_muted,
        );
    }

    for (i, drive) in state.drives.iter().enumerate() {
        let Some(&rect) = layout.drive_rects.get(i) else {
            continue;
        };
        if rect.bottom() > layout.sidebar.bottom() {
            break;
        }
        let active = *current_path == drive.root;
        let hovered = state.hover_drive == Some(i);
        let is_drop =
            matches!(state.drop_target, Some(DropTarget::SidebarDrive { index, .. }) if index == i);

        if is_drop {
            d2d.fill_rounded(rect, 6.0, pal.accent_soft);
            d2d.stroke_rounded(rect, 6.0, 1.5, pal.accent);
        } else if active {
            d2d.fill_rounded(rect, 6.0, pal.accent_soft);
        } else if hovered {
            d2d.fill_rounded(rect, 6.0, pal.row_hover_bg);
        }

        let title = format!("{} ({})", drive.label, drive.letter);
        d2d.draw_text(
            &title,
            RectF::new(rect.x + 10.0, rect.y + 4.0, rect.w - 20.0, 18.0),
            &d2d.font_ui,
            if active || is_drop {
                pal.text_primary
            } else {
                pal.text_secondary
            },
        );

        let bar = RectF::new(rect.x + 10.0, rect.y + 25.0, rect.w - 20.0, 4.5);
        d2d.fill_rounded(bar, 2.2, pal.capacity_track);
        let fill_color = if drive.used_ratio > 0.88 {
            pal.capacity_warn
        } else {
            pal.capacity_fill
        };
        d2d.fill_rounded(
            RectF::new(bar.x, bar.y, (bar.w * drive.used_ratio).max(2.0), bar.h),
            2.2,
            fill_color,
        );

        let sub = format!("{} free", format_bytes(drive.free_bytes));
        d2d.draw_text(
            &sub,
            RectF::new(rect.x + 10.0, rect.y + 30.0, rect.w - 20.0, 13.0),
            &d2d.font_small,
            pal.text_muted,
        );
    }
}

fn column_label(col: SortColumn) -> &'static str {
    match col {
        SortColumn::Name => "Name",
        SortColumn::Modified => "Date modified",
        SortColumn::Type => "Type",
        SortColumn::Size => "Size",
    }
}

fn draw_pane(
    d2d: &D2dContext,
    state: &AppState,
    pane_layout: &PaneLayout,
    pane_id: PaneId,
    thumbs_to_request: &mut Vec<(PathBuf, String)>,
) {
    let pal = state.palette;
    let tab = state.pane(pane_id);
    let is_active_pane = state.active_pane == pane_id;
    let mode = state.config.view_mode;

    d2d.fill_rect(pane_layout.area, pal.surface_bg);

    if pane_layout.path_strip.h > 0.0 {
        let strip = pane_layout.path_strip;
        let is_indexed = tab.index_mode.is_some();
        d2d.fill_rect(
            strip,
            if is_indexed {
                pal.accent_soft
            } else if is_active_pane {
                pal.tab_active_bg
            } else {
                pal.sidebar_bg
            },
        );
        if is_active_pane || is_indexed {
            d2d.fill_rect(RectF::new(strip.x, strip.y, strip.w, 2.0), pal.accent);
        }
        let strip_str = match tab.index_mode {
            Some(snappy_index::IndexMode::RecursiveSearch) => {
                if tab.loading {
                    format!(
                        "Searching '{}' in {}… (Esc to cancel)",
                        tab.search_query,
                        tab.path.display()
                    )
                } else {
                    format!(
                        "Search '{}'  •  {}{} match(es)  •  {} scanned in {:.0} ms  •  Esc to exit",
                        tab.search_query,
                        format_count(tab.filtered.len()),
                        if tab.search_truncated { "+" } else { "" },
                        format_count(tab.search_scanned),
                        tab.load_ms
                    )
                }
            }
            Some(snappy_index::IndexMode::FlatView) => {
                if tab.loading {
                    format!(
                        "Flattening subfolders in {}… (Esc to cancel)",
                        tab.path.display()
                    )
                } else {
                    format!(
                        "Flat View (Branch)  •  {}{} files in {:.0} ms  •  Ctrl+Shift+B or Esc to exit",
                        format_count(tab.filtered.len()),
                        if tab.search_truncated { "+" } else { "" },
                        tab.load_ms
                    )
                }
            }
            None => tab.path.display().to_string(),
        };
        d2d.draw_text(
            &strip_str,
            RectF::new(
                strip.x + 12.0,
                strip.y + 1.0,
                (strip.w - 24.0).max(20.0),
                strip.h - 2.0,
            ),
            if is_active_pane || is_indexed {
                &d2d.font_ui_bold
            } else {
                &d2d.font_small
            },
            if is_indexed {
                pal.accent
            } else if is_active_pane {
                pal.text_primary
            } else {
                pal.text_muted
            },
        );
        d2d.draw_line(
            strip.x,
            strip.bottom() - 0.5,
            strip.right(),
            strip.bottom() - 0.5,
            1.0,
            pal.border_subtle,
        );
    }

    let Some(rt) = d2d.target.clone() else {
        return;
    };

    let active_resize_col = match state.drag_mode {
        DragMode::ColumnResize { col_idx, .. } => Some(col_idx),
        _ => None,
    };

    // Column Headers (Details View only)
    if mode == ViewMode::Details && pane_layout.header.h > 0.0 {
        d2d.fill_rect(pane_layout.header, pal.toolbar_bg);
        d2d.draw_line(
            pane_layout.header.x,
            pane_layout.header.bottom() - 0.5,
            pane_layout.header.right(),
            pane_layout.header.bottom() - 0.5,
            1.0,
            pal.border_subtle,
        );

        let header_clip = RectF::new(
            pane_layout.header.x,
            pane_layout.header.y,
            pane_layout.viewport.w,
            pane_layout.header.h,
        );
        let header_clip_d2d = to_d2d_rect(header_clip);
        unsafe {
            rt.PushAxisAlignedClip(&header_clip_d2d, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        let reorder_info = match state.drag_mode {
            DragMode::ColumnReorder {
                pane,
                col_idx,
                current_x,
                grab_offset_x,
                drop_slot,
            } if pane == pane_id => Some((col_idx, current_x, grab_offset_x, drop_slot)),
            _ => None,
        };

        for col in &pane_layout.columns {
            let is_dragged = reorder_info
                .map(|(idx, _, _, _)| idx == col.index)
                .unwrap_or(false);
            let is_hovered = state.hover_col_header == Some((pane_id, col.index))
                && state.hover_col_divider.is_none()
                && reorder_info.is_none()
                && active_resize_col.is_none();

            if is_hovered {
                d2d.fill_rect(
                    RectF::new(col.rect.x, col.rect.y, col.rect.w, col.rect.h - 1.0),
                    pal.row_hover_bg,
                );
            } else if is_dragged {
                d2d.fill_rect(
                    RectF::new(col.rect.x, col.rect.y, col.rect.w, col.rect.h - 1.0),
                    pal.accent_soft,
                );
            }

            let right_align = col.kind == SortColumn::Size;
            draw_col_header(
                d2d,
                pal,
                col.rect,
                column_label(col.kind),
                col.kind,
                tab.sort_col,
                tab.sort_dir,
                right_align,
                is_dragged,
            );

            let div_active = active_resize_col == Some(col.index)
                || state.hover_col_divider == Some((pane_id, col.index));
            let div_color = if div_active {
                pal.accent
            } else {
                pal.border_subtle
            };
            let div_w = if div_active { 2.0 } else { 1.0 };
            d2d.draw_line(
                col.rect.right() - 0.5,
                col.rect.y + 5.0,
                col.rect.right() - 0.5,
                col.rect.bottom() - 5.0,
                div_w,
                div_color,
            );
        }

        if let Some((drag_idx, cur_x, grab_off, drop_slot)) = reorder_info {
            if let Some(src) = pane_layout.columns.get(drag_idx) {
                let drop_x = if drop_slot == 0 {
                    pane_layout
                        .columns
                        .first()
                        .map(|c| c.rect.x + 1.5)
                        .unwrap_or(pane_layout.header.x + 1.5)
                } else if let Some(prev) = pane_layout.columns.get(drop_slot - 1) {
                    prev.rect.right()
                } else {
                    pane_layout.header.right() - 2.0
                };

                d2d.fill_rect(
                    RectF::new(
                        drop_x - 1.25,
                        pane_layout.header.y + 2.0,
                        2.5,
                        pane_layout.header.h - 4.0,
                    ),
                    pal.accent,
                );
                d2d.fill_rounded(
                    RectF::new(drop_x - 3.5, pane_layout.header.y + 1.0, 7.0, 4.0),
                    1.5,
                    pal.accent,
                );
                d2d.fill_rounded(
                    RectF::new(drop_x - 3.5, pane_layout.header.bottom() - 5.0, 7.0, 4.0),
                    1.5,
                    pal.accent,
                );

                let ghost_x = (cur_x - grab_off).clamp(
                    pane_layout.header.x,
                    pane_layout.viewport.right() - src.rect.w.min(pane_layout.viewport.w),
                );
                let ghost = RectF::new(ghost_x, src.rect.y + 2.0, src.rect.w, src.rect.h - 4.0);
                d2d.fill_rounded(ghost, 5.0, pal.menu_bg);
                d2d.stroke_rounded(ghost, 5.0, 1.2, pal.accent);
                draw_col_header(
                    d2d,
                    pal,
                    ghost,
                    column_label(src.kind),
                    src.kind,
                    tab.sort_col,
                    tab.sort_dir,
                    src.kind == SortColumn::Size,
                    false,
                );
            }
        }

        unsafe {
            rt.PopAxisAlignedClip();
        }
    }

    if let Some(err) = &tab.error {
        d2d.draw_text(
            err,
            pane_layout.viewport.inset(20.0, 20.0),
            &d2d.font_doc_wrap,
            pal.danger,
        );
        return;
    }

    if tab.loading && tab.filtered.is_empty() {
        d2d.draw_text(
            "Loading…",
            pane_layout.viewport.inset(20.0, 18.0),
            &d2d.font_ui,
            pal.text_muted,
        );
        return;
    }

    if tab.filtered.is_empty() {
        let empty_msg = if tab.filter_text.is_empty() {
            "This folder is empty."
        } else {
            "No files match the current filter."
        };
        d2d.draw_text(
            empty_msg,
            pane_layout.viewport.inset(20.0, 18.0),
            &d2d.font_ui,
            pal.text_muted,
        );
        return;
    }

    let clip_rect = to_d2d_rect(pane_layout.viewport);
    unsafe {
        rt.PushAxisAlignedClip(&clip_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }

    match mode {
        ViewMode::Details => {
            let first_row = (tab.scroll_y / ROW_H).floor().max(0.0) as usize;
            let visible_rows = (pane_layout.viewport.h / ROW_H).ceil() as usize + 2;
            let last_row = (first_row + visible_rows).min(tab.filtered.len());

            for row in first_row..last_row {
                let entry_idx = tab.filtered[row];
                let entry = &tab.entries[entry_idx];
                let ry = pane_layout.viewport.y + row as f32 * ROW_H - tab.scroll_y;
                let row_rect = RectF::new(
                    pane_layout.viewport.x + 6.0,
                    ry + 1.0,
                    pane_layout.viewport.w - 12.0,
                    ROW_H - 2.0,
                );

                let is_selected = tab.selected.contains(&entry_idx);
                let is_focused = tab.focused_row == Some(row) && is_active_pane;
                let is_hovered = state.hover_row == Some((pane_id, row));
                let is_drop_folder = matches!(
                    state.drop_target,
                    Some(DropTarget::FolderItem { pane, row: dr, .. }) if pane == pane_id && dr == row
                );

                if is_drop_folder {
                    d2d.fill_rounded(row_rect, 5.0, pal.accent_soft);
                    d2d.stroke_rounded(row_rect, 5.0, 1.5, pal.accent);
                } else if is_selected {
                    let mut sel_bg = pal.row_selected_bg;
                    if !is_active_pane {
                        sel_bg[3] *= 0.45;
                    }
                    d2d.fill_rounded(row_rect, 5.0, sel_bg);
                    if is_focused {
                        d2d.stroke_rounded(row_rect, 5.0, 1.0, pal.row_selected_border);
                    }
                } else if is_hovered {
                    d2d.fill_rounded(row_rect, 5.0, pal.row_hover_bg);
                } else if is_focused {
                    d2d.stroke_rounded(row_rect, 5.0, 1.0, pal.border_subtle);
                }

                for col in &pane_layout.columns {
                    if col.rect.right() < pane_layout.viewport.x
                        || col.rect.x > pane_layout.viewport.right()
                    {
                        continue;
                    }
                    match col.kind {
                        SortColumn::Name => {
                            let mut icon_color = pal.icon_color(entry.kind);
                            if entry.is_hidden {
                                icon_color[3] *= 0.55;
                            }
                            d2d.draw_file_icon(
                                col.rect.x + 12.0,
                                ry + 7.0,
                                16.0,
                                entry.kind,
                                icon_color,
                                pal.surface_bg,
                            );

                            let mut name_color = pal.text_primary;
                            if entry.is_hidden {
                                name_color[3] = 0.55;
                            }
                            let tag = state.tag_store.get(&entry.path);
                            let name_offset = if tag != snappy_tools::TagColor::None {
                                d2d.fill_rounded(
                                    RectF::new(col.rect.x + 36.0, ry + 11.0, 8.0, 8.0),
                                    4.0,
                                    tag.rgba(),
                                );
                                50.0
                            } else {
                                36.0
                            };
                            d2d.draw_text(
                                &entry.name,
                                RectF::new(
                                    col.rect.x + name_offset,
                                    ry,
                                    (col.rect.w - name_offset - 28.0).max(8.0),
                                    ROW_H,
                                ),
                                &d2d.font_ui,
                                name_color,
                            );
                            if state.config.dev_mode {
                                if let Some(badge) = state.git_status.badges.get(&entry.name_lower)
                                {
                                    let bcol = match badge {
                                        snappy_tools::GitBadge::Modified => [0.96, 0.72, 0.24, 1.0],
                                        snappy_tools::GitBadge::Added => [0.30, 0.84, 0.50, 1.0],
                                        snappy_tools::GitBadge::Untracked => {
                                            [0.46, 0.78, 0.98, 1.0]
                                        }
                                        snappy_tools::GitBadge::Deleted => [0.95, 0.36, 0.40, 1.0],
                                        snappy_tools::GitBadge::Renamed => [0.76, 0.54, 0.98, 1.0],
                                        snappy_tools::GitBadge::Conflict => [1.0, 0.30, 0.30, 1.0],
                                    };
                                    d2d.draw_text(
                                        badge.short_code(),
                                        RectF::new(col.rect.right() - 22.0, ry, 18.0, ROW_H),
                                        &d2d.font_ui_bold,
                                        bcol,
                                    );
                                }
                            }
                        }
                        SortColumn::Modified => {
                            d2d.draw_text(
                                &entry.modified_str,
                                RectF::new(
                                    col.rect.x + 8.0,
                                    ry,
                                    (col.rect.w - 14.0).max(8.0),
                                    ROW_H,
                                ),
                                &d2d.font_small,
                                pal.text_secondary,
                            );
                        }
                        SortColumn::Type => {
                            d2d.draw_text(
                                &entry.type_label,
                                RectF::new(
                                    col.rect.x + 8.0,
                                    ry,
                                    (col.rect.w - 14.0).max(8.0),
                                    ROW_H,
                                ),
                                &d2d.font_small,
                                pal.text_secondary,
                            );
                        }
                        SortColumn::Size => {
                            let show_sizes = state.config.show_folder_sizes;
                            let folder_computed =
                                entry.is_dir && tab.folder_sizes.contains_key(&entry.path);
                            let show_bar = (show_sizes || tab.index_mode.is_some())
                                && tab.max_item_size > 0
                                && entry.size > 0
                                && (!entry.is_dir || folder_computed);

                            if show_bar {
                                let ratio = (entry.size as f64 / tab.max_item_size as f64)
                                    .clamp(0.02, 1.0)
                                    as f32;
                                let bar_max_w = (col.rect.w - 16.0).max(8.0);
                                let bar_w = bar_max_w * ratio;
                                d2d.fill_rounded(
                                    RectF::new(
                                        col.rect.x + 6.0 + (bar_max_w - bar_w),
                                        ry + 5.0,
                                        bar_w,
                                        ROW_H - 10.0,
                                    ),
                                    3.0,
                                    pal.accent_soft,
                                );
                            }

                            if !entry.is_dir {
                                let size_str = format_bytes(entry.size);
                                d2d.draw_text(
                                    &size_str,
                                    RectF::new(
                                        col.rect.x + 4.0,
                                        ry,
                                        (col.rect.w - 14.0).max(8.0),
                                        ROW_H,
                                    ),
                                    &d2d.font_ui_right,
                                    pal.text_secondary,
                                );
                            } else if show_sizes {
                                let size_str = if folder_computed {
                                    format_bytes(entry.size)
                                } else {
                                    "…".to_string()
                                };
                                d2d.draw_text(
                                    &size_str,
                                    RectF::new(
                                        col.rect.x + 4.0,
                                        ry,
                                        (col.rect.w - 14.0).max(8.0),
                                        ROW_H,
                                    ),
                                    &d2d.font_ui_right,
                                    if folder_computed {
                                        pal.accent
                                    } else {
                                        pal.text_muted
                                    },
                                );
                            }
                        }
                    }
                }
            }

            if let Some(res_idx) = active_resize_col {
                if let Some(col) = pane_layout.columns.get(res_idx) {
                    d2d.draw_line(
                        col.rect.right() - 0.5,
                        pane_layout.viewport.y,
                        col.rect.right() - 0.5,
                        pane_layout.viewport.bottom(),
                        1.0,
                        pal.accent_soft,
                    );
                }
            }
        }
        ViewMode::Columns => {
            let (col1, col2, col3) = pane_layout.miller_columns();
            // Column borders
            d2d.draw_line(
                col1.right(),
                col1.y,
                col1.right(),
                col1.bottom(),
                1.0,
                pal.border_subtle,
            );
            d2d.draw_line(
                col2.right(),
                col2.y,
                col2.right(),
                col2.bottom(),
                1.0,
                pal.border_subtle,
            );

            let max_rows = ((col1.h / ROW_H).floor() as usize).max(1);
            // Col 1: Parent directory
            for (i, e) in state
                .miller_parent_entries
                .iter()
                .take(max_rows)
                .enumerate()
            {
                let ry = col1.y + i as f32 * ROW_H;
                let r = RectF::new(col1.x + 4.0, ry + 1.0, (col1.w - 8.0).max(8.0), ROW_H - 2.0);
                if e.path == tab.path {
                    d2d.fill_rounded(r, 5.0, pal.accent_soft);
                }
                d2d.draw_file_icon(
                    col1.x + 10.0,
                    ry + 7.0,
                    15.0,
                    e.kind,
                    pal.icon_color(e.kind),
                    pal.surface_bg,
                );
                d2d.draw_text(
                    &e.name,
                    RectF::new(col1.x + 31.0, ry, (col1.w - 38.0).max(8.0), ROW_H),
                    &d2d.font_small,
                    if e.path == tab.path {
                        pal.accent
                    } else {
                        pal.text_secondary
                    },
                );
            }

            // Col 2: Current directory
            let first_row = (tab.scroll_y / ROW_H).floor().max(0.0) as usize;
            let vis = (col2.h / ROW_H).ceil() as usize + 1;
            let last_row = (first_row + vis).min(tab.filtered.len());
            for row in first_row..last_row {
                let entry_idx = tab.filtered[row];
                let e = &tab.entries[entry_idx];
                let ry = col2.y + row as f32 * ROW_H - tab.scroll_y;
                let r = RectF::new(col2.x + 4.0, ry + 1.0, (col2.w - 8.0).max(8.0), ROW_H - 2.0);
                let is_sel = tab.selected.contains(&entry_idx);
                let is_foc = tab.focused_row == Some(row) && is_active_pane;
                if is_sel || is_foc {
                    d2d.fill_rounded(r, 5.0, pal.row_selected_bg);
                }
                d2d.draw_file_icon(
                    col2.x + 10.0,
                    ry + 7.0,
                    15.0,
                    e.kind,
                    pal.icon_color(e.kind),
                    pal.surface_bg,
                );
                let suffix = if e.is_dir { "  ›" } else { "" };
                d2d.draw_text(
                    &format!("{}{suffix}", e.name),
                    RectF::new(col2.x + 31.0, ry, (col2.w - 38.0).max(8.0), ROW_H),
                    &d2d.font_ui,
                    pal.text_primary,
                );
            }

            // Col 3: Child folder peek
            if state.miller_child_entries.is_empty() {
                let hint = if state.miller_child_path.is_some() {
                    "(Empty folder)"
                } else {
                    "Select a folder to peek"
                };
                d2d.draw_text(
                    hint,
                    RectF::new(col3.x + 12.0, col3.y + 12.0, (col3.w - 20.0).max(8.0), 24.0),
                    &d2d.font_small,
                    pal.text_muted,
                );
            } else {
                for (i, e) in state.miller_child_entries.iter().take(max_rows).enumerate() {
                    let ry = col3.y + i as f32 * ROW_H;
                    d2d.draw_file_icon(
                        col3.x + 10.0,
                        ry + 7.0,
                        15.0,
                        e.kind,
                        pal.icon_color(e.kind),
                        pal.surface_bg,
                    );
                    d2d.draw_text(
                        &e.name,
                        RectF::new(col3.x + 31.0, ry, (col3.w - 38.0).max(8.0), ROW_H),
                        &d2d.font_small,
                        pal.text_secondary,
                    );
                }
            }
        }
        ViewMode::Grid => {
            let cols = pane_layout.grid_cols();
            let first_grid_row =
                ((tab.scroll_y - GRID_PAD).max(0.0) / GRID_CELL_H).floor() as usize;
            let visible_grid_rows = (pane_layout.viewport.h / GRID_CELL_H).ceil() as usize + 2;
            let start_idx = first_grid_row * cols;
            let end_idx = ((first_grid_row + visible_grid_rows) * cols).min(tab.filtered.len());

            for idx in start_idx..end_idx {
                let entry_idx = tab.filtered[idx];
                let entry = &tab.entries[entry_idx];
                let card = pane_layout.grid_cell_rect(idx, tab.scroll_y);

                let is_selected = tab.selected.contains(&entry_idx);
                let is_focused = tab.focused_row == Some(idx) && is_active_pane;
                let is_hovered = state.hover_row == Some((pane_id, idx));
                let is_drop_folder = matches!(
                    state.drop_target,
                    Some(DropTarget::FolderItem { pane, row: dr, .. }) if pane == pane_id && dr == idx
                );

                if is_drop_folder {
                    d2d.fill_rounded(card, 8.0, pal.accent_soft);
                    d2d.stroke_rounded(card, 8.0, 1.5, pal.accent);
                } else if is_selected {
                    let mut sel_bg = pal.row_selected_bg;
                    if !is_active_pane {
                        sel_bg[3] *= 0.45;
                    }
                    d2d.fill_rounded(card, 8.0, sel_bg);
                    if is_focused {
                        d2d.stroke_rounded(card, 8.0, 1.2, pal.row_selected_border);
                    }
                } else if is_hovered {
                    d2d.fill_rounded(card, 8.0, pal.row_hover_bg);
                } else {
                    d2d.fill_rounded(
                        card,
                        8.0,
                        [
                            pal.toolbar_bg[0],
                            pal.toolbar_bg[1],
                            pal.toolbar_bg[2],
                            0.45,
                        ],
                    );
                }

                // Thumbnail / Icon area (top 76px)
                let thumb_box = RectF::new(card.x + 8.0, card.y + 8.0, card.w - 16.0, 72.0);
                if let Some(bmp) = d2d.get_thumbnail(&entry.path) {
                    let sz = unsafe { bmp.GetSize() };
                    let bw = sz.width.max(1.0);
                    let bh = sz.height.max(1.0);
                    let scale = (thumb_box.w / bw).min(thumb_box.h / bh);
                    let dw = bw * scale;
                    let dh = bh * scale;
                    let dst = RectF::new(
                        thumb_box.x + (thumb_box.w - dw) * 0.5,
                        thumb_box.y + (thumb_box.h - dh) * 0.5,
                        dw,
                        dh,
                    );
                    d2d.draw_bitmap(bmp, dst);
                    d2d.stroke_rounded(dst, 3.0, 1.0, pal.border_subtle);
                } else {
                    if !entry.is_dir && snappy_preview::is_thumb_image_ext(&entry.extension) {
                        thumbs_to_request.push((entry.path.clone(), entry.extension.clone()));
                    }
                    let mut icon_color = pal.icon_color(entry.kind);
                    if entry.is_hidden {
                        icon_color[3] *= 0.55;
                    }
                    let icon_sz = 44.0;
                    d2d.draw_file_icon(
                        thumb_box.x + (thumb_box.w - icon_sz) * 0.5,
                        thumb_box.y + (thumb_box.h - icon_sz) * 0.5,
                        icon_sz,
                        entry.kind,
                        icon_color,
                        pal.surface_bg,
                    );
                }

                // Centered 2-line filename label
                let tag = state.tag_store.get(&entry.path);
                if tag != snappy_tools::TagColor::None {
                    d2d.fill_rounded(
                        RectF::new(card.right() - 16.0, card.y + 8.0, 9.0, 9.0),
                        4.5,
                        tag.rgba(),
                    );
                }
                let label_rect = RectF::new(card.x + 6.0, card.y + 84.0, card.w - 12.0, 32.0);
                let mut name_color = pal.text_primary;
                if entry.is_hidden {
                    name_color[3] = 0.55;
                }
                d2d.draw_text(&entry.name, label_rect, &d2d.font_grid_label, name_color);
            }
        }
    }

    unsafe {
        rt.PopAxisAlignedClip();
    }

    // Marquee rubber-band selection overlay
    if let DragMode::MarqueeSelect {
        pane,
        start_x,
        start_y,
        current_x,
        current_y,
        ..
    } = state.drag_mode
    {
        if pane == pane_id {
            let x0 = start_x.min(current_x);
            let y0 = start_y.min(current_y);
            let w = (start_x - current_x).abs();
            let h = (start_y - current_y).abs();
            let mr = RectF::new(x0, y0, w, h);
            let mut fill = pal.accent;
            fill[3] = 0.16;
            d2d.fill_rect(mr, fill);
            d2d.stroke_rounded(mr, 1.0, 1.0, pal.accent);
        }
    }

    // Highlight pane root if dragging files directly onto this pane
    if matches!(state.drop_target, Some(DropTarget::PaneRoot { pane, .. }) if pane == pane_id) {
        d2d.stroke_rounded(pane_layout.viewport.inset(2.0, 2.0), 6.0, 2.0, pal.accent);
    }

    // Minimalist Scrollbar Thumb
    let content_h = pane_layout.content_height(mode, tab.filtered.len());
    if content_h > pane_layout.viewport.h {
        let ratio = (pane_layout.viewport.h / content_h).clamp(0.05, 1.0);
        let thumb_h = (pane_layout.scrollbar_track.h * ratio).max(28.0);
        let max_scroll = (content_h - pane_layout.viewport.h).max(1.0);
        let scroll_pct = (tab.scroll_y / max_scroll).clamp(0.0, 1.0);
        let thumb_y =
            pane_layout.scrollbar_track.y + scroll_pct * (pane_layout.scrollbar_track.h - thumb_h);
        d2d.fill_rounded(
            RectF::new(pane_layout.scrollbar_track.x + 3.0, thumb_y, 6.0, thumb_h),
            3.0,
            pal.scrollbar_thumb,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_col_header(
    d2d: &D2dContext,
    pal: snappy_core::ThemePalette,
    rect: RectF,
    label: &str,
    col: SortColumn,
    active_col: SortColumn,
    dir: SortDirection,
    right_align: bool,
    dimmed: bool,
) {
    let text = if col == active_col {
        match dir {
            SortDirection::Ascending => format!("{label} ▲"),
            SortDirection::Descending => format!("{label} ▼"),
        }
    } else {
        label.to_string()
    };
    let text_rect = RectF::new(rect.x + 10.0, rect.y, (rect.w - 20.0).max(8.0), rect.h);
    let fmt = if right_align {
        &d2d.font_small_right
    } else {
        &d2d.font_small
    };
    let mut color = if col == active_col {
        pal.text_primary
    } else {
        pal.text_muted
    };
    if dimmed {
        color[3] *= 0.45;
    }
    d2d.draw_text(&text, text_rect, fmt, color);
}

fn draw_preview_panel(
    d2d: &D2dContext,
    state: &AppState,
    layout: &UiLayout,
    pdf_pages_to_request: &mut Vec<usize>,
    observed_pdf_page: &mut Option<(usize, f32)>,
) {
    let pal = state.palette;
    d2d.fill_rect(layout.preview_panel, pal.preview_bg);
    let prev_split_active = state.drag_mode == DragMode::PreviewSplit
        || layout
            .preview_splitter
            .contains(state.hover_pos.0, state.hover_pos.1);
    d2d.draw_line(
        layout.preview_panel.x + 0.5,
        layout.preview_panel.y,
        layout.preview_panel.x + 0.5,
        layout.preview_panel.bottom(),
        if prev_split_active { 2.0 } else { 1.0 },
        if prev_split_active {
            pal.accent
        } else {
            pal.border_subtle
        },
    );

    if state.preview_loading && state.preview_data.is_none() {
        d2d.draw_text(
            "Generating independent preview…",
            layout.preview_panel.inset(18.0, 22.0),
            &d2d.font_ui,
            pal.text_muted,
        );
        return;
    }

    let Some(preview) = &state.preview_data else {
        d2d.draw_text(
            "Select any file to preview\n(Images, Visual PDF, Syntax Code,\nWord DOCX, Excel XLSX, PPTX, ZIP, Hex)\n\nCtrl+K: Command Palette\nCtrl+2: Grid Thumbnail View",
            layout.preview_panel.inset(20.0, 32.0),
            &d2d.font_doc_wrap,
            pal.text_muted,
        );
        return;
    };

    d2d.draw_text(
        &preview.meta.title,
        RectF::new(
            layout.preview_header.x + 16.0,
            layout.preview_header.y + 8.0,
            (layout.preview_header.w - 122.0).max(40.0),
            24.0,
        ),
        &d2d.font_title,
        pal.text_primary,
    );

    if preview.content.plain_text_for_copy().is_some() {
        draw_pager_btn(
            d2d,
            state,
            layout.preview_find_btn,
            "Find",
            state.preview_find_open,
        );
        draw_pager_btn(d2d, state, layout.preview_copy_btn, "Copy", true);
    }

    let body_rect = if state.preview_find_open && preview.content.plain_text_for_copy().is_some() {
        let fb = layout.preview_find_bar;
        d2d.fill_rect(fb, pal.toolbar_bg);
        d2d.draw_line(
            fb.x,
            fb.bottom() - 0.5,
            fb.right(),
            fb.bottom() - 0.5,
            1.0,
            pal.border_subtle,
        );
        let input_r = RectF::new(fb.x + 10.0, fb.y + 5.0, (fb.w - 20.0).max(60.0), 24.0);
        d2d.fill_rounded(input_r, 5.0, pal.input_bg);
        d2d.stroke_rounded(input_r, 5.0, 1.0, pal.accent);
        let disp = if state.preview_find_edit.buf.is_empty() {
            "Find in preview… (Esc to close)".to_string()
        } else {
            state.preview_find_edit.display_string()
        };
        d2d.draw_text(
            &disp,
            input_r.inset(8.0, 0.0),
            &d2d.font_small,
            if state.preview_find_edit.buf.is_empty() {
                pal.text_muted
            } else {
                pal.text_primary
            },
        );
        RectF::new(
            layout.preview_body.x,
            layout.preview_body.y + fb.h,
            layout.preview_body.w,
            (layout.preview_body.h - fb.h).max(40.0),
        )
    } else {
        layout.preview_body
    };
    let find_q = if state.preview_find_open {
        state.preview_find_edit.buf.trim().to_ascii_lowercase()
    } else {
        String::new()
    };

    let sub = format!(
        "{}  •  {}  •  {:.1} ms",
        preview.meta.badge, preview.meta.size_str, preview.meta.parse_ms
    );
    d2d.draw_text(
        &sub,
        RectF::new(
            layout.preview_header.x + 16.0,
            layout.preview_header.y + 34.0,
            layout.preview_header.w - 32.0,
            18.0,
        ),
        &d2d.font_small,
        pal.accent,
    );

    d2d.draw_line(
        layout.preview_header.x + 14.0,
        layout.preview_header.bottom() - 0.5,
        layout.preview_header.right() - 14.0,
        layout.preview_header.bottom() - 0.5,
        1.0,
        pal.border_subtle,
    );

    let Some(rt) = &d2d.target else {
        return;
    };

    match &preview.content {
        PreviewContent::Image { width, height, .. } => {
            let canvas = RectF::new(
                layout.preview_body.x,
                layout.preview_body.y,
                layout.preview_body.w,
                (layout.preview_body.h - layout.pdf_pager_bar.h).max(40.0),
            );
            let clip = to_d2d_rect(canvas);
            unsafe {
                rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
            if let Some((gen, bmp)) = &d2d.preview_bitmap {
                if *gen == state.preview_data_gen && state.preview_data_gen == state.preview_gen {
                    let pad = 12.0;
                    let max_w = (canvas.w - pad * 2.0).max(32.0);
                    let iw = (*width).max(1) as f32;
                    let ih = (*height).max(1) as f32;
                    let base_scale = if state.preview_fit_page {
                        let max_h = (canvas.h - pad * 2.0).max(32.0);
                        (max_w / iw).min(max_h / ih).min(1.0)
                    } else {
                        (max_w / iw).min(1.0)
                    };
                    let scale = base_scale * state.preview_zoom;
                    let dw = iw * scale;
                    let dh = ih * scale;
                    let dx = canvas.x + (canvas.w - dw) * 0.5 + state.preview_pan_x;
                    let dy = if dh <= canvas.h - pad * 2.0 {
                        canvas.y + (canvas.h - dh) * 0.5 + state.preview_pan_y
                    } else {
                        canvas.y + pad - state.preview_scroll_y + state.preview_pan_y
                    };

                    let frame = RectF::new(dx - 2.0, dy - 2.0, dw + 4.0, dh + 4.0);
                    d2d.fill_rounded(frame, 6.0, pal.input_bg);
                    d2d.draw_bitmap_rotated(
                        bmp,
                        RectF::new(dx, dy, dw, dh),
                        state.preview_rotation_deg,
                    );
                    d2d.stroke_rounded(frame, 6.0, 1.0, pal.border_subtle);
                }
            }
            unsafe {
                rt.PopAxisAlignedClip();
            }
            draw_preview_bottom_bar(d2d, state, layout, None);
        }
        PreviewContent::PdfDocument {
            page_dimensions, ..
        } => {
            let canvas = RectF::new(
                layout.preview_body.x,
                layout.preview_body.y,
                layout.preview_body.w,
                (layout.preview_body.h - layout.pdf_pager_bar.h).max(40.0),
            );
            let total_pages = page_dimensions.len();
            let (rects, total_h) =
                AppState::pdf_page_rects(page_dimensions, canvas.w, state.preview_zoom);
            let max_scroll = (total_h - canvas.h).max(0.0);
            let scroll_y = state.preview_scroll_y.clamp(0.0, max_scroll);
            let view_mid = scroll_y + canvas.h * 0.35;

            let mut cur_page = 0usize;
            let mut last_visible_page = 0usize;

            let clip = to_d2d_rect(canvas);
            unsafe {
                rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }

            for (page_idx, &(y_top, dw, dh)) in rects.iter().enumerate() {
                let y_bot = y_top + dh;
                if y_top <= view_mid {
                    cur_page = page_idx;
                }
                if y_bot < scroll_y - 20.0 || y_top > scroll_y + canvas.h + 20.0 {
                    continue;
                }
                last_visible_page = page_idx;

                let dx = if dw <= canvas.w - 22.0 {
                    canvas.x + (canvas.w - 10.0 - dw) * 0.5
                } else {
                    canvas.x + 12.0 + state.preview_pan_x
                };
                let dy = canvas.y + y_top - scroll_y;
                let page_rect = RectF::new(dx, dy, dw, dh);

                // Clean white paper page elevation shadow
                d2d.fill_rounded(
                    RectF::new(dx + 2.0, dy + 3.0, dw, dh),
                    4.0,
                    [0.0, 0.0, 0.0, 0.26],
                );
                d2d.fill_rect(page_rect, [1.0, 1.0, 1.0, 1.0]);

                if let Some(bmp) = d2d.get_pdf_page(state.preview_data_gen, page_idx) {
                    d2d.draw_bitmap_rotated(bmp, page_rect, state.preview_rotation_deg);
                } else {
                    if !state.preview_loading && state.preview_data_gen == state.preview_gen {
                        pdf_pages_to_request.push(page_idx);
                    }
                    let ph_txt = format!("Rendering page {}…", page_idx + 1);
                    d2d.draw_text(
                        &ph_txt,
                        page_rect,
                        &d2d.font_ui_center,
                        [0.35, 0.38, 0.44, 1.0],
                    );
                }

                d2d.stroke_rounded(page_rect, 2.0, 1.0, pal.border_subtle);
            }

            // Prefetch 1 page ahead smoothly while reading.
            if !state.preview_loading
                && state.preview_data_gen == state.preview_gen
                && last_visible_page + 1 < total_pages
                && d2d
                    .get_pdf_page(state.preview_data_gen, last_visible_page + 1)
                    .is_none()
            {
                pdf_pages_to_request.push(last_visible_page + 1);
            }

            // Sleek Preview Scrollbar Thumb
            if total_h > canvas.h {
                let track_x = canvas.right() - 8.0;
                let ratio = (canvas.h / total_h).clamp(0.05, 1.0);
                let thumb_h = (canvas.h * ratio).max(28.0);
                let pct = (scroll_y / max_scroll.max(1.0)).clamp(0.0, 1.0);
                let thumb_y = canvas.y + pct * (canvas.h - thumb_h);
                d2d.fill_rounded(
                    RectF::new(track_x, thumb_y, 5.5, thumb_h),
                    2.75,
                    pal.scrollbar_thumb,
                );
            }

            unsafe {
                rt.PopAxisAlignedClip();
            }

            *observed_pdf_page = Some((cur_page, total_h));
            draw_preview_bottom_bar(d2d, state, layout, Some((cur_page, total_pages)));
        }
        PreviewContent::Code { lines, .. } => {
            let clip = to_d2d_rect(body_rect);
            unsafe {
                rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
            let line_h = 18.0f32;
            let gutter_w = 42.0f32;

            d2d.fill_rect(
                RectF::new(body_rect.x, body_rect.y, gutter_w, body_rect.h),
                pal.sidebar_bg,
            );
            d2d.draw_line(
                body_rect.x + gutter_w,
                body_rect.y,
                body_rect.x + gutter_w,
                body_rect.bottom(),
                1.0,
                pal.border_subtle,
            );

            let first = (state.preview_scroll_y / line_h).floor().max(0.0) as usize;
            let vis = (body_rect.h / line_h).ceil() as usize + 2;
            let last = (first + vis).min(lines.len());
            let code_x = body_rect.x + gutter_w + 10.0;
            let code_w = (body_rect.w - gutter_w - 18.0).max(20.0);

            for (idx, line) in lines.iter().enumerate().take(last).skip(first) {
                let ly = body_rect.y + 8.0 + idx as f32 * line_h - state.preview_scroll_y;
                if !find_q.is_empty() && line.text.to_ascii_lowercase().contains(&find_q) {
                    d2d.fill_rect(
                        RectF::new(
                            body_rect.x + gutter_w + 1.0,
                            ly,
                            body_rect.w - gutter_w - 2.0,
                            line_h,
                        ),
                        [0.98, 0.78, 0.24, 0.22],
                    );
                }
                let num_str = (idx + 1).to_string();
                d2d.draw_text(
                    &num_str,
                    RectF::new(body_rect.x + 2.0, ly, gutter_w - 8.0, line_h),
                    &d2d.font_small_right,
                    pal.text_muted,
                );
                d2d.draw_highlighted_line(line, code_x, ly, code_w, line_h, pal.text_primary);
            }

            unsafe {
                rt.PopAxisAlignedClip();
            }
        }
        PreviewContent::Table { headers, rows, .. } => {
            let clip = to_d2d_rect(body_rect);
            unsafe {
                rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
            let num_cols = headers.len().max(1);
            let col_w = ((body_rect.w - 12.0) / num_cols.min(6) as f32).clamp(76.0, 180.0);
            let hdr_h = 26.0f32;
            let row_h = 24.0f32;

            // Sticky header row
            d2d.fill_rect(
                RectF::new(body_rect.x, body_rect.y, body_rect.w, hdr_h),
                pal.toolbar_bg,
            );
            for (ci, h_txt) in headers.iter().enumerate() {
                let cx = body_rect.x + ci as f32 * col_w;
                if cx > body_rect.right() {
                    break;
                }
                d2d.draw_text(
                    h_txt,
                    RectF::new(cx + 8.0, body_rect.y, (col_w - 12.0).max(16.0), hdr_h),
                    &d2d.font_ui_bold,
                    pal.accent,
                );
                d2d.draw_line(
                    cx + col_w,
                    body_rect.y,
                    cx + col_w,
                    body_rect.bottom(),
                    1.0,
                    pal.border_subtle,
                );
            }
            d2d.draw_line(
                body_rect.x,
                body_rect.y + hdr_h,
                body_rect.right(),
                body_rect.y + hdr_h,
                1.0,
                pal.accent,
            );

            let first = (state.preview_scroll_y / row_h).floor().max(0.0) as usize;
            let vis = ((body_rect.h - hdr_h) / row_h).ceil() as usize + 2;
            let last = (first + vis).min(rows.len());
            for (r_idx, row) in rows.iter().enumerate().take(last).skip(first) {
                let ry = body_rect.y + hdr_h + r_idx as f32 * row_h - state.preview_scroll_y;
                if ry + row_h < body_rect.y + hdr_h {
                    continue;
                }
                let hit_find = !find_q.is_empty()
                    && row.iter().any(|c| c.to_ascii_lowercase().contains(&find_q));
                if hit_find {
                    d2d.fill_rect(
                        RectF::new(body_rect.x, ry, body_rect.w, row_h),
                        [0.98, 0.78, 0.24, 0.22],
                    );
                } else if r_idx % 2 == 1 {
                    d2d.fill_rect(
                        RectF::new(body_rect.x, ry, body_rect.w, row_h),
                        [0.5, 0.5, 0.5, 0.05],
                    );
                }
                for (ci, cell) in row.iter().enumerate() {
                    let cx = body_rect.x + ci as f32 * col_w;
                    if cx > body_rect.right() {
                        break;
                    }
                    d2d.draw_text(
                        cell,
                        RectF::new(cx + 8.0, ry, (col_w - 12.0).max(16.0), row_h),
                        &d2d.font_small,
                        pal.text_primary,
                    );
                }
            }
            unsafe {
                rt.PopAxisAlignedClip();
            }
        }
        PreviewContent::Markdown { blocks } => {
            let clip = to_d2d_rect(body_rect);
            unsafe {
                rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
            let mut y = body_rect.y + 12.0 - state.preview_scroll_y;
            let content_w = (body_rect.w - 32.0).max(40.0);
            for block in blocks {
                if y > body_rect.bottom() + 40.0 {
                    break;
                }
                match block {
                    snappy_preview::MdBlock::Heading { level, text } => {
                        let bh = match level {
                            1 => 30.0,
                            2 => 26.0,
                            _ => 22.0,
                        };
                        if y + bh >= body_rect.y {
                            d2d.draw_text(
                                text,
                                RectF::new(body_rect.x + 16.0, y, content_w, bh),
                                if *level == 1 {
                                    &d2d.font_title
                                } else {
                                    &d2d.font_ui_bold
                                },
                                if *level == 1 {
                                    pal.accent
                                } else {
                                    pal.text_primary
                                },
                            );
                            if *level <= 2 {
                                d2d.draw_line(
                                    body_rect.x + 16.0,
                                    y + bh - 2.0,
                                    body_rect.x + 16.0 + content_w,
                                    y + bh - 2.0,
                                    1.0,
                                    pal.border_subtle,
                                );
                            }
                        }
                        y += bh + 6.0;
                    }
                    snappy_preview::MdBlock::Paragraph(text) => {
                        let est_lines = ((text.chars().count() as f32 * 6.8) / content_w)
                            .ceil()
                            .max(1.0);
                        let bh = (est_lines * 18.0).min(180.0);
                        if y + bh >= body_rect.y {
                            if !find_q.is_empty() && text.to_ascii_lowercase().contains(&find_q) {
                                d2d.fill_rounded(
                                    RectF::new(body_rect.x + 12.0, y, content_w + 8.0, bh),
                                    4.0,
                                    [0.98, 0.78, 0.24, 0.20],
                                );
                            }
                            d2d.draw_text(
                                text,
                                RectF::new(body_rect.x + 16.0, y, content_w, bh),
                                &d2d.font_doc_wrap,
                                pal.text_primary,
                            );
                        }
                        y += bh + 8.0;
                    }
                    snappy_preview::MdBlock::Bullet(text) => {
                        let est_lines = ((text.chars().count() as f32 * 6.8)
                            / (content_w - 16.0).max(20.0))
                        .ceil()
                        .max(1.0);
                        let bh = (est_lines * 18.0).min(120.0);
                        if y + bh >= body_rect.y {
                            d2d.draw_text(
                                "•",
                                RectF::new(body_rect.x + 18.0, y, 14.0, 18.0),
                                &d2d.font_ui_bold,
                                pal.accent,
                            );
                            d2d.draw_text(
                                text,
                                RectF::new(body_rect.x + 32.0, y, (content_w - 16.0).max(20.0), bh),
                                &d2d.font_doc_wrap,
                                pal.text_primary,
                            );
                        }
                        y += bh + 4.0;
                    }
                    snappy_preview::MdBlock::Quote(text) => {
                        let est_lines = ((text.chars().count() as f32 * 6.8)
                            / (content_w - 18.0).max(20.0))
                        .ceil()
                        .max(1.0);
                        let bh = (est_lines * 18.0 + 6.0).min(140.0);
                        if y + bh >= body_rect.y {
                            d2d.fill_rect(RectF::new(body_rect.x + 16.0, y, 3.0, bh), pal.accent);
                            d2d.draw_text(
                                text,
                                RectF::new(
                                    body_rect.x + 28.0,
                                    y + 3.0,
                                    (content_w - 16.0).max(20.0),
                                    bh,
                                ),
                                &d2d.font_doc_wrap,
                                pal.text_secondary,
                            );
                        }
                        y += bh + 8.0;
                    }
                    snappy_preview::MdBlock::CodeBlock(code) => {
                        let lcnt = code.lines().count().clamp(1, 20) as f32;
                        let bh = lcnt * 16.5 + 12.0;
                        if y + bh >= body_rect.y {
                            d2d.fill_rounded(
                                RectF::new(body_rect.x + 16.0, y, content_w, bh),
                                6.0,
                                pal.sidebar_bg,
                            );
                            d2d.stroke_rounded(
                                RectF::new(body_rect.x + 16.0, y, content_w, bh),
                                6.0,
                                1.0,
                                pal.border_subtle,
                            );
                            d2d.draw_text(
                                code,
                                RectF::new(
                                    body_rect.x + 24.0,
                                    y + 6.0,
                                    (content_w - 16.0).max(20.0),
                                    bh - 10.0,
                                ),
                                &d2d.font_mono_wrap,
                                pal.text_primary,
                            );
                        }
                        y += bh + 10.0;
                    }
                    snappy_preview::MdBlock::Divider => {
                        if y + 10.0 >= body_rect.y {
                            d2d.draw_line(
                                body_rect.x + 16.0,
                                y + 5.0,
                                body_rect.x + 16.0 + content_w,
                                y + 5.0,
                                1.0,
                                pal.border_subtle,
                            );
                        }
                        y += 14.0;
                    }
                }
            }
            unsafe {
                rt.PopAxisAlignedClip();
            }
        }
        PreviewContent::Text { body, monospace } => {
            let clip = to_d2d_rect(body_rect);
            unsafe {
                rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
            let fmt = if *monospace {
                &d2d.font_mono_wrap
            } else {
                &d2d.font_doc_wrap
            };
            let text_rect = RectF::new(
                body_rect.x + 16.0,
                body_rect.y + 12.0 - state.preview_scroll_y,
                (body_rect.w - 32.0).max(40.0),
                (body_rect.h + state.preview_scroll_y + 4000.0).max(200.0),
            );
            d2d.draw_text(body, text_rect, fmt, pal.text_primary);
            unsafe {
                rt.PopAxisAlignedClip();
            }
        }
        PreviewContent::Error(err) => {
            d2d.draw_text(
                err,
                layout.preview_body.inset(16.0, 16.0),
                &d2d.font_doc_wrap,
                pal.danger,
            );
        }
    }
}

fn draw_preview_bottom_bar(
    d2d: &D2dContext,
    state: &AppState,
    layout: &UiLayout,
    pdf_pages: Option<(usize, usize)>,
) {
    let pal = state.palette;
    let bar = layout.pdf_pager_bar;
    d2d.fill_rect(bar, pal.toolbar_bg);
    d2d.draw_line(
        bar.x,
        bar.y + 0.5,
        bar.right(),
        bar.y + 0.5,
        1.0,
        pal.border_subtle,
    );

    if let Some((page_index, total_pages)) = pdf_pages {
        if total_pages > 1 {
            draw_pager_btn(d2d, state, layout.pdf_prev_btn, "‹ Prev", page_index > 0);
            draw_pager_btn(
                d2d,
                state,
                layout.pdf_next_btn,
                "Next ›",
                page_index + 1 < total_pages,
            );
            let label = format!("{} / {}", page_index + 1, total_pages);
            let label_rect = RectF::new(
                layout.pdf_prev_btn.right() + 2.0,
                bar.y,
                (layout.pdf_next_btn.x - layout.pdf_prev_btn.right() - 4.0).max(40.0),
                bar.h,
            );
            d2d.draw_text(&label, label_rect, &d2d.font_ui_center, pal.text_secondary);
        } else {
            d2d.draw_text(
                "1 / 1",
                RectF::new(bar.x + 12.0, bar.y, 70.0, bar.h),
                &d2d.font_small,
                pal.text_muted,
            );
        }
    } else if state.preview_zoom > 1.01 {
        d2d.draw_text(
            "Drag to pan",
            RectF::new(bar.x + 12.0, bar.y, 110.0, bar.h),
            &d2d.font_small,
            pal.text_muted,
        );
    }

    // Rotate (↻), Fit Mode (FitW/FitP) & Zoom controls (−  Fit / 100%  +)
    draw_pager_btn(d2d, state, layout.pdf_rotate_btn, "↻", true);
    draw_pager_btn(
        d2d,
        state,
        layout.pdf_fit_btn,
        if state.preview_fit_page {
            "FitP"
        } else {
            "FitW"
        },
        true,
    );
    draw_pager_btn(
        d2d,
        state,
        layout.pdf_zoom_out_btn,
        "−",
        state.preview_zoom > 0.51,
    );
    let pct = if (state.preview_zoom - 1.0).abs() < 0.02 {
        "Fit".to_string()
    } else {
        format!("{}%", (state.preview_zoom * 100.0).round() as i32)
    };
    draw_pager_btn(d2d, state, layout.pdf_zoom_reset_btn, &pct, true);
    draw_pager_btn(
        d2d,
        state,
        layout.pdf_zoom_in_btn,
        "+",
        state.preview_zoom < 2.99,
    );
}

fn draw_pager_btn(d2d: &D2dContext, state: &AppState, rect: RectF, label: &str, enabled: bool) {
    let pal = state.palette;
    let hovered = enabled && rect.contains(state.hover_pos.0, state.hover_pos.1);
    d2d.fill_rounded(
        rect,
        6.0,
        if hovered {
            pal.row_hover_bg
        } else {
            pal.input_bg
        },
    );
    d2d.stroke_rounded(
        rect,
        6.0,
        1.0,
        if hovered {
            pal.accent
        } else {
            pal.border_subtle
        },
    );
    d2d.draw_text(
        label,
        rect,
        &d2d.font_small,
        if !enabled {
            pal.text_muted
        } else if hovered {
            pal.text_primary
        } else {
            pal.text_secondary
        },
    );
}

fn draw_file_drag_badge(
    d2d: &D2dContext,
    state: &AppState,
    layout: &UiLayout,
    count: usize,
    x: f32,
    y: f32,
) {
    let pal = state.palette;
    let is_copy = unsafe {
        (windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(
            windows::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL.0 as i32,
        ) as u16
            & 0x8000)
            != 0
    };
    let verb = if is_copy { "Copy" } else { "Move" };
    let msg = if let Some(target) = &state.drop_target {
        format!("{verb} {count} item(s) → {}", target.label())
    } else {
        format!("{verb} {count} item(s)")
    };
    let bw = (msg.chars().count() as f32 * 7.4 + 28.0).clamp(140.0, 340.0);
    let bh = 28.0;
    let bx = (x + 14.0).min(layout.width - bw - 8.0);
    let by = (y + 14.0).min(layout.height - bh - 8.0);
    let rect = RectF::new(bx, by, bw, bh);
    d2d.fill_rounded(rect, 7.0, pal.menu_bg);
    d2d.stroke_rounded(rect, 7.0, 1.3, pal.accent);
    d2d.draw_text(&msg, rect, &d2d.font_ui_center, pal.text_primary);
}

fn draw_status_bar(d2d: &D2dContext, state: &AppState, layout: &UiLayout) {
    let pal = state.palette;
    d2d.fill_rect(layout.status_bar, pal.sidebar_bg);
    d2d.draw_line(
        0.0,
        layout.status_bar.y + 0.5,
        layout.width,
        layout.status_bar.y + 0.5,
        1.0,
        pal.border_subtle,
    );

    let tab = state.active();
    let total_str = format!("{} items", format_count(tab.filtered.len()));
    let sel = tab.selected_entries();
    let branch_suffix = if state.config.dev_mode {
        state
            .git_status
            .branch
            .as_deref()
            .map(|b| format!("   •   ⎇ {b}"))
            .unwrap_or_default()
    } else {
        String::new()
    };
    let transfer_suffix = if state.transfer_worker.has_active_jobs() {
        "   •   Transfers Active (Ctrl+J)"
    } else {
        ""
    };
    let admin_prefix = if state.is_elevated {
        "[Admin]   •   "
    } else {
        ""
    };
    let left_text = if !sel.is_empty() {
        let sel_bytes: u64 = sel.iter().filter(|e| !e.is_dir).map(|e| e.size).sum();
        if sel_bytes > 0 {
            format!(
                "{admin_prefix}{total_str}   •   {} selected ({}){branch_suffix}{transfer_suffix}   •   Ctrl+K",
                format_count(sel.len()),
                format_bytes(sel_bytes)
            )
        } else {
            format!(
                "{admin_prefix}{total_str}   •   {} selected{branch_suffix}{transfer_suffix}   •   Ctrl+K",
                format_count(sel.len())
            )
        }
    } else {
        format!("{admin_prefix}{total_str}{branch_suffix}{transfer_suffix}   •   Ctrl+K Commands")
    };

    d2d.draw_text(
        &left_text,
        RectF::new(
            14.0,
            layout.status_bar.y,
            layout.width * 0.42,
            layout.status_bar.h,
        ),
        &d2d.font_small,
        pal.text_secondary,
    );

    if let Some(info) = &state.update_available {
        let pill = layout.update_pill;
        let hovered = pill.contains(state.hover_pos.0, state.hover_pos.1);
        d2d.fill_rounded(
            pill,
            10.0,
            if hovered { pal.accent } else { pal.accent_soft },
        );
        d2d.stroke_rounded(pill, 10.0, 1.0, pal.accent);
        let label = if state.update_installing {
            "Downloading…".to_string()
        } else {
            format!("⬆ Update {}", info.tag)
        };
        d2d.draw_text(
            &label,
            pill,
            &d2d.font_small,
            if hovered {
                [0.05, 0.07, 0.10, 1.0]
            } else {
                pal.accent
            },
        );
    }

    if state.config.show_perf_hud {
        let hud = format!(
            "v{}  •  RAM: {:.1} MB  •  Scan: {:.1} ms  •  Frame: {:.2} ms",
            snappy_shell::APP_VERSION,
            state.ram_mb,
            tab.load_ms,
            state.last_render_ms
        );
        d2d.draw_text(
            &hud,
            RectF::new(
                layout.width * 0.56,
                layout.status_bar.y,
                layout.width * 0.44 - 14.0,
                layout.status_bar.h,
            ),
            &d2d.font_small_right,
            pal.text_muted,
        );
    }
}

fn draw_command_palette(d2d: &D2dContext, state: &AppState, layout: &UiLayout) {
    let pal = state.palette;
    let cp = &state.cmd_palette;
    let pl = &layout.palette;

    d2d.fill_rect(
        RectF::new(0.0, 0.0, layout.width, layout.height),
        [0.0, 0.0, 0.0, 0.36],
    );

    let visible_count = cp.filtered.len().min(pl.max_visible).max(1);
    let modal_h = 56.0 + visible_count as f32 * pl.row_h + 10.0;
    let modal = RectF::new(pl.modal.x, pl.modal.y, pl.modal.w, modal_h);

    d2d.fill_rounded(modal, 10.0, pal.menu_bg);
    d2d.stroke_rounded(modal, 10.0, 1.3, pal.accent);

    d2d.fill_rounded(pl.input, 6.0, pal.input_bg);
    d2d.stroke_rounded(pl.input, 6.0, 1.0, pal.border_subtle);
    let query_display = if cp.query.is_empty() {
        "> Type a command or folder name…".to_string()
    } else {
        format!("> {}|", cp.query)
    };
    d2d.draw_text(
        &query_display,
        pl.input.inset(10.0, 0.0),
        &d2d.font_ui,
        if cp.query.is_empty() {
            pal.text_muted
        } else {
            pal.text_primary
        },
    );

    if cp.filtered.is_empty() {
        d2d.draw_text(
            "No matching commands",
            RectF::new(pl.list.x + 12.0, pl.list.y, pl.list.w - 24.0, pl.row_h),
            &d2d.font_ui,
            pal.text_muted,
        );
        return;
    }

    let scroll_start = if cp.selected >= pl.max_visible {
        cp.selected + 1 - pl.max_visible
    } else {
        0
    };

    for (slot, &entry_idx) in cp
        .filtered
        .iter()
        .skip(scroll_start)
        .take(pl.max_visible)
        .enumerate()
    {
        let filtered_idx = scroll_start + slot;
        let entry = &cp.entries[entry_idx];
        let row_rect = RectF::new(
            pl.list.x + 4.0,
            pl.list.y + slot as f32 * pl.row_h,
            pl.list.w - 8.0,
            pl.row_h - 2.0,
        );

        let is_sel = filtered_idx == cp.selected;
        let is_hov = cp.hover == Some(filtered_idx);

        if is_sel {
            d2d.fill_rounded(row_rect, 6.0, pal.row_selected_bg);
            d2d.stroke_rounded(row_rect, 6.0, 1.0, pal.row_selected_border);
        } else if is_hov {
            d2d.fill_rounded(row_rect, 6.0, pal.row_hover_bg);
        }

        let cat_rect = RectF::new(row_rect.x + 10.0, row_rect.y + 6.0, 82.0, row_rect.h - 12.0);
        d2d.fill_rounded(cat_rect, 4.0, pal.accent_soft);
        d2d.draw_text(entry.category, cat_rect, &d2d.font_small, pal.accent);

        let title_x = cat_rect.right() + 10.0;
        let right_reserve = if entry.shortcut.is_empty() {
            16.0
        } else {
            104.0
        };
        d2d.draw_text(
            &entry.title,
            RectF::new(
                title_x,
                row_rect.y,
                (row_rect.right() - title_x - right_reserve).max(40.0),
                row_rect.h,
            ),
            if is_sel {
                &d2d.font_ui_bold
            } else {
                &d2d.font_ui
            },
            pal.text_primary,
        );

        if !entry.shortcut.is_empty() {
            d2d.draw_text(
                entry.shortcut,
                RectF::new(row_rect.right() - 96.0, row_rect.y, 86.0, row_rect.h),
                &d2d.font_small_right,
                pal.text_muted,
            );
        }
    }
}

fn draw_inline_modal(d2d: &D2dContext, state: &AppState, layout: &UiLayout) {
    let pal = state.palette;
    let is_search = state.input_mode == InputMode::RecursiveSearch;
    let modal_w = (if is_search { 540.0f32 } else { 420.0f32 }).min(layout.width - 40.0);
    let modal_h = if is_search { 114.0f32 } else { 98.0f32 };
    let modal = RectF::new(
        (layout.width - modal_w) * 0.5,
        layout.toolbar.bottom() + 28.0,
        modal_w,
        modal_h,
    );

    d2d.fill_rounded(modal, 10.0, pal.menu_bg);
    d2d.stroke_rounded(modal, 10.0, 1.2, pal.accent);

    let title = match &state.input_mode {
        InputMode::Rename(_) => "Rename Item (Enter to save, Esc to cancel)",
        InputMode::NewFolder => "Create New Folder (Enter to create, Esc to cancel)",
        InputMode::NewFile => "Create New File (Enter to create, Esc to cancel)",
        InputMode::RecursiveSearch => {
            "Recursive Search in Current Folder (Enter to search, Esc to cancel)"
        }
        _ => "",
    };
    d2d.draw_text(
        title,
        RectF::new(modal.x + 16.0, modal.y + 12.0, modal.w - 32.0, 22.0),
        &d2d.font_ui_bold,
        pal.text_primary,
    );

    let field = RectF::new(modal.x + 16.0, modal.y + 44.0, modal.w - 32.0, 34.0);
    d2d.fill_rounded(field, 6.0, pal.input_bg);
    d2d.stroke_rounded(field, 6.0, 1.2, pal.accent);

    let buf_display = state.input_edit.display_string();
    d2d.draw_text(
        &buf_display,
        field.inset(10.0, 0.0),
        &d2d.font_ui,
        pal.text_primary,
    );

    if is_search {
        d2d.draw_text(
            "Filters: ext:pdf,rs   size:>10mb   content:keyword   is:dir / is:file",
            RectF::new(modal.x + 16.0, modal.y + 84.0, modal.w - 32.0, 18.0),
            &d2d.font_small,
            pal.text_muted,
        );
    }
}

fn draw_context_menu(d2d: &D2dContext, state: &AppState, menu: &crate::state::ContextMenu) {
    let pal = state.palette;
    let r = menu.rect();
    d2d.fill_rounded(r, 8.0, pal.menu_bg);
    d2d.stroke_rounded(r, 8.0, 1.0, pal.menu_border);

    for (i, item) in menu.items.iter().enumerate() {
        let ir = menu.item_rect(i);
        if item.separator_before {
            d2d.draw_line(
                r.x + 10.0,
                ir.y - 3.5,
                r.right() - 10.0,
                ir.y - 3.5,
                1.0,
                pal.border_subtle,
            );
        }
        if menu.hovered == Some(i) {
            d2d.fill_rounded(ir, 5.0, pal.row_hover_bg);
        }
        let label_color = if item.danger {
            pal.danger
        } else {
            pal.text_primary
        };
        d2d.draw_text(
            item.label,
            RectF::new(ir.x + 10.0, ir.y, ir.w - 75.0, ir.h),
            &d2d.font_ui,
            label_color,
        );
        if !item.shortcut.is_empty() {
            d2d.draw_text(
                item.shortcut,
                RectF::new(ir.right() - 80.0, ir.y, 70.0, ir.h),
                &d2d.font_small_right,
                pal.text_muted,
            );
        }
    }
}

pub fn toast_rect(layout: &UiLayout, msg: &str, undoable: bool) -> (RectF, Option<RectF>) {
    let extra = if undoable { 72.0 } else { 0.0 };
    let tw = (msg.chars().count() as f32 * 7.8 + 36.0 + extra).clamp(180.0, 540.0);
    let th = 32.0;
    let rect = RectF::new(
        (layout.width - tw) * 0.5,
        layout.status_bar.y - th - 12.0,
        tw,
        th,
    );
    let undo_btn = if undoable {
        Some(RectF::new(rect.right() - 62.0, rect.y + 4.0, 54.0, 24.0))
    } else {
        None
    };
    (rect, undo_btn)
}

pub fn toast_rect_for(state: &AppState, layout: &UiLayout, msg: &str) -> (RectF, Option<RectF>) {
    let (mut rect, mut undo_btn) = toast_rect(layout, msg, state.toast_undoable);
    if let Some(q) = crate::transfer_ui::queue_rect(state, layout) {
        if rect.right() > q.x && rect.x < q.right() && rect.bottom() > q.y {
            let new_y = (q.y - rect.h - 10.0).max(layout.toolbar.bottom() + 8.0);
            let dy = new_y - rect.y;
            rect.y = new_y;
            if let Some(ref mut ub) = undo_btn {
                ub.y += dy;
            }
        }
    }
    (rect, undo_btn)
}

fn draw_toast(d2d: &D2dContext, state: &AppState, layout: &UiLayout, msg: &str) {
    let pal = state.palette;
    let (rect, undo_btn) = toast_rect_for(state, layout, msg);
    d2d.fill_rounded(rect, 8.0, pal.menu_bg);
    d2d.stroke_rounded(rect, 8.0, 1.0, pal.accent);
    let text_rect = if let Some(ub) = undo_btn {
        RectF::new(
            rect.x + 12.0,
            rect.y,
            (ub.x - rect.x - 16.0).max(40.0),
            rect.h,
        )
    } else {
        rect
    };
    d2d.draw_text(msg, text_rect, &d2d.font_ui_center, pal.text_primary);
    if let Some(ub) = undo_btn {
        let hov = ub.contains(state.hover_pos.0, state.hover_pos.1);
        d2d.fill_rounded(ub, 5.0, if hov { pal.accent } else { pal.accent_soft });
        d2d.draw_text(
            "Undo",
            ub,
            &d2d.font_small,
            if hov {
                [0.05, 0.07, 0.10, 1.0]
            } else {
                pal.accent
            },
        );
    }
}
