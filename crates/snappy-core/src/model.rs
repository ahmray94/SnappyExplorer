use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileKind {
    Folder,
    Code,
    Text,
    Document,
    Pdf,
    Spreadsheet,
    Presentation,
    Image,
    Audio,
    Video,
    Archive,
    Executable,
    System,
    Unknown,
}

impl FileKind {
    pub fn from_extension(ext: &str) -> Self {
        match ext {
            "rs" | "c" | "h" | "cpp" | "hpp" | "cc" | "cs" | "go" | "py" | "js" | "jsx"
            | "ts" | "tsx" | "java" | "kt" | "swift" | "zig" | "lua" | "rb" | "php"
            | "html" | "htm" | "css" | "scss" | "sql" | "sh" | "ps1" | "bat" | "cmd"
            | "json" | "toml" | "yaml" | "yml" | "xml" | "ini" | "cfg" | "env" => Self::Code,

            "txt" | "md" | "markdown" | "log" | "csv" | "tsv" | "rtf" | "nfo" => Self::Text,

            "docx" | "doc" | "odt" | "pages" => Self::Document,
            "pdf" => Self::Pdf,
            "xlsx" | "xls" | "ods" | "xlsm" => Self::Spreadsheet,
            "pptx" | "ppt" | "odp" => Self::Presentation,

            "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "svg" | "tif"
            | "tiff" | "avif" | "heic" | "psd" | "raw" | "dng" | "cr2" => Self::Image,

            "mp3" | "wav" | "flac" | "ogg" | "opus" | "m4a" | "aac" | "wma" => Self::Audio,

            "mp4" | "mkv" | "webm" | "avi" | "mov" | "wmv" | "m4v" | "flv" => Self::Video,

            "zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "iso" => {
                Self::Archive
            }

            "exe" | "msi" | "msix" | "com" | "appx" | "lnk" => Self::Executable,

            "dll" | "sys" | "drv" | "ocx" | "lib" | "pdb" | "reg" => Self::System,

            _ => Self::Unknown,
        }
    }

    pub fn type_label(self, ext: &str) -> String {
        match self {
            Self::Folder => "File folder".to_string(),
            Self::Pdf => "PDF Document".to_string(),
            Self::Document => format!("{} Document", ext.to_ascii_uppercase()),
            Self::Spreadsheet => format!("{} Spreadsheet", ext.to_ascii_uppercase()),
            Self::Presentation => format!("{} Presentation", ext.to_ascii_uppercase()),
            Self::Image => format!("{} Image", ext.to_ascii_uppercase()),
            Self::Audio => format!("{} Audio", ext.to_ascii_uppercase()),
            Self::Video => format!("{} Video", ext.to_ascii_uppercase()),
            Self::Archive => format!("{} Archive", ext.to_ascii_uppercase()),
            Self::Executable => "Application".to_string(),
            Self::Code => format!("{} Source", ext.to_ascii_uppercase()),
            Self::Text => {
                if ext.is_empty() {
                    "Text File".to_string()
                } else {
                    format!("{} File", ext.to_ascii_uppercase())
                }
            }
            Self::System => format!("{} System", ext.to_ascii_uppercase()),
            Self::Unknown => {
                if ext.is_empty() {
                    "File".to_string()
                } else {
                    format!("{} File", ext.to_ascii_uppercase())
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub name: String,
    pub name_lower: String,
    pub extension: String,
    pub type_label: String,
    pub path: PathBuf,
    pub kind: FileKind,
    pub size: u64,
    pub modified_ft: u64,
    pub modified_str: String,
    pub is_dir: bool,
    pub is_hidden: bool,
    pub is_system: bool,
    pub is_symlink: bool,
    pub is_readonly: bool,
}

#[derive(Debug, Clone)]
pub struct DriveInfo {
    pub root: PathBuf,
    pub letter: String,
    pub label: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub used_ratio: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickIcon {
    Home,
    Desktop,
    Downloads,
    Documents,
    Pictures,
    Music,
    Videos,
    Folder,
}

#[derive(Debug, Clone)]
pub struct QuickPlace {
    pub name: String,
    pub path: PathBuf,
    pub icon: QuickIcon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ViewMode {
    #[default]
    Details,
    Grid,
    Columns,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortColumn {
    Name,
    Modified,
    Type,
    Size,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    Ascending,
    Descending,
}

impl SortDirection {
    pub fn toggle(self) -> Self {
        match self {
            Self::Ascending => Self::Descending,
            Self::Descending => Self::Ascending,
        }
    }
}
