use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::tags::{TagColor, TagStore};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum RuleAction {
    MoveTo(PathBuf),
    ApplyTag(TagColor),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderRule {
    pub name: String,
    pub enabled: bool,
    pub source_dir: PathBuf,
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub name_contains: String,
    #[serde(default)]
    pub min_age_days: Option<u32>,
    pub action: RuleAction,
}

#[derive(Debug, Clone)]
pub struct RuleMatch {
    pub rule_name: String,
    pub file: PathBuf,
    pub action_summary: String,
}

#[derive(Debug, Clone, Default)]
pub struct RuleRunReport {
    pub matches: Vec<RuleMatch>,
    pub executed: usize,
    pub errors: Vec<String>,
    pub dry_run: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RuleStore {
    #[serde(default)]
    pub rules: Vec<FolderRule>,
}

impl RuleStore {
    pub fn rules_path() -> Option<PathBuf> {
        snappy_core::AppConfig::config_path()
            .and_then(|p| p.parent().map(|d| d.join("rules.toml")))
    }

    pub fn load() -> Self {
        let Some(path) = Self::rules_path() else {
            return Self::default();
        };
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        toml::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = Self::rules_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(text) = toml::to_string_pretty(self) {
            let _ = fs::write(path, text);
        }
    }

    /// Appends handy starter rules for organizing a Downloads folder without overwriting existing ones.
    pub fn add_downloads_presets(&mut self, downloads_dir: &Path) {
        let presets = [
            (
                "Images -> Pictures",
                vec!["png", "jpg", "jpeg", "webp", "gif"],
                downloads_dir.join("Images"),
            ),
            (
                "Documents -> Docs",
                vec!["pdf", "docx", "xlsx", "pptx", "txt"],
                downloads_dir.join("Documents"),
            ),
            (
                "Archives -> Archives",
                vec!["zip", "7z", "rar", "tar", "gz"],
                downloads_dir.join("Archives"),
            ),
            (
                "Installers -> Installers",
                vec!["msi", "exe", "msix"],
                downloads_dir.join("Installers"),
            ),
        ];

        for (name, exts, dest) in presets {
            if !self.rules.iter().any(|r| r.name == name) {
                self.rules.push(FolderRule {
                    name: name.to_string(),
                    enabled: true,
                    source_dir: downloads_dir.to_path_buf(),
                    extensions: exts.into_iter().map(ToString::to_string).collect(),
                    name_contains: String::new(),
                    min_age_days: None,
                    action: RuleAction::MoveTo(dest),
                });
            }
        }
    }
}

/// Evaluates all enabled folder rules (dry-run preview or real execution).
pub fn evaluate_rules(
    store: &RuleStore,
    tags: &mut TagStore,
    dry_run: bool,
) -> RuleRunReport {
    let mut report = RuleRunReport {
        dry_run,
        ..Default::default()
    };
    let now = SystemTime::now();

    for rule in store.rules.iter().filter(|r| r.enabled) {
        let Ok(rd) = fs::read_dir(&rule.source_dir) else {
            continue;
        };
        let normalized_exts: Vec<String> = rule
            .extensions
            .iter()
            .map(|e| e.trim_start_matches('.').to_ascii_lowercase())
            .filter(|e| !e.is_empty())
            .collect();
        let substr = rule.name_contains.to_ascii_lowercase();

        for item in rd.flatten() {
            let path = item.path();
            if !path.is_file() {
                continue;
            }
            let file_name = item.file_name().to_string_lossy().into_owned();
            if !substr.is_empty() && !file_name.to_ascii_lowercase().contains(&substr) {
                continue;
            }
            if !normalized_exts.is_empty() {
                let ext = path
                    .extension()
                    .map(|e| e.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default();
                if !normalized_exts.contains(&ext) {
                    continue;
                }
            }
            if let Some(days) = rule.min_age_days {
                let modified = item
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(now);
                let age = now.duration_since(modified).unwrap_or(Duration::ZERO);
                if age < Duration::from_secs(days as u64 * 86_400) {
                    continue;
                }
            }

            match &rule.action {
                RuleAction::MoveTo(dest_dir) => {
                    let target = unique_rule_target(dest_dir, &file_name);
                    let summary = format!("Move -> {}", dest_dir.display());
                    if !dry_run {
                        if let Err(e) = fs::create_dir_all(dest_dir) {
                            report
                                .errors
                                .push(format!("{}: create dir failed ({e})", rule.name));
                            continue;
                        }
                        if let Err(e) = move_file_safe(&path, &target) {
                            report.errors.push(format!("{}: {e}", rule.name));
                            continue;
                        }
                        report.executed += 1;
                    }
                    report.matches.push(RuleMatch {
                        rule_name: rule.name.clone(),
                        file: path,
                        action_summary: summary,
                    });
                }
                RuleAction::ApplyTag(color) => {
                    let summary = format!("Tag {}", color.label());
                    if !dry_run {
                        tags.set(&path, *color);
                        report.executed += 1;
                    }
                    report.matches.push(RuleMatch {
                        rule_name: rule.name.clone(),
                        file: path,
                        action_summary: summary,
                    });
                }
            }
        }
    }

    if !dry_run && report.executed > 0 {
        tags.save();
    }
    report
}

fn unique_rule_target(dest_dir: &Path, file_name: &str) -> PathBuf {
    let base = dest_dir.join(file_name);
    if !base.exists() {
        return base;
    }
    let p = Path::new(file_name);
    let stem = p
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let ext = p
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();
    for i in 1..10_000 {
        let candidate = dest_dir.join(format!("{stem} ({i}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dest_dir.join(format!("{stem}_moved{ext}"))
}

fn move_file_safe(from: &Path, to: &Path) -> Result<(), String> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    fs::copy(from, to).map_err(|e| format!("copy failed: {e}"))?;
    fs::remove_file(from).map_err(|e| format!("remove original failed: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_dry_run_and_moves_matching_files() {
        let dir = std::env::temp_dir().join(format!("snappy_rules_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let src = dir.join("downloads");
        let dst = dir.join("pdfs");
        fs::create_dir_all(&src).expect("mkdir src");
        fs::write(src.join("invoice_2026.pdf"), b"pdf").expect("write pdf");
        fs::write(src.join("notes.txt"), b"txt").expect("write txt");

        let mut store = RuleStore::default();
        store.rules.push(FolderRule {
            name: "Invoices".to_string(),
            enabled: true,
            source_dir: src.clone(),
            extensions: vec!["pdf".to_string()],
            name_contains: "invoice".to_string(),
            min_age_days: None,
            action: RuleAction::MoveTo(dst.clone()),
        });

        let mut tags = TagStore::default();
        let dry = evaluate_rules(&store, &mut tags, true);
        assert_eq!(dry.matches.len(), 1);
        assert_eq!(dry.executed, 0);
        assert!(src.join("invoice_2026.pdf").exists());

        let real = evaluate_rules(&store, &mut tags, false);
        assert_eq!(real.executed, 1);
        assert!(dst.join("invoice_2026.pdf").exists());
        assert!(src.join("notes.txt").exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
