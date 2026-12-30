use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use regex::RegexBuilder;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseMode {
    Keep,
    Lower,
    Upper,
    Title,
}

impl CaseMode {
    pub fn next(self) -> Self {
        match self {
            Self::Keep => Self::Lower,
            Self::Lower => Self::Upper,
            Self::Upper => Self::Title,
            Self::Title => Self::Keep,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Keep => "Keep",
            Self::Lower => "lower",
            Self::Upper => "UPPER",
            Self::Title => "Title",
        }
    }
}

#[derive(Debug, Clone)]
pub struct RenameRule {
    pub find: String,
    pub replace: String,
    pub use_regex: bool,
    pub case_sensitive: bool,
    pub prefix: String,
    pub suffix: String,
    pub case_mode: CaseMode,
    pub counter_start: Option<usize>,
    pub counter_pad: usize,
}

impl Default for RenameRule {
    fn default() -> Self {
        Self {
            find: String::new(),
            replace: String::new(),
            use_regex: false,
            case_sensitive: false,
            prefix: String::new(),
            suffix: String::new(),
            case_mode: CaseMode::Keep,
            counter_start: None,
            counter_pad: 3,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RenamePreviewItem {
    pub old_path: PathBuf,
    pub old_name: String,
    pub new_name: String,
    pub new_path: PathBuf,
    pub changed: bool,
    pub conflict: Option<String>,
}

fn split_stem_ext(path: &Path) -> (String, String) {
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if path.is_dir() {
        return (file_name, String::new());
    }
    if let Some(dot) = file_name.rfind('.') {
        if dot > 0 {
            return (
                file_name[..dot].to_string(),
                file_name[dot + 1..].to_string(),
            );
        }
    }
    (file_name, String::new())
}

fn apply_case(input: &str, mode: CaseMode) -> String {
    match mode {
        CaseMode::Keep => input.to_string(),
        CaseMode::Lower => input.to_lowercase(),
        CaseMode::Upper => input.to_uppercase(),
        CaseMode::Title => {
            let mut out = String::with_capacity(input.len());
            let mut cap_next = true;
            for ch in input.chars() {
                if ch.is_alphanumeric() {
                    if cap_next {
                        for uc in ch.to_uppercase() {
                            out.push(uc);
                        }
                        cap_next = false;
                    } else {
                        for lc in ch.to_lowercase() {
                            out.push(lc);
                        }
                    }
                } else {
                    out.push(ch);
                    cap_next = true;
                }
            }
            out
        }
    }
}

fn expand_tokens(
    template: &str,
    stem: &str,
    ext: &str,
    parent: &str,
    counter: Option<usize>,
    pad: usize,
) -> String {
    let mut out = template
        .replace("{name}", stem)
        .replace("{ext}", ext)
        .replace("{parent}", parent);
    if let Some(n) = counter {
        let formatted = format!("{n:0width$}", width = pad.max(1));
        out = out.replace("{n}", &formatted);
    } else {
        out = out.replace("{n}", "");
    }
    out
}

fn has_invalid_windows_chars(name: &str) -> bool {
    const INVALID: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
    let trimmed = name.trim();
    trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.ends_with('.')
        || trimmed
            .chars()
            .any(|c| INVALID.contains(&c) || c.is_control())
}

pub fn preview_batch_rename(paths: &[PathBuf], rule: &RenameRule) -> Vec<RenamePreviewItem> {
    let compiled_regex = if rule.use_regex && !rule.find.is_empty() {
        RegexBuilder::new(&rule.find)
            .case_insensitive(!rule.case_sensitive)
            .build()
            .err()
            .map(Err)
            .or_else(|| {
                RegexBuilder::new(&rule.find)
                    .case_insensitive(!rule.case_sensitive)
                    .build()
                    .ok()
                    .map(Ok)
            })
    } else {
        None
    };

    let regex_err = match &compiled_regex {
        Some(Err(e)) => Some(format!("Invalid regex: {e}")),
        _ => None,
    };

    let mut items = Vec::with_capacity(paths.len());
    let mut target_counts: HashMap<PathBuf, usize> = HashMap::new();
    let old_set: HashSet<PathBuf> = paths.iter().cloned().collect();

    for (idx, old_path) in paths.iter().enumerate() {
        let old_name = old_path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (orig_stem, orig_ext) = split_stem_ext(old_path);
        let parent_dir = old_path.parent().unwrap_or_else(|| Path::new(""));
        let parent_name = parent_dir
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();

        let counter_val = rule.counter_start.map(|s| s + idx);
        let expanded_replace = expand_tokens(
            &rule.replace,
            &orig_stem,
            &orig_ext,
            &parent_name,
            counter_val,
            rule.counter_pad,
        );

        let mut stem = orig_stem.clone();
        if !rule.find.is_empty() {
            if let Some(Ok(re)) = &compiled_regex {
                stem = re
                    .replace_all(&stem, expanded_replace.as_str())
                    .into_owned();
            } else if !rule.use_regex {
                if rule.case_sensitive {
                    stem = stem.replace(&rule.find, &expanded_replace);
                } else {
                    let find_low = rule.find.to_lowercase();
                    let stem_low = stem.to_lowercase();
                    if find_low == rule.find.to_lowercase() && !find_low.is_empty() {
                        // Safe Unicode-friendly fallback using escaped regex
                        if let Ok(re) = RegexBuilder::new(&regex::escape(&rule.find))
                            .case_insensitive(true)
                            .build()
                        {
                            stem = re
                                .replace_all(&stem, expanded_replace.as_str())
                                .into_owned();
                        }
                    } else {
                        let _ = stem_low;
                    }
                }
            }
        }

        let prefix = expand_tokens(
            &rule.prefix,
            &orig_stem,
            &orig_ext,
            &parent_name,
            counter_val,
            rule.counter_pad,
        );
        let suffix = expand_tokens(
            &rule.suffix,
            &orig_stem,
            &orig_ext,
            &parent_name,
            counter_val,
            rule.counter_pad,
        );

        // If user enabled Counter without typing {n} anywhere, append _001 automatically.
        let uses_counter_token = rule.prefix.contains("{n}")
            || rule.suffix.contains("{n}")
            || rule.replace.contains("{n}");
        let auto_counter = match (counter_val, uses_counter_token) {
            (Some(n), false) => format!("_{n:0width$}", width = rule.counter_pad.max(1)),
            _ => String::new(),
        };

        stem = apply_case(&stem, rule.case_mode);
        let final_stem = format!("{prefix}{stem}{suffix}{auto_counter}");
        let new_name = if orig_ext.is_empty() {
            final_stem
        } else {
            format!("{final_stem}.{orig_ext}")
        };
        let new_path = parent_dir.join(&new_name);
        let changed = new_name != old_name;

        let mut conflict = None;
        if let Some(err) = &regex_err {
            conflict = Some(err.clone());
        } else if has_invalid_windows_chars(&new_name) {
            conflict = Some("Invalid filename".to_string());
        } else if changed {
            let lower_key = PathBuf::from(new_path.to_string_lossy().to_ascii_lowercase());
            *target_counts.entry(lower_key).or_insert(0) += 1;
            let same_file_case_change = old_path.to_string_lossy().to_ascii_lowercase()
                == new_path.to_string_lossy().to_ascii_lowercase();
            if !same_file_case_change && new_path.exists() && !old_set.contains(&new_path) {
                conflict = Some("Already exists".to_string());
            }
        } else {
            let lower_key = PathBuf::from(new_path.to_string_lossy().to_ascii_lowercase());
            *target_counts.entry(lower_key).or_insert(0) += 1;
        }

        items.push(RenamePreviewItem {
            old_path: old_path.clone(),
            old_name,
            new_name,
            new_path,
            changed,
            conflict,
        });
    }

    // Mark duplicate destination collisions.
    for item in &mut items {
        if item.conflict.is_some() {
            continue;
        }
        let lower_key = PathBuf::from(item.new_path.to_string_lossy().to_ascii_lowercase());
        if target_counts.get(&lower_key).copied().unwrap_or(0) > 1 {
            item.conflict = Some("Duplicate target".to_string());
        }
    }

    items
}

/// Applies a validated batch rename using a 2-phase temp rename so cyclic swaps
/// (`a -> b`, `b -> a`) and Windows case-only renames succeed cleanly.
/// Returns the undo log as `(new_path, old_path)` pairs.
pub fn apply_batch_rename(items: &[RenamePreviewItem]) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    if let Some(bad) = items.iter().find(|i| i.conflict.is_some()) {
        return Err(format!(
            "Cannot rename '{}': {}",
            bad.old_name,
            bad.conflict.as_deref().unwrap_or("conflict")
        ));
    }

    let to_rename: Vec<&RenamePreviewItem> = items.iter().filter(|i| i.changed).collect();
    if to_rename.is_empty() {
        return Ok(Vec::new());
    }

    // Phase 1: move each changed item to a unique temporary sibling name.
    let mut staged: Vec<(PathBuf, PathBuf, PathBuf)> = Vec::with_capacity(to_rename.len());
    for (idx, item) in to_rename.iter().enumerate() {
        let parent = item
            .old_path
            .parent()
            .ok_or_else(|| "Cannot rename root path.".to_string())?;
        let mut tmp_path = parent.join(format!(".snappy_ren_{idx}_{}", std::process::id()));
        let mut salt = 0u32;
        while tmp_path.exists() {
            salt += 1;
            tmp_path = parent.join(format!(".snappy_ren_{idx}_{salt}_{}", std::process::id()));
        }
        if let Err(e) = std::fs::rename(&item.old_path, &tmp_path) {
            // Roll back already staged items.
            for (orig, tmp, _) in staged.into_iter().rev() {
                let _ = std::fs::rename(&tmp, &orig);
            }
            return Err(format!("Failed renaming '{}': {e}", item.old_name));
        }
        staged.push((item.old_path.clone(), tmp_path, item.new_path.clone()));
    }

    // Phase 2: move each staged temp file to its final destination.
    let mut undo_log = Vec::with_capacity(staged.len());
    for (orig, tmp, dest) in staged {
        if let Err(e) = std::fs::rename(&tmp, &dest) {
            let _ = std::fs::rename(&tmp, &orig);
            for (new_p, old_p) in undo_log.into_iter().rev() {
                let _ = std::fs::rename(&new_p, &old_p);
            }
            return Err(format!("Failed finalizing '{}': {e}", dest.display()));
        }
        undo_log.push((dest, orig));
    }

    Ok(undo_log)
}

pub fn undo_batch_rename(log: &[(PathBuf, PathBuf)]) -> Result<usize, String> {
    let mut count = 0usize;
    let mut staged = Vec::with_capacity(log.len());

    for (idx, (current, original)) in log.iter().enumerate() {
        if !current.exists() {
            continue;
        }
        let parent = current.parent().unwrap_or_else(|| Path::new(""));
        let tmp = parent.join(format!(".snappy_undo_{idx}_{}", std::process::id()));
        std::fs::rename(current, &tmp).map_err(|e| format!("Undo failed: {e}"))?;
        staged.push((tmp, original.clone()));
    }

    for (tmp, original) in staged {
        std::fs::rename(&tmp, &original).map_err(|e| format!("Undo finalize failed: {e}"))?;
        count += 1;
    }

    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regex_prefix_counter_and_case_work() {
        let paths = vec![
            PathBuf::from(r"C:\Photos\IMG_10.jpg"),
            PathBuf::from(r"C:\Photos\IMG_20.jpg"),
        ];
        let rule = RenameRule {
            find: r"IMG_(\d+)".to_string(),
            replace: "trip-$1".to_string(),
            use_regex: true,
            case_sensitive: false,
            prefix: "{n}_".to_string(),
            suffix: "_{parent}".to_string(),
            case_mode: CaseMode::Title,
            counter_start: Some(1),
            counter_pad: 2,
        };
        let preview = preview_batch_rename(&paths, &rule);
        assert_eq!(preview[0].new_name, "01_Trip-10_Photos.jpg");
        assert_eq!(preview[1].new_name, "02_Trip-20_Photos.jpg");
        assert!(preview.iter().all(|i| i.conflict.is_none()));
    }

    #[test]
    fn detects_duplicate_target_conflict() {
        let paths = vec![
            PathBuf::from(r"C:\Dir\a.txt"),
            PathBuf::from(r"C:\Dir\b.txt"),
        ];
        let rule = RenameRule {
            find: "b".to_string(),
            replace: "a".to_string(),
            ..Default::default()
        };
        let preview = preview_batch_rename(&paths, &rule);
        assert!(preview.iter().any(|i| i.conflict.is_some()));
    }

    #[test]
    fn cyclic_rename_and_undo_round_trip() {
        let dir = std::env::temp_dir().join(format!("snappy_ren_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("alpha.txt");
        let b = dir.join("beta.txt");
        std::fs::write(&a, "A").unwrap();
        std::fs::write(&b, "B").unwrap();

        let items = vec![
            RenamePreviewItem {
                old_path: a.clone(),
                old_name: "alpha.txt".into(),
                new_name: "beta.txt".into(),
                new_path: b.clone(),
                changed: true,
                conflict: None,
            },
            RenamePreviewItem {
                old_path: b.clone(),
                old_name: "beta.txt".into(),
                new_name: "alpha.txt".into(),
                new_path: a.clone(),
                changed: true,
                conflict: None,
            },
        ];

        let undo = apply_batch_rename(&items).unwrap();
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "A");
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "B");

        let undone = undo_batch_rename(&undo).unwrap();
        assert_eq!(undone, 2);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "A");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "B");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
