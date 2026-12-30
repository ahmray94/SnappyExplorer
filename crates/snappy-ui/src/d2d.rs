use std::collections::{HashMap, VecDeque};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use snappy_core::theme::Rgba;
use snappy_core::{FileKind, ThemePalette};
use snappy_preview::{HighlightedLine, TokenKind};
use windows::core::{IUnknown, Interface, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
    D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_RANGE, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

use crate::layout::RectF;

const MAX_GPU_THUMBS: usize = 120;
const MAX_GPU_PDF_PAGES: usize = 10;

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
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub struct D2dContext {
    pub d2d_factory: ID2D1Factory,
    pub dwrite_factory: IDWriteFactory,
    pub target: Option<ID2D1HwndRenderTarget>,
    pub brush: Option<ID2D1SolidColorBrush>,
    pub syn_brushes: Option<[ID2D1SolidColorBrush; 6]>,
    pub preview_bitmap: Option<(u64, ID2D1Bitmap)>,
    pub pdf_page_bitmaps: HashMap<(u64, usize), ID2D1Bitmap>,
    pub pdf_page_order: VecDeque<(u64, usize)>,
    pub thumb_bitmaps: HashMap<PathBuf, ID2D1Bitmap>,
    pub thumb_order: VecDeque<PathBuf>,
    pub font_scale: f32,

    pub font_ui: IDWriteTextFormat,
    pub font_ui_right: IDWriteTextFormat,
    pub font_ui_center: IDWriteTextFormat,
    pub font_ui_bold: IDWriteTextFormat,
    pub font_small: IDWriteTextFormat,
    pub font_small_right: IDWriteTextFormat,
    pub font_grid_label: IDWriteTextFormat,
    pub font_title: IDWriteTextFormat,
    pub font_doc_wrap: IDWriteTextFormat,
    pub font_mono_wrap: IDWriteTextFormat,
    pub font_mono_line: IDWriteTextFormat,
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
            let font_grid_label = create_format(
                &dwrite_factory,
                ui_family,
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
                true,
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
            let font_mono_line = create_format(
                &dwrite_factory,
                mono_family,
                12.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )
            .or_else(|_| {
                create_format(
                    &dwrite_factory,
                    "Consolas",
                    12.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                    DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                    false,
                )
            })?;

            Ok(Self {
                d2d_factory,
                dwrite_factory,
                target: None,
                brush: None,
                syn_brushes: None,
                preview_bitmap: None,
                pdf_page_bitmaps: HashMap::new(),
                pdf_page_order: VecDeque::new(),
                thumb_bitmaps: HashMap::new(),
                thumb_order: VecDeque::new(),
                font_scale: 1.0,
                font_ui,
                font_ui_right,
                font_ui_center,
                font_ui_bold,
                font_small,
                font_small_right,
                font_grid_label,
                font_title,
                font_doc_wrap,
                font_mono_wrap,
                font_mono_line,
            })
        }
    }

    pub fn ensure_target(
        &mut self,
        hwnd: HWND,
        width_px: u32,
        height_px: u32,
        dpi: f32,
    ) -> Result<(), String> {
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
            let white = to_d2d_color([1.0, 1.0, 1.0, 1.0]);
            let brush = rt
                .CreateSolidColorBrush(&white, None)
                .map_err(|e| format!("CreateSolidColorBrush failed: {e}"))?;

            let mut sbs = Vec::with_capacity(6);
            for _ in 0..6 {
                sbs.push(
                    rt.CreateSolidColorBrush(&white, None)
                        .map_err(|e| format!("CreateSolidColorBrush(syn) failed: {e}"))?,
                );
            }
            let syn_arr: [ID2D1SolidColorBrush; 6] = sbs
                .try_into()
                .map_err(|_| "Failed to initialize syntax brush palette.".to_string())?;

            self.target = Some(rt);
            self.brush = Some(brush);
            self.syn_brushes = Some(syn_arr);
        }
        Ok(())
    }

    pub fn set_font_scale(&mut self, scale: f32) -> Result<(), String> {
        let s = scale.clamp(0.9, 1.3);
        if (s - self.font_scale).abs() < 0.01 {
            return Ok(());
        }
        unsafe {
            let ui_family = "Segoe UI";
            let mono_family = "Cascadia Code";
            self.font_ui = create_format(
                &self.dwrite_factory,
                ui_family,
                13.5 * s,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            self.font_ui_right = create_format(
                &self.dwrite_factory,
                ui_family,
                13.0 * s,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            self.font_ui_center = create_format(
                &self.dwrite_factory,
                ui_family,
                13.0 * s,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            self.font_ui_bold = create_format(
                &self.dwrite_factory,
                ui_family,
                13.0 * s,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            self.font_small = create_format(
                &self.dwrite_factory,
                ui_family,
                11.5 * s,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            self.font_small_right = create_format(
                &self.dwrite_factory,
                ui_family,
                11.5 * s,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            self.font_grid_label = create_format(
                &self.dwrite_factory,
                ui_family,
                11.5 * s,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
                true,
            )?;
            self.font_title = create_format(
                &self.dwrite_factory,
                ui_family,
                15.0 * s,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
            self.font_doc_wrap = create_format(
                &self.dwrite_factory,
                ui_family,
                13.0 * s,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
                true,
            )?;
            self.font_mono_wrap = create_format(
                &self.dwrite_factory,
                mono_family,
                12.0 * s,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
                true,
            )?;
            self.font_mono_line = create_format(
                &self.dwrite_factory,
                mono_family,
                12.0 * s,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            )?;
        }
        self.font_scale = s;
        Ok(())
    }

    pub fn draw_bitmap_rotated(&self, bmp: &ID2D1Bitmap, rect: RectF, rotation_deg: i32) {
        let deg = rotation_deg.rem_euclid(360);
        if deg == 0 {
            self.draw_bitmap(bmp, rect);
            return;
        }
        let Some(rt) = &self.target else {
            return;
        };
        let cx = rect.x + rect.w * 0.5;
        let cy = rect.y + rect.h * 0.5;
        let rad = (deg as f32).to_radians();
        let cos = rad.cos();
        let sin = rad.sin();
        let mat = windows::Foundation::Numerics::Matrix3x2 {
            M11: cos,
            M12: sin,
            M21: -sin,
            M22: cos,
            M31: cx - cx * cos + cy * sin,
            M32: cy - cx * sin - cy * cos,
        };
        let identity = windows::Foundation::Numerics::Matrix3x2::identity();
        unsafe {
            rt.SetTransform(&mat);
            rt.DrawBitmap(
                bmp,
                Some(&to_d2d_rect(rect)),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
            rt.SetTransform(&identity);
        }
    }

    pub fn sync_syntax_palette(&self, pal: &ThemePalette) {
        let Some(sbs) = &self.syn_brushes else {
            return;
        };
        unsafe {
            sbs[0].SetColor(&to_d2d_color(pal.syn_keyword));
            sbs[1].SetColor(&to_d2d_color(pal.syn_string));
            sbs[2].SetColor(&to_d2d_color(pal.syn_comment));
            sbs[3].SetColor(&to_d2d_color(pal.syn_number));
            sbs[4].SetColor(&to_d2d_color(pal.syn_type));
            sbs[5].SetColor(&to_d2d_color(pal.syn_heading));
        }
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
        self.pdf_page_bitmaps.clear();
        self.pdf_page_order.clear();
        self.thumb_bitmaps.clear();
        self.thumb_order.clear();
        self.syn_brushes = None;
        self.brush = None;
        self.target = None;
    }

    pub fn clear_pdf_pages_except(&mut self, doc_gen: u64) {
        if self.pdf_page_bitmaps.keys().any(|&(g, _)| g != doc_gen) {
            self.pdf_page_bitmaps.retain(|&(g, _), _| g == doc_gen);
            self.pdf_page_order.retain(|&(g, _)| g == doc_gen);
        }
    }

    pub fn clear_all_pdf_pages(&mut self) {
        self.pdf_page_bitmaps.clear();
        self.pdf_page_order.clear();
    }

    pub fn upload_pdf_page(
        &mut self,
        doc_gen: u64,
        page_index: usize,
        width: u32,
        height: u32,
        bgra: &[u8],
    ) {
        let key = (doc_gen, page_index);
        if let Some(bmp) = self.create_bgra_bitmap(width, height, bgra) {
            if !self.pdf_page_bitmaps.contains_key(&key) {
                if self.pdf_page_bitmaps.len() >= MAX_GPU_PDF_PAGES {
                    if let Some(old) = self.pdf_page_order.pop_front() {
                        self.pdf_page_bitmaps.remove(&old);
                    }
                }
                self.pdf_page_order.push_back(key);
            }
            self.pdf_page_bitmaps.insert(key, bmp);
        }
    }

    pub fn get_pdf_page(&self, doc_gen: u64, page_index: usize) -> Option<&ID2D1Bitmap> {
        self.pdf_page_bitmaps.get(&(doc_gen, page_index))
    }

    pub fn upload_preview_bitmap(&mut self, gen: u64, width: u32, height: u32, bgra: &[u8]) {
        if let Some((cached_gen, _)) = &self.preview_bitmap {
            if *cached_gen == gen {
                return;
            }
        }
        if let Some(bmp) = self.create_bgra_bitmap(width, height, bgra) {
            self.preview_bitmap = Some((gen, bmp));
        }
    }

    pub fn upload_thumbnail(&mut self, path: PathBuf, width: u32, height: u32, bgra: &[u8]) {
        if self.thumb_bitmaps.contains_key(&path) {
            return;
        }
        if let Some(bmp) = self.create_bgra_bitmap(width, height, bgra) {
            if self.thumb_bitmaps.len() >= MAX_GPU_THUMBS {
                if let Some(old) = self.thumb_order.pop_front() {
                    self.thumb_bitmaps.remove(&old);
                }
            }
            self.thumb_order.push_back(path.clone());
            self.thumb_bitmaps.insert(path, bmp);
        }
    }

    pub fn get_thumbnail(&self, path: &Path) -> Option<&ID2D1Bitmap> {
        self.thumb_bitmaps.get(path)
    }

    fn create_bgra_bitmap(&self, width: u32, height: u32, bgra: &[u8]) -> Option<ID2D1Bitmap> {
        let rt = self.target.as_ref()?;
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        unsafe {
            rt.CreateBitmap(
                D2D_SIZE_U { width, height },
                Some(bgra.as_ptr().cast()),
                width * 4,
                &props,
            )
            .ok()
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

    pub fn fill_ellipse(&self, cx: f32, cy: f32, rx: f32, ry: f32, color: Rgba) {
        let (Some(rt), Some(brush)) = (&self.target, &self.brush) else {
            return;
        };
        let ell = D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: cx, y: cy },
            radiusX: rx,
            radiusY: ry,
        };
        unsafe {
            brush.SetColor(&to_d2d_color(color));
            rt.FillEllipse(&ell, brush);
        }
    }

    #[allow(dead_code)]
    pub fn stroke_ellipse(&self, cx: f32, cy: f32, rx: f32, ry: f32, stroke_w: f32, color: Rgba) {
        let (Some(rt), Some(brush)) = (&self.target, &self.brush) else {
            return;
        };
        let ell = D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: cx, y: cy },
            radiusX: rx,
            radiusY: ry,
        };
        unsafe {
            brush.SetColor(&to_d2d_color(color));
            rt.DrawEllipse(&ell, brush, stroke_w, None);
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

    /// Renders a single syntax-highlighted source line using DirectWrite `SetDrawingEffect`.
    pub fn draw_highlighted_line(
        &self,
        line: &HighlightedLine,
        x: f32,
        y: f32,
        max_w: f32,
        line_h: f32,
        base_color: Rgba,
    ) {
        let (Some(rt), Some(brush), Some(sbs)) = (&self.target, &self.brush, &self.syn_brushes)
        else {
            return;
        };
        if line.text.is_empty() || max_w <= 4.0 {
            return;
        }
        let wide: Vec<u16> = line.text.encode_utf16().collect();
        unsafe {
            let Ok(layout) =
                self.dwrite_factory
                    .CreateTextLayout(&wide, &self.font_mono_line, max_w, line_h)
            else {
                return;
            };
            for span in &line.spans {
                let b_idx = match span.kind {
                    TokenKind::Keyword => 0,
                    TokenKind::String => 1,
                    TokenKind::Comment => 2,
                    TokenKind::Number => 3,
                    TokenKind::Type => 4,
                    TokenKind::Heading => 5,
                };
                if let Ok(unk) = sbs[b_idx].cast::<IUnknown>() {
                    let _ = layout.SetDrawingEffect(
                        &unk,
                        DWRITE_TEXT_RANGE {
                            startPosition: span.start_utf16,
                            length: span.len_utf16,
                        },
                    );
                }
            }
            brush.SetColor(&to_d2d_color(base_color));
            rt.DrawTextLayout(
                D2D_POINT_2F { x, y },
                &layout,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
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

    pub fn draw_file_icon(&self, x: f32, y: f32, size: f32, kind: FileKind, color: Rgba, bg: Rgba) {
        match kind {
            FileKind::Folder => {
                self.fill_rounded(
                    RectF::new(x, y + size * 0.12, size * 0.48, size * 0.28),
                    (size * 0.12).max(2.0),
                    color,
                );
                self.fill_rounded(
                    RectF::new(x, y + size * 0.26, size, size * 0.66),
                    (size * 0.14).max(2.5),
                    color,
                );
                self.fill_rect(
                    RectF::new(x + 2.0, y + size * 0.34, size - 4.0, (size * 0.06).max(1.2)),
                    [1.0, 1.0, 1.0, 0.28],
                );
            }
            _ => {
                let pad_x = size * 0.12;
                let doc = RectF::new(x + pad_x, y + size * 0.06, size - pad_x * 2.0, size * 0.88);
                let stroke = (size * 0.075).clamp(1.2, 2.2);
                let rad = (size * 0.12).clamp(2.2, 5.0);
                self.fill_rounded(doc, rad, [color[0], color[1], color[2], 0.18]);
                self.stroke_rounded(doc, rad, stroke, color);

                match kind {
                    FileKind::Image => {
                        self.fill_rounded(
                            RectF::new(
                                doc.x + doc.w * 0.22,
                                doc.y + doc.h * 0.20,
                                (size * 0.18).max(3.0),
                                (size * 0.18).max(3.0),
                            ),
                            (size * 0.09).max(1.5),
                            color,
                        );
                        self.draw_line(
                            doc.x + doc.w * 0.16,
                            doc.y + doc.h * 0.78,
                            doc.x + doc.w * 0.52,
                            doc.y + doc.h * 0.50,
                            stroke,
                            color,
                        );
                        self.draw_line(
                            doc.x + doc.w * 0.52,
                            doc.y + doc.h * 0.50,
                            doc.x + doc.w * 0.84,
                            doc.y + doc.h * 0.78,
                            stroke,
                            color,
                        );
                    }
                    FileKind::Pdf
                    | FileKind::Document
                    | FileKind::Spreadsheet
                    | FileKind::Presentation => {
                        self.fill_rounded(
                            RectF::new(
                                doc.x + doc.w * 0.16,
                                doc.y + doc.h * 0.50,
                                doc.w * 0.68,
                                doc.h * 0.34,
                            ),
                            (size * 0.08).max(1.5),
                            color,
                        );
                        self.draw_line(
                            doc.x + doc.w * 0.18,
                            doc.y + doc.h * 0.28,
                            doc.x + doc.w * 0.78,
                            doc.y + doc.h * 0.28,
                            stroke,
                            color,
                        );
                        let _ = bg;
                    }
                    FileKind::Archive => {
                        let cx = doc.x + doc.w * 0.5;
                        for step in 0..3 {
                            let sy = doc.y + doc.h * (0.20 + step as f32 * 0.24);
                            self.fill_rect(
                                RectF::new(cx - doc.w * 0.14, sy, doc.w * 0.28, doc.h * 0.12),
                                color,
                            );
                        }
                    }
                    _ => {
                        self.draw_line(
                            doc.x + doc.w * 0.20,
                            doc.y + doc.h * 0.32,
                            doc.x + doc.w * 0.80,
                            doc.y + doc.h * 0.32,
                            stroke,
                            color,
                        );
                        self.draw_line(
                            doc.x + doc.w * 0.20,
                            doc.y + doc.h * 0.54,
                            doc.x + doc.w * 0.80,
                            doc.y + doc.h * 0.54,
                            stroke,
                            color,
                        );
                        self.draw_line(
                            doc.x + doc.w * 0.20,
                            doc.y + doc.h * 0.76,
                            doc.x + doc.w * 0.60,
                            doc.y + doc.h * 0.76,
                            stroke,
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
