use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TagColor {
    #[default]
    None,
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
}

impl TagColor {
    pub const ALL: [TagColor; 7] = [
        TagColor::Red,
        TagColor::Orange,
        TagColor::Yellow,
        TagColor::Green,
        TagColor::Blue,
        TagColor::Purple,
        TagColor::None,
    ];

    pub fn rgba(self) -> [f32; 4] {
        match self {
            Self::None => [0.0, 0.0, 0.0, 0.0],
            Self::Red => [0.95, 0.34, 0.38, 1.0],
            Self::Orange => [0.98, 0.58, 0.24, 1.0],
            Self::Yellow => [0.96, 0.80, 0.24, 1.0],
            Self::Green => [0.30, 0.80, 0.48, 1.0],
            Self::Blue => [0.30, 0.68, 0.98, 1.0],
            Self::Purple => [0.72, 0.46, 0.96, 1.0],
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "Clear Label",
            Self::Red => "Red",
            Self::Orange => "Orange",
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Blue => "Blue",
            Self::Purple => "Purple",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TagStore {
    #[serde(default)]
    pub labels: HashMap<String, TagColor>,
}

impl TagStore {
    pub fn store_path() -> Option<PathBuf> {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                if dir.join("portable.flag").exists() {
                    return Some(dir.join("tags.toml"));
                }
            }
        }
        std::env::var_os("APPDATA").map(|app| {
            PathBuf::from(app)
                .join("SnappyExplorer")
                .join("tags.toml")
        })
    }

    fn key(path: &Path) -> String {
        path.to_string_lossy().to_ascii_lowercase()
    }

    pub fn load() -> Self {
        let Some(path) = Self::store_path() else {
            return Self::default();
        };
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        toml::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = Self::store_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = toml::to_string_pretty(self) {
            let _ = std::fs::write(path, text);
        }
    }

    pub fn get(&self, path: &Path) -> TagColor {
        self.labels
            .get(&Self::key(path))
            .copied()
            .unwrap_or(TagColor::None)
    }

    pub fn set(&mut self, path: &Path, color: TagColor) {
        let k = Self::key(path);
        if color == TagColor::None {
            self.labels.remove(&k);
        } else {
            self.labels.insert(k, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sets_clears_and_roundtrips_toml() {
        let mut store = TagStore::default();
        let p = Path::new(r"C:\Docs\Report.pdf");
        store.set(p, TagColor::Blue);
        assert_eq!(store.get(Path::new(r"c:\docs\report.pdf")), TagColor::Blue);

        let serialized = toml::to_string(&store).unwrap();
        let decoded: TagStore = toml::from_str(&serialized).unwrap();
        assert_eq!(decoded.get(p), TagColor::Blue);

        store.set(p, TagColor::None);
        assert_eq!(store.get(p), TagColor::None);
    }
}
