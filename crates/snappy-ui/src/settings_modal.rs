use snappy_core::{ThemeMode, ViewMode};
use windows::Win32::Foundation::HWND;

use crate::d2d::D2dContext;
use crate::layout::{RectF, UiLayout};
use crate::state::AppState;

const FONT_SCALES: [f32; 5] = [0.9, 1.0, 1.1, 1.2, 1.3];

fn toggle_rect(m: RectF, col: usize, row: usize) -> RectF {
    let pad = 20.0;
    let gap = 20.0;
    let col_w = (m.w - pad * 2.0 - gap) * 0.5;
    let avail_h = (m.h - 102.0).max(200.0);
    let row_step = (avail_h / 5.0).clamp(48.0, 62.0);
    let x = m.x + pad + col as f32 * (col_w + gap);
    let y = m.y + 54.0 + row as f32 * row_step;
    RectF::new(x, y + 18.0, col_w.min(340.0), 26.0)
}

pub fn draw_settings_modal(d2d: &D2dContext, state: &AppState, layout: &UiLayout, m: RectF) {
    let pal = state.palette;
    let cfg = &state.config;
    let is_default_fm = snappy_shell::is_default_file_manager();

    let items: [(usize, usize, &str, String, bool); 10] = [
        (
            0,
            0,
            "Theme",
            if cfg.theme == ThemeMode::Dark {
                "Dark Mode"
            } else {
                "Light Mode"
            }
            .to_string(),
            cfg.theme == ThemeMode::Dark,
        ),
        (
            1,
            0,
            "UI & Preview Font Scale",
            format!(
                "{}%  (Click to cycle)",
                (cfg.font_scale * 100.0).round() as i32
            ),
            (cfg.font_scale - 1.0).abs() > 0.02,
        ),
        (
            0,
            1,
            "Default View Mode",
            match cfg.view_mode {
                ViewMode::Details => "Details (List)",
                ViewMode::Grid => "Grid Thumbnails",
                ViewMode::Columns => "Miller Columns",
            }
            .to_string(),
            false,
        ),
        (
            1,
            1,
            "Hidden & System Files",
            if cfg.show_hidden { "Shown" } else { "Hidden" }.to_string(),
            cfg.show_hidden,
        ),
        (
            0,
            2,
            "Developer Mode (Git Badges)",
            if cfg.dev_mode { "Enabled" } else { "Off" }.to_string(),
            cfg.dev_mode,
        ),
        (
            1,
            2,
            "BLAKE3 Transfer Verification",
            if cfg.verify_transfers_blake3 {
                "Verify All Copies"
            } else {
                "Off (Fastest)"
            }
            .to_string(),
            cfg.verify_transfers_blake3,
        ),
        (
            0,
            3,
            "Single-Instance Tabs",
            if cfg.single_instance {
                "Reuse Open Window"
            } else {
                "Allow Multiple Windows"
            }
            .to_string(),
            cfg.single_instance,
        ),
        (
            1,
            3,
            "Auto-Check GitHub Updates",
            if cfg.auto_check_updates {
                "Enabled"
            } else {
                "Manual Only"
            }
            .to_string(),
            cfg.auto_check_updates,
        ),
        (
            0,
            4,
            "Default File Manager (HKCU)",
            if is_default_fm {
                "SnappyExplorer (Click to Restore)"
            } else {
                "Windows Explorer (Click to Set)"
            }
            .to_string(),
            is_default_fm,
        ),
        (
            1,
            4,
            "Performance HUD (Status Bar)",
            if cfg.show_perf_hud { "Shown" } else { "Hidden" }.to_string(),
            cfg.show_perf_hud,
        ),
    ];

    for (col, row, label, value, active) in items {
        let r = toggle_rect(m, col, row);
        d2d.draw_text(
            label,
            RectF::new(r.x, r.y - 18.0, r.w, 16.0),
            &d2d.font_small,
            pal.text_muted,
        );
        let hov = r.contains(state.hover_pos.0, state.hover_pos.1);
        d2d.fill_rounded(
            r,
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
            r,
            6.0,
            1.0,
            if active || hov {
                pal.accent
            } else {
                pal.border_subtle
            },
        );
        d2d.draw_text(
            &value,
            r.inset(10.0, 0.0),
            &d2d.font_ui,
            if active { pal.accent } else { pal.text_primary },
        );
    }

    let footer = format!(
        "Config: {}   •   Pinned: {}   •   Network Bookmarks: {}   •   Recent: {}",
        snappy_core::AppConfig::config_path()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "portable".to_string()),
        cfg.pinned_paths.len(),
        cfg.network_bookmarks.len(),
        cfg.recent_folders.len(),
    );
    d2d.draw_text(
        &footer,
        RectF::new(m.x + 20.0, m.bottom() - 36.0, (m.w - 40.0).max(120.0), 22.0),
        &d2d.font_small,
        pal.text_muted,
    );
    let _ = layout;
}

pub fn handle_settings_click(
    state: &mut AppState,
    d2d: &mut D2dContext,
    hwnd: HWND,
    m: RectF,
    x: f32,
    y: f32,
) {
    if toggle_rect(m, 0, 0).contains(x, y) {
        state.toggle_theme();
        crate::window::apply_win11_dwm_public(hwnd, state.config.theme);
    } else if toggle_rect(m, 1, 0).contains(x, y) {
        let cur = state.config.font_scale;
        let idx = FONT_SCALES
            .iter()
            .position(|&s| (s - cur).abs() < 0.04)
            .unwrap_or(1);
        let next = FONT_SCALES[(idx + 1) % FONT_SCALES.len()];
        state.config.font_scale = next;
        state.config.save();
        let _ = d2d.set_font_scale(next);
        state.show_toast(format!("Font scale: {}%", (next * 100.0).round() as i32));
    } else if toggle_rect(m, 0, 1).contains(x, y) {
        state.toggle_view_mode();
    } else if toggle_rect(m, 1, 1).contains(x, y) {
        state.config.show_hidden = !state.config.show_hidden;
        state.config.save();
        state.trigger_load_visible();
    } else if toggle_rect(m, 0, 2).contains(x, y) {
        state.config.dev_mode = !state.config.dev_mode;
        state.config.save();
        if state.config.dev_mode {
            state.request_git_status_if_enabled();
        } else {
            state.git_status = snappy_tools::GitDirStatus::default();
        }
    } else if toggle_rect(m, 1, 2).contains(x, y) {
        state.config.verify_transfers_blake3 = !state.config.verify_transfers_blake3;
        state.config.save();
    } else if toggle_rect(m, 0, 3).contains(x, y) {
        state.config.single_instance = !state.config.single_instance;
        state.config.save();
    } else if toggle_rect(m, 1, 3).contains(x, y) {
        state.config.auto_check_updates = !state.config.auto_check_updates;
        state.config.save();
    } else if toggle_rect(m, 0, 4).contains(x, y) {
        if snappy_shell::is_default_file_manager() {
            match snappy_shell::restore_windows_explorer_default() {
                Ok(()) => state.show_toast("Restored Windows Explorer as default"),
                Err(e) => state.show_toast(e),
            }
        } else if let Ok(exe) = std::env::current_exe() {
            match snappy_shell::set_as_default_file_manager(&exe) {
                Ok(()) => state.show_toast("SnappyExplorer set as default file manager"),
                Err(e) => state.show_toast(e),
            }
        }
    } else if toggle_rect(m, 1, 4).contains(x, y) {
        state.config.show_perf_hud = !state.config.show_perf_hud;
        state.config.save();
    }
}

pub fn draw_shortcuts_modal(d2d: &D2dContext, state: &AppState, m: RectF) {
    let pal = state.palette;
    let left_items: &[(&str, &str)] = &[
        ("NAVIGATION", ""),
        ("Ctrl + K", "Command Palette"),
        ("Ctrl + P", "Recent Folders Quick Jump"),
        ("Ctrl + L", "Focus Address Bar"),
        ("Alt + ← / → / ↑", "Back / Forward / Up"),
        ("Ctrl + T / W / Tab", "New / Close / Cycle Tab"),
        ("Ctrl + Shift + T", "Reopen Closed Tab"),
        ("Middle-Click", "Open Folder in New Tab / Close Tab"),
        ("VIEWS & LAYOUT", ""),
        ("Ctrl + 1 / 2 / 3", "Details / Grid / Miller Columns"),
        ("F3  (or Ctrl + \\)", "Toggle Dual-Pane Split"),
        ("Ctrl + B", "Toggle Left Sidebar"),
        ("Space  (or Alt + P)", "Toggle Preview Panel"),
        ("Ctrl + ,", "Open Settings"),
        ("F1  (or ?)", "Keyboard Shortcuts"),
    ];
    let right_items: &[(&str, &str)] = &[
        ("FILES, SEARCH & SELECTION", ""),
        ("Type letters", "Type-Ahead Quick Jump"),
        ("/  (or Ctrl + F)", "Live Filter Current Folder"),
        ("Ctrl + Shift + F", "Recursive Power Search"),
        ("Ctrl + Shift + B", "Flat / Branch View"),
        ("F2", "Smart Rename (Selects Stem)"),
        ("Ctrl + Z / Y", "Undo / Redo File Actions"),
        ("Ctrl + C / X / V", "Copy / Cut / Async Paste"),
        ("Drag empty space", "Marquee Box Selection"),
        ("TRANSFERS & PRO TOOLS", ""),
        ("Ctrl + J", "File Transfer Queue"),
        ("F6 / Shift + F6", "Copy / Move to Other Pane"),
        ("Ctrl + R", "Batch Rename Tool"),
        ("Alt + D", "Disk Space Treemap"),
        ("Ctrl + Shift + R", "Rotate Image / PDF 90°"),
    ];

    let col_w = (m.w - 60.0) * 0.5;
    let draw_col = |base_x: f32, rows: &[(&str, &str)]| {
        let mut y = m.y + 58.0;
        for &(key, desc) in rows {
            if desc.is_empty() {
                d2d.draw_text(
                    key,
                    RectF::new(base_x, y, col_w, 20.0),
                    &d2d.font_small,
                    pal.accent,
                );
                y += 22.0;
            } else {
                let badge = RectF::new(base_x, y + 2.0, 128.0, 22.0);
                d2d.fill_rounded(badge, 4.0, pal.input_bg);
                d2d.stroke_rounded(badge, 4.0, 1.0, pal.border_subtle);
                d2d.draw_text(key, badge, &d2d.font_small, pal.text_primary);
                d2d.draw_text(
                    desc,
                    RectF::new(base_x + 138.0, y, (col_w - 138.0).max(80.0), 26.0),
                    &d2d.font_small,
                    pal.text_secondary,
                );
                y += 28.0;
            }
        }
    };

    draw_col(m.x + 20.0, left_items);
    draw_col(m.x + 40.0 + col_w, right_items);
}
