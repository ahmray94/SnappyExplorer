use crate::config::ThemeMode;
use crate::model::FileKind;

pub type Rgba = [f32; 4];

#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub mode: ThemeMode,
    pub window_bg: Rgba,
    pub sidebar_bg: Rgba,
    pub toolbar_bg: Rgba,
    pub surface_bg: Rgba,
    pub preview_bg: Rgba,
    pub input_bg: Rgba,
    pub tab_active_bg: Rgba,
    pub tab_hover_bg: Rgba,
    pub row_hover_bg: Rgba,
    pub row_selected_bg: Rgba,
    pub row_selected_border: Rgba,
    pub border_subtle: Rgba,
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_muted: Rgba,
    pub accent: Rgba,
    pub accent_soft: Rgba,
    pub danger: Rgba,
    pub capacity_track: Rgba,
    pub capacity_fill: Rgba,
    pub capacity_warn: Rgba,
    pub scrollbar_thumb: Rgba,
    pub menu_bg: Rgba,
    pub menu_border: Rgba,
    pub syn_keyword: Rgba,
    pub syn_string: Rgba,
    pub syn_comment: Rgba,
    pub syn_number: Rgba,
    pub syn_type: Rgba,
    pub syn_heading: Rgba,
}

impl ThemePalette {
    pub fn from_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self::dark(),
            ThemeMode::Light => Self::light(),
        }
    }

    pub fn dark() -> Self {
        Self {
            mode: ThemeMode::Dark,
            window_bg: [0.094, 0.098, 0.110, 1.0],
            sidebar_bg: [0.078, 0.082, 0.094, 1.0],
            toolbar_bg: [0.106, 0.110, 0.125, 1.0],
            surface_bg: [0.094, 0.098, 0.110, 1.0],
            preview_bg: [0.084, 0.088, 0.100, 1.0],
            input_bg: [0.135, 0.141, 0.160, 1.0],
            tab_active_bg: [0.145, 0.153, 0.176, 1.0],
            tab_hover_bg: [0.125, 0.131, 0.150, 1.0],
            row_hover_bg: [0.145, 0.153, 0.176, 0.85],
            row_selected_bg: [0.145, 0.255, 0.365, 0.72],
            row_selected_border: [0.300, 0.720, 0.990, 0.65],
            border_subtle: [1.0, 1.0, 1.0, 0.075],
            text_primary: [0.945, 0.955, 0.975, 1.0],
            text_secondary: [0.680, 0.710, 0.765, 1.0],
            text_muted: [0.470, 0.500, 0.555, 1.0],
            accent: [0.298, 0.761, 1.000, 1.0],
            accent_soft: [0.298, 0.761, 1.000, 0.16],
            danger: [0.960, 0.380, 0.420, 1.0],
            capacity_track: [1.0, 1.0, 1.0, 0.10],
            capacity_fill: [0.298, 0.761, 1.000, 0.85],
            capacity_warn: [0.960, 0.420, 0.360, 0.90],
            scrollbar_thumb: [1.0, 1.0, 1.0, 0.22],
            menu_bg: [0.125, 0.131, 0.152, 0.98],
            menu_border: [1.0, 1.0, 1.0, 0.14],
            syn_keyword: [0.776, 0.471, 0.867, 1.0],
            syn_string: [0.596, 0.765, 0.475, 1.0],
            syn_comment: [0.460, 0.505, 0.565, 1.0],
            syn_number: [0.820, 0.604, 0.400, 1.0],
            syn_type: [0.337, 0.714, 0.761, 1.0],
            syn_heading: [0.380, 0.686, 0.937, 1.0],
        }
    }

    pub fn light() -> Self {
        Self {
            mode: ThemeMode::Light,
            window_bg: [0.968, 0.973, 0.982, 1.0],
            sidebar_bg: [0.940, 0.948, 0.962, 1.0],
            toolbar_bg: [0.984, 0.987, 0.992, 1.0],
            surface_bg: [0.992, 0.994, 0.998, 1.0],
            preview_bg: [0.958, 0.964, 0.976, 1.0],
            input_bg: [1.0, 1.0, 1.0, 1.0],
            tab_active_bg: [1.0, 1.0, 1.0, 1.0],
            tab_hover_bg: [0.910, 0.922, 0.942, 1.0],
            row_hover_bg: [0.915, 0.930, 0.955, 0.90],
            row_selected_bg: [0.820, 0.905, 0.990, 0.95],
            row_selected_border: [0.000, 0.404, 0.753, 0.55],
            border_subtle: [0.0, 0.0, 0.0, 0.085],
            text_primary: [0.100, 0.115, 0.145, 1.0],
            text_secondary: [0.350, 0.385, 0.445, 1.0],
            text_muted: [0.540, 0.575, 0.630, 1.0],
            accent: [0.000, 0.404, 0.753, 1.0],
            accent_soft: [0.000, 0.404, 0.753, 0.12],
            danger: [0.820, 0.180, 0.220, 1.0],
            capacity_track: [0.0, 0.0, 0.0, 0.08],
            capacity_fill: [0.000, 0.450, 0.820, 0.85],
            capacity_warn: [0.850, 0.240, 0.200, 0.90],
            scrollbar_thumb: [0.0, 0.0, 0.0, 0.22],
            menu_bg: [0.995, 0.996, 1.0, 0.99],
            menu_border: [0.0, 0.0, 0.0, 0.14],
            syn_keyword: [0.580, 0.140, 0.560, 1.0],
            syn_string: [0.080, 0.470, 0.220, 1.0],
            syn_comment: [0.440, 0.490, 0.540, 1.0],
            syn_number: [0.720, 0.340, 0.040, 1.0],
            syn_type: [0.020, 0.380, 0.580, 1.0],
            syn_heading: [0.000, 0.360, 0.740, 1.0],
        }
    }

    pub fn icon_color(&self, kind: FileKind) -> Rgba {
        match kind {
            FileKind::Folder => [0.97, 0.78, 0.28, 1.0],
            FileKind::Code => [0.36, 0.80, 0.98, 1.0],
            FileKind::Text => self.text_secondary,
            FileKind::Document => [0.28, 0.58, 0.96, 1.0],
            FileKind::Pdf => [0.94, 0.36, 0.36, 1.0],
            FileKind::Spreadsheet => [0.25, 0.78, 0.48, 1.0],
            FileKind::Presentation => [0.96, 0.52, 0.26, 1.0],
            FileKind::Image => [0.76, 0.48, 0.98, 1.0],
            FileKind::Audio => [0.96, 0.42, 0.68, 1.0],
            FileKind::Video => [0.98, 0.45, 0.40, 1.0],
            FileKind::Archive => [0.88, 0.66, 0.34, 1.0],
            FileKind::Executable => [0.32, 0.84, 0.66, 1.0],
            FileKind::System => self.text_muted,
            FileKind::Unknown => self.text_muted,
        }
    }
}
