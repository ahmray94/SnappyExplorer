use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

use crate::model::{SortColumn, ViewMode};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderFormat {
    pub view_mode: ViewMode,
    pub sort_column: SortColumn,
    pub sort_ascending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkBookmark {
    pub name: String,
    pub path: String,
}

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

fn default_font_scale() -> f32 {
    1.0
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
    #[serde(default)]
    pub window_x: Option<i32>,
    #[serde(default)]
    pub window_y: Option<i32>,
    #[serde(default)]
    pub window_maximized: bool,
    #[serde(default = "default_font_scale")]
    pub font_scale: f32,
    #[serde(default = "default_true")]
    pub single_instance: bool,
    #[serde(default)]
    pub recent_folders: Vec<PathBuf>,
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
    #[serde(default)]
    pub dev_mode: bool,
    #[serde(default)]
    pub verify_transfers_blake3: bool,
    #[serde(default)]
    pub folder_formats: HashMap<String, FolderFormat>,
    #[serde(default)]
    pub network_bookmarks: Vec<NetworkBookmark>,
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
            window_x: None,
            window_y: None,
            window_maximized: false,
            font_scale: 1.0,
            single_instance: true,
            recent_folders: Vec::new(),
            pinned_paths: Vec::new(),
            columns: default_columns(),
            session_tabs: Vec::new(),
            session_active_tab: 0,
            dual_pane: false,
            dual_split_ratio: 0.5,
            secondary_path: None,
            view_mode: ViewMode::Details,
            dev_mode: false,
            verify_transfers_blake3: false,
            folder_formats: HashMap::new(),
            network_bookmarks: Vec::new(),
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

    pub fn set_folder_format(&mut self, dir: &std::path::Path, format: FolderFormat) {
        let key = dir.to_string_lossy().to_ascii_lowercase();
        if self.folder_formats.len() >= 500 && !self.folder_formats.contains_key(&key) {
            if let Some(first_key) = self.folder_formats.keys().next().cloned() {
                self.folder_formats.remove(&first_key);
            }
        }
        self.folder_formats.insert(key, format);
        self.save();
    }

    pub fn get_folder_format(&self, dir: &std::path::Path) -> Option<FolderFormat> {
        let key = dir.to_string_lossy().to_ascii_lowercase();
        self.folder_formats.get(&key).copied()
    }

    pub fn clear_folder_format(&mut self, dir: &std::path::Path) {
        let key = dir.to_string_lossy().to_ascii_lowercase();
        self.folder_formats.remove(&key);
        self.save();
    }

    /// Moves `dir` to the front of `recent_folders` (deduplicated case-insensitively, capped at 30).
    pub fn record_recent_folder(&mut self, dir: &std::path::Path) {
        let key = dir.to_string_lossy().to_ascii_lowercase();
        self.recent_folders
            .retain(|p| p.to_string_lossy().to_ascii_lowercase() != key);
        self.recent_folders.insert(0, dir.to_path_buf());
        if self.recent_folders.len() > 30 {
            self.recent_folders.truncate(30);
        }
    }

    /// Pins or unpins a folder in memory without writing to disk.
    pub fn toggle_pinned_in_memory(&mut self, dir: &std::path::Path) -> bool {
        let key = dir.to_string_lossy().to_ascii_lowercase();
        if let Some(pos) = self
            .pinned_paths
            .iter()
            .position(|p| p.to_string_lossy().to_ascii_lowercase() == key)
        {
            self.pinned_paths.remove(pos);
            false
        } else {
            self.pinned_paths.push(dir.to_path_buf());
            true
        }
    }

    /// Pins or unpins a folder in `pinned_paths` and persists to `config.toml`.
    /// Returns `true` if the folder is now pinned.
    pub fn toggle_pinned_path(&mut self, dir: &std::path::Path) -> bool {
        let pinned = self.toggle_pinned_in_memory(dir);
        self.save();
        pinned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_recent_and_pinned_folders() {
        let mut cfg = AppConfig::default();
        let a = PathBuf::from(r"C:\Alpha");
        let b = PathBuf::from(r"C:\Beta");
        cfg.record_recent_folder(&a);
        cfg.record_recent_folder(&b);
        cfg.record_recent_folder(std::path::Path::new(r"c:\alpha"));
        assert_eq!(cfg.recent_folders.len(), 2);
        assert_eq!(
            cfg.recent_folders[0].to_string_lossy().to_ascii_lowercase(),
            r"c:\alpha"
        );

        // Use pure in-memory helper so unit tests NEVER pollute real %APPDATA%\config.toml.
        assert!(cfg.toggle_pinned_in_memory(&a));
        assert_eq!(cfg.pinned_paths.len(), 1);
        assert!(!cfg.toggle_pinned_in_memory(std::path::Path::new(r"c:\alpha")));
        assert!(cfg.pinned_paths.is_empty());
    }
}
