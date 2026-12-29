use std::time::Instant;

use snappy_core::{format_bytes, format_count, SortColumn, SortDirection, ThemeMode};
use snappy_preview::PreviewContent;
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE;

use crate::d2d::{to_d2d_color, to_d2d_rect, D2dContext};
use crate::layout::{PaneLayout, RectF, UiLayout, ROW_H};
use crate::state::{AppState, DragMode, InputMode, PaneId};

pub fn paint(d2d: &mut D2dContext, state: &mut AppState, layout: &UiLayout) -> bool {
    let started = Instant::now();

    // Ensure GPU preview bitmap is uploaded if current preview is an image or rendered PDF page.
    if let Some(preview) = &state.preview_data {
        match &preview.content {
            PreviewContent::Image {
                rgba,
                width,
                height,
                ..
            } => {
                d2d.upload_preview_bitmap(state.preview_gen, *width, *height, rgba);
            }
            PreviewContent::PdfPage {
                bgra,
                width,
                height,
                ..
            } => {
                d2d.upload_preview_bitmap(state.preview_gen, *width, *height, bgra);
            }
            _ => {}
        }
    }

    let Some(rt) = d2d.target.clone() else {
        return false;
    };

    let pal = state.palette;

    unsafe {
        rt.BeginDraw();
        rt.Clear(Some(&to_d2d_color(pal.window_bg)));
    }

    draw_tab_bar(d2d, state, layout);
    draw_toolbar(d2d, state, layout);
    draw_sidebar(d2d, state, layout);

    draw_pane(d2d, state, &layout.primary_pane, PaneId::Primary);
    if let Some(sec) = &layout.secondary_pane {
        draw_pane(d2d, state, sec, PaneId::Secondary);
        // Clean vertical split divider between left and right panes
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
        draw_preview_panel(d2d, state, layout);
    }
    draw_status_bar(d2d, state, layout);

    if matches!(
        state.input_mode,
        InputMode::Rename(_) | InputMode::NewFolder | InputMode::NewFile
    ) {
        draw_inline_modal(d2d, state, layout);
    }

    if let Some(menu) = &state.context_menu {
        draw_context_menu(d2d, state, menu);
    }

    if state.cmd_palette.open {
        draw_command_palette(d2d, state, layout);
    }

    if let Some((msg, _)) = &state.toast {
        draw_toast(d2d, state, layout, msg);
    }

    let end_res = unsafe { rt.EndDraw(None, None) };
    state.last_render_ms = started.elapsed().as_secs_f64() * 1000.0;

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
        if is_active {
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
        let title_rect = RectF::new(t.rect.x + 10.0, t.rect.y, (t.rect.w - 34.0).max(20.0), t.rect.h);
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
    d2d.draw_text("+", layout.new_tab_btn, &d2d.font_ui_center, pal.text_secondary);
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
    let can_up = tab.path.parent().is_some();

    draw_icon_btn(d2d, state, layout.btn_back, "←", can_back);
    draw_icon_btn(d2d, state, layout.btn_forward, "→", can_fwd);
    draw_icon_btn(d2d, state, layout.btn_up, "↑", can_up);
    draw_icon_btn(d2d, state, layout.btn_refresh, "↻", true);

    // Address / Breadcrumb Bar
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
        let display = format!("{}|", state.input_buf);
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
                if is_last { &d2d.font_ui_bold } else { &d2d.font_ui },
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

    // Inline live filter box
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
        format!("{}|", state.input_buf)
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

    draw_icon_btn(d2d, state, layout.btn_new_folder, "+📁", true);
    draw_toggle_pill(d2d, state, layout.btn_dual_toggle, "Split", state.config.dual_pane);
    draw_toggle_pill(
        d2d,
        state,
        layout.btn_preview_toggle,
        "Preview",
        state.config.show_preview_panel,
    );

    let theme_glyph = match state.config.theme {
        ThemeMode::Dark => "☀",
        ThemeMode::Light => "☾",
    };
    draw_icon_btn(d2d, state, layout.btn_theme_toggle, theme_glyph, true);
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

        if active {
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
            RectF::new(14.0, first_drive_rect.y - 22.0, layout.sidebar.w - 24.0, 18.0),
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

        if active {
            d2d.fill_rounded(rect, 6.0, pal.accent_soft);
        } else if hovered {
            d2d.fill_rounded(rect, 6.0, pal.row_hover_bg);
        }

        let title = format!("{} ({})", drive.label, drive.letter);
        d2d.draw_text(
            &title,
            RectF::new(rect.x + 10.0, rect.y + 4.0, rect.w - 20.0, 18.0),
            &d2d.font_ui,
            if active {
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

fn draw_pane(d2d: &D2dContext, state: &AppState, pane_layout: &PaneLayout, pane_id: PaneId) {
    let pal = state.palette;
    let tab = state.pane(pane_id);
    let is_active_pane = state.active_pane == pane_id;

    d2d.fill_rect(pane_layout.area, pal.surface_bg);

    // Compact path strip shown only in Dual-Pane mode
    if pane_layout.path_strip.h > 0.0 {
        let strip = pane_layout.path_strip;
        d2d.fill_rect(
            strip,
            if is_active_pane {
                pal.tab_active_bg
            } else {
                pal.sidebar_bg
            },
        );
        if is_active_pane {
            d2d.fill_rect(RectF::new(strip.x, strip.y, strip.w, 2.0), pal.accent);
        }
        let path_str = tab.path.display().to_string();
        d2d.draw_text(
            &path_str,
            RectF::new(strip.x + 12.0, strip.y + 1.0, (strip.w - 24.0).max(20.0), strip.h - 2.0),
            if is_active_pane {
                &d2d.font_ui_bold
            } else {
                &d2d.font_small
            },
            if is_active_pane {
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

    // Column Headers
    d2d.fill_rect(pane_layout.header, pal.toolbar_bg);
    d2d.draw_line(
        pane_layout.header.x,
        pane_layout.header.bottom() - 0.5,
        pane_layout.header.right(),
        pane_layout.header.bottom() - 0.5,
        1.0,
        pal.border_subtle,
    );

    let Some(rt) = d2d.target.clone() else {
        return;
    };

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

    let active_resize_col = match state.drag_mode {
        DragMode::ColumnResize { col_idx, .. } => Some(col_idx),
        _ => None,
    };

    for col in &pane_layout.columns {
        let is_dragged = reorder_info.map(|(idx, _, _, _)| idx == col.index).unwrap_or(false);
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
                RectF::new(drop_x - 1.25, pane_layout.header.y + 2.0, 2.5, pane_layout.header.h - 4.0),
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

        if is_selected {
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
                    d2d.draw_text(
                        &entry.name,
                        RectF::new(
                            col.rect.x + 36.0,
                            ry,
                            (col.rect.w - 42.0).max(8.0),
                            ROW_H,
                        ),
                        &d2d.font_ui,
                        name_color,
                    );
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

    unsafe {
        rt.PopAxisAlignedClip();
    }

    // Minimalist Scrollbar Thumb
    let content_h = tab.filtered.len() as f32 * ROW_H;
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

fn draw_preview_panel(d2d: &D2dContext, state: &AppState, layout: &UiLayout) {
    let pal = state.palette;
    d2d.fill_rect(layout.preview_panel, pal.preview_bg);
    d2d.draw_line(
        layout.preview_panel.x + 0.5,
        layout.preview_panel.y,
        layout.preview_panel.x + 0.5,
        layout.preview_panel.bottom(),
        1.0,
        pal.border_subtle,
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
            "Select any file to preview\n(Images, Visual PDF, Word DOCX,\nExcel XLSX, PowerPoint, ZIP, Code, Hex)\n\nPress Ctrl+K for Command Palette.",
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
            layout.preview_header.w - 32.0,
            24.0,
        ),
        &d2d.font_title,
        pal.text_primary,
    );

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
    let clip = to_d2d_rect(layout.preview_body);
    unsafe {
        rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }

    match &preview.content {
        PreviewContent::Image {
            width,
            height,
            orig_width,
            orig_height,
            ..
        } => {
            if let Some((gen, bmp)) = &d2d.preview_bitmap {
                if *gen == state.preview_gen {
                    let pad = 16.0;
                    let max_w = (layout.preview_body.w - pad * 2.0).max(32.0);
                    let max_h = (layout.preview_body.h - pad * 2.0 - 28.0).max(32.0);
                    let iw = (*width).max(1) as f32;
                    let ih = (*height).max(1) as f32;
                    let scale = (max_w / iw).min(max_h / ih).min(1.0);
                    let dw = iw * scale;
                    let dh = ih * scale;
                    let dx = layout.preview_body.x + (layout.preview_body.w - dw) * 0.5;
                    let dy = layout.preview_body.y + pad;

                    let frame = RectF::new(dx - 2.0, dy - 2.0, dw + 4.0, dh + 4.0);
                    d2d.fill_rounded(frame, 6.0, pal.input_bg);
                    d2d.draw_bitmap(bmp, RectF::new(dx, dy, dw, dh));
                    d2d.stroke_rounded(frame, 6.0, 1.0, pal.border_subtle);

                    let cap = format!("Original: {} × {} px", orig_width, orig_height);
                    d2d.draw_text(
                        &cap,
                        RectF::new(
                            layout.preview_body.x + 16.0,
                            dy + dh + 10.0,
                            layout.preview_body.w - 32.0,
                            20.0,
                        ),
                        &d2d.font_small,
                        pal.text_muted,
                    );
                }
            }
        }
        PreviewContent::PdfPage {
            width,
            height,
            page_index,
            total_pages,
            ..
        } => {
            let pager_h = if *total_pages > 1 {
                layout.pdf_pager_bar.h
            } else {
                0.0
            };
            if let Some((gen, bmp)) = &d2d.preview_bitmap {
                if *gen == state.preview_gen {
                    let pad = 14.0;
                    let max_w = (layout.preview_body.w - pad * 2.0).max(32.0);
                    let max_h = (layout.preview_body.h - pager_h - pad * 2.0).max(32.0);
                    let iw = (*width).max(1) as f32;
                    let ih = (*height).max(1) as f32;
                    let scale = (max_w / iw).min(max_h / ih);
                    let dw = iw * scale;
                    let dh = ih * scale;
                    let dx = layout.preview_body.x + (layout.preview_body.w - dw) * 0.5;
                    let dy = layout.preview_body.y
                        + ((layout.preview_body.h - pager_h - dh) * 0.5).max(pad);

                    let shadow = RectF::new(dx + 2.0, dy + 3.0, dw, dh);
                    d2d.fill_rounded(shadow, 4.0, [0.0, 0.0, 0.0, 0.28]);
                    let page_rect = RectF::new(dx, dy, dw, dh);
                    d2d.fill_rect(page_rect, [1.0, 1.0, 1.0, 1.0]);
                    d2d.draw_bitmap(bmp, page_rect);
                    d2d.stroke_rounded(page_rect, 2.0, 1.0, pal.border_subtle);
                }
            }

            if *total_pages > 1 {
                let bar = layout.pdf_pager_bar;
                d2d.fill_rect(bar, pal.toolbar_bg);
                d2d.draw_line(bar.x, bar.y + 0.5, bar.right(), bar.y + 0.5, 1.0, pal.border_subtle);

                let can_prev = *page_index > 0;
                let can_next = *page_index + 1 < *total_pages;

                draw_pager_btn(d2d, state, layout.pdf_prev_btn, "‹ Prev", can_prev);
                draw_pager_btn(d2d, state, layout.pdf_next_btn, "Next ›", can_next);

                let label = format!("Page {} / {}", page_index + 1, total_pages);
                let label_rect = RectF::new(
                    layout.pdf_prev_btn.right() + 4.0,
                    bar.y,
                    (layout.pdf_next_btn.x - layout.pdf_prev_btn.right() - 8.0).max(40.0),
                    bar.h,
                );
                d2d.draw_text(&label, label_rect, &d2d.font_ui_center, pal.text_secondary);
            }
        }
        PreviewContent::Text { body, monospace } => {
            let fmt = if *monospace {
                &d2d.font_mono_wrap
            } else {
                &d2d.font_doc_wrap
            };
            let text_rect = RectF::new(
                layout.preview_body.x + 16.0,
                layout.preview_body.y + 12.0 - state.preview_scroll_y,
                (layout.preview_body.w - 32.0).max(40.0),
                (layout.preview_body.h + state.preview_scroll_y + 4000.0).max(200.0),
            );
            d2d.draw_text(body, text_rect, fmt, pal.text_primary);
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

    unsafe {
        rt.PopAxisAlignedClip();
    }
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
        &d2d.font_ui_center,
        if !enabled {
            pal.text_muted
        } else if hovered {
            pal.text_primary
        } else {
            pal.text_secondary
        },
    );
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
    let left_text = if !sel.is_empty() {
        let sel_bytes: u64 = sel.iter().filter(|e| !e.is_dir).map(|e| e.size).sum();
        if sel_bytes > 0 {
            format!(
                "{total_str}   •   {} selected ({})   •   Ctrl+K Commands",
                format_count(sel.len()),
                format_bytes(sel_bytes)
            )
        } else {
            format!(
                "{total_str}   •   {} selected   •   Ctrl+K Commands",
                format_count(sel.len())
            )
        }
    } else {
        format!("{total_str}   •   Ctrl+K Commands")
    };

    d2d.draw_text(
        &left_text,
        RectF::new(14.0, layout.status_bar.y, layout.width * 0.55, layout.status_bar.h),
        &d2d.font_small,
        pal.text_secondary,
    );

    if state.config.show_perf_hud {
        let hud = format!(
            "RAM: {:.1} MB   •   Scan: {:.1} ms   •   Frame: {:.2} ms   •   Live Watch",
            state.ram_mb, tab.load_ms, state.last_render_ms
        );
        d2d.draw_text(
            &hud,
            RectF::new(
                layout.width * 0.45,
                layout.status_bar.y,
                layout.width * 0.55 - 14.0,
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

    // Subtle dim scrim behind palette
    d2d.fill_rect(
        RectF::new(0.0, 0.0, layout.width, layout.height),
        [0.0, 0.0, 0.0, 0.36],
    );

    // Compute snug dynamic height for filtered entries
    let visible_count = cp.filtered.len().min(pl.max_visible).max(1);
    let modal_h = 56.0 + visible_count as f32 * pl.row_h + 10.0;
    let modal = RectF::new(pl.modal.x, pl.modal.y, pl.modal.w, modal_h);

    d2d.fill_rounded(modal, 10.0, pal.menu_bg);
    d2d.stroke_rounded(modal, 10.0, 1.3, pal.accent);

    // Query input field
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

        // Category pill
        let cat_rect = RectF::new(row_rect.x + 10.0, row_rect.y + 6.0, 82.0, row_rect.h - 12.0);
        d2d.fill_rounded(cat_rect, 4.0, pal.accent_soft);
        d2d.draw_text(entry.category, cat_rect, &d2d.font_small, pal.accent);

        // Title
        let title_x = cat_rect.right() + 10.0;
        let right_reserve = if entry.shortcut.is_empty() { 16.0 } else { 104.0 };
        d2d.draw_text(
            &entry.title,
            RectF::new(
                title_x,
                row_rect.y,
                (row_rect.right() - title_x - right_reserve).max(40.0),
                row_rect.h,
            ),
            if is_sel { &d2d.font_ui_bold } else { &d2d.font_ui },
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
    let modal_w = 420.0f32.min(layout.width - 40.0);
    let modal_h = 98.0f32;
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

    let buf_display = format!("{}|", state.input_buf);
    d2d.draw_text(&buf_display, field.inset(10.0, 0.0), &d2d.font_ui, pal.text_primary);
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

fn draw_toast(d2d: &D2dContext, state: &AppState, layout: &UiLayout, msg: &str) {
    let pal = state.palette;
    let tw = (msg.chars().count() as f32 * 7.8 + 36.0).clamp(180.0, 480.0);
    let th = 32.0;
    let rect = RectF::new(
        (layout.width - tw) * 0.5,
        layout.status_bar.y - th - 12.0,
        tw,
        th,
    );
    d2d.fill_rounded(rect, 8.0, pal.menu_bg);
    d2d.stroke_rounded(rect, 8.0, 1.0, pal.accent);
    d2d.draw_text(msg, rect, &d2d.font_ui_center, pal.text_primary);
}
