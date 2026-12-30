use std::path::{Path, PathBuf};

use image::ImageFormat;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageTargetFormat {
    Png,
    Jpeg,
    WebP,
    Bmp,
}

impl ImageTargetFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::WebP => "webp",
            Self::Bmp => "bmp",
        }
    }

    fn to_image_format(self) -> ImageFormat {
        match self {
            Self::Png => ImageFormat::Png,
            Self::Jpeg => ImageFormat::Jpeg,
            Self::WebP => ImageFormat::WebP,
            Self::Bmp => ImageFormat::Bmp,
        }
    }
}

pub fn is_convertible_image(path: &Path) -> bool {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "tif" | "tiff"
    )
}

/// Converts (and optionally downscales to fit within `max_dim`) one or more images offline
/// using the already-linked pure-Rust `image` crate. Never overwrites source files.
pub fn convert_images(
    paths: &[PathBuf],
    format: ImageTargetFormat,
    max_dim: Option<u32>,
) -> Result<Vec<PathBuf>, String> {
    if paths.is_empty() {
        return Err("No image files selected.".to_string());
    }

    let mut outputs = Vec::new();
    let suffix = if max_dim.is_some() {
        "resized"
    } else {
        "converted"
    };

    for src in paths {
        if !src.is_file() {
            continue;
        }
        let img =
            image::open(src).map_err(|e| format!("Failed decoding {}: {e}", src.display()))?;
        let processed = match max_dim {
            Some(limit) if img.width() > limit || img.height() > limit => {
                img.thumbnail(limit, limit)
            }
            _ => img,
        };

        let parent = src.parent().unwrap_or_else(|| Path::new("."));
        let stem = src
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "image".to_string());
        let ext = format.extension();

        let mut dest = parent.join(format!("{stem}_{suffix}.{ext}"));
        let mut idx = 1usize;
        while dest.exists() {
            dest = parent.join(format!("{stem}_{suffix}_{idx}.{ext}"));
            idx += 1;
        }

        // JPEG/BMP require RGB without alpha channel.
        let save_res = match format {
            ImageTargetFormat::Jpeg => {
                let rgb = processed.to_rgb8();
                rgb.save_with_format(&dest, ImageFormat::Jpeg)
            }
            _ => processed.save_with_format(&dest, format.to_image_format()),
        };
        save_res.map_err(|e| format!("Failed saving {}: {e}", dest.display()))?;
        outputs.push(dest);
    }

    if outputs.is_empty() {
        return Err("No convertible image files in selection.".to_string());
    }
    Ok(outputs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};

    #[test]
    fn converts_and_resizes_image_without_overwriting() {
        let dir = std::env::temp_dir().join(format!("snappy_media_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");

        let src = dir.join("sample.png");
        let img = ImageBuffer::from_pixel(64, 32, Rgba([20u8, 140, 220, 255]));
        img.save(&src).expect("save png");

        let converted = convert_images(std::slice::from_ref(&src), ImageTargetFormat::Jpeg, None)
            .expect("to jpg");
        assert_eq!(converted.len(), 1);
        assert!(converted[0].exists());
        assert_eq!(
            converted[0].extension().and_then(|e| e.to_str()),
            Some("jpg")
        );

        let resized = convert_images(std::slice::from_ref(&src), ImageTargetFormat::Png, Some(16))
            .expect("resize");
        assert_eq!(resized.len(), 1);
        let decoded = image::open(&resized[0]).expect("open resized");
        assert!(decoded.width() <= 16 && decoded.height() <= 16);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
