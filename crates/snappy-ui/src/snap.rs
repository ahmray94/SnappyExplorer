use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, IsZoomed, SetWindowPos, ShowWindow, SWP_NOACTIVATE, SWP_NOZORDER, SW_MAXIMIZE,
    SW_RESTORE,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapZone {
    LeftHalf,
    RightHalf,
    TopHalf,
    BottomHalf,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Center,
    MaximizeToggle,
}

impl SnapZone {
    pub fn label(self) -> &'static str {
        match self {
            SnapZone::LeftHalf => "Left Half",
            SnapZone::RightHalf => "Right Half",
            SnapZone::TopHalf => "Top Half",
            SnapZone::BottomHalf => "Bottom Half",
            SnapZone::TopLeft => "Top-Left Quarter",
            SnapZone::TopRight => "Top-Right Quarter",
            SnapZone::BottomLeft => "Bottom-Left Quarter",
            SnapZone::BottomRight => "Bottom-Right Quarter",
            SnapZone::Center => "Centered",
            SnapZone::MaximizeToggle => "Maximize / Restore",
        }
    }
}

/// Invisible outer DWM shadow/resize frame insets (in physical pixels) around the visible window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameInsets {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Converts `(r, g, b)` to Win32 `COLORREF` (`0x00BBGGRR`) for DWM caption/text/border attributes.
pub const fn rgb_to_colorref(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

/// Clamps a window's outer Win32 `RECT` so its **visible** frame stays strictly inside `work`
/// (preventing the bottom edge from hiding behind the Windows taskbar or spilling off-screen).
pub fn clamp_rect_to_work_area(rect: RECT, work: RECT, insets: FrameInsets) -> RECT {
    let work_w = (work.right - work.left).max(200);
    let work_h = (work.bottom - work.top).max(200);

    let mut vis = RECT {
        left: rect.left + insets.left,
        top: rect.top + insets.top,
        right: rect.right - insets.right,
        bottom: rect.bottom - insets.bottom,
    };

    let vis_w = (vis.right - vis.left).clamp(1, work_w);
    let vis_h = (vis.bottom - vis.top).clamp(1, work_h);
    vis.right = vis.left + vis_w;
    vis.bottom = vis.top + vis_h;

    if vis.right > work.right {
        let shift = vis.right - work.right;
        vis.left -= shift;
        vis.right -= shift;
    }
    if vis.left < work.left {
        let shift = work.left - vis.left;
        vis.left += shift;
        vis.right += shift;
    }
    if vis.bottom > work.bottom {
        let shift = vis.bottom - work.bottom;
        vis.top -= shift;
        vis.bottom -= shift;
    }
    if vis.top < work.top {
        let shift = work.top - vis.top;
        vis.top += shift;
        vis.bottom += shift;
    }

    RECT {
        left: vis.left - insets.left,
        top: vis.top - insets.top,
        right: vis.right + insets.right,
        bottom: vis.bottom + insets.bottom,
    }
}

/// Magnetically snaps a moving window's visible edges flush to `work` edges when within
/// `threshold_px`, while allowing deliberate drags past the threshold to cross monitors.
pub fn magnetic_snap_rect(rect: RECT, work: RECT, insets: FrameInsets, threshold_px: i32) -> RECT {
    if threshold_px <= 0 {
        return rect;
    }
    let mut vis = RECT {
        left: rect.left + insets.left,
        top: rect.top + insets.top,
        right: rect.right - insets.right,
        bottom: rect.bottom - insets.bottom,
    };
    let vis_w = vis.right - vis.left;
    let vis_h = vis.bottom - vis.top;

    if (vis.left - work.left).abs() <= threshold_px {
        vis.left = work.left;
        vis.right = vis.left + vis_w;
    } else if (vis.right - work.right).abs() <= threshold_px {
        vis.right = work.right;
        vis.left = vis.right - vis_w;
    }

    if (vis.top - work.top).abs() <= threshold_px {
        vis.top = work.top;
        vis.bottom = vis.top + vis_h;
    } else if (vis.bottom - work.bottom).abs() <= threshold_px {
        vis.bottom = work.bottom;
        vis.top = vis.bottom - vis_h;
    }

    RECT {
        left: vis.left - insets.left,
        top: vis.top - insets.top,
        right: vis.right + insets.right,
        bottom: vis.bottom + insets.bottom,
    }
}

/// Computes the pixel-flush outer Win32 `RECT` for a Linux-style tiling `SnapZone`,
/// compensating for invisible DWM border `insets`.
pub fn snap_rect_for(work: RECT, zone: SnapZone, insets: FrameInsets) -> RECT {
    let w = (work.right - work.left).max(200);
    let h = (work.bottom - work.top).max(200);
    let hw = w / 2;
    let hh = h / 2;

    let vis = match zone {
        SnapZone::LeftHalf => RECT {
            left: work.left,
            top: work.top,
            right: work.left + hw,
            bottom: work.bottom,
        },
        SnapZone::RightHalf => RECT {
            left: work.left + hw,
            top: work.top,
            right: work.right,
            bottom: work.bottom,
        },
        SnapZone::TopHalf => RECT {
            left: work.left,
            top: work.top,
            right: work.right,
            bottom: work.top + hh,
        },
        SnapZone::BottomHalf => RECT {
            left: work.left,
            top: work.top + hh,
            right: work.right,
            bottom: work.bottom,
        },
        SnapZone::TopLeft => RECT {
            left: work.left,
            top: work.top,
            right: work.left + hw,
            bottom: work.top + hh,
        },
        SnapZone::TopRight => RECT {
            left: work.left + hw,
            top: work.top,
            right: work.right,
            bottom: work.top + hh,
        },
        SnapZone::BottomLeft => RECT {
            left: work.left,
            top: work.top + hh,
            right: work.left + hw,
            bottom: work.bottom,
        },
        SnapZone::BottomRight => RECT {
            left: work.left + hw,
            top: work.top + hh,
            right: work.right,
            bottom: work.bottom,
        },
        SnapZone::Center => {
            let cw = ((w as f32) * 0.80).round() as i32;
            let ch = ((h as f32) * 0.82).round() as i32;
            let cx = work.left + (w - cw) / 2;
            let cy = work.top + (h - ch) / 2;
            RECT {
                left: cx,
                top: cy,
                right: cx + cw,
                bottom: cy + ch,
            }
        }
        SnapZone::MaximizeToggle => work,
    };

    RECT {
        left: vis.left - insets.left,
        top: vis.top - insets.top,
        right: vis.right + insets.right,
        bottom: vis.bottom + insets.bottom,
    }
}

pub fn monitor_work_area(hwnd: HWND) -> Option<RECT> {
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            Some(mi.rcWork)
        } else {
            None
        }
    }
}

pub fn measure_frame_insets(hwnd: HWND) -> FrameInsets {
    unsafe {
        let mut outer = RECT::default();
        if GetWindowRect(hwnd, &mut outer).is_err() {
            return FrameInsets::default();
        }
        let mut vis = RECT::default();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut vis as *mut RECT).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
        .is_err()
        {
            return FrameInsets::default();
        }
        FrameInsets {
            left: (vis.left - outer.left).clamp(0, 24),
            top: (vis.top - outer.top).clamp(0, 24),
            right: (outer.right - vis.right).clamp(0, 24),
            bottom: (outer.bottom - vis.bottom).clamp(0, 24),
        }
    }
}

pub fn clamp_window_to_work_area(hwnd: HWND) {
    unsafe {
        if IsZoomed(hwnd).as_bool() {
            return;
        }
        let Some(work) = monitor_work_area(hwnd) else {
            return;
        };
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return;
        }
        let insets = measure_frame_insets(hwnd);
        let clamped = clamp_rect_to_work_area(rect, work, insets);
        if clamped != rect {
            let _ = SetWindowPos(
                hwnd,
                HWND::default(),
                clamped.left,
                clamped.top,
                clamped.right - clamped.left,
                clamped.bottom - clamped.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

pub fn snap_window(hwnd: HWND, zone: SnapZone) {
    unsafe {
        if zone == SnapZone::MaximizeToggle {
            let cmd = if IsZoomed(hwnd).as_bool() {
                SW_RESTORE
            } else {
                SW_MAXIMIZE
            };
            let _ = ShowWindow(hwnd, cmd);
            return;
        }

        if IsZoomed(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let Some(work) = monitor_work_area(hwnd) else {
            return;
        };
        let insets = measure_frame_insets(hwnd);
        let target = snap_rect_for(work, zone, insets);
        let _ = SetWindowPos(
            hwnd,
            HWND::default(),
            target.left,
            target.top,
            target.right - target.left,
            target.bottom - target.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work_1080p() -> RECT {
        RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032, // 48px taskbar at bottom
        }
    }

    fn typical_insets() -> FrameInsets {
        FrameInsets {
            left: 7,
            top: 0,
            right: 7,
            bottom: 7,
        }
    }

    #[test]
    fn rgb_to_colorref_uses_bgr_order() {
        assert_eq!(rgb_to_colorref(20, 21, 24), 0x0018_1514);
        assert_eq!(rgb_to_colorref(240, 242, 245), 0x00F5_F2F0);
    }

    #[test]
    fn clamps_bottom_above_taskbar_and_oversized_window() {
        let work = work_1080p();
        let insets = typical_insets();
        // Window whose visible bottom dips behind taskbar (1060 > 1032)
        let bad = RECT {
            left: 100,
            top: 300,
            right: 1420,
            bottom: 1067,
        };
        let fixed = clamp_rect_to_work_area(bad, work, insets);
        assert_eq!(fixed.bottom - insets.bottom, work.bottom);
        assert_eq!(fixed.left + insets.left, 107);

        // Oversized window taller & wider than work area
        let huge = RECT {
            left: -50,
            top: -50,
            right: 2200,
            bottom: 1300,
        };
        let clamped_huge = clamp_rect_to_work_area(huge, work, insets);
        assert_eq!(clamped_huge.left + insets.left, work.left);
        assert_eq!(clamped_huge.top + insets.top, work.top);
        assert_eq!(clamped_huge.right - insets.right, work.right);
        assert_eq!(clamped_huge.bottom - insets.bottom, work.bottom);
    }

    #[test]
    fn magnetic_snap_locks_to_work_edges_within_threshold_and_releases_outside() {
        let work = work_1080p();
        let insets = typical_insets();
        let near = RECT {
            left: 10 - insets.left,
            top: 12 - insets.top,
            right: 910 + insets.right,
            bottom: 712 + insets.bottom,
        };
        let snapped = magnetic_snap_rect(near, work, insets, 16);
        assert_eq!(snapped.left + insets.left, work.left);
        assert_eq!(snapped.top + insets.top, work.top);
        assert_eq!(snapped.right - insets.right, 900);

        let far = RECT {
            left: 80 - insets.left,
            top: 80 - insets.top,
            right: 980 + insets.right,
            bottom: 780 + insets.bottom,
        };
        assert_eq!(magnetic_snap_rect(far, work, insets, 16), far);
    }

    #[test]
    fn snap_zones_tile_flush_with_dwm_insets_and_never_cross_taskbar() {
        let work = work_1080p();
        let insets = typical_insets();

        let left = snap_rect_for(work, SnapZone::LeftHalf, insets);
        let right = snap_rect_for(work, SnapZone::RightHalf, insets);
        assert_eq!(left.left + insets.left, 0);
        assert_eq!(left.right - insets.right, 960);
        assert_eq!(right.left + insets.left, 960);
        assert_eq!(right.right - insets.right, 1920);
        assert_eq!(left.bottom - insets.bottom, work.bottom);
        assert_eq!(right.bottom - insets.bottom, work.bottom);

        let br = snap_rect_for(work, SnapZone::BottomRight, insets);
        assert_eq!(br.left + insets.left, 960);
        assert_eq!(br.top + insets.top, 516);
        assert_eq!(br.right - insets.right, 1920);
        assert_eq!(br.bottom - insets.bottom, 1032);
    }
}
