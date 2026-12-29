use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use snappy_core::theme::Rgba;
use snappy_core::FileKind;
use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
    D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

use crate::layout::RectF;

pub fn to_d2d_color(c: Rgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c[0],
        g: c[1],
        b: c[2],
        a: c[3],
    }
}

pub fn to_d2d_rect(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.x + r.w,
        bottom: r.y + r.h,
    }
}

fn wide_z(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

pub struct D2dContext {
    pub d2d_factory: ID2D1Factory,
    pub dwrite_factory: IDWriteFactory,
    pub target: Option<ID2D1HwndRenderTarget>,
    pub brush: Option<ID2D1SolidColorBrush>,
    pub preview_bitmap: Option<(u64, ID2D1Bitmap)>,

    pub font_ui: IDWriteTextFormat,
    pub font_ui_right: IDWriteTextFormat,
    pub font_ui_center: IDWriteTextFormat,
    pub font_ui_bold: IDWriteTextFormat,
    pub font_small: IDWriteTextFormat,
    pub font_small_right: IDWriteTextFormat,
    pub font_title: IDWriteTextFormat,
    pub font_doc_wrap: IDWriteTextFormat,
    pub font_mono_wrap: IDWriteTextFormat,
}

impl D2dContext {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let d2d_factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                    .map_err(|e| format!("D2D1CreateFactory failed: {e}"))?;
            let dwrite_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DWriteCreateFactory failed: {e}"))?;

            let ui_family = "Segoe UI";
            let mono_family = "Cascadia Code";

            let font_ui = create_format(
                &dwrite_factory,
                ui_family,
                13.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            let font_ui_right = create_format(
                &dwrite_factory,
                ui_family,
                13.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            let font_ui_center = create_format(
                &dwrite_factory,
                ui_family,
                13.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            let font_ui_bold = create_format(
                &dwrite_factory,
                ui_family,
                13.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            let font_small = create_format(
                &dwrite_factory,
                ui_family,
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            let font_small_right = create_format(
                &dwrite_factory,
                ui_family,
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            let font_title = create_format(
                &dwrite_factory,
                ui_family,
                15.0,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            let font_doc_wrap = create_format(
                &dwrite_factory,
                ui_family,
                13.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
                true,
            )?;
            let font_mono_wrap = create_format(
                &dwrite_factory,
                mono_family,
                12.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
                true,
            )
            .or_else(|_| {
                create_format(
                    &dwrite_factory,
                    "Consolas",
                    12.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                    DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
                    true,
                )
            })?;

            Ok(Self {
                d2d_factory,
                dwrite_factory,
                target: None,
                brush: None,
                preview_bitmap: None,
                font_ui,
                font_ui_right,
                font_ui_center,
                font_ui_bold,
                font_small,
                font_small_right,
                font_title,
                font_doc_wrap,
                font_mono_wrap,
            })
        }
    }

    pub fn ensure_target(&mut self, hwnd: HWND, width_px: u32, height_px: u32, dpi: f32) -> Result<(), String> {
        if self.target.is_some() {
            return Ok(());
        }
        unsafe {
            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                dpiX: dpi,
                dpiY: dpi,
                ..Default::default()
            };
            let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd,
                pixelSize: D2D_SIZE_U {
                    width: width_px.max(1),
                    height: height_px.max(1),
                },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            let rt = self
                .d2d_factory
                .CreateHwndRenderTarget(&rt_props, &hwnd_props)
                .map_err(|e| format!("CreateHwndRenderTarget failed: {e}"))?;
            let brush = rt
                .CreateSolidColorBrush(&to_d2d_color([1.0, 1.0, 1.0, 1.0]), None)
                .map_err(|e| format!("CreateSolidColorBrush failed: {e}"))?;
            self.target = Some(rt);
            self.brush = Some(brush);
        }
        Ok(())
    }

    pub fn resize(&mut self, width_px: u32, height_px: u32, dpi: f32) {
        if let Some(rt) = &self.target {
            unsafe {
                rt.SetDpi(dpi, dpi);
                let _ = rt.Resize(&D2D_SIZE_U {
                    width: width_px.max(1),
                    height: height_px.max(1),
                });
            }
        }
    }

    pub fn discard_device_resources(&mut self) {
        self.preview_bitmap = None;
        self.brush = None;
        self.target = None;
    }

    pub fn upload_preview_bitmap(&mut self, gen: u64, width: u32, height: u32, bgra: &[u8]) {
        if let Some((cached_gen, _)) = &self.preview_bitmap {
            if *cached_gen == gen {
                return;
            }
        }
        let Some(rt) = &self.target else {
            return;
        };
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        unsafe {
            if let Ok(bmp) = rt.CreateBitmap(
                D2D_SIZE_U { width, height },
                Some(bgra.as_ptr().cast()),
                width * 4,
                &props,
            ) {
                self.preview_bitmap = Some((gen, bmp));
            }
        }
    }

    pub fn fill_rect(&self, rect: RectF, color: Rgba) {
        let (Some(rt), Some(brush)) = (&self.target, &self.brush) else {
            return;
        };
        unsafe {
            brush.SetColor(&to_d2d_color(color));
            rt.FillRectangle(&to_d2d_rect(rect), brush);
        }
    }

    pub fn fill_rounded(&self, rect: RectF, radius: f32, color: Rgba) {
        let (Some(rt), Some(brush)) = (&self.target, &self.brush) else {
            return;
        };
        let rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(rect),
            radiusX: radius,
            radiusY: radius,
        };
        unsafe {
            brush.SetColor(&to_d2d_color(color));
            rt.FillRoundedRectangle(&rr, brush);
        }
    }

    pub fn stroke_rounded(&self, rect: RectF, radius: f32, stroke_w: f32, color: Rgba) {
        let (Some(rt), Some(brush)) = (&self.target, &self.brush) else {
            return;
        };
        let rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(rect),
            radiusX: radius,
            radiusY: radius,
        };
        unsafe {
            brush.SetColor(&to_d2d_color(color));
            rt.DrawRoundedRectangle(&rr, brush, stroke_w, None);
        }
    }

    pub fn draw_line(&self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, color: Rgba) {
        let (Some(rt), Some(brush)) = (&self.target, &self.brush) else {
            return;
        };
        unsafe {
            brush.SetColor(&to_d2d_color(color));
            rt.DrawLine(
                D2D_POINT_2F { x: x1, y: y1 },
                D2D_POINT_2F { x: x2, y: y2 },
                brush,
                width,
                None,
            );
        }
    }

    pub fn draw_text(&self, text: &str, rect: RectF, format: &IDWriteTextFormat, color: Rgba) {
        let (Some(rt), Some(brush)) = (&self.target, &self.brush) else {
            return;
        };
        if rect.w <= 1.0 || rect.h <= 1.0 || text.is_empty() {
            return;
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            brush.SetColor(&to_d2d_color(color));
            rt.DrawText(
                &wide,
                format,
                &to_d2d_rect(rect),
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    pub fn draw_bitmap(&self, bmp: &ID2D1Bitmap, dst: RectF) {
        let Some(rt) = &self.target else {
            return;
        };
        let d2d_dst = to_d2d_rect(dst);
        unsafe {
            rt.DrawBitmap(
                bmp,
                Some(&d2d_dst),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
    }

    /// Draws clean, ultra-sharp GPU vector file/folder icons with zero GDI overhead.
    pub fn draw_file_icon(&self, x: f32, y: f32, size: f32, kind: FileKind, color: Rgba, bg: Rgba) {
        match kind {
            FileKind::Folder => {
                // Folder back tab
                self.fill_rounded(
                    RectF::new(x, y + size * 0.12, size * 0.48, size * 0.28),
                    2.0,
                    color,
                );
                // Folder main body
                self.fill_rounded(
                    RectF::new(x, y + size * 0.26, size, size * 0.66),
                    2.5,
                    color,
                );
                // Subtle highlight stripe
                self.fill_rect(
                    RectF::new(x + 2.0, y + size * 0.34, size - 4.0, 1.2),
                    [1.0, 1.0, 1.0, 0.28],
                );
            }
            _ => {
                // Crisp document badge
                let pad_x = size * 0.12;
                let doc = RectF::new(x + pad_x, y + size * 0.06, size - pad_x * 2.0, size * 0.88);
                self.fill_rounded(doc, 2.2, [color[0], color[1], color[2], 0.18]);
                self.stroke_rounded(doc, 2.2, 1.25, color);

                // Inner glyph lines depending on type
                match kind {
                    FileKind::Image => {
                        self.fill_rounded(
                            RectF::new(doc.x + 3.0, doc.y + 3.5, 3.0, 3.0),
                            1.5,
                            color,
                        );
                        self.draw_line(
                            doc.x + 2.5,
                            doc.y + doc.h - 3.5,
                            doc.x + doc.w * 0.52,
                            doc.y + doc.h * 0.52,
                            1.2,
                            color,
                        );
                        self.draw_line(
                            doc.x + doc.w * 0.52,
                            doc.y + doc.h * 0.52,
                            doc.x + doc.w - 2.5,
                            doc.y + doc.h - 3.5,
                            1.2,
                            color,
                        );
                    }
                    FileKind::Pdf | FileKind::Document | FileKind::Spreadsheet | FileKind::Presentation => {
                        self.fill_rounded(
                            RectF::new(doc.x + 2.5, doc.y + doc.h * 0.50, doc.w - 5.0, doc.h * 0.34),
                            1.5,
                            color,
                        );
                        self.draw_line(
                            doc.x + 3.0,
                            doc.y + doc.h * 0.26,
                            doc.x + doc.w - 3.5,
                            doc.y + doc.h * 0.26,
                            1.2,
                            color,
                        );
                        let _ = bg;
                    }
                    FileKind::Archive => {
                        let cx = doc.x + doc.w * 0.5;
                        for step in 0..3 {
                            let sy = doc.y + 3.0 + step as f32 * 3.5;
                            self.fill_rect(RectF::new(cx - 1.5, sy, 3.0, 2.0), color);
                        }
                    }
                    _ => {
                        self.draw_line(
                            doc.x + 3.0,
                            doc.y + doc.h * 0.32,
                            doc.x + doc.w - 3.0,
                            doc.y + doc.h * 0.32,
                            1.2,
                            color,
                        );
                        self.draw_line(
                            doc.x + 3.0,
                            doc.y + doc.h * 0.55,
                            doc.x + doc.w - 3.0,
                            doc.y + doc.h * 0.55,
                            1.2,
                            color,
                        );
                        self.draw_line(
                            doc.x + 3.0,
                            doc.y + doc.h * 0.76,
                            doc.x + doc.w * 0.65,
                            doc.y + doc.h * 0.76,
                            1.2,
                            color,
                        );
                    }
                }
            }
        }
    }
}

unsafe fn create_format(
    factory: &IDWriteFactory,
    family: &str,
    size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    text_align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
    para_align: windows::Win32::Graphics::DirectWrite::DWRITE_PARAGRAPH_ALIGNMENT,
    wrap: bool,
) -> Result<IDWriteTextFormat, String> {
    let fam = wide_z(family);
    let loc = wide_z("en-us");
    let fmt = factory
        .CreateTextFormat(
            PCWSTR(fam.as_ptr()),
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            PCWSTR(loc.as_ptr()),
        )
        .map_err(|e| format!("CreateTextFormat({family}) failed: {e}"))?;

    let _ = fmt.SetTextAlignment(text_align);
    let _ = fmt.SetParagraphAlignment(para_align);
    let _ = fmt.SetWordWrapping(if wrap {
        DWRITE_WORD_WRAPPING_WRAP
    } else {
        DWRITE_WORD_WRAPPING_NO_WRAP
    });

    if !wrap {
        let trimming = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: 0,
            delimiterCount: 0,
        };
        if let Ok(ellipsis) = factory.CreateEllipsisTrimmingSign(&fmt) {
            let _ = fmt.SetTrimming(&trimming, &ellipsis);
        }
    }

    Ok(fmt)
}
