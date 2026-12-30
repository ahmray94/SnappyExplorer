use snappy_core::format_bytes;
use snappy_transfer::{ConflictResolution, TransferKind, TransferStatus};

use crate::d2d::D2dContext;
use crate::layout::{RectF, UiLayout};
use crate::state::AppState;

const PANEL_W: f32 = 380.0;
const ROW_H: f32 = 58.0;
const HEADER_H: f32 = 34.0;

pub fn queue_rect(state: &AppState, layout: &UiLayout) -> Option<RectF> {
    let snaps = state.transfer_worker.snapshots();
    let conflict = state.transfer_worker.active_conflict();
    let should_show =
        state.show_transfer_queue || conflict.is_some() || state.transfer_worker.has_active_jobs();
    if !should_show || (snaps.is_empty() && !state.show_transfer_queue) {
        return None;
    }

    let conflict_h = if conflict.is_some() { 118.0 } else { 0.0 };
    let rows = snaps.len().clamp(0, 4) as f32;
    let body_h = if rows == 0.0 {
        44.0
    } else {
        rows * ROW_H + 8.0
    };
    let total_h = HEADER_H + conflict_h + body_h;

    let x = (layout.width - PANEL_W - 14.0).max(12.0);
    let y = (layout.status_bar.y - total_h - 10.0).max(layout.toolbar.bottom() + 8.0);
    Some(RectF::new(x, y, PANEL_W, total_h))
}

fn header_rects(panel: RectF) -> (RectF, RectF, RectF) {
    let close = RectF::new(panel.right() - 28.0, panel.y + 6.0, 22.0, 22.0);
    let clear = RectF::new(close.x - 52.0, panel.y + 6.0, 46.0, 22.0);
    let blake = RectF::new(clear.x - 74.0, panel.y + 6.0, 68.0, 22.0);
    (blake, clear, close)
}

fn conflict_rects(panel: RectF) -> (RectF, RectF, RectF, RectF, RectF) {
    let cy = panel.y + HEADER_H + 6.0;
    let bx = panel.x + 12.0;
    let bw = 78.0;
    let gap = 6.0;
    let by = cy + 68.0;
    let r_over = RectF::new(bx, by, bw, 24.0);
    let r_skip = RectF::new(r_over.right() + gap, by, 62.0, 24.0);
    let r_both = RectF::new(r_skip.right() + gap, by, 76.0, 24.0);
    let r_newer = RectF::new(r_both.right() + gap, by, 68.0, 24.0);
    let r_all = RectF::new(r_newer.right() + gap, by, 60.0, 24.0);
    (r_over, r_skip, r_both, r_newer, r_all)
}

fn job_action_rects(row: RectF) -> (RectF, RectF, RectF) {
    let cancel = RectF::new(row.right() - 28.0, row.y + 6.0, 22.0, 20.0);
    let pause = RectF::new(cancel.x - 56.0, row.y + 6.0, 52.0, 20.0);
    let limit = RectF::new(pause.x - 62.0, row.y + 6.0, 58.0, 20.0);
    (limit, pause, cancel)
}

fn draw_pill(d2d: &D2dContext, state: &AppState, r: RectF, label: &str, active: bool) {
    let pal = state.palette;
    let hov = r.contains(state.hover_pos.0, state.hover_pos.1);
    d2d.fill_rounded(
        r,
        5.0,
        if active {
            pal.accent_soft
        } else if hov {
            pal.row_hover_bg
        } else {
            pal.input_bg
        },
    );
    d2d.stroke_rounded(
        r,
        5.0,
        1.0,
        if active || hov {
            pal.accent
        } else {
            pal.border_subtle
        },
    );
    d2d.draw_text(
        label,
        r,
        &d2d.font_small,
        if active { pal.accent } else { pal.text_primary },
    );
}

pub fn draw_transfer_overlay(d2d: &D2dContext, state: &AppState, layout: &UiLayout) {
    let Some(panel) = queue_rect(state, layout) else {
        return;
    };
    let pal = state.palette;
    d2d.fill_rounded(panel, 10.0, pal.menu_bg);
    d2d.stroke_rounded(panel, 10.0, 1.2, pal.accent);

    // Header
    d2d.draw_text(
        "File Transfers",
        RectF::new(panel.x + 12.0, panel.y, 130.0, HEADER_H),
        &d2d.font_ui_bold,
        pal.text_primary,
    );
    let (blake_btn, clear_btn, close_btn) = header_rects(panel);
    draw_pill(
        d2d,
        state,
        blake_btn,
        if state.config.verify_transfers_blake3 {
            "BLAKE3 ✓"
        } else {
            "BLAKE3"
        },
        state.config.verify_transfers_blake3,
    );
    draw_pill(d2d, state, clear_btn, "Clear", false);
    draw_pill(d2d, state, close_btn, "×", false);
    d2d.draw_line(
        panel.x + 1.0,
        panel.y + HEADER_H,
        panel.right() - 1.0,
        panel.y + HEADER_H,
        1.0,
        pal.border_subtle,
    );

    let mut y = panel.y + HEADER_H;

    // Optional Conflict Resolution prompt
    if let Some(conflict) = state.transfer_worker.active_conflict() {
        let box_r = RectF::new(panel.x + 8.0, y + 6.0, panel.w - 16.0, 106.0);
        d2d.fill_rounded(box_r, 7.0, pal.surface_bg);
        d2d.stroke_rounded(box_r, 7.0, 1.1, pal.danger);

        let fname = conflict
            .dest
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        d2d.draw_text(
            &format!("Conflict: {fname}"),
            RectF::new(box_r.x + 10.0, box_r.y + 6.0, box_r.w - 20.0, 20.0),
            &d2d.font_ui_bold,
            pal.text_primary,
        );
        let meta = format!(
            "Source: {} ({})  •  Existing: {}",
            format_bytes(conflict.source_size),
            if conflict.source_newer {
                "newer"
            } else {
                "older/same"
            },
            format_bytes(conflict.dest_size)
        );
        d2d.draw_text(
            &meta,
            RectF::new(box_r.x + 10.0, box_r.y + 28.0, box_r.w - 20.0, 18.0),
            &d2d.font_small,
            pal.text_secondary,
        );

        let (r_over, r_skip, r_both, r_newer, r_all) = conflict_rects(panel);
        draw_pill(d2d, state, r_over, "Replace", false);
        draw_pill(d2d, state, r_skip, "Skip", false);
        draw_pill(d2d, state, r_both, "Keep Both", false);
        draw_pill(d2d, state, r_newer, "If Newer", false);
        draw_pill(
            d2d,
            state,
            r_all,
            if state.transfer_apply_all_conflict {
                "All ✓"
            } else {
                "All"
            },
            state.transfer_apply_all_conflict,
        );
        y += 118.0;
    }

    let snaps = state.transfer_worker.snapshots();
    if snaps.is_empty() {
        d2d.draw_text(
            "No active or recent transfers. (Ctrl+J to hide)",
            RectF::new(panel.x + 12.0, y + 6.0, panel.w - 24.0, 32.0),
            &d2d.font_small,
            pal.text_muted,
        );
        return;
    }

    for job in snaps.iter().rev().take(4) {
        let row = RectF::new(panel.x + 8.0, y + 4.0, panel.w - 16.0, ROW_H - 6.0);
        d2d.fill_rounded(row, 6.0, pal.surface_bg);
        d2d.stroke_rounded(row, 6.0, 1.0, pal.border_subtle);

        let verb = if job.kind == TransferKind::Move {
            "Move"
        } else {
            "Copy"
        };
        let status_lbl = match job.status {
            TransferStatus::Queued => "Queued",
            TransferStatus::Running => "Running",
            TransferStatus::Paused => "Paused",
            TransferStatus::WaitingConflict => "Conflict",
            TransferStatus::Completed => {
                if job.verified_ok == Some(true) {
                    "Done ✓"
                } else {
                    "Done"
                }
            }
            TransferStatus::Failed => "Failed",
            TransferStatus::Cancelled => "Cancelled",
        };
        let title = format!("{verb} {} item(s)  •  {status_lbl}", job.sources.len());
        d2d.draw_text(
            &title,
            RectF::new(row.x + 10.0, row.y + 4.0, (row.w - 190.0).max(80.0), 22.0),
            &d2d.font_small,
            if job.status == TransferStatus::Failed {
                pal.danger
            } else {
                pal.text_primary
            },
        );

        let (limit_btn, pause_btn, cancel_btn) = job_action_rects(row);
        match job.status {
            TransferStatus::Running | TransferStatus::Paused | TransferStatus::Queued => {
                let lim_label = match job.speed_limit_mbps {
                    None => "Max",
                    Some(v) if v >= 40.0 => "50 MB/s",
                    Some(_) => "10 MB/s",
                };
                draw_pill(
                    d2d,
                    state,
                    limit_btn,
                    lim_label,
                    job.speed_limit_mbps.is_some(),
                );
                draw_pill(
                    d2d,
                    state,
                    pause_btn,
                    if job.status == TransferStatus::Paused {
                        "Resume"
                    } else {
                        "Pause"
                    },
                    job.status == TransferStatus::Paused,
                );
                draw_pill(d2d, state, cancel_btn, "×", false);
            }
            TransferStatus::Failed if !job.failed_items.is_empty() => {
                draw_pill(d2d, state, pause_btn, "Retry", false);
            }
            _ => {}
        }

        // Progress bar
        let bar = RectF::new(row.x + 10.0, row.y + 30.0, row.w - 20.0, 6.0);
        d2d.fill_rounded(bar, 3.0, pal.input_bg);
        let pct = if job.bytes_total > 0 {
            (job.bytes_done as f64 / job.bytes_total as f64).clamp(0.0, 1.0) as f32
        } else if job.status == TransferStatus::Completed {
            1.0
        } else {
            0.0
        };
        if pct > 0.0 {
            d2d.fill_rounded(
                RectF::new(bar.x, bar.y, (bar.w * pct).max(4.0), bar.h),
                3.0,
                if job.status == TransferStatus::Failed {
                    pal.danger
                } else {
                    pal.accent
                },
            );
        }

        let speed_txt = if job.speed_bps > 1.0 {
            format!("  •  {}/s", format_bytes(job.speed_bps as u64))
        } else {
            String::new()
        };
        let sub = format!(
            "{} / {}{speed_txt}  •  {}/{} files",
            format_bytes(job.bytes_done),
            format_bytes(job.bytes_total),
            job.files_done,
            job.files_total
        );
        d2d.draw_text(
            &sub,
            RectF::new(row.x + 10.0, row.y + 37.0, row.w - 20.0, 14.0),
            &d2d.font_small,
            pal.text_muted,
        );
        y += ROW_H;
    }
}

/// Handles a left-click on the Transfer Queue overlay. Returns `true` if the click was consumed.
pub fn handle_transfer_click(state: &mut AppState, layout: &UiLayout, x: f32, y: f32) -> bool {
    let Some(panel) = queue_rect(state, layout) else {
        return false;
    };
    if !panel.contains(x, y) {
        return false;
    }

    let (blake_btn, clear_btn, close_btn) = header_rects(panel);
    if close_btn.contains(x, y) {
        state.show_transfer_queue = false;
        return true;
    }
    if clear_btn.contains(x, y) {
        state.transfer_worker.clear_completed();
        return true;
    }
    if blake_btn.contains(x, y) {
        state.config.verify_transfers_blake3 = !state.config.verify_transfers_blake3;
        state.config.save();
        state.show_toast(if state.config.verify_transfers_blake3 {
            "BLAKE3 transfer verification enabled"
        } else {
            "BLAKE3 transfer verification disabled"
        });
        return true;
    }

    let mut cur_y = panel.y + HEADER_H;
    if let Some(conflict) = state.transfer_worker.active_conflict() {
        let (r_over, r_skip, r_both, r_newer, r_all) = conflict_rects(panel);
        if r_all.contains(x, y) {
            state.transfer_apply_all_conflict = !state.transfer_apply_all_conflict;
            return true;
        }
        let apply_all = state.transfer_apply_all_conflict;
        let choice = if r_over.contains(x, y) {
            Some(ConflictResolution::Overwrite)
        } else if r_skip.contains(x, y) {
            Some(ConflictResolution::Skip)
        } else if r_both.contains(x, y) {
            Some(ConflictResolution::KeepBoth)
        } else if r_newer.contains(x, y) {
            Some(ConflictResolution::OverwriteIfNewer)
        } else {
            None
        };
        if let Some(res) = choice {
            state
                .transfer_worker
                .resolve_conflict(conflict.job_id, res, apply_all);
            state.transfer_apply_all_conflict = false;
            return true;
        }
        cur_y += 118.0;
    }

    let snaps = state.transfer_worker.snapshots();
    for job in snaps.iter().rev().take(4) {
        let row = RectF::new(panel.x + 8.0, cur_y + 4.0, panel.w - 16.0, ROW_H - 6.0);
        let (limit_btn, pause_btn, cancel_btn) = job_action_rects(row);
        if matches!(
            job.status,
            TransferStatus::Running | TransferStatus::Paused | TransferStatus::Queued
        ) {
            if cancel_btn.contains(x, y) {
                state.transfer_worker.cancel(job.id);
                return true;
            }
            if pause_btn.contains(x, y) {
                if job.status == TransferStatus::Paused {
                    state.transfer_worker.resume(job.id);
                } else {
                    state.transfer_worker.pause(job.id);
                }
                return true;
            }
            if limit_btn.contains(x, y) {
                let next = match job.speed_limit_mbps {
                    None => Some(50.0),
                    Some(v) if v >= 40.0 => Some(10.0),
                    Some(_) => None,
                };
                state.transfer_worker.set_speed_limit(job.id, next);
                return true;
            }
        } else if job.status == TransferStatus::Failed
            && !job.failed_items.is_empty()
            && pause_btn.contains(x, y)
        {
            state.transfer_worker.retry_failed(job.id);
            return true;
        }
        cur_y += ROW_H;
    }

    true
}
