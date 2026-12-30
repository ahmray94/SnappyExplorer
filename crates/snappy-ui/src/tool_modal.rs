use std::path::PathBuf;

use snappy_core::{format_bytes, format_count};
use snappy_tools::{
    apply_batch_rename, compare_folders, squarify, sync_left_to_right, undo_batch_rename,
    DiffStatus, TreemapRect,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE;

use crate::d2d::{to_d2d_rect, D2dContext};
use crate::layout::{RectF, UiLayout};
use crate::state::{AppState, BatchRenameField, ToolModal};

const TREEMAP_COLORS: [[f32; 4]; 10] = [
    [0.16, 0.42, 0.68, 1.0],
    [0.18, 0.52, 0.58, 1.0],
    [0.24, 0.46, 0.64, 1.0],
    [0.32, 0.36, 0.66, 1.0],
    [0.20, 0.50, 0.42, 1.0],
    [0.44, 0.34, 0.60, 1.0],
    [0.54, 0.36, 0.24, 1.0],
    [0.58, 0.30, 0.36, 1.0],
    [0.48, 0.44, 0.22, 1.0],
    [0.34, 0.44, 0.52, 1.0],
];

pub fn modal_rect(layout: &UiLayout) -> RectF {
    let mw = (layout.width - 64.0).clamp(520.0, 920.0);
    let mh = (layout.height - 88.0).clamp(360.0, 620.0);
    RectF::new(
        (layout.width - mw) * 0.5,
        (layout.height - mh) * 0.5,
        mw,
        mh,
    )
}

fn close_btn_rect(m: RectF) -> RectF {
    RectF::new(m.right() - 40.0, m.y + 10.0, 28.0, 28.0)
}

// Batch Rename geometry
struct RenameGeom {
    find_box: RectF,
    replace_box: RectF,
    prefix_box: RectF,
    suffix_box: RectF,
    btn_regex: RectF,
    btn_counter: RectF,
    btn_case: RectF,
    btn_apply: RectF,
    btn_undo: RectF,
    table: RectF,
}

fn rename_geom(m: RectF) -> RenameGeom {
    let pad = 16.0;
    let col_w = (m.w - pad * 3.0) * 0.5;
    let row1_y = m.y + 68.0;
    let row2_y = row1_y + 48.0;
    let find_box = RectF::new(m.x + pad, row1_y, col_w, 28.0);
    let replace_box = RectF::new(m.x + pad * 2.0 + col_w, row1_y, col_w, 28.0);
    let prefix_box = RectF::new(m.x + pad, row2_y, col_w, 28.0);
    let suffix_box = RectF::new(m.x + pad * 2.0 + col_w, row2_y, col_w, 28.0);

    let bar_y = row2_y + 38.0;
    let btn_regex = RectF::new(m.x + pad, bar_y, 92.0, 26.0);
    let btn_counter = RectF::new(btn_regex.right() + 8.0, bar_y, 108.0, 26.0);
    let btn_case = RectF::new(btn_counter.right() + 8.0, bar_y, 114.0, 26.0);

    let btn_apply = RectF::new(m.right() - pad - 122.0, bar_y, 122.0, 26.0);
    let btn_undo = RectF::new(btn_apply.x - 86.0, bar_y, 78.0, 26.0);

    let table_y = bar_y + 36.0;
    let table = RectF::new(
        m.x + pad,
        table_y,
        m.w - pad * 2.0,
        (m.bottom() - table_y - 14.0).max(80.0),
    );
    RenameGeom {
        find_box,
        replace_box,
        prefix_box,
        suffix_box,
        btn_regex,
        btn_counter,
        btn_case,
        btn_apply,
        btn_undo,
        table,
    }
}

// Hashes geometry
fn hash_row_copy_rect(m: RectF, row_idx: usize) -> RectF {
    let y = m.y + 72.0 + row_idx as f32 * 52.0;
    RectF::new(m.right() - 78.0, y + 18.0, 62.0, 24.0)
}

fn hash_compare_rect(m: RectF) -> RectF {
    RectF::new(m.x + 16.0, m.y + 296.0, m.w - 32.0, 30.0)
}

// Duplicates geometry
fn dup_btns(m: RectF) -> (RectF, RectF, RectF) {
    let y = m.y + 54.0;
    let auto_btn = RectF::new(m.right() - 294.0, y, 134.0, 26.0);
    let del_btn = RectF::new(m.right() - 152.0, y, 136.0, 26.0);
    let list = RectF::new(
        m.x + 16.0,
        y + 36.0,
        m.w - 32.0,
        (m.bottom() - y - 50.0).max(80.0),
    );
    (auto_btn, del_btn, list)
}

// Treemap geometry
fn treemap_rects_geom(m: RectF) -> (RectF, RectF) {
    let up_btn = RectF::new(m.right() - 114.0, m.y + 11.0, 66.0, 26.0);
    let canvas = RectF::new(m.x + 14.0, m.y + 52.0, m.w - 28.0, (m.h - 90.0).max(120.0));
    (up_btn, canvas)
}

// Folder diff geometry
fn diff_geom(m: RectF) -> (RectF, RectF) {
    let sync_btn = RectF::new(m.right() - 186.0, m.y + 52.0, 170.0, 26.0);
    let list = RectF::new(
        m.x + 16.0,
        m.y + 88.0,
        m.w - 32.0,
        (m.bottom() - m.y - 102.0).max(80.0),
    );
    (sync_btn, list)
}

fn rules_geom(m: RectF) -> (RectF, RectF, RectF, RectF) {
    let y = m.y + 54.0;
    let run_btn = RectF::new(m.right() - 134.0, y, 118.0, 26.0);
    let dry_btn = RectF::new(run_btn.x - 122.0, y, 114.0, 26.0);
    let preset_btn = RectF::new(dry_btn.x - 156.0, y, 148.0, 26.0);
    let list = RectF::new(
        m.x + 16.0,
        y + 36.0,
        m.w - 32.0,
        (m.bottom() - y - 50.0).max(80.0),
    );
    (preset_btn, dry_btn, run_btn, list)
}

pub fn draw_tool_modal(d2d: &D2dContext, state: &AppState, layout: &UiLayout) {
    if matches!(state.tool_modal, ToolModal::None) {
        return;
    }
    let pal = state.palette;
    d2d.fill_rect(
        RectF::new(0.0, 0.0, layout.width, layout.height),
        [0.0, 0.0, 0.0, 0.45],
    );

    let m = modal_rect(layout);
    d2d.fill_rounded(m, 12.0, pal.menu_bg);
    d2d.stroke_rounded(m, 12.0, 1.3, pal.accent);

    let title = match &state.tool_modal {
        ToolModal::None => return,
        ToolModal::BatchRename { paths, .. } => {
            format!("Batch Renamer  •  {} item(s)", paths.len())
        }
        ToolModal::Hashes { path, .. } => {
            let name = path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            format!("Checksums & Hashes  •  {name}")
        }
        ToolModal::Duplicates { root, .. } => {
            format!("Duplicate Finder (BLAKE3)  •  {}", root.display())
        }
        ToolModal::Treemap { root, .. } => {
            format!("Disk Space Treemap  •  {}", root.display())
        }
        ToolModal::FolderDiff { .. } => "Folder Compare & Sync".to_string(),
        ToolModal::FolderRules { .. } => {
            format!(
                "Automated Folder Rules  •  {} rule(s)",
                state.rule_store.rules.len()
            )
        }
        ToolModal::Settings => "Settings & Preferences  (Ctrl+,)".to_string(),
        ToolModal::Shortcuts => "Keyboard Shortcuts  (F1 / ?)".to_string(),
    };

    d2d.draw_text(
        &title,
        RectF::new(m.x + 18.0, m.y + 10.0, (m.w - 160.0).max(100.0), 28.0),
        &d2d.font_title,
        pal.text_primary,
    );

    let cb = close_btn_rect(m);
    let cb_hov = cb.contains(state.hover_pos.0, state.hover_pos.1);
    if cb_hov {
        d2d.fill_rounded(cb, 6.0, pal.row_hover_bg);
    }
    d2d.draw_text("×", cb, &d2d.font_ui_center, pal.text_primary);
    d2d.draw_line(
        m.x,
        m.y + 44.0,
        m.right(),
        m.y + 44.0,
        1.0,
        pal.border_subtle,
    );

    match &state.tool_modal {
        ToolModal::None => {}
        ToolModal::BatchRename {
            rule,
            active_field,
            previews,
            scroll_y,
            last_undo,
            ..
        } => {
            let g = rename_geom(m);
            draw_labeled_input(
                d2d,
                state,
                g.find_box,
                "Find (text or regex)",
                &rule.find,
                *active_field == BatchRenameField::Find,
            );
            draw_labeled_input(
                d2d,
                state,
                g.replace_box,
                "Replace ({n}, {name}, {ext}, {parent})",
                &rule.replace,
                *active_field == BatchRenameField::Replace,
            );
            draw_labeled_input(
                d2d,
                state,
                g.prefix_box,
                "Prefix",
                &rule.prefix,
                *active_field == BatchRenameField::Prefix,
            );
            draw_labeled_input(
                d2d,
                state,
                g.suffix_box,
                "Suffix",
                &rule.suffix,
                *active_field == BatchRenameField::Suffix,
            );

            draw_tool_pill(
                d2d,
                state,
                g.btn_regex,
                if rule.use_regex {
                    "Regex: ON"
                } else {
                    "Regex: OFF"
                },
                rule.use_regex,
                true,
            );
            draw_tool_pill(
                d2d,
                state,
                g.btn_counter,
                if rule.counter_start.is_some() {
                    "Counter: ON"
                } else {
                    "Counter: OFF"
                },
                rule.counter_start.is_some(),
                true,
            );
            draw_tool_pill(
                d2d,
                state,
                g.btn_case,
                &format!("Case: {}", rule.case_mode.label()),
                rule.case_mode != snappy_tools::CaseMode::Keep,
                true,
            );

            let has_conflict = previews.iter().any(|i| i.conflict.is_some());
            let changed_count = previews.iter().filter(|i| i.changed).count();
            draw_tool_pill(d2d, state, g.btn_undo, "Undo", false, !last_undo.is_empty());
            draw_tool_pill(
                d2d,
                state,
                g.btn_apply,
                &format!("Apply ({changed_count})"),
                changed_count > 0 && !has_conflict,
                changed_count > 0 && !has_conflict,
            );

            d2d.fill_rounded(g.table, 6.0, pal.surface_bg);
            d2d.stroke_rounded(g.table, 6.0, 1.0, pal.border_subtle);

            if let Some(rt) = &d2d.target {
                let clip = to_d2d_rect(g.table);
                unsafe {
                    rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                }
                let row_h = 26.0f32;
                let half = (g.table.w - 36.0) * 0.5;
                let first = (*scroll_y / row_h).floor().max(0.0) as usize;
                let vis = (g.table.h / row_h).ceil() as usize + 2;
                let last = (first + vis).min(previews.len());
                for (idx, it) in previews.iter().enumerate().take(last).skip(first) {
                    let ry = g.table.y + 4.0 + idx as f32 * row_h - *scroll_y;
                    if idx % 2 == 1 {
                        d2d.fill_rect(
                            RectF::new(g.table.x + 1.0, ry, g.table.w - 2.0, row_h),
                            [
                                pal.toolbar_bg[0],
                                pal.toolbar_bg[1],
                                pal.toolbar_bg[2],
                                0.35,
                            ],
                        );
                    }
                    d2d.draw_text(
                        &it.old_name,
                        RectF::new(g.table.x + 10.0, ry, half, row_h),
                        &d2d.font_small,
                        pal.text_secondary,
                    );
                    d2d.draw_text(
                        "→",
                        RectF::new(g.table.x + 10.0 + half, ry, 18.0, row_h),
                        &d2d.font_small,
                        pal.text_muted,
                    );
                    let right_text = if let Some(c) = &it.conflict {
                        format!("{}  [{}]", it.new_name, c)
                    } else {
                        it.new_name.clone()
                    };
                    let right_color = if it.conflict.is_some() {
                        pal.danger
                    } else if it.changed {
                        pal.accent
                    } else {
                        pal.text_muted
                    };
                    d2d.draw_text(
                        &right_text,
                        RectF::new(g.table.x + 28.0 + half, ry, half, row_h),
                        &d2d.font_small,
                        right_color,
                    );
                }
                unsafe {
                    rt.PopAxisAlignedClip();
                }
            }
        }
        ToolModal::Hashes {
            loading,
            result,
            compare_buf,
            compare_focused,
            ..
        } => {
            if *loading {
                d2d.draw_text(
                    "Computing CRC32, MD5, SHA-256, and BLAKE3…",
                    RectF::new(m.x + 20.0, m.y + 72.0, m.w - 40.0, 28.0),
                    &d2d.font_ui,
                    pal.text_secondary,
                );
                return;
            }
            match result {
                Some(Err(err)) => {
                    d2d.draw_text(
                        err,
                        RectF::new(m.x + 20.0, m.y + 72.0, m.w - 40.0, 40.0),
                        &d2d.font_doc_wrap,
                        pal.danger,
                    );
                }
                Some(Ok(h)) => {
                    let rows = [
                        ("CRC32", h.crc32.as_str()),
                        ("MD5", h.md5.as_str()),
                        ("SHA-256", h.sha256.as_str()),
                        ("BLAKE3", h.blake3.as_str()),
                    ];
                    for (i, (label, val)) in rows.iter().enumerate() {
                        let y = m.y + 72.0 + i as f32 * 52.0;
                        d2d.draw_text(
                            label,
                            RectF::new(m.x + 16.0, y, 120.0, 16.0),
                            &d2d.font_small,
                            pal.text_muted,
                        );
                        let box_r = RectF::new(m.x + 16.0, y + 18.0, m.w - 102.0, 24.0);
                        d2d.fill_rounded(box_r, 5.0, pal.input_bg);
                        d2d.stroke_rounded(box_r, 5.0, 1.0, pal.border_subtle);
                        d2d.draw_text(
                            val,
                            box_r.inset(8.0, 0.0),
                            &d2d.font_mono_line,
                            pal.text_primary,
                        );
                        draw_tool_pill(d2d, state, hash_row_copy_rect(m, i), "Copy", false, true);
                    }

                    let cmp_rect = hash_compare_rect(m);
                    draw_labeled_input(
                        d2d,
                        state,
                        cmp_rect,
                        "Compare / Verify Hash (paste or type)",
                        compare_buf,
                        *compare_focused,
                    );

                    let clean = compare_buf.trim().to_ascii_lowercase();
                    if !clean.is_empty() {
                        let matched = [
                            ("CRC32", h.crc32.as_str()),
                            ("MD5", h.md5.as_str()),
                            ("SHA-256", h.sha256.as_str()),
                            ("BLAKE3", h.blake3.as_str()),
                        ]
                        .into_iter()
                        .find(|(_, v)| *v == clean);

                        let (msg, color) = if let Some((algo, _)) = matched {
                            (format!("✓ EXACT MATCH ({algo})"), [0.30, 0.84, 0.50, 1.0])
                        } else {
                            (
                                "✗ Does not match any computed digest".to_string(),
                                pal.danger,
                            )
                        };
                        d2d.draw_text(
                            &msg,
                            RectF::new(m.x + 16.0, cmp_rect.bottom() + 10.0, m.w - 32.0, 22.0),
                            &d2d.font_ui_bold,
                            color,
                        );
                    }

                    let meta = format!(
                        "{}  •  Computed in {:.1} ms (single streaming pass)",
                        format_bytes(h.size),
                        h.elapsed_ms
                    );
                    d2d.draw_text(
                        &meta,
                        RectF::new(m.x + 16.0, m.bottom() - 34.0, m.w - 32.0, 20.0),
                        &d2d.font_small,
                        pal.text_muted,
                    );
                }
                None => {}
            }
        }
        ToolModal::Duplicates {
            loading,
            report,
            scroll_y,
            marked,
            ..
        } => {
            let (auto_btn, del_btn, list) = dup_btns(m);
            if *loading {
                d2d.draw_text(
                    "Scanning (3-stage Size → 4KB BLAKE3 → Full BLAKE3)…",
                    RectF::new(m.x + 18.0, m.y + 60.0, m.w - 36.0, 28.0),
                    &d2d.font_ui,
                    pal.text_secondary,
                );
                return;
            }
            let Some(rep) = report else { return };
            let summary = format!(
                "{} group(s)  •  {} reclaimable  •  {} scanned ({:.0} ms)",
                rep.groups.len(),
                format_bytes(rep.total_wasted_bytes),
                format_count(rep.scanned_files),
                rep.elapsed_ms
            );
            d2d.draw_text(
                &summary,
                RectF::new(m.x + 16.0, m.y + 54.0, (m.w - 320.0).max(120.0), 26.0),
                &d2d.font_small,
                pal.text_secondary,
            );

            draw_tool_pill(
                d2d,
                state,
                auto_btn,
                "Auto-Mark Dupes",
                false,
                !rep.groups.is_empty(),
            );
            draw_tool_pill(
                d2d,
                state,
                del_btn,
                &format!("Recycle ({})", marked.len()),
                !marked.is_empty(),
                !marked.is_empty(),
            );

            d2d.fill_rounded(list, 6.0, pal.surface_bg);
            d2d.stroke_rounded(list, 6.0, 1.0, pal.border_subtle);

            if rep.groups.is_empty() {
                d2d.draw_text(
                    "No exact duplicate files found!",
                    list.inset(16.0, 16.0),
                    &d2d.font_ui,
                    pal.accent,
                );
                return;
            }

            if let Some(rt) = &d2d.target {
                let clip = to_d2d_rect(list);
                unsafe {
                    rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                }
                let mut y = list.y + 6.0 - *scroll_y;
                let row_h = 24.0f32;
                for (gi, g) in rep.groups.iter().enumerate() {
                    if y + row_h >= list.y && y <= list.bottom() {
                        let hdr = format!(
                            "Group {}  •  {} each  •  {} copies  •  BLAKE3: {}…",
                            gi + 1,
                            format_bytes(g.size),
                            g.files.len(),
                            &g.hash[..12]
                        );
                        d2d.fill_rect(
                            RectF::new(list.x + 2.0, y, list.w - 4.0, row_h),
                            pal.toolbar_bg,
                        );
                        d2d.draw_text(
                            &hdr,
                            RectF::new(list.x + 10.0, y, list.w - 20.0, row_h),
                            &d2d.font_small,
                            pal.accent,
                        );
                    }
                    y += row_h;
                    for p in &g.files {
                        if y + row_h >= list.y && y <= list.bottom() {
                            let is_marked = marked.contains(p);
                            let r = RectF::new(list.x + 8.0, y + 1.0, list.w - 16.0, row_h - 2.0);
                            if is_marked {
                                d2d.fill_rounded(r, 4.0, [0.95, 0.34, 0.38, 0.20]);
                            }
                            let label = format!(
                                "{}  {}",
                                if is_marked { "[×]" } else { "[  ]" },
                                p.display()
                            );
                            d2d.draw_text(
                                &label,
                                r.inset(6.0, 0.0),
                                &d2d.font_small,
                                if is_marked {
                                    pal.danger
                                } else {
                                    pal.text_primary
                                },
                            );
                        }
                        y += row_h;
                    }
                    y += 4.0;
                }
                unsafe {
                    rt.PopAxisAlignedClip();
                }
            }
        }
        ToolModal::Treemap {
            loading,
            data,
            hovered,
            ..
        } => {
            let (up_btn, canvas) = treemap_rects_geom(m);
            draw_tool_pill(d2d, state, up_btn, "↑ Up", false, true);
            if *loading {
                d2d.draw_text(
                    "Scanning disk usage for treemap…",
                    canvas.inset(16.0, 16.0),
                    &d2d.font_ui,
                    pal.text_secondary,
                );
                return;
            }
            let Some(td) = data else { return };
            let rects: Vec<TreemapRect> =
                squarify(&td.items, canvas.x, canvas.y, canvas.w, canvas.h);
            if rects.is_empty() {
                d2d.draw_text(
                    "No non-empty files or folders found here.",
                    canvas.inset(16.0, 16.0),
                    &d2d.font_ui,
                    pal.text_muted,
                );
                return;
            }
            for tr in &rects {
                let it = &td.items[tr.item_idx];
                let box_r = RectF::new(
                    tr.x + 1.5,
                    tr.y + 1.5,
                    (tr.w - 3.0).max(1.0),
                    (tr.h - 3.0).max(1.0),
                );
                let mut col = TREEMAP_COLORS[it.color_idx % TREEMAP_COLORS.len()];
                let is_hov = *hovered == Some(tr.item_idx);
                if is_hov {
                    col[0] = (col[0] + 0.16).min(1.0);
                    col[1] = (col[1] + 0.16).min(1.0);
                    col[2] = (col[2] + 0.16).min(1.0);
                }
                d2d.fill_rounded(box_r, 4.0, col);
                if is_hov {
                    d2d.stroke_rounded(box_r, 4.0, 1.8, [1.0, 1.0, 1.0, 0.9]);
                }
                if box_r.w > 64.0 && box_r.h > 28.0 {
                    let lbl = format!("{}{}", if it.is_dir { "📁 " } else { "" }, it.name);
                    d2d.draw_text(
                        &lbl,
                        RectF::new(box_r.x + 6.0, box_r.y + 4.0, box_r.w - 12.0, 18.0),
                        &d2d.font_small,
                        [0.97, 0.98, 1.0, 1.0],
                    );
                    if box_r.h > 42.0 {
                        d2d.draw_text(
                            &format_bytes(it.size),
                            RectF::new(box_r.x + 6.0, box_r.y + 22.0, box_r.w - 12.0, 16.0),
                            &d2d.font_small,
                            [0.85, 0.90, 0.96, 0.9],
                        );
                    }
                }
            }

            let info_text = if let Some(idx) = *hovered {
                if let Some(it) = td.items.get(idx) {
                    let pct = if td.total_bytes > 0 {
                        (it.size as f64 / td.total_bytes as f64) * 100.0
                    } else {
                        0.0
                    };
                    format!(
                        "{}  •  {}  ({:.1}%){}",
                        it.name,
                        format_bytes(it.size),
                        pct,
                        if it.is_dir {
                            "  —  click to drill down"
                        } else {
                            ""
                        }
                    )
                } else {
                    String::new()
                }
            } else {
                format!("Total: {}  •  {} top items  •  Scanned in {:.0} ms  •  Click any folder to drill down", format_bytes(td.total_bytes), td.items.len(), td.elapsed_ms)
            };
            d2d.draw_text(
                &info_text,
                RectF::new(m.x + 16.0, m.bottom() - 30.0, m.w - 32.0, 22.0),
                &d2d.font_small,
                pal.text_primary,
            );
        }
        ToolModal::FolderDiff {
            left,
            right,
            report,
            scroll_y,
            ..
        } => {
            let (sync_btn, list) = diff_geom(m);
            let Some(rep) = report else { return };
            let summary = format!(
                "L: {}  ↔  R: {}   |   +{} only L   -{} only R   ≠{} diff   ={} same",
                left.file_name()
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_default(),
                right
                    .file_name()
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_default(),
                rep.only_left,
                rep.only_right,
                rep.modified,
                rep.identical
            );
            d2d.draw_text(
                &summary,
                RectF::new(m.x + 16.0, m.y + 52.0, (m.w - 220.0).max(120.0), 26.0),
                &d2d.font_small,
                pal.text_secondary,
            );
            draw_tool_pill(
                d2d,
                state,
                sync_btn,
                "Sync Left → Right",
                rep.only_left + rep.modified > 0,
                true,
            );

            d2d.fill_rounded(list, 6.0, pal.surface_bg);
            d2d.stroke_rounded(list, 6.0, 1.0, pal.border_subtle);

            if rep.items.is_empty() {
                d2d.draw_text(
                    "Folders are identical!",
                    list.inset(16.0, 16.0),
                    &d2d.font_ui,
                    [0.30, 0.84, 0.50, 1.0],
                );
                return;
            }
            if let Some(rt) = &d2d.target {
                let clip = to_d2d_rect(list);
                unsafe {
                    rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                }
                let row_h = 25.0f32;
                let first = (*scroll_y / row_h).floor().max(0.0) as usize;
                let vis = (list.h / row_h).ceil() as usize + 2;
                let last = (first + vis).min(rep.items.len());
                for (idx, it) in rep.items.iter().enumerate().take(last).skip(first) {
                    let ry = list.y + 4.0 + idx as f32 * row_h - *scroll_y;
                    let (tag, col) = match it.status {
                        DiffStatus::OnlyLeft => ("+ LEFT ", [0.30, 0.84, 0.50, 1.0]),
                        DiffStatus::OnlyRight => ("- RIGHT", [0.95, 0.38, 0.42, 1.0]),
                        DiffStatus::LeftNewer => ("→ NEWER", pal.accent),
                        DiffStatus::RightNewer => ("← NEWER", [0.98, 0.68, 0.28, 1.0]),
                        DiffStatus::SizeDiffers => ("≠ SIZE ", [0.98, 0.68, 0.28, 1.0]),
                        DiffStatus::Identical => ("= SAME ", pal.text_muted),
                    };
                    d2d.draw_text(
                        tag,
                        RectF::new(list.x + 10.0, ry, 72.0, row_h),
                        &d2d.font_small,
                        col,
                    );
                    d2d.draw_text(
                        &it.rel_path,
                        RectF::new(list.x + 86.0, ry, (list.w - 220.0).max(80.0), row_h),
                        &d2d.font_small,
                        pal.text_primary,
                    );
                    let sizes = format!(
                        "{} / {}",
                        format_bytes(it.left_size),
                        format_bytes(it.right_size)
                    );
                    d2d.draw_text(
                        &sizes,
                        RectF::new(list.right() - 134.0, ry, 124.0, row_h),
                        &d2d.font_small_right,
                        pal.text_muted,
                    );
                }
                unsafe {
                    rt.PopAxisAlignedClip();
                }
            }
        }
        ToolModal::FolderRules { report, scroll_y } => {
            let (preset_btn, dry_btn, run_btn, list) = rules_geom(m);
            let rule_count = state.rule_store.rules.len();
            let summary = if let Some(rep) = report {
                if rep.dry_run {
                    format!(
                        "{rule_count} rule(s)  •  {} file(s) would match",
                        rep.matches.len()
                    )
                } else {
                    format!(
                        "{rule_count} rule(s)  •  Organized {} file(s)  ({} err)",
                        rep.executed,
                        rep.errors.len()
                    )
                }
            } else {
                format!("{rule_count} rule(s) loaded from rules.toml")
            };
            d2d.draw_text(
                &summary,
                RectF::new(m.x + 16.0, m.y + 54.0, (m.w - 430.0).max(100.0), 26.0),
                &d2d.font_small,
                pal.text_secondary,
            );
            draw_tool_pill(d2d, state, preset_btn, "+ Downloads Presets", false, true);
            draw_tool_pill(
                d2d,
                state,
                dry_btn,
                "Preview (Dry Run)",
                false,
                rule_count > 0,
            );
            draw_tool_pill(
                d2d,
                state,
                run_btn,
                "Run Rules Now",
                rule_count > 0,
                rule_count > 0,
            );

            d2d.fill_rounded(list, 6.0, pal.surface_bg);
            d2d.stroke_rounded(list, 6.0, 1.0, pal.border_subtle);

            if state.rule_store.rules.is_empty() {
                d2d.draw_text(
                    "No rules yet. Click '+ Downloads Presets' to add smart rules for Images, Docs, Archives & Installers, or edit rules.toml.",
                    list.inset(16.0, 16.0),
                    &d2d.font_doc_wrap,
                    pal.text_muted,
                );
                return;
            }

            if let Some(rt) = &d2d.target {
                let clip = to_d2d_rect(list);
                unsafe {
                    rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                }
                let mut y = list.y + 8.0 - *scroll_y;
                let row_h = 26.0f32;
                for rule in &state.rule_store.rules {
                    if y + row_h >= list.y && y <= list.bottom() {
                        let exts = if rule.extensions.is_empty() {
                            "*".to_string()
                        } else {
                            rule.extensions.join(",")
                        };
                        let act = match &rule.action {
                            snappy_tools::RuleAction::MoveTo(d) => format!("→ {}", d.display()),
                            snappy_tools::RuleAction::ApplyTag(c) => format!("Tag {}", c.label()),
                        };
                        let line = format!(
                            "[{}] {}   [{}]   {act}",
                            if rule.enabled { "ON" } else { "OFF" },
                            rule.name,
                            exts
                        );
                        d2d.draw_text(
                            &line,
                            RectF::new(list.x + 12.0, y, list.w - 24.0, row_h),
                            &d2d.font_small,
                            pal.text_primary,
                        );
                    }
                    y += row_h;
                }
                if let Some(rep) = report {
                    if !rep.matches.is_empty() {
                        y += 10.0;
                        d2d.draw_text(
                            if rep.dry_run {
                                "Preview Matches:"
                            } else {
                                "Processed:"
                            },
                            RectF::new(list.x + 12.0, y, list.w - 24.0, 22.0),
                            &d2d.font_small,
                            pal.accent,
                        );
                        y += 22.0;
                        for rm in rep.matches.iter().take(100) {
                            if y + 22.0 >= list.y && y <= list.bottom() {
                                let fname = rm
                                    .file
                                    .file_name()
                                    .map(|s| s.to_string_lossy().into_owned())
                                    .unwrap_or_default();
                                d2d.draw_text(
                                    &format!("• {fname}   ({})", rm.action_summary),
                                    RectF::new(list.x + 18.0, y, list.w - 30.0, 22.0),
                                    &d2d.font_small,
                                    pal.text_secondary,
                                );
                            }
                            y += 22.0;
                        }
                    }
                }
                unsafe {
                    rt.PopAxisAlignedClip();
                }
            }
        }
        ToolModal::Settings => {
            crate::settings_modal::draw_settings_modal(d2d, state, layout, m);
        }
        ToolModal::Shortcuts => {
            crate::settings_modal::draw_shortcuts_modal(d2d, state, m);
        }
    }
}

fn draw_labeled_input(
    d2d: &D2dContext,
    state: &AppState,
    rect: RectF,
    label: &str,
    value: &str,
    focused: bool,
) {
    let pal = state.palette;
    d2d.draw_text(
        label,
        RectF::new(rect.x, rect.y - 16.0, rect.w, 15.0),
        &d2d.font_small,
        pal.text_muted,
    );
    d2d.fill_rounded(rect, 6.0, pal.input_bg);
    d2d.stroke_rounded(
        rect,
        6.0,
        if focused { 1.4 } else { 1.0 },
        if focused {
            pal.accent
        } else {
            pal.border_subtle
        },
    );
    let txt = if focused {
        format!("{value}|")
    } else {
        value.to_string()
    };
    d2d.draw_text(&txt, rect.inset(8.0, 0.0), &d2d.font_ui, pal.text_primary);
}

fn draw_tool_pill(
    d2d: &D2dContext,
    state: &AppState,
    rect: RectF,
    label: &str,
    active: bool,
    enabled: bool,
) {
    let pal = state.palette;
    let hov = enabled && rect.contains(state.hover_pos.0, state.hover_pos.1);
    d2d.fill_rounded(
        rect,
        6.0,
        if active {
            pal.accent_soft
        } else if hov {
            pal.row_hover_bg
        } else {
            pal.input_bg
        },
    );
    d2d.stroke_rounded(
        rect,
        6.0,
        1.0,
        if active || hov {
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
        } else if active {
            pal.accent
        } else {
            pal.text_primary
        },
    );
}

pub fn handle_modal_mouse_move(state: &mut AppState, layout: &UiLayout, x: f32, y: f32) {
    let m = modal_rect(layout);
    if let ToolModal::Treemap {
        data: Some(td),
        hovered,
        ..
    } = &mut state.tool_modal
    {
        let (_, canvas) = treemap_rects_geom(m);
        let rects = squarify(&td.items, canvas.x, canvas.y, canvas.w, canvas.h);
        *hovered = rects
            .iter()
            .find(|r| RectF::new(r.x, r.y, r.w, r.h).contains(x, y))
            .map(|r| r.item_idx);
    }
}

pub fn handle_modal_wheel(state: &mut AppState, delta: f32) {
    match &mut state.tool_modal {
        ToolModal::BatchRename { scroll_y, .. }
        | ToolModal::Duplicates { scroll_y, .. }
        | ToolModal::FolderDiff { scroll_y, .. }
        | ToolModal::FolderRules { scroll_y, .. } => {
            *scroll_y = (*scroll_y - delta * 64.0).max(0.0);
        }
        _ => {}
    }
}

pub fn handle_modal_click(
    state: &mut AppState,
    d2d: &mut D2dContext,
    hwnd: HWND,
    layout: &UiLayout,
    x: f32,
    y: f32,
) {
    let m = modal_rect(layout);
    if !m.contains(x, y) || close_btn_rect(m).contains(x, y) {
        state.close_tool_modal();
        return;
    }

    if matches!(state.tool_modal, ToolModal::Settings) {
        crate::settings_modal::handle_settings_click(state, d2d, hwnd, m, x, y);
        return;
    }

    match &mut state.tool_modal {
        ToolModal::None | ToolModal::Settings | ToolModal::Shortcuts => {}
        ToolModal::BatchRename {
            rule,
            active_field,
            previews,
            last_undo,
            ..
        } => {
            let g = rename_geom(m);
            if g.find_box.contains(x, y) {
                *active_field = BatchRenameField::Find;
            } else if g.replace_box.contains(x, y) {
                *active_field = BatchRenameField::Replace;
            } else if g.prefix_box.contains(x, y) {
                *active_field = BatchRenameField::Prefix;
            } else if g.suffix_box.contains(x, y) {
                *active_field = BatchRenameField::Suffix;
            } else if g.btn_regex.contains(x, y) {
                rule.use_regex = !rule.use_regex;
                state.refresh_batch_rename_preview();
            } else if g.btn_counter.contains(x, y) {
                rule.counter_start = if rule.counter_start.is_some() {
                    None
                } else {
                    Some(1)
                };
                state.refresh_batch_rename_preview();
            } else if g.btn_case.contains(x, y) {
                rule.case_mode = rule.case_mode.next();
                state.refresh_batch_rename_preview();
            } else if g.btn_apply.contains(x, y) {
                match apply_batch_rename(previews) {
                    Ok(log) => {
                        let count = log.len();
                        let global_log = log.clone();
                        *last_undo = log;
                        state.push_undo(crate::state::UndoOp::BatchRename { pairs: global_log });
                        state.show_toast(format!("Renamed {count} item(s) — Ctrl+Z to Undo"));
                        state.trigger_load_visible();
                    }
                    Err(e) => state.show_toast(e),
                }
            } else if g.btn_undo.contains(x, y) && !last_undo.is_empty() {
                let log = std::mem::take(last_undo);
                match undo_batch_rename(&log) {
                    Ok(n) => {
                        state.show_toast(format!("Undid {n} rename(s)"));
                        state.trigger_load_visible();
                    }
                    Err(e) => state.show_toast(e),
                }
            }
        }
        ToolModal::Hashes {
            result,
            compare_focused,
            ..
        } => {
            *compare_focused = hash_compare_rect(m).contains(x, y);
            if let Some(Ok(h)) = result {
                let digests = [
                    ("CRC32", h.crc32.clone()),
                    ("MD5", h.md5.clone()),
                    ("SHA-256", h.sha256.clone()),
                    ("BLAKE3", h.blake3.clone()),
                ];
                for (i, (name, val)) in digests.iter().enumerate() {
                    if hash_row_copy_rect(m, i).contains(x, y) {
                        if snappy_shell::copy_text_to_clipboard(hwnd, val).is_ok() {
                            state.show_toast(format!("Copied {name} digest"));
                        }
                        break;
                    }
                }
            }
        }
        ToolModal::Duplicates {
            report,
            scroll_y,
            marked,
            ..
        } => {
            let (auto_btn, del_btn, list) = dup_btns(m);
            if let Some(rep) = report {
                if auto_btn.contains(x, y) {
                    marked.clear();
                    for g in &rep.groups {
                        for p in g.files.iter().skip(1) {
                            marked.insert(p.clone());
                        }
                    }
                    let count = marked.len();
                    state.show_toast(format!(
                        "Marked {count} duplicate(s) (keeping 1st copy of each)"
                    ));
                    return;
                }
                if del_btn.contains(x, y) && !marked.is_empty() {
                    let targets: Vec<PathBuf> = marked.iter().cloned().collect();
                    let root = rep.root.clone();
                    match snappy_shell::delete_files(hwnd, &targets, false) {
                        Ok(()) => {
                            state.show_toast(format!("Recycled {} duplicate(s)", targets.len()));
                            state.trigger_load_visible();
                            state.open_duplicates(root);
                        }
                        Err(e) => state.show_toast(e),
                    }
                    return;
                }
                if list.contains(x, y) {
                    let row_h = 24.0f32;
                    let mut cy = list.y + 6.0 - *scroll_y;
                    for g in &rep.groups {
                        cy += row_h;
                        for p in &g.files {
                            if y >= cy && y < cy + row_h {
                                if !marked.remove(p) {
                                    marked.insert(p.clone());
                                }
                                return;
                            }
                            cy += row_h;
                        }
                        cy += 4.0;
                    }
                }
            }
        }
        ToolModal::Treemap { root, data, .. } => {
            let (up_btn, canvas) = treemap_rects_geom(m);
            if up_btn.contains(x, y) {
                if let Some(parent) = root.parent().map(|p| p.to_path_buf()) {
                    state.open_treemap(parent);
                }
                return;
            }
            if let Some(td) = data {
                let rects = squarify(&td.items, canvas.x, canvas.y, canvas.w, canvas.h);
                if let Some(hit) = rects
                    .iter()
                    .find(|r| RectF::new(r.x, r.y, r.w, r.h).contains(x, y))
                {
                    let item = &td.items[hit.item_idx];
                    if item.is_dir {
                        let next = item.path.clone();
                        state.open_treemap(next);
                    }
                }
            }
        }
        ToolModal::FolderDiff {
            left,
            right,
            report,
            ..
        } => {
            let (sync_btn, _) = diff_geom(m);
            if sync_btn.contains(x, y) {
                if let Some(rep) = report {
                    match sync_left_to_right(rep) {
                        Ok(n) => {
                            let l = left.clone();
                            let r = right.clone();
                            let hidden = state.config.show_hidden;
                            *report = Some(compare_folders(&l, &r, hidden));
                            state.show_toast(format!("Synced {n} file(s) Left → Right"));
                            state.trigger_load_visible();
                        }
                        Err(e) => state.show_toast(e),
                    }
                }
            }
        }
        ToolModal::FolderRules { report, .. } => {
            let (preset_btn, dry_btn, run_btn, _) = rules_geom(m);
            if preset_btn.contains(x, y) {
                let dl = state
                    .places
                    .iter()
                    .find(|p| p.name.eq_ignore_ascii_case("Downloads"))
                    .map(|p| p.path.clone())
                    .unwrap_or_else(|| state.tabs[state.active_tab].path.clone());
                state.rule_store.add_downloads_presets(&dl);
                state.rule_store.save();
                *report = Some(snappy_tools::evaluate_rules(
                    &state.rule_store,
                    &mut state.tag_store,
                    true,
                ));
                state.toast = Some((
                    "Added Downloads auto-organize presets".to_string(),
                    std::time::Instant::now(),
                ));
            } else if dry_btn.contains(x, y) {
                *report = Some(snappy_tools::evaluate_rules(
                    &state.rule_store,
                    &mut state.tag_store,
                    true,
                ));
            } else if run_btn.contains(x, y) {
                let rep =
                    snappy_tools::evaluate_rules(&state.rule_store, &mut state.tag_store, false);
                let count = rep.executed;
                *report = Some(rep);
                state.toast = Some((
                    format!("Organized {count} file(s) with Folder Rules"),
                    std::time::Instant::now(),
                ));
                state.trigger_load_visible();
            }
        }
    }
}

pub fn handle_modal_char(state: &mut AppState, ch: char) -> bool {
    if ch.is_control() {
        return false;
    }
    match &mut state.tool_modal {
        ToolModal::BatchRename {
            rule, active_field, ..
        } => {
            let target = match active_field {
                BatchRenameField::Find => &mut rule.find,
                BatchRenameField::Replace => &mut rule.replace,
                BatchRenameField::Prefix => &mut rule.prefix,
                BatchRenameField::Suffix => &mut rule.suffix,
            };
            target.push(ch);
            state.refresh_batch_rename_preview();
            true
        }
        ToolModal::Hashes {
            compare_buf,
            compare_focused,
            ..
        } if *compare_focused => {
            compare_buf.push(ch);
            true
        }
        _ => true,
    }
}

pub fn handle_modal_key(state: &mut AppState, vk: u16) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_BACK, VK_ESCAPE, VK_TAB};

    if vk == VK_ESCAPE.0 {
        state.close_tool_modal();
        return true;
    }
    match &mut state.tool_modal {
        ToolModal::BatchRename {
            rule, active_field, ..
        } => {
            if vk == VK_TAB.0 {
                *active_field = active_field.next();
                return true;
            }
            if vk == VK_BACK.0 {
                let target = match active_field {
                    BatchRenameField::Find => &mut rule.find,
                    BatchRenameField::Replace => &mut rule.replace,
                    BatchRenameField::Prefix => &mut rule.prefix,
                    BatchRenameField::Suffix => &mut rule.suffix,
                };
                target.pop();
                state.refresh_batch_rename_preview();
                return true;
            }
            true
        }
        ToolModal::Hashes {
            compare_buf,
            compare_focused,
            ..
        } if *compare_focused && vk == VK_BACK.0 => {
            compare_buf.pop();
            true
        }
        _ => true,
    }
}
