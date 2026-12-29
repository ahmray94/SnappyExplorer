use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::model::{SortColumn, ViewMode};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ColumnConfig {
    pub kind: SortColumn,
    pub width: f32,
}

pub fn default_columns() -> Vec<ColumnConfig> {
    vec![
        ColumnConfig {
            kind: SortColumn::Name,
            width: 380.0,
        },
        ColumnConfig {
            kind: SortColumn::Modified,
            width: 146.0,
        },
        ColumnConfig {
            kind: SortColumn::Type,
            width: 140.0,
        },
        ColumnConfig {
            kind: SortColumn::Size,
            width: 96.0,
        },
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    Dark,
    Light,
}

fn default_split_ratio() -> f32 {
    0.5
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub theme: ThemeMode,
    pub show_hidden: bool,
    #[serde(default = "default_true")]
    pub show_sidebar: bool,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    #[serde(default)]
    pub show_folder_sizes: bool,
    pub show_preview_panel: bool,
    pub show_perf_hud: bool,
    pub sidebar_width: f32,
    pub preview_width: f32,
    pub window_width: i32,
    pub window_height: i32,
    pub pinned_paths: Vec<PathBuf>,
    #[serde(default = "default_columns")]
    pub columns: Vec<ColumnConfig>,
    #[serde(default)]
    pub session_tabs: Vec<PathBuf>,
    #[serde(default)]
    pub session_active_tab: usize,
    #[serde(default)]
    pub dual_pane: bool,
    #[serde(default = "default_split_ratio")]
    pub dual_split_ratio: f32,
    #[serde(default)]
    pub secondary_path: Option<PathBuf>,
    #[serde(default)]
    pub view_mode: ViewMode,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
            show_hidden: false,
            show_sidebar: true,
            auto_check_updates: true,
            show_folder_sizes: false,
            show_preview_panel: true,
            show_perf_hud: true,
            sidebar_width: 216.0,
            preview_width: 360.0,
            window_width: 1320,
            window_height: 820,
            pinned_paths: Vec::new(),
            columns: default_columns(),
            session_tabs: Vec::new(),
            session_active_tab: 0,
            dual_pane: false,
            dual_split_ratio: 0.5,
            secondary_path: None,
            view_mode: ViewMode::Details,
        }
    }
}

impl AppConfig {
    pub fn config_path() -> Option<PathBuf> {
        // Portable mode: if `portable.flag` exists next to executable, store config locally.
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                if dir.join("portable.flag").exists() {
                    return Some(dir.join("config.toml"));
                }
            }
        }
        std::env::var_os("APPDATA").map(|app| {
            PathBuf::from(app)
                .join("SnappyExplorer")
                .join("config.toml")
        })
    }

    pub fn load() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        toml::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = Self::config_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = toml::to_string_pretty(self) {
            let _ = std::fs::write(path, text);
        }
    }
}
