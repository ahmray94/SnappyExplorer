use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

use snappy_core::{split_breadcrumbs, ThemeMode, ViewMode};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMSBT_MAINWINDOW, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR,
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, InvalidateRect, ScreenToClient, PAINTSTRUCT,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END,
    VK_ESCAPE, VK_F2, VK_F3, VK_F5, VK_F6, VK_HOME, VK_LEFT, VK_MENU, VK_NEXT, VK_OEM_5, VK_PRIOR,
    VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::Shell::{
    DragAcceptFiles, DragFinish, DragQueryFileW, DragQueryPoint, HDROP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowLongPtrW, GetWindowPlacement, GetWindowRect, IsZoomed, LoadCursorW, LoadIconW,
    PostQuitMessage, RegisterClassW, SetCursor, SetTimer, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, TranslateMessage, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, GWLP_USERDATA,
    HTCAPTION, HTCLIENT, IDC_ARROW, IDC_SIZEWE, MINMAXINFO, MSG, SWP_NOACTIVATE, SWP_NOZORDER,
    SW_MAXIMIZE, SW_SHOW, WINDOWPLACEMENT, WM_CHAR, WM_COPYDATA, WM_CREATE, WM_DESTROY,
    WM_DPICHANGED, WM_DROPFILES, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_MOVING, WM_NCHITTEST, WM_PAINT, WM_RBUTTONDOWN, WM_SETCURSOR, WM_SIZE, WM_SYSKEYDOWN,
    WM_TIMER, WM_XBUTTONDOWN, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

use crate::d2d::D2dContext;
use crate::layout::{PaneLayout, MAX_COL_W, MIN_COL_W, ROW_H};
use crate::palette::PaletteAction;
use crate::render;
use crate::state::{
    AppState, ContextAction, DragMode, InputMode, PaneId, ToolModal, UndoOp, WM_APP_ARCHIVE_DONE,
    WM_APP_FS_DONE, WM_APP_GIT_DONE, WM_APP_PREVIEW_DONE, WM_APP_SEARCH_DONE, WM_APP_SIZES_DONE,
    WM_APP_THUMB_DONE, WM_APP_TOOL_DONE, WM_APP_TRANSFER_EVENT, WM_APP_UPDATE_EVENT,
    WM_APP_WATCH_PRIMARY, WM_APP_WATCH_SECONDARY,
};

const TIMER_HUD: usize = 1;

struct WindowController {
    d2d: D2dContext,
    state: AppState,
}

fn wide_z(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn key_down(vk: u16) -> bool {
    unsafe { (GetKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

fn loword_i16(v: isize) -> f32 {
    (v as u32 & 0xFFFF) as i16 as f32
}

fn hiword_i16(v: isize) -> f32 {
    ((v as u32 >> 16) & 0xFFFF) as i16 as f32
}

pub fn apply_win11_dwm_public(hwnd: HWND, mode: ThemeMode) {
    apply_win11_dwm(hwnd, mode);
}

fn apply_win11_dwm(hwnd: HWND, mode: ThemeMode) {
    unsafe {
        let dark = BOOL(if mode == ThemeMode::Dark { 1 } else { 0 });
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const BOOL).cast(),
            std::mem::size_of::<BOOL>() as u32,
        );

        let corner = DWMWCP_ROUND.0;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );

        let backdrop = DWMSBT_MAINWINDOW.0;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&backdrop as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );

        // Match native caption bar, title text, and window border directly to our active palette
        // so Windows' accent theme never clashes with SnappyExplorer's top bar.
        let (caption_color, text_color, border_color) = match mode {
            ThemeMode::Dark => (
                crate::snap::rgb_to_colorref(20, 21, 24),
                crate::snap::rgb_to_colorref(241, 243, 249),
                crate::snap::rgb_to_colorref(48, 52, 66),
            ),
            ThemeMode::Light => (
                crate::snap::rgb_to_colorref(240, 242, 245),
                crate::snap::rgb_to_colorref(26, 29, 37),
                crate::snap::rgb_to_colorref(200, 206, 218),
            ),
        };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&caption_color as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR,
            (&text_color as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&border_color as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

pub fn run_main_window(
    initial_path: Option<PathBuf>,
    force_new_instance: bool,
) -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let d2d = D2dContext::new()?;
    let state = AppState::new(initial_path.clone());
    if !force_new_instance
        && state.config.single_instance
        && snappy_shell::try_forward_to_existing_instance(
            "SnappyExplorerMainWindow",
            initial_path.as_deref(),
        )
    {
        unsafe { CoUninitialize() };
        return Ok(());
    }
    let init_x = state.config.window_x.unwrap_or(CW_USEDEFAULT);
    let init_y = state.config.window_y.unwrap_or(CW_USEDEFAULT);
    let init_w = state.config.window_width;
    let init_h = state.config.window_height;
    let start_max = state.config.window_maximized;
    let mut d2d = d2d;
    let _ = d2d.set_font_scale(state.config.font_scale);

    let title_str = if state.is_elevated {
        "SnappyExplorer [Administrator]"
    } else {
        "SnappyExplorer"
    };
    let controller = Box::new(WindowController { d2d, state });
    let controller_ptr = Box::into_raw(controller);

    let class_name = wide_z("SnappyExplorerMainWindow");
    let title = wide_z(title_str);

    unsafe {
        let hinstance = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e}"))?;
        #[allow(clippy::manual_dangling_ptr)]
        let app_icon = LoadIconW(hinstance, PCWSTR(1 as *const u16)).unwrap_or_default();
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance.into(),
            hIcon: app_icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            Default::default(),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            init_x,
            init_y,
            init_w,
            init_h,
            None,
            None,
            hinstance,
            Some(controller_ptr.cast()),
        )
        .map_err(|e| format!("CreateWindowExW failed: {e}"))?;

        if !start_max {
            crate::snap::clamp_window_to_work_area(hwnd);
        }
        let _ = ShowWindow(hwnd, if start_max { SW_MAXIMIZE } else { SW_SHOW });
        if !start_max {
            // Re-clamp after ShowWindow once DWM reports final frame insets.
            crate::snap::clamp_window_to_work_area(hwnd);
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        CoUninitialize();
    }

    Ok(())
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        let cs = &*(lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
        let ptr = cs.lpCreateParams as *mut WindowController;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        if !ptr.is_null() {
            let ctrl = &mut *ptr;
            ctrl.state.hwnd = hwnd;
            let dpi = GetDpiForWindow(hwnd).max(96) as f32;
            ctrl.state.dpi = dpi;
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let scale = dpi / 96.0;
            ctrl.state.width = (rc.right - rc.left) as f32 / scale;
            ctrl.state.height = (rc.bottom - rc.top) as f32 / scale;
            apply_win11_dwm(hwnd, ctrl.state.config.theme);
            DragAcceptFiles(hwnd, true);
            let _ = SetTimer(hwnd, TIMER_HUD, 1000, None);
            ctrl.state.init_watchers(hwnd);
            ctrl.state.init_updater(hwnd);
            ctrl.state.init_transfer_worker(hwnd);
            ctrl.state.trigger_load_visible();
        }
        return LRESULT(0);
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowController;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let ctrl = &mut *ptr;

    match msg {
        WM_ERASEBKGND => LRESULT(1),

        WM_GETMINMAXINFO => {
            if lparam.0 != 0 {
                let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
                let scale = ctrl.state.dpi / 96.0;
                mmi.ptMinTrackSize.x = (520.0 * scale).round() as i32;
                mmi.ptMinTrackSize.y = (360.0 * scale).round() as i32;
            }
            LRESULT(0)
        }

        WM_NCHITTEST => {
            let def = DefWindowProcW(hwnd, msg, wparam, lparam);
            if def.0 == HTCLIENT as isize
                && matches!(ctrl.state.tool_modal, ToolModal::None)
                && !ctrl.state.cmd_palette.open
                && ctrl.state.context_menu.is_none()
                && matches!(ctrl.state.drag_mode, DragMode::None)
            {
                let mut pt = POINT {
                    x: loword_i16(lparam.0) as i32,
                    y: hiword_i16(lparam.0) as i32,
                };
                let _ = ScreenToClient(hwnd, &mut pt);
                let scale = ctrl.state.dpi / 96.0;
                let x = pt.x as f32 / scale;
                let y = pt.y as f32 / scale;
                let layout = ctrl.state.compute_layout();
                if layout.tab_bar.contains(x, y)
                    && !layout.tabs.iter().any(|t| t.rect.contains(x, y))
                    && !layout.new_tab_btn.contains(x, y)
                {
                    return LRESULT(HTCAPTION as isize);
                }
            }
            def
        }

        WM_MOVING => {
            if lparam.0 != 0 && !key_down(VK_MENU.0) && !IsZoomed(hwnd).as_bool() {
                let rect = &mut *(lparam.0 as *mut RECT);
                if let Some(work) = crate::snap::monitor_work_area(hwnd) {
                    let insets = crate::snap::measure_frame_insets(hwnd);
                    let scale = ctrl.state.dpi / 96.0;
                    let threshold = (16.0 * scale).round() as i32;
                    *rect = crate::snap::magnetic_snap_rect(*rect, work, insets, threshold);
                }
            }
            LRESULT(1)
        }

        WM_SIZE => {
            let raw_w = lparam.0 as u32 & 0xFFFF;
            let raw_h = (lparam.0 as u32 >> 16) & 0xFFFF;
            // SIZE_MINIMIZED (1) or 0x0 client area — skip resize & scroll clamping.
            if wparam.0 == 1 || raw_w == 0 || raw_h == 0 {
                return LRESULT(0);
            }
            let w_px = raw_w.max(1);
            let h_px = raw_h.max(1);
            let scale = ctrl.state.dpi / 96.0;
            ctrl.state.width = w_px as f32 / scale;
            ctrl.state.height = h_px as f32 / scale;
            ctrl.d2d.resize(w_px, h_px, ctrl.state.dpi);
            let layout = ctrl.state.compute_layout();
            let mode = ctrl.state.config.view_mode;
            let p_ch = layout
                .primary_pane
                .content_height(mode, ctrl.state.pane(PaneId::Primary).filtered.len());
            ctrl.state
                .pane_mut(PaneId::Primary)
                .clamp_scroll_for(p_ch, layout.primary_pane.viewport.h);
            ctrl.state.pane_mut(PaneId::Primary).clamp_scroll_x(
                layout.primary_pane.total_columns_w,
                layout.primary_pane.viewport.w,
            );
            if let Some(sec) = &layout.secondary_pane {
                let s_ch =
                    sec.content_height(mode, ctrl.state.pane(PaneId::Secondary).filtered.len());
                ctrl.state
                    .pane_mut(PaneId::Secondary)
                    .clamp_scroll_for(s_ch, sec.viewport.h);
                ctrl.state
                    .pane_mut(PaneId::Secondary)
                    .clamp_scroll_x(sec.total_columns_w, sec.viewport.w);
            }
            invalidate(hwnd);
            LRESULT(0)
        }

        WM_SETCURSOR => {
            if (lparam.0 as u32 & 0xFFFF) == HTCLIENT {
                let layout = ctrl.state.compute_layout();
                let (mx, my) = ctrl.state.hover_pos;
                let want_size_we = matches!(
                    ctrl.state.drag_mode,
                    DragMode::SidebarSplit
                        | DragMode::DualSplit
                        | DragMode::PreviewSplit
                        | DragMode::ColumnResize { .. }
                ) || ctrl.state.hover_col_divider.is_some()
                    || (layout.sidebar_splitter.w > 0.0
                        && layout.sidebar_splitter.contains(mx, my))
                    || (layout.dual_splitter.w > 0.0 && layout.dual_splitter.contains(mx, my))
                    || (layout.preview_splitter.w > 0.0
                        && layout.preview_splitter.contains(mx, my));
                let cursor_id = if want_size_we { IDC_SIZEWE } else { IDC_ARROW };
                if let Ok(cur) = LoadCursorW(None, cursor_id) {
                    SetCursor(cur);
                    return LRESULT(1);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }

        WM_DPICHANGED => {
            let new_dpi = (wparam.0 as u32 & 0xFFFF).max(96) as f32;
            ctrl.state.dpi = new_dpi;
            if lparam.0 != 0 {
                let suggested = *(lparam.0 as *const RECT);
                let clamped = if let Some(work) = crate::snap::monitor_work_area(hwnd) {
                    let insets = crate::snap::measure_frame_insets(hwnd);
                    crate::snap::clamp_rect_to_work_area(suggested, work, insets)
                } else {
                    suggested
                };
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
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let w_px = (rc.right - rc.left).max(1) as u32;
            let h_px = (rc.bottom - rc.top).max(1) as u32;
            let scale = new_dpi / 96.0;
            ctrl.state.width = w_px as f32 / scale;
            ctrl.state.height = h_px as f32 / scale;
            ctrl.d2d.resize(w_px, h_px, new_dpi);
            invalidate(hwnd);
            LRESULT(0)
        }

        WM_DROPFILES => {
            let hdrop = HDROP(wparam.0 as *mut _);
            handle_external_drop(ctrl, hwnd, hdrop);
            invalidate(hwnd);
            LRESULT(0)
        }

        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            if rc.right > rc.left && rc.bottom > rc.top {
                let w_px = (rc.right - rc.left) as u32;
                let h_px = (rc.bottom - rc.top) as u32;
                if ctrl
                    .d2d
                    .ensure_target(hwnd, w_px, h_px, ctrl.state.dpi)
                    .is_ok()
                {
                    let layout = ctrl.state.compute_layout();
                    render::paint(&mut ctrl.d2d, &mut ctrl.state, &layout);
                }
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }

        WM_TIMER => {
            if wparam.0 == TIMER_HUD {
                ctrl.state.ram_mb = snappy_shell::current_process_ram_mb();
                let expired = ctrl.state.expire_toast();
                if ctrl.state.config.show_perf_hud || expired {
                    invalidate(hwnd);
                }
            }
            LRESULT(0)
        }

        WM_APP_FS_DONE => {
            if ctrl.state.drain_fs_results() {
                invalidate(hwnd);
            }
            LRESULT(0)
        }

        WM_APP_PREVIEW_DONE => {
            if ctrl.state.drain_preview_results() {
                invalidate(hwnd);
            }
            LRESULT(0)
        }

        WM_APP_THUMB_DONE => {
            if ctrl.state.drain_thumb_results() {
                invalidate(hwnd);
            }
            LRESULT(0)
        }

        WM_APP_UPDATE_EVENT => {
            let (updated, should_exit) = ctrl.state.drain_update_events();
            if should_exit {
                let _ = DestroyWindow(hwnd);
            } else if updated {
                invalidate(hwnd);
            }
            LRESULT(0)
        }

        WM_APP_SEARCH_DONE => {
            if ctrl.state.drain_search_results() {
                invalidate(hwnd);
            }
            LRESULT(0)
        }

        WM_APP_SIZES_DONE => {
            if ctrl.state.drain_size_results() {
                invalidate(hwnd);
            }
            LRESULT(0)
        }

        WM_APP_TOOL_DONE => {
            if ctrl.state.drain_tool_events() {
                invalidate(hwnd);
            }
            LRESULT(0)
        }

        WM_APP_TRANSFER_EVENT => {
            if ctrl.state.drain_transfer_events() {
                invalidate(hwnd);
            }
            LRESULT(0)
        }

        WM_APP_GIT_DONE => {
            if ctrl.state.drain_git_events() {
                invalidate(hwnd);
            }
            LRESULT(0)
        }

        WM_APP_ARCHIVE_DONE => {
            if ctrl.state.drain_archive_events() {
                invalidate(hwnd);
            }
            LRESULT(0)
        }

        WM_COPYDATA => {
            if let Some(maybe_path) = snappy_shell::decode_copydata_path(lparam.0) {
                if let Some(p) = maybe_path {
                    ctrl.state.new_tab(Some(p));
                }
                invalidate(hwnd);
                return LRESULT(1);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }

        WM_APP_WATCH_PRIMARY => {
            if let Some(w) = &ctrl.state.primary_watcher {
                if w.drain_changed().is_some() {
                    ctrl.state.trigger_load_pane(PaneId::Primary);
                }
            }
            LRESULT(0)
        }

        WM_APP_WATCH_SECONDARY => {
            if let Some(w) = &ctrl.state.secondary_watcher {
                if w.drain_changed().is_some() && ctrl.state.config.dual_pane {
                    ctrl.state.trigger_load_pane(PaneId::Secondary);
                }
            }
            LRESULT(0)
        }

        WM_MOUSEMOVE => {
            let scale = ctrl.state.dpi / 96.0;
            let x = loword_i16(lparam.0) / scale;
            let y = hiword_i16(lparam.0) / scale;
            handle_mouse_move(ctrl, x, y);
            invalidate(hwnd);
            LRESULT(0)
        }

        WM_LBUTTONDOWN => {
            let scale = ctrl.state.dpi / 96.0;
            let x = loword_i16(lparam.0) / scale;
            let y = hiword_i16(lparam.0) / scale;
            handle_left_down(ctrl, hwnd, x, y);
            invalidate(hwnd);
            LRESULT(0)
        }

        WM_LBUTTONDBLCLK => {
            let scale = ctrl.state.dpi / 96.0;
            let x = loword_i16(lparam.0) / scale;
            let y = hiword_i16(lparam.0) / scale;
            handle_left_double_click(ctrl, x, y);
            invalidate(hwnd);
            LRESULT(0)
        }

        WM_LBUTTONUP => {
            let prev = std::mem::replace(&mut ctrl.state.drag_mode, DragMode::None);
            let target = ctrl.state.drop_target.take();
            if prev != DragMode::None {
                let _ = ReleaseCapture();
                match prev {
                    DragMode::ColumnHeaderPending { pane, col_idx, .. } => {
                        if let Some(col_cfg) = ctrl.state.config.columns.get(col_idx) {
                            let clicked = col_cfg.kind;
                            let tab = ctrl.state.pane_mut(pane);
                            if tab.sort_col == clicked {
                                tab.sort_dir = tab.sort_dir.toggle();
                            } else {
                                tab.sort_col = clicked;
                                tab.sort_dir = snappy_core::SortDirection::Ascending;
                            }
                            tab.apply_sort_and_filter();
                        }
                    }
                    DragMode::ColumnReorder {
                        col_idx, drop_slot, ..
                    } => {
                        ctrl.state.reorder_column(col_idx, drop_slot);
                    }
                    DragMode::FileDrag { paths, .. } => {
                        if let Some(drop_t) = target {
                            let dest_dir = drop_t.dest_path().to_path_buf();
                            let dest_label = drop_t.label().to_string();
                            // If dragging entries out of an open virtual archive, extract them asynchronously.
                            let archive_items: Vec<(PathBuf, String)> = paths
                                .iter()
                                .filter_map(|p| snappy_archive::parse_virtual_path(p))
                                .collect();
                            if !archive_items.is_empty()
                                && snappy_archive::parse_virtual_path(&dest_dir).is_none()
                            {
                                let hwnd_raw = hwnd.0 as isize;
                                ctrl.state.show_toast(format!(
                                    "Extracting {} item(s) → {dest_label}",
                                    archive_items.len()
                                ));
                                ctrl.state.archive_worker.submit(snappy_archive::ArchiveJob::ExtractMany {
                                    items: archive_items,
                                    dest_dir,
                                    notify: Box::new(move || {
                                        if hwnd_raw != 0 {
                                            unsafe {
                                                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                                                    HWND(hwnd_raw as *mut _),
                                                    WM_APP_ARCHIVE_DONE,
                                                    WPARAM(0),
                                                    LPARAM(0),
                                                );
                                            }
                                        }
                                    }),
                                });
                            } else {
                                let valid_sources: Vec<PathBuf> = paths
                                    .into_iter()
                                    .filter(|p| {
                                        p != &dest_dir
                                            && p.parent() != Some(dest_dir.as_path())
                                            && !dest_dir.starts_with(p)
                                    })
                                    .collect();
                                if !valid_sources.is_empty() {
                                    let is_copy = key_down(VK_CONTROL.0);
                                    let kind = if is_copy {
                                        snappy_transfer::TransferKind::Copy
                                    } else {
                                        snappy_transfer::TransferKind::Move
                                    };
                                    ctrl.state.enqueue_transfer(valid_sources, dest_dir, kind);
                                    ctrl.state.show_toast(format!(
                                        "Queued {} → {}",
                                        if is_copy { "copy" } else { "move" },
                                        dest_label
                                    ));
                                }
                            }
                        }
                    }
                    DragMode::MarqueeSelect { .. } => {
                        ctrl.state.request_preview_for_focused();
                    }
                    DragMode::SidebarSplit
                    | DragMode::DualSplit
                    | DragMode::PreviewSplit
                    | DragMode::ColumnResize { .. } => {
                        ctrl.state.config.save();
                    }
                    DragMode::Scrollbar(_)
                    | DragMode::PreviewScrollbar
                    | DragMode::PreviewPan { .. }
                    | DragMode::FileDragPending { .. }
                    | DragMode::None => {}
                }
                invalidate(hwnd);
            }
            LRESULT(0)
        }

        WM_RBUTTONDOWN => {
            let scale = ctrl.state.dpi / 96.0;
            let x = loword_i16(lparam.0) / scale;
            let y = hiword_i16(lparam.0) / scale;
            handle_right_down(ctrl, x, y);
            invalidate(hwnd);
            LRESULT(0)
        }

        WM_MBUTTONDOWN => {
            let scale = ctrl.state.dpi / 96.0;
            let x = loword_i16(lparam.0) / scale;
            let y = hiword_i16(lparam.0) / scale;
            let layout = ctrl.state.compute_layout();
            if let Some(t) = layout.tabs.iter().find(|t| t.rect.contains(x, y)) {
                ctrl.state.close_tab(t.index);
                invalidate(hwnd);
            } else if let Some(i) = layout.place_rects.iter().position(|r| r.contains(x, y)) {
                if let Some(p) = ctrl.state.places.get(i).map(|q| q.path.clone()) {
                    ctrl.state.new_tab(Some(p));
                    invalidate(hwnd);
                }
            } else if let Some(i) = layout.pinned_rects.iter().position(|r| r.contains(x, y)) {
                if let Some(p) = ctrl.state.config.pinned_paths.get(i).cloned() {
                    ctrl.state.new_tab(Some(p));
                    invalidate(hwnd);
                }
            } else if let Some(i) = layout.drive_rects.iter().position(|r| r.contains(x, y)) {
                if let Some(p) = ctrl.state.drives.get(i).map(|d| d.root.clone()) {
                    ctrl.state.new_tab(Some(p));
                    invalidate(hwnd);
                }
            } else {
                let crumbs = split_breadcrumbs(&ctrl.state.active().path);
                if let Some(c) = layout.crumbs.iter().find(|c| c.rect.contains(x, y)) {
                    if let Some((_, p)) = crumbs.get(c.index) {
                        ctrl.state.new_tab(Some(p.clone()));
                        invalidate(hwnd);
                    }
                } else {
                    let (pid, pl) = pane_at_point(&layout, x, y);
                    let tab = ctrl.state.pane(pid);
                    if let Some(row) = pl.item_hit_test(
                        ctrl.state.config.view_mode,
                        x,
                        y,
                        tab.scroll_y,
                        tab.filtered.len(),
                    ) {
                        if let Some(&idx) = tab.filtered.get(row) {
                            if let Some(e) = tab.entries.get(idx) {
                                if e.is_dir {
                                    let p = e.path.clone();
                                    ctrl.state.new_tab(Some(p));
                                    invalidate(hwnd);
                                } else if snappy_archive::is_supported_archive_file(&e.path) {
                                    ctrl.state.new_tab(Some(snappy_archive::make_virtual_path(
                                        &e.path, "",
                                    )));
                                    invalidate(hwnd);
                                }
                            }
                        }
                    }
                }
            }
            LRESULT(0)
        }

        WM_XBUTTONDOWN => {
            let btn = (wparam.0 >> 16) & 0xFFFF;
            if btn == 1 {
                ctrl.state.go_back();
            } else if btn == 2 {
                ctrl.state.go_forward();
            }
            invalidate(hwnd);
            LRESULT(1)
        }

        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as u16 as i16) as f32 / 120.0;
            if !matches!(ctrl.state.tool_modal, ToolModal::None) {
                crate::tool_modal::handle_modal_wheel(&mut ctrl.state, delta);
                invalidate(hwnd);
                return LRESULT(0);
            }
            let layout = ctrl.state.compute_layout();
            let (mx, my) = ctrl.state.hover_pos;
            if layout.preview_panel.w > 0.0 && layout.preview_panel.contains(mx, my) {
                if key_down(VK_CONTROL.0) {
                    ctrl.state.adjust_preview_zoom(delta * 0.2);
                } else if key_down(VK_SHIFT.0) && ctrl.state.preview_zoom > 1.01 {
                    ctrl.state.preview_pan_x += delta * 64.0;
                } else {
                    let is_pdf = ctrl.state.preview_data.as_ref().is_some_and(|p| {
                        matches!(
                            p.content,
                            snappy_preview::PreviewContent::PdfDocument { .. }
                        )
                    });
                    if is_pdf {
                        let canvas_h = (layout.preview_body.h - layout.pdf_pager_bar.h).max(40.0);
                        let max_scroll = (ctrl.state.preview_pdf_total_h - canvas_h).max(0.0);
                        ctrl.state.preview_scroll_y =
                            (ctrl.state.preview_scroll_y - delta * 96.0).clamp(0.0, max_scroll);
                    } else {
                        ctrl.state.preview_scroll_y =
                            (ctrl.state.preview_scroll_y - delta * 64.0).max(0.0);
                    }
                }
            } else {
                let (pane_id, pane_layout) = pane_at_point(&layout, mx, my);
                let mode = ctrl.state.config.view_mode;
                let count = ctrl.state.pane(pane_id).filtered.len();
                let ch = pane_layout.content_height(mode, count);
                let tab = ctrl.state.pane_mut(pane_id);
                if key_down(VK_SHIFT.0) && mode == ViewMode::Details {
                    tab.scroll_x -= delta * 64.0;
                    tab.clamp_scroll_x(pane_layout.total_columns_w, pane_layout.viewport.w);
                } else {
                    tab.scroll_y -= delta * ROW_H * 3.0;
                    tab.clamp_scroll_for(ch, pane_layout.viewport.h);
                }
            }
            invalidate(hwnd);
            LRESULT(0)
        }

        WM_MOUSEHWHEEL => {
            let delta = ((wparam.0 >> 16) as u16 as i16) as f32 / 120.0;
            let layout = ctrl.state.compute_layout();
            let (mx, my) = ctrl.state.hover_pos;
            if ctrl.state.config.view_mode == ViewMode::Details {
                let (pane_id, pane_layout) = pane_at_point(&layout, mx, my);
                let tab = ctrl.state.pane_mut(pane_id);
                tab.scroll_x += delta * 64.0;
                tab.clamp_scroll_x(pane_layout.total_columns_w, pane_layout.viewport.w);
                invalidate(hwnd);
            }
            LRESULT(0)
        }

        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wparam.0 as u16;
            if handle_key_down(ctrl, hwnd, vk) {
                invalidate(hwnd);
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }

        WM_CHAR => {
            let ch = char::from_u32(wparam.0 as u32);
            if let Some(c) = ch {
                if handle_char(ctrl, c) {
                    invalidate(hwnd);
                    return LRESULT(0);
                }
            }
            LRESULT(0)
        }

        WM_DESTROY => {
            let mut wp = WINDOWPLACEMENT {
                length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            if GetWindowPlacement(hwnd, &mut wp).is_ok() {
                let is_max = wp.showCmd
                    == windows::Win32::UI::WindowsAndMessaging::SW_SHOWMAXIMIZED.0 as u32;
                let is_min = wp.showCmd
                    == windows::Win32::UI::WindowsAndMessaging::SW_SHOWMINIMIZED.0 as u32;
                let mut cur_rc = wp.rcNormalPosition;
                if !is_max && !is_min {
                    let mut live_rc = RECT::default();
                    if GetWindowRect(hwnd, &mut live_rc).is_ok() {
                        cur_rc = live_rc;
                    }
                }
                ctrl.state.config.window_x = Some(cur_rc.left);
                ctrl.state.config.window_y = Some(cur_rc.top);
                ctrl.state.config.window_width = (cur_rc.right - cur_rc.left).max(520);
                ctrl.state.config.window_height = (cur_rc.bottom - cur_rc.top).max(360);
                ctrl.state.config.window_maximized = is_max;
            }
            ctrl.state.save_session();
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            PostQuitMessage(0);
            LRESULT(0)
        }

        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn handle_external_drop(ctrl: &mut WindowController, hwnd: HWND, hdrop: HDROP) {
    let mut pt = POINT::default();
    let mut paths = Vec::new();
    unsafe {
        let _ = DragQueryPoint(hdrop, &mut pt);
        let count = DragQueryFileW(hdrop, u32::MAX, None);
        for i in 0..count {
            let len = DragQueryFileW(hdrop, i, None);
            if len > 0 {
                let mut buf = vec![0u16; (len + 1) as usize];
                let written = DragQueryFileW(hdrop, i, Some(&mut buf));
                if written > 0 {
                    paths.push(PathBuf::from(OsString::from_wide(&buf[..written as usize])));
                }
            }
        }
        DragFinish(hdrop);
    }

    if paths.is_empty() {
        return;
    }

    let scale = ctrl.state.dpi / 96.0;
    let x = pt.x as f32 / scale;
    let y = pt.y as f32 / scale;
    let layout = ctrl.state.compute_layout();
    let (dest_dir, label) = if let Some(target) = ctrl.state.resolve_drop_target(&layout, x, y) {
        (target.dest_path().to_path_buf(), target.label().to_string())
    } else {
        (
            ctrl.state.active().path.clone(),
            ctrl.state.active().title.clone(),
        )
    };

    let valid: Vec<PathBuf> = paths
        .into_iter()
        .filter(|p| {
            p != &dest_dir && p.parent() != Some(dest_dir.as_path()) && !dest_dir.starts_with(p)
        })
        .collect();
    if valid.is_empty() {
        return;
    }

    let is_move = key_down(VK_SHIFT.0);
    let kind = if is_move {
        snappy_transfer::TransferKind::Move
    } else {
        snappy_transfer::TransferKind::Copy
    };
    let _ = hwnd;
    ctrl.state.enqueue_transfer(valid, dest_dir, kind);
    ctrl.state.show_toast(format!(
        "Queued {} → {}",
        if is_move { "move" } else { "copy" },
        label
    ));
}

fn invalidate(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(hwnd, None, false);
    }
}

fn pane_at_point(layout: &crate::layout::UiLayout, x: f32, y: f32) -> (PaneId, &PaneLayout) {
    if let Some(sec) = &layout.secondary_pane {
        if sec.area.contains(x, y) {
            return (PaneId::Secondary, sec);
        }
    }
    (PaneId::Primary, &layout.primary_pane)
}

fn pane_layout_for(layout: &crate::layout::UiLayout, id: PaneId) -> &PaneLayout {
    match id {
        PaneId::Secondary => layout
            .secondary_pane
            .as_ref()
            .unwrap_or(&layout.primary_pane),
        PaneId::Primary => &layout.primary_pane,
    }
}

fn handle_mouse_move(ctrl: &mut WindowController, x: f32, y: f32) {
    ctrl.state.hover_pos = (x, y);
    let layout = ctrl.state.compute_layout();

    if !matches!(ctrl.state.tool_modal, ToolModal::None) {
        crate::tool_modal::handle_modal_mouse_move(&mut ctrl.state, &layout, x, y);
        return;
    }

    if ctrl.state.cmd_palette.open {
        let pl = &layout.palette;
        let scroll_start = if ctrl.state.cmd_palette.selected >= pl.max_visible {
            ctrl.state.cmd_palette.selected + 1 - pl.max_visible
        } else {
            0
        };
        if pl.list.contains(x, y) {
            let slot = ((y - pl.list.y) / pl.row_h).floor() as usize;
            let idx = scroll_start + slot;
            if idx < ctrl.state.cmd_palette.filtered.len() {
                ctrl.state.cmd_palette.hover = Some(idx);
            } else {
                ctrl.state.cmd_palette.hover = None;
            }
        } else {
            ctrl.state.cmd_palette.hover = None;
        }
        return;
    }

    match ctrl.state.drag_mode.clone() {
        DragMode::SidebarSplit => {
            ctrl.state.config.sidebar_width = x.clamp(160.0, 320.0);
            return;
        }
        DragMode::DualSplit => {
            let rel = (x - layout.panes_region.x) / layout.panes_region.w.max(1.0);
            ctrl.state.config.dual_split_ratio = rel.clamp(0.25, 0.75);
            return;
        }
        DragMode::PreviewSplit => {
            let min_list = if ctrl.state.config.dual_pane {
                260.0
            } else {
                150.0
            };
            let max_prev = (ctrl.state.width - layout.sidebar.w - min_list).max(220.0);
            ctrl.state.config.preview_width = (ctrl.state.width - x).clamp(220.0, max_prev);
            return;
        }
        DragMode::PreviewScrollbar => {
            let canvas_h = (layout.preview_body.h - layout.pdf_pager_bar.h).max(40.0);
            let max_scroll = (ctrl.state.preview_pdf_total_h - canvas_h).max(0.0);
            let pct = ((y - layout.preview_body.y) / canvas_h).clamp(0.0, 1.0);
            ctrl.state.preview_scroll_y = pct * max_scroll;
            return;
        }
        DragMode::PreviewPan { last_x, last_y } => {
            ctrl.state.preview_pan_x += x - last_x;
            let is_pdf = ctrl.state.preview_data.as_ref().is_some_and(|p| {
                matches!(
                    p.content,
                    snappy_preview::PreviewContent::PdfDocument { .. }
                )
            });
            if is_pdf {
                let canvas_h = (layout.preview_body.h - layout.pdf_pager_bar.h).max(40.0);
                let max_scroll = (ctrl.state.preview_pdf_total_h - canvas_h).max(0.0);
                ctrl.state.preview_scroll_y =
                    (ctrl.state.preview_scroll_y - (y - last_y)).clamp(0.0, max_scroll);
            } else {
                ctrl.state.preview_pan_y += y - last_y;
            }
            ctrl.state.drag_mode = DragMode::PreviewPan {
                last_x: x,
                last_y: y,
            };
            return;
        }
        DragMode::Scrollbar(pane_id) => {
            let pl = pane_layout_for(&layout, pane_id);
            let mode = ctrl.state.config.view_mode;
            let content_h = pl.content_height(mode, ctrl.state.pane(pane_id).filtered.len());
            let max_scroll = (content_h - pl.viewport.h).max(0.0);
            let pct = ((y - pl.scrollbar_track.y) / pl.scrollbar_track.h.max(1.0)).clamp(0.0, 1.0);
            ctrl.state.pane_mut(pane_id).scroll_y = pct * max_scroll;
            return;
        }
        DragMode::ColumnResize {
            col_idx,
            start_x,
            start_width,
        } => {
            if let Some(col) = ctrl.state.config.columns.get_mut(col_idx) {
                col.width = (start_width + (x - start_x)).clamp(MIN_COL_W, MAX_COL_W);
            }
            let updated = ctrl.state.compute_layout();
            ctrl.state.pane_mut(PaneId::Primary).clamp_scroll_x(
                updated.primary_pane.total_columns_w,
                updated.primary_pane.viewport.w,
            );
            if let Some(sec) = &updated.secondary_pane {
                ctrl.state
                    .pane_mut(PaneId::Secondary)
                    .clamp_scroll_x(sec.total_columns_w, sec.viewport.w);
            }
            return;
        }
        DragMode::ColumnHeaderPending {
            pane,
            col_idx,
            start_x,
            grab_offset_x,
        } => {
            if (x - start_x).abs() > 5.0 {
                let pl = pane_layout_for(&layout, pane);
                let drop_slot = compute_drop_slot(&pl.columns, x);
                ctrl.state.drag_mode = DragMode::ColumnReorder {
                    pane,
                    col_idx,
                    current_x: x,
                    grab_offset_x,
                    drop_slot,
                };
            }
            return;
        }
        DragMode::ColumnReorder {
            pane,
            col_idx,
            grab_offset_x,
            ..
        } => {
            let pl = pane_layout_for(&layout, pane);
            let drop_slot = compute_drop_slot(&pl.columns, x);
            ctrl.state.drag_mode = DragMode::ColumnReorder {
                pane,
                col_idx,
                current_x: x,
                grab_offset_x,
                drop_slot,
            };
            return;
        }
        DragMode::FileDragPending {
            pane,
            start_x,
            start_y,
            paths,
        } => {
            let dist = ((x - start_x).powi(2) + (y - start_y).powi(2)).sqrt();
            if dist > 6.0 {
                ctrl.state.drop_target = ctrl.state.resolve_drop_target(&layout, x, y);
                ctrl.state.drag_mode = DragMode::FileDrag {
                    source_pane: pane,
                    paths,
                    current_x: x,
                    current_y: y,
                };
            }
            return;
        }
        DragMode::FileDrag {
            source_pane, paths, ..
        } => {
            ctrl.state.drop_target = ctrl.state.resolve_drop_target(&layout, x, y);
            ctrl.state.drag_mode = DragMode::FileDrag {
                source_pane,
                paths,
                current_x: x,
                current_y: y,
            };
            return;
        }
        DragMode::MarqueeSelect {
            pane,
            start_x,
            start_y,
            additive,
            ..
        } => {
            ctrl.state.drag_mode = DragMode::MarqueeSelect {
                pane,
                start_x,
                start_y,
                current_x: x,
                current_y: y,
                additive,
            };
            let pl = pane_layout_for(&layout, pane);
            let mode = ctrl.state.config.view_mode;
            let rx0 = start_x.min(x);
            let ry0 = start_y.min(y);
            let rx1 = start_x.max(x);
            let ry1 = start_y.max(y);
            let tab = ctrl.state.pane_mut(pane);
            if !additive {
                tab.selected.clear();
            }
            match mode {
                ViewMode::Details | ViewMode::Columns => {
                    let count = tab.filtered.len();
                    for row in 0..count {
                        let y0 = pl.viewport.y + row as f32 * ROW_H - tab.scroll_y;
                        let y1 = y0 + ROW_H;
                        if y1 >= ry0 && y0 <= ry1 {
                            if let Some(&idx) = tab.filtered.get(row) {
                                tab.selected.insert(idx);
                                tab.focused_row = Some(row);
                            }
                        }
                    }
                }
                ViewMode::Grid => {
                    let count = tab.filtered.len();
                    for item in 0..count {
                        let cr = pl.grid_cell_rect(item, tab.scroll_y);
                        if cr.right() >= rx0 && cr.x <= rx1 && cr.bottom() >= ry0 && cr.y <= ry1 {
                            if let Some(&idx) = tab.filtered.get(item) {
                                tab.selected.insert(idx);
                                tab.focused_row = Some(item);
                            }
                        }
                    }
                }
            }
            return;
        }
        DragMode::None => {}
    }

    if let Some(menu) = &mut ctrl.state.context_menu {
        menu.hovered = None;
        for i in 0..menu.items.len() {
            if menu.item_rect(i).contains(x, y) {
                menu.hovered = Some(i);
                break;
            }
        }
        return;
    }

    ctrl.state.hover_tab = layout
        .tabs
        .iter()
        .find(|t| t.rect.contains(x, y))
        .map(|t| t.index);
    ctrl.state.hover_place = layout.place_rects.iter().position(|r| r.contains(x, y));
    ctrl.state.hover_pinned = layout.pinned_rects.iter().position(|r| r.contains(x, y));
    ctrl.state.hover_drive = layout.drive_rects.iter().position(|r| r.contains(x, y));

    ctrl.state.hover_col_divider = None;
    ctrl.state.hover_col_header = None;
    ctrl.state.hover_row = None;

    let mode = ctrl.state.config.view_mode;
    let check_panes: [(PaneId, Option<&PaneLayout>); 2] = [
        (PaneId::Primary, Some(&layout.primary_pane)),
        (PaneId::Secondary, layout.secondary_pane.as_ref()),
    ];

    for (pid, maybe_pl) in check_panes {
        let Some(pl) = maybe_pl else { continue };
        if pl.header.h > 0.0 && pl.header.contains(x, y) && x <= pl.viewport.right() {
            if let Some(c) = pl.columns.iter().find(|c| c.resize_handle.contains(x, y)) {
                ctrl.state.hover_col_divider = Some((pid, c.index));
            }
            if let Some(c) = pl.columns.iter().find(|c| c.rect.contains(x, y)) {
                ctrl.state.hover_col_header = Some((pid, c.index));
            }
        } else if pl.viewport.contains(x, y) {
            let tab = ctrl.state.pane(pid);
            if let Some(hit) = pl.item_hit_test(mode, x, y, tab.scroll_y, tab.filtered.len()) {
                ctrl.state.hover_row = Some((pid, hit));
            }
        }
    }
}

fn handle_left_down(ctrl: &mut WindowController, hwnd: HWND, x: f32, y: f32) {
    let layout = ctrl.state.compute_layout();

    if !matches!(ctrl.state.tool_modal, ToolModal::None) {
        crate::tool_modal::handle_modal_click(&mut ctrl.state, &mut ctrl.d2d, hwnd, &layout, x, y);
        return;
    }

    // Clickable [Undo] pill on toast banner
    if ctrl.state.toast_undoable {
        if let Some((msg, _)) = &ctrl.state.toast {
            let (_, undo_btn) = render::toast_rect_for(&ctrl.state, &layout, msg);
            if let Some(ub) = undo_btn {
                if ub.contains(x, y) {
                    ctrl.state.toast = None;
                    ctrl.state.toast_undoable = false;
                    ctrl.state.perform_undo();
                    return;
                }
            }
        }
    }

    if crate::transfer_ui::handle_transfer_click(&mut ctrl.state, &layout, x, y) {
        return;
    }

    if ctrl.state.cmd_palette.open {
        let pl = &layout.palette;
        let visible_count = ctrl
            .state
            .cmd_palette
            .filtered
            .len()
            .min(pl.max_visible)
            .max(1);
        let modal = crate::layout::RectF::new(
            pl.modal.x,
            pl.modal.y,
            pl.modal.w,
            56.0 + visible_count as f32 * pl.row_h + 10.0,
        );
        if pl.list.contains(x, y) {
            let scroll_start = if ctrl.state.cmd_palette.selected >= pl.max_visible {
                ctrl.state.cmd_palette.selected + 1 - pl.max_visible
            } else {
                0
            };
            let slot = ((y - pl.list.y) / pl.row_h).floor() as usize;
            let idx = scroll_start + slot;
            if idx < ctrl.state.cmd_palette.filtered.len() {
                ctrl.state.cmd_palette.selected = idx;
                if let Some(action) = ctrl.state.cmd_palette.selected_action() {
                    ctrl.state.cmd_palette.close();
                    execute_palette_action(ctrl, hwnd, action);
                }
            }
            return;
        }
        if !modal.contains(x, y) {
            ctrl.state.cmd_palette.close();
        }
        return;
    }

    if let Some(menu) = ctrl.state.context_menu.take() {
        for i in 0..menu.items.len() {
            if menu.item_rect(i).contains(x, y) {
                execute_context_action(ctrl, hwnd, menu.items[i].action);
                return;
            }
        }
        return;
    }

    if matches!(
        ctrl.state.input_mode,
        InputMode::Rename(_)
            | InputMode::NewFolder
            | InputMode::NewFile
            | InputMode::RecursiveSearch
    ) {
        ctrl.state.input_mode = InputMode::None;
        ctrl.state.input_buf.clear();
        return;
    }

    if layout.sidebar_splitter.w > 0.0 && layout.sidebar_splitter.contains(x, y) {
        ctrl.state.drag_mode = DragMode::SidebarSplit;
        unsafe { SetCapture(hwnd) };
        return;
    }
    if layout.dual_splitter.w > 0.0 && layout.dual_splitter.contains(x, y) {
        ctrl.state.drag_mode = DragMode::DualSplit;
        unsafe { SetCapture(hwnd) };
        return;
    }
    if layout.preview_splitter.w > 0.0 && layout.preview_splitter.contains(x, y) {
        ctrl.state.drag_mode = DragMode::PreviewSplit;
        unsafe { SetCapture(hwnd) };
        return;
    }

    // Preview Panel controls (Copy, Find, Rotate, Fit, PDF scroll/pager + Zoom + Pan drag)
    if layout.preview_panel.w > 0.0 && layout.preview_panel.contains(x, y) {
        let copyable_text = ctrl
            .state
            .preview_data
            .as_ref()
            .and_then(|p| p.content.plain_text_for_copy());
        if let Some(txt) = copyable_text {
            if layout.preview_copy_btn.contains(x, y) {
                match snappy_shell::copy_text_to_clipboard(hwnd, &txt) {
                    Ok(()) => ctrl.state.show_toast("Copied preview text to clipboard"),
                    Err(e) => ctrl.state.show_toast(e),
                }
                return;
            }
            if layout.preview_find_btn.contains(x, y) {
                ctrl.state.preview_find_open = !ctrl.state.preview_find_open;
                if ctrl.state.preview_find_open {
                    ctrl.state.preview_find_edit.select_all();
                }
                return;
            }
            if ctrl.state.preview_find_open && layout.preview_find_bar.contains(x, y) {
                return;
            }
        }
        let is_zoomable = ctrl.state.preview_data.as_ref().is_some_and(|p| {
            matches!(
                p.content,
                snappy_preview::PreviewContent::PdfDocument { .. }
                    | snappy_preview::PreviewContent::Image { .. }
            )
        });
        if is_zoomable {
            if layout.pdf_rotate_btn.contains(x, y) {
                ctrl.state.rotate_preview_90();
                return;
            }
            if layout.pdf_fit_btn.contains(x, y) {
                ctrl.state.toggle_preview_fit();
                return;
            }
            if layout.pdf_zoom_out_btn.contains(x, y) {
                ctrl.state.adjust_preview_zoom(-0.25);
                return;
            }
            if layout.pdf_zoom_reset_btn.contains(x, y) {
                ctrl.state.reset_preview_zoom();
                return;
            }
            if layout.pdf_zoom_in_btn.contains(x, y) {
                ctrl.state.adjust_preview_zoom(0.25);
                return;
            }
            let is_multipage_pdf = ctrl.state.preview_data.as_ref().is_some_and(|p| {
                matches!(
                    p.content,
                    snappy_preview::PreviewContent::PdfDocument { ref page_dimensions, .. }
                        if page_dimensions.len() > 1
                )
            });
            let canvas_h = (layout.preview_body.h - layout.pdf_pager_bar.h).max(40.0);
            if is_multipage_pdf {
                if layout.pdf_prev_btn.contains(x, y) {
                    ctrl.state
                        .preview_step_pdf_page(-1, layout.preview_body.w, canvas_h);
                    return;
                }
                if layout.pdf_next_btn.contains(x, y) {
                    ctrl.state
                        .preview_step_pdf_page(1, layout.preview_body.w, canvas_h);
                    return;
                }
            }
            // Preview scrollbar dragging on right edge of PDF canvas
            if x >= layout.preview_body.right() - 14.0
                && y >= layout.preview_body.y
                && y <= layout.pdf_pager_bar.y
                && ctrl.state.preview_pdf_total_h > canvas_h
            {
                ctrl.state.drag_mode = DragMode::PreviewScrollbar;
                unsafe { SetCapture(hwnd) };
                handle_mouse_move(ctrl, x, y);
                return;
            }
            if layout.preview_body.contains(x, y)
                && !layout.pdf_pager_bar.contains(x, y)
                && ctrl.state.preview_zoom > 1.01
            {
                ctrl.state.drag_mode = DragMode::PreviewPan {
                    last_x: x,
                    last_y: y,
                };
                unsafe { SetCapture(hwnd) };
                return;
            }
        }
        return;
    }

    // Status bar clickable Update pill
    if ctrl.state.update_available.is_some() && layout.update_pill.contains(x, y) {
        ctrl.state.start_update_install();
        return;
    }

    // Tabs
    for t in &layout.tabs {
        if ctrl.state.tabs.len() > 1 && t.close_rect.contains(x, y) {
            ctrl.state.close_tab(t.index);
            return;
        }
        if t.rect.contains(x, y) {
            ctrl.state.active_tab = t.index;
            ctrl.state.active_pane = PaneId::Primary;
            if ctrl.state.tabs[t.index].entries.is_empty() && !ctrl.state.tabs[t.index].loading {
                ctrl.state.trigger_load_pane(PaneId::Primary);
            }
            ctrl.state.sync_watchers();
            ctrl.state.request_preview_for_focused();
            return;
        }
    }
    if layout.new_tab_btn.contains(x, y) {
        ctrl.state.new_tab(None);
        return;
    }

    // Toolbar buttons
    if layout.btn_sidebar_toggle.contains(x, y) {
        ctrl.state.toggle_sidebar();
        return;
    }
    if layout.btn_back.contains(x, y) {
        ctrl.state.go_back();
        return;
    }
    if layout.btn_forward.contains(x, y) {
        ctrl.state.go_forward();
        return;
    }
    if layout.btn_up.contains(x, y) {
        ctrl.state.go_up();
        return;
    }
    if layout.btn_refresh.contains(x, y) {
        ctrl.state.drives = snappy_fs::enumerate_drives();
        ctrl.state.trigger_load_visible();
        ctrl.state.force_refresh_preview();
        return;
    }
    if layout.btn_new_folder.contains(x, y) {
        ctrl.state.input_mode = InputMode::NewFolder;
        ctrl.state.input_edit.set_all("New folder");
        ctrl.state.input_buf = ctrl.state.input_edit.buf.clone();
        return;
    }
    if layout.btn_view_toggle.contains(x, y) {
        ctrl.state.toggle_view_mode();
        return;
    }
    if layout.btn_dual_toggle.contains(x, y) {
        ctrl.state.toggle_dual_pane();
        return;
    }
    if layout.btn_preview_toggle.contains(x, y) {
        ctrl.state.toggle_preview();
        return;
    }
    if layout.btn_settings.contains(x, y) {
        ctrl.state.tool_modal = ToolModal::Settings;
        return;
    }
    if layout.btn_theme_toggle.contains(x, y) {
        ctrl.state.toggle_theme();
        apply_win11_dwm(hwnd, ctrl.state.config.theme);
        return;
    }

    // Address bar / Breadcrumbs
    if layout.address_bar.contains(x, y) {
        if ctrl.state.input_mode != InputMode::AddressBar {
            let crumbs = split_breadcrumbs(&ctrl.state.active().path);
            for c in &layout.crumbs {
                if c.rect.contains(x, y) {
                    if let Some((_, target)) = crumbs.get(c.index) {
                        ctrl.state.navigate_to(target.clone(), true);
                        return;
                    }
                }
            }
            ctrl.state.input_mode = InputMode::AddressBar;
            let p_str = ctrl.state.active().path.display().to_string();
            ctrl.state.input_edit.set_all(p_str.clone());
            ctrl.state.input_buf = p_str;
        }
        return;
    }

    if layout.filter_box.contains(x, y) {
        ctrl.state.input_mode = InputMode::FilterBox;
        let f_str = ctrl.state.active().filter_text.clone();
        ctrl.state.input_edit.set_end(f_str.clone());
        ctrl.state.input_buf = f_str;
        return;
    }

    if matches!(
        ctrl.state.input_mode,
        InputMode::AddressBar | InputMode::FilterBox
    ) {
        ctrl.state.input_mode = InputMode::None;
    }

    // Sidebar places, pinned folders & drives
    for (i, r) in layout.place_rects.iter().enumerate() {
        if r.contains(x, y) {
            if let Some(p) = ctrl.state.places.get(i).map(|q| q.path.clone()) {
                ctrl.state.navigate_to(p, true);
            }
            return;
        }
    }
    for (i, r) in layout.pinned_rects.iter().enumerate() {
        if r.contains(x, y) {
            if let Some(p) = ctrl.state.config.pinned_paths.get(i).cloned() {
                ctrl.state.navigate_to(p, true);
            }
            return;
        }
    }
    for (i, r) in layout.drive_rects.iter().enumerate() {
        if r.contains(x, y) {
            if let Some(p) = ctrl.state.drives.get(i).map(|d| d.root.clone()) {
                ctrl.state.navigate_to(p, true);
            }
            return;
        }
    }

    let mode = ctrl.state.config.view_mode;
    let check_panes: [(PaneId, Option<&PaneLayout>); 2] = [
        (PaneId::Primary, Some(&layout.primary_pane)),
        (PaneId::Secondary, layout.secondary_pane.as_ref()),
    ];

    for (pid, maybe_pl) in check_panes {
        let Some(pl) = maybe_pl else { continue };
        if !pl.area.contains(x, y) {
            continue;
        }

        let switched = ctrl.state.active_pane != pid;
        ctrl.state.active_pane = pid;

        if pl.scrollbar_track.contains(x, y) {
            ctrl.state.drag_mode = DragMode::Scrollbar(pid);
            unsafe { SetCapture(hwnd) };
            handle_mouse_move(ctrl, x, y);
            return;
        }

        if pl.header.h > 0.0 && pl.header.contains(x, y) && x <= pl.viewport.right() {
            if let Some(col) = pl.columns.iter().find(|c| c.resize_handle.contains(x, y)) {
                ctrl.state.drag_mode = DragMode::ColumnResize {
                    col_idx: col.index,
                    start_x: x,
                    start_width: col.rect.w,
                };
                unsafe { SetCapture(hwnd) };
                return;
            }
            if let Some(col) = pl.columns.iter().find(|c| c.rect.contains(x, y)) {
                ctrl.state.drag_mode = DragMode::ColumnHeaderPending {
                    pane: pid,
                    col_idx: col.index,
                    start_x: x,
                    grab_offset_x: x - col.rect.x,
                };
                unsafe { SetCapture(hwnd) };
                return;
            }
            return;
        }

        if pl.viewport.contains(x, y) && mode == ViewMode::Columns {
            let (col1, col2, col3) = pl.miller_columns();
            if col1.contains(x, y) {
                let row = ((y - col1.y) / ROW_H).floor() as usize;
                if let Some(target) = ctrl
                    .state
                    .miller_parent_entries
                    .get(row)
                    .map(|e| (e.path.clone(), e.is_dir))
                {
                    if target.1 {
                        ctrl.state.navigate_to(target.0, true);
                    }
                }
                return;
            }
            if col3.contains(x, y) {
                let row = ((y - col3.y) / ROW_H).floor() as usize;
                if let Some(target) = ctrl
                    .state
                    .miller_child_entries
                    .get(row)
                    .map(|e| (e.path.clone(), e.is_dir))
                {
                    if target.1 {
                        ctrl.state.navigate_to(target.0, true);
                    } else if snappy_archive::is_supported_archive_file(&target.0) {
                        ctrl.state
                            .navigate_to(snappy_archive::make_virtual_path(&target.0, ""), true);
                    }
                }
                return;
            }
            if !col2.contains(x, y) {
                return;
            }
        }

        if pl.viewport.contains(x, y) {
            let ctrl_down = key_down(VK_CONTROL.0);
            let shift_down = key_down(VK_SHIFT.0);
            let hit = {
                let tab = ctrl.state.pane(pid);
                pl.item_hit_test(mode, x, y, tab.scroll_y, tab.filtered.len())
            };

            let tab = ctrl.state.pane_mut(pid);
            if let Some(r) = hit {
                let entry_idx = tab.filtered[r];

                if shift_down {
                    let anchor = tab.anchor_row.unwrap_or(r);
                    let (lo, hi) = if anchor <= r {
                        (anchor, r)
                    } else {
                        (r, anchor)
                    };
                    if !ctrl_down {
                        tab.selected.clear();
                    }
                    for rr in lo..=hi {
                        tab.selected.insert(tab.filtered[rr]);
                    }
                    tab.focused_row = Some(r);
                } else if ctrl_down {
                    if !tab.selected.remove(&entry_idx) {
                        tab.selected.insert(entry_idx);
                    }
                    tab.focused_row = Some(r);
                    tab.anchor_row = Some(r);
                } else {
                    if !tab.selected.contains(&entry_idx) {
                        tab.selected.clear();
                        tab.selected.insert(entry_idx);
                    }
                    tab.focused_row = Some(r);
                    tab.anchor_row = Some(r);
                }

                // Arm internal drag-and-drop if user moves mouse > 6px
                let drag_paths: Vec<PathBuf> = tab
                    .selected_entries()
                    .into_iter()
                    .map(|e| e.path.clone())
                    .collect();
                if !drag_paths.is_empty() && !ctrl_down && !shift_down {
                    ctrl.state.drag_mode = DragMode::FileDragPending {
                        pane: pid,
                        start_x: x,
                        start_y: y,
                        paths: drag_paths,
                    };
                    unsafe { SetCapture(hwnd) };
                }

                ctrl.state.refresh_miller_columns();
                ctrl.state.request_preview_for_focused();
            } else {
                if !ctrl_down && !shift_down {
                    tab.selected.clear();
                    tab.focused_row = None;
                }
                ctrl.state.drag_mode = DragMode::MarqueeSelect {
                    pane: pid,
                    start_x: x,
                    start_y: y,
                    current_x: x,
                    current_y: y,
                    additive: ctrl_down || shift_down,
                };
                unsafe { SetCapture(hwnd) };
            }
            return;
        }

        if switched {
            ctrl.state.request_preview_for_focused();
        }
        return;
    }
}

fn compute_drop_slot(cols: &[crate::layout::ColumnLayout], x: f32) -> usize {
    for (i, c) in cols.iter().enumerate() {
        let mid = c.rect.x + c.rect.w * 0.5;
        if x < mid {
            return i;
        }
    }
    cols.len()
}

fn handle_left_double_click(ctrl: &mut WindowController, x: f32, y: f32) {
    if ctrl.state.cmd_palette.open {
        return;
    }
    let layout = ctrl.state.compute_layout();
    if let Some(t) = layout.tabs.iter().find(|t| t.rect.contains(x, y)) {
        ctrl.state.open_tab_context_menu(t.index, x, y);
        return;
    }
    if let Some(i) = layout.pinned_rects.iter().position(|r| r.contains(x, y)) {
        ctrl.state.open_pinned_context_menu(i, x, y);
        return;
    }
    let mode = ctrl.state.config.view_mode;
    let check_panes: [(PaneId, Option<&PaneLayout>); 2] = [
        (PaneId::Primary, Some(&layout.primary_pane)),
        (PaneId::Secondary, layout.secondary_pane.as_ref()),
    ];

    for (pid, maybe_pl) in check_panes {
        let Some(pl) = maybe_pl else { continue };
        if pl.header.h > 0.0 && pl.header.contains(x, y) && x <= pl.viewport.right() {
            if let Some(col) = pl.columns.iter().find(|c| c.resize_handle.contains(x, y)) {
                ctrl.state.autofit_column(col.index, pid);
                let updated = ctrl.state.compute_layout();
                ctrl.state.pane_mut(PaneId::Primary).clamp_scroll_x(
                    updated.primary_pane.total_columns_w,
                    updated.primary_pane.viewport.w,
                );
                if let Some(sec) = &updated.secondary_pane {
                    ctrl.state
                        .pane_mut(PaneId::Secondary)
                        .clamp_scroll_x(sec.total_columns_w, sec.viewport.w);
                }
                return;
            }
        }
        if pl.viewport.contains(x, y) {
            ctrl.state.active_pane = pid;
            let tab = ctrl.state.pane(pid);
            if pl
                .item_hit_test(mode, x, y, tab.scroll_y, tab.filtered.len())
                .is_some()
            {
                open_focused_entry(ctrl);
            }
            return;
        }
    }
}

fn handle_right_down(ctrl: &mut WindowController, x: f32, y: f32) {
    if ctrl.state.cmd_palette.open {
        ctrl.state.cmd_palette.close();
        return;
    }
    let layout = ctrl.state.compute_layout();
    if let Some(t) = layout.tabs.iter().find(|t| t.rect.contains(x, y)) {
        ctrl.state.open_tab_context_menu(t.index, x, y);
        return;
    }
    if let Some(i) = layout.pinned_rects.iter().position(|r| r.contains(x, y)) {
        ctrl.state.open_pinned_context_menu(i, x, y);
        return;
    }
    let mode = ctrl.state.config.view_mode;
    let check_panes: [(PaneId, Option<&PaneLayout>); 2] = [
        (PaneId::Primary, Some(&layout.primary_pane)),
        (PaneId::Secondary, layout.secondary_pane.as_ref()),
    ];

    for (pid, maybe_pl) in check_panes {
        let Some(pl) = maybe_pl else { continue };
        if pl.viewport.contains(x, y) {
            ctrl.state.active_pane = pid;
            let hit = {
                let tab = ctrl.state.pane(pid);
                pl.item_hit_test(mode, x, y, tab.scroll_y, tab.filtered.len())
            };
            let tab = ctrl.state.pane_mut(pid);
            if let Some(r) = hit {
                let entry_idx = tab.filtered[r];
                if !tab.selected.contains(&entry_idx) {
                    tab.selected.clear();
                    tab.selected.insert(entry_idx);
                    tab.focused_row = Some(r);
                    tab.anchor_row = Some(r);
                }
                ctrl.state.refresh_miller_columns();
                ctrl.state.request_preview_for_focused();
                ctrl.state.open_context_menu(x, y, true);
            } else {
                tab.selected.clear();
                ctrl.state.open_context_menu(x, y, false);
            }
            return;
        }
    }
}

fn open_focused_entry(ctrl: &mut WindowController) {
    let target = ctrl
        .state
        .active()
        .focused_entry()
        .map(|e| (e.path.clone(), e.is_dir));
    let Some((path, is_dir)) = target else {
        return;
    };
    if is_dir {
        ctrl.state.navigate_to(path, true);
    } else if snappy_archive::parse_virtual_path(&path).is_some() {
        ctrl.state
            .show_toast("Right-click → Extract Here to open files inside archives.");
    } else if snappy_archive::is_supported_archive_file(&path) {
        let vpath = snappy_archive::make_virtual_path(&path, "");
        ctrl.state.navigate_to(vpath, true);
    } else if let Err(e) = snappy_shell::open_item(&path) {
        ctrl.state.show_toast(e);
    }
}

fn transfer_to_other_pane(ctrl: &mut WindowController, _hwnd: HWND, is_move: bool) {
    if !ctrl.state.config.dual_pane {
        ctrl.state
            .show_toast("Enable Dual-Pane (F3) to transfer between panes.");
        return;
    }
    let sources: Vec<PathBuf> = ctrl
        .state
        .active()
        .selected_entries()
        .into_iter()
        .map(|e| e.path.clone())
        .collect();
    if sources.is_empty() {
        ctrl.state.show_toast("Select one or more items first.");
        return;
    }
    let dest_pane = ctrl.state.opposite_pane_id();
    let target_dir = ctrl.state.pane(dest_pane).path.clone();
    let kind = if is_move {
        snappy_transfer::TransferKind::Move
    } else {
        snappy_transfer::TransferKind::Copy
    };
    ctrl.state.enqueue_transfer(sources, target_dir, kind);
}

fn execute_palette_action(ctrl: &mut WindowController, hwnd: HWND, action: PaletteAction) {
    match action {
        PaletteAction::ToggleDualPane => ctrl.state.toggle_dual_pane(),
        PaletteAction::ToggleViewMode => ctrl.state.toggle_view_mode(),
        PaletteAction::SetViewDetails => ctrl.state.set_view_mode(ViewMode::Details),
        PaletteAction::SetViewGrid => ctrl.state.set_view_mode(ViewMode::Grid),
        PaletteAction::SetViewColumns => ctrl.state.set_view_mode(ViewMode::Columns),
        PaletteAction::ToggleSidebar => ctrl.state.toggle_sidebar(),
        PaletteAction::ToggleTransferQueue => {
            ctrl.state.show_transfer_queue = !ctrl.state.show_transfer_queue;
        }
        PaletteAction::ToggleVerifyTransfers => {
            ctrl.state.config.verify_transfers_blake3 = !ctrl.state.config.verify_transfers_blake3;
            ctrl.state.config.save();
            ctrl.state
                .show_toast(if ctrl.state.config.verify_transfers_blake3 {
                    "BLAKE3 transfer verification enabled"
                } else {
                    "BLAKE3 transfer verification disabled"
                });
        }
        PaletteAction::ToggleDevMode => {
            ctrl.state.config.dev_mode = !ctrl.state.config.dev_mode;
            ctrl.state.config.save();
            if ctrl.state.config.dev_mode {
                ctrl.state.request_git_status_if_enabled();
                ctrl.state
                    .show_toast("Developer Mode enabled (Git badges & WSL/POSIX paths)");
            } else {
                ctrl.state.git_status = snappy_tools::GitDirStatus::default();
                ctrl.state.show_toast("Developer Mode disabled");
            }
        }
        PaletteAction::RememberFolderFormat => ctrl.state.remember_current_folder_format(),
        PaletteAction::ResetFolderFormat => ctrl.state.reset_current_folder_format(),
        PaletteAction::ToggleDefaultFileManager => {
            if snappy_shell::is_default_file_manager() {
                match snappy_shell::restore_windows_explorer_default() {
                    Ok(()) => ctrl
                        .state
                        .show_toast("Restored Windows Explorer as default"),
                    Err(e) => ctrl.state.show_toast(e),
                }
            } else if let Ok(exe) = std::env::current_exe() {
                match snappy_shell::set_as_default_file_manager(&exe) {
                    Ok(()) => ctrl
                        .state
                        .show_toast("SnappyExplorer set as default file manager (HKCU)"),
                    Err(e) => ctrl.state.show_toast(e),
                }
            }
        }
        PaletteAction::Undo => ctrl.state.perform_undo(),
        PaletteAction::Redo => ctrl.state.perform_redo(),
        PaletteAction::ExtractHere => ctrl.state.extract_selected_archive(false),
        PaletteAction::ExtractToFolder => ctrl.state.extract_selected_archive(true),
        PaletteAction::CompressToZip => ctrl.state.compress_selected_to_zip(),
        PaletteAction::CopyWslPath => {
            execute_context_action(ctrl, hwnd, ContextAction::CopyWslPath)
        }
        PaletteAction::CopyPosixPath => {
            execute_context_action(ctrl, hwnd, ContextAction::CopyPosixPath)
        }
        PaletteAction::CopyRelativePath => {
            execute_context_action(ctrl, hwnd, ContextAction::CopyRelativePath)
        }
        PaletteAction::ConvertImagePng => ctrl
            .state
            .run_media_action(snappy_tools::ImageTargetFormat::Png, None),
        PaletteAction::ConvertImageWebp => ctrl
            .state
            .run_media_action(snappy_tools::ImageTargetFormat::WebP, None),
        PaletteAction::ConvertImageJpeg => ctrl
            .state
            .run_media_action(snappy_tools::ImageTargetFormat::Jpeg, None),
        PaletteAction::ResizeImage1920 => ctrl
            .state
            .run_media_action(snappy_tools::ImageTargetFormat::Png, Some(1920)),
        PaletteAction::OpenFolderRules => ctrl.state.open_folder_rules_modal(),
        PaletteAction::RunFolderRulesNow => {
            let rep = snappy_tools::evaluate_rules(
                &ctrl.state.rule_store,
                &mut ctrl.state.tag_store,
                false,
            );
            ctrl.state
                .show_toast(format!("Folder Rules organized {} file(s)", rep.executed));
            ctrl.state.trigger_load_visible();
        }
        PaletteAction::RevealInExplorer => {
            execute_context_action(ctrl, hwnd, ContextAction::RevealInExplorer)
        }
        PaletteAction::RestartAsAdmin => {
            let cur = ctrl.state.active().path.clone();
            let dir = if snappy_archive::parse_virtual_path(&cur).is_none() && cur.exists() {
                Some(cur)
            } else {
                None
            };
            match snappy_shell::relaunch_as_administrator(dir.as_deref()) {
                Ok(()) => unsafe {
                    let _ = DestroyWindow(hwnd);
                },
                Err(e) => ctrl.state.show_toast(e),
            }
        }
        PaletteAction::CheckIndexServiceStatus => match snappy_index::ping_index_service() {
            Some((count, drives)) => ctrl.state.show_toast(format!(
                "NTFS Index Service active: {} items indexed ({})",
                snappy_core::format_count(count),
                if drives.is_empty() {
                    "indexing…".to_string()
                } else {
                    drives
                }
            )),
            None => ctrl.state.show_toast(
                "NTFS Index Service not running (using parallel walker). Use Ctrl+K to enable.",
            ),
        },
        PaletteAction::EnableIndexService => {
            match snappy_shell::manage_index_service_elevated(true) {
                Ok(()) => ctrl
                    .state
                    .show_toast("Starting SnappyExplorerIndex service (Automatic)…"),
                Err(e) => ctrl.state.show_toast(e),
            }
        }
        PaletteAction::DisableIndexService => {
            match snappy_shell::manage_index_service_elevated(false) {
                Ok(()) => ctrl
                    .state
                    .show_toast("Stopping SnappyExplorerIndex service (Manual)…"),
                Err(e) => ctrl.state.show_toast(e),
            }
        }
        PaletteAction::SnapWindow(zone) => {
            crate::snap::snap_window(hwnd, zone);
            ctrl.state.show_toast(format!("Snapped: {}", zone.label()));
        }
        PaletteAction::OpenSettings => ctrl.state.tool_modal = ToolModal::Settings,
        PaletteAction::OpenShortcuts => ctrl.state.tool_modal = ToolModal::Shortcuts,
        PaletteAction::TogglePinFolder => {
            let p = ctrl.state.active().path.clone();
            if snappy_archive::parse_virtual_path(&p).is_none() {
                let pinned = ctrl.state.config.toggle_pinned_path(&p);
                ctrl.state.show_toast(if pinned {
                    "Pinned folder to sidebar"
                } else {
                    "Unpinned folder from sidebar"
                });
            }
        }
        PaletteAction::DuplicateTab => {
            let p = ctrl.state.tabs[ctrl.state.active_tab].path.clone();
            ctrl.state.new_tab(Some(p));
        }
        PaletteAction::CloseOtherTabs => {
            let keep = ctrl.state.active_tab;
            if keep < ctrl.state.tabs.len() {
                let tab = ctrl.state.tabs.remove(keep);
                ctrl.state.tabs.clear();
                ctrl.state.tabs.push(tab);
                ctrl.state.active_tab = 0;
                ctrl.state.save_session();
            }
        }
        PaletteAction::CopyPreviewText => {
            if let Some(txt) = ctrl
                .state
                .preview_data
                .as_ref()
                .and_then(|p| p.content.plain_text_for_copy())
            {
                match snappy_shell::copy_text_to_clipboard(hwnd, &txt) {
                    Ok(()) => ctrl.state.show_toast("Copied preview text to clipboard"),
                    Err(e) => ctrl.state.show_toast(e),
                }
            }
        }
        PaletteAction::TogglePreviewFind => {
            ctrl.state.preview_find_open = !ctrl.state.preview_find_open;
            if ctrl.state.preview_find_open {
                ctrl.state.preview_find_edit.select_all();
            }
        }
        PaletteAction::RotatePreview => ctrl.state.rotate_preview_90(),
        PaletteAction::TogglePreviewFit => ctrl.state.toggle_preview_fit(),
        PaletteAction::RecursiveSearch => {
            ctrl.state.input_mode = InputMode::RecursiveSearch;
            ctrl.state.input_buf = ctrl.state.active().search_query.clone();
        }
        PaletteAction::ToggleFlatView => ctrl.state.toggle_flat_view(),
        PaletteAction::ToggleFolderSizes => ctrl.state.toggle_folder_sizes(),
        PaletteAction::SwapPanes => ctrl.state.swap_panes(),
        PaletteAction::SwitchActivePane => {
            if ctrl.state.config.dual_pane {
                ctrl.state.active_pane = ctrl.state.opposite_pane_id();
                ctrl.state.refresh_miller_columns();
                ctrl.state.request_preview_for_focused();
            }
        }
        PaletteAction::CopyToOtherPane => transfer_to_other_pane(ctrl, hwnd, false),
        PaletteAction::MoveToOtherPane => transfer_to_other_pane(ctrl, hwnd, true),
        PaletteAction::TogglePreview => ctrl.state.toggle_preview(),
        PaletteAction::ZoomInPreview => ctrl.state.adjust_preview_zoom(0.25),
        PaletteAction::ZoomOutPreview => ctrl.state.adjust_preview_zoom(-0.25),
        PaletteAction::ResetZoomPreview => ctrl.state.reset_preview_zoom(),
        PaletteAction::ToggleTheme => {
            ctrl.state.toggle_theme();
            apply_win11_dwm(hwnd, ctrl.state.config.theme);
        }
        PaletteAction::ToggleHidden => {
            ctrl.state.config.show_hidden = !ctrl.state.config.show_hidden;
            ctrl.state.config.save();
            ctrl.state.trigger_load_visible();
        }
        PaletteAction::TogglePerfHud => {
            ctrl.state.config.show_perf_hud = !ctrl.state.config.show_perf_hud;
            ctrl.state.config.save();
        }
        PaletteAction::NewTab => ctrl.state.new_tab(None),
        PaletteAction::CloseTab => {
            let idx = ctrl.state.active_tab;
            ctrl.state.close_tab(idx);
        }
        PaletteAction::ReopenClosedTab => ctrl.state.reopen_closed_tab(),
        PaletteAction::NewFolder => execute_context_action(ctrl, hwnd, ContextAction::NewFolder),
        PaletteAction::NewFile => execute_context_action(ctrl, hwnd, ContextAction::NewFile),
        PaletteAction::RenameSelected => execute_context_action(ctrl, hwnd, ContextAction::Rename),
        PaletteAction::CopyPath => execute_context_action(ctrl, hwnd, ContextAction::CopyPath),
        PaletteAction::OpenTerminal => {
            execute_context_action(ctrl, hwnd, ContextAction::OpenTerminal)
        }
        PaletteAction::Refresh => {
            ctrl.state.drives = snappy_fs::enumerate_drives();
            ctrl.state.trigger_load_visible();
            ctrl.state.force_refresh_preview();
        }
        PaletteAction::ResetColumns => {
            ctrl.state.config.columns = snappy_core::default_columns();
            ctrl.state.pane_mut(PaneId::Primary).scroll_x = 0.0;
            ctrl.state.pane_mut(PaneId::Secondary).scroll_x = 0.0;
            ctrl.state.config.save();
            ctrl.state.show_toast("Reset columns to default");
        }
        PaletteAction::OpenBatchRename => ctrl.state.open_batch_rename(),
        PaletteAction::OpenHashTool => ctrl.state.open_hash_tool(),
        PaletteAction::OpenTreemap => {
            let root = ctrl.state.active().path.clone();
            ctrl.state.open_treemap(root);
        }
        PaletteAction::OpenDuplicates => {
            let root = ctrl.state.active().path.clone();
            ctrl.state.open_duplicates(root);
        }
        PaletteAction::OpenFolderDiff => ctrl.state.open_folder_diff(),
        PaletteAction::SetTagColor(color) => ctrl.state.set_selected_tag_color(color),
        PaletteAction::CheckForUpdates => ctrl.state.check_for_updates_manual(),
        PaletteAction::InstallAvailableUpdate => ctrl.state.start_update_install(),
        PaletteAction::JumpTo(path) => ctrl.state.navigate_to(path, true),
    }
}

fn execute_context_action(ctrl: &mut WindowController, hwnd: HWND, action: ContextAction) {
    match action {
        ContextAction::Open => open_focused_entry(ctrl),
        ContextAction::OpenContainingFolder => {
            if let Some(parent) = ctrl
                .state
                .active()
                .focused_entry()
                .and_then(|e| e.path.parent().map(|p| p.to_path_buf()))
            {
                ctrl.state.navigate_to(parent, true);
            }
        }
        ContextAction::TogglePreview => ctrl.state.toggle_preview(),
        ContextAction::ExtractHere => ctrl.state.extract_selected_archive(false),
        ContextAction::ExtractToFolder => ctrl.state.extract_selected_archive(true),
        ContextAction::CompressToZip => ctrl.state.compress_selected_to_zip(),
        ContextAction::ConvertImagePng => ctrl
            .state
            .run_media_action(snappy_tools::ImageTargetFormat::Png, None),
        ContextAction::ConvertImageWebp => ctrl
            .state
            .run_media_action(snappy_tools::ImageTargetFormat::WebP, None),
        ContextAction::ConvertImageJpeg => ctrl
            .state
            .run_media_action(snappy_tools::ImageTargetFormat::Jpeg, None),
        ContextAction::ResizeImage1920 => ctrl
            .state
            .run_media_action(snappy_tools::ImageTargetFormat::Png, Some(1920)),
        ContextAction::CopyWslPath => {
            let p = ctrl
                .state
                .active()
                .focused_entry()
                .map(|e| e.path.clone())
                .unwrap_or_else(|| ctrl.state.active().path.clone());
            if let Some(wsl) = snappy_network::to_wsl_path(&p) {
                match snappy_shell::copy_text_to_clipboard(hwnd, &wsl) {
                    Ok(()) => ctrl.state.show_toast(format!("Copied {wsl}")),
                    Err(e) => ctrl.state.show_toast(e),
                }
            } else {
                ctrl.state.show_toast("Not a Windows/WSL convertible path.");
            }
        }
        ContextAction::CopyPosixPath => {
            let p = ctrl
                .state
                .active()
                .focused_entry()
                .map(|e| e.path.clone())
                .unwrap_or_else(|| ctrl.state.active().path.clone());
            let posix = snappy_network::to_posix_path(&p);
            match snappy_shell::copy_text_to_clipboard(hwnd, &posix) {
                Ok(()) => ctrl.state.show_toast("POSIX path copied"),
                Err(e) => ctrl.state.show_toast(e),
            }
        }
        ContextAction::CopyRelativePath => {
            let base = ctrl
                .state
                .git_status
                .repo_root
                .clone()
                .unwrap_or_else(|| ctrl.state.active().path.clone());
            let p = ctrl
                .state
                .active()
                .focused_entry()
                .map(|e| e.path.clone())
                .unwrap_or_else(|| ctrl.state.active().path.clone());
            let rel = snappy_network::to_relative_posix_path(&base, &p)
                .unwrap_or_else(|| snappy_network::to_posix_path(&p));
            match snappy_shell::copy_text_to_clipboard(hwnd, &rel) {
                Ok(()) => ctrl.state.show_toast(format!("Copied {rel}")),
                Err(e) => ctrl.state.show_toast(e),
            }
        }
        ContextAction::RevealInExplorer => {
            let p = ctrl
                .state
                .active()
                .focused_entry()
                .map(|e| e.path.clone())
                .unwrap_or_else(|| ctrl.state.active().path.clone());
            if let Err(e) = snappy_shell::reveal_in_explorer(&p) {
                ctrl.state.show_toast(e);
            }
        }
        ContextAction::ClassicShellMenu => {
            let p = ctrl
                .state
                .active()
                .focused_entry()
                .map(|e| e.path.clone())
                .unwrap_or_else(|| ctrl.state.active().path.clone());
            let mut pt = POINT::default();
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt);
            }
            if let Err(e) = snappy_shell::show_classic_shell_menu(hwnd, &p, pt.x, pt.y) {
                ctrl.state.show_toast(e);
            }
        }
        ContextAction::PinToSidebar => {
            let p = ctrl
                .state
                .active()
                .focused_entry()
                .filter(|e| e.is_dir)
                .map(|e| e.path.clone())
                .unwrap_or_else(|| ctrl.state.active().path.clone());
            if snappy_archive::parse_virtual_path(&p).is_none() {
                let pinned = ctrl.state.config.toggle_pinned_path(&p);
                ctrl.state.show_toast(if pinned {
                    "Pinned to sidebar"
                } else {
                    "Removed from pinned"
                });
            }
        }
        ContextAction::UnpinFromSidebar(idx) => {
            if idx < ctrl.state.config.pinned_paths.len() {
                ctrl.state.config.pinned_paths.remove(idx);
                ctrl.state.config.save();
                ctrl.state.show_toast("Unpinned from sidebar");
            }
        }
        ContextAction::DuplicateTab(idx) => {
            if let Some(p) = ctrl.state.tabs.get(idx).map(|t| t.path.clone()) {
                ctrl.state.new_tab(Some(p));
            }
        }
        ContextAction::CloseTab(idx) => ctrl.state.close_tab(idx),
        ContextAction::CloseOtherTabs(keep) => {
            if keep < ctrl.state.tabs.len() {
                let tab = ctrl.state.tabs.remove(keep);
                ctrl.state.tabs.clear();
                ctrl.state.tabs.push(tab);
                ctrl.state.active_tab = 0;
                ctrl.state.save_session();
            }
        }
        ContextAction::Copy | ContextAction::Cut => {
            let paths: Vec<PathBuf> = ctrl
                .state
                .active()
                .selected_entries()
                .into_iter()
                .map(|e| e.path.clone())
                .collect();
            let is_cut = action == ContextAction::Cut;
            if !paths.is_empty() {
                match snappy_shell::copy_files_to_clipboard(hwnd, &paths, is_cut) {
                    Ok(()) => ctrl.state.show_toast(format!(
                        "{} {} item(s)",
                        if is_cut { "Cut" } else { "Copied" },
                        paths.len()
                    )),
                    Err(e) => ctrl.state.show_toast(e),
                }
            }
        }
        ContextAction::Paste => {
            let dir = ctrl.state.active().path.clone();
            match snappy_shell::read_clipboard_files(hwnd) {
                Ok((paths, is_move)) => {
                    if paths.is_empty() {
                        ctrl.state.show_toast("Clipboard has no files to paste.");
                    } else {
                        let kind = if is_move {
                            snappy_transfer::TransferKind::Move
                        } else {
                            snappy_transfer::TransferKind::Copy
                        };
                        let count = paths.len();
                        ctrl.state.enqueue_transfer(paths, dir, kind);
                        ctrl.state.show_toast(format!(
                            "Queued {} {count} item(s)",
                            if is_move { "move of" } else { "copy of" }
                        ));
                    }
                }
                Err(e) => ctrl.state.show_toast(e),
            }
        }
        ContextAction::CopyToOtherPane => transfer_to_other_pane(ctrl, hwnd, false),
        ContextAction::MoveToOtherPane => transfer_to_other_pane(ctrl, hwnd, true),
        ContextAction::Rename => {
            if let Some((name, path, is_dir)) = ctrl
                .state
                .active()
                .focused_entry()
                .map(|e| (e.name.clone(), e.path.clone(), e.is_dir))
            {
                ctrl.state.input_edit.set_rename_smart(&name, is_dir);
                ctrl.state.input_buf = name;
                ctrl.state.input_mode = InputMode::Rename(path);
            }
        }
        ContextAction::BatchRename => ctrl.state.open_batch_rename(),
        ContextAction::ComputeHashes => ctrl.state.open_hash_tool(),
        ContextAction::DiskTreemap => {
            let root = ctrl.state.active().path.clone();
            ctrl.state.open_treemap(root);
        }
        ContextAction::FindDuplicates => {
            let root = ctrl.state.active().path.clone();
            ctrl.state.open_duplicates(root);
        }
        ContextAction::LabelColor(color) => ctrl.state.set_selected_tag_color(color),
        ContextAction::CopyPath => {
            let text = ctrl
                .state
                .active()
                .focused_entry()
                .map(|e| e.path.display().to_string())
                .unwrap_or_else(|| ctrl.state.active().path.display().to_string());
            match snappy_shell::copy_text_to_clipboard(hwnd, &text) {
                Ok(()) => ctrl.state.show_toast("Path copied to clipboard"),
                Err(e) => ctrl.state.show_toast(e),
            }
        }
        ContextAction::OpenTerminal => {
            let dir = ctrl.state.active().path.clone();
            if let Err(e) = snappy_shell::open_in_terminal(&dir) {
                ctrl.state.show_toast(e);
            }
        }
        ContextAction::Properties => {
            let path = ctrl
                .state
                .active()
                .focused_entry()
                .map(|e| e.path.clone())
                .unwrap_or_else(|| ctrl.state.active().path.clone());
            if let Err(e) = snappy_shell::open_properties(hwnd, &path) {
                ctrl.state.show_toast(e);
            }
        }
        ContextAction::NewFolder => {
            ctrl.state.input_edit.set_all("New folder");
            ctrl.state.input_buf = "New folder".to_string();
            ctrl.state.input_mode = InputMode::NewFolder;
        }
        ContextAction::NewFile => {
            ctrl.state.input_edit.set_rename_smart("notes.txt", false);
            ctrl.state.input_buf = "notes.txt".to_string();
            ctrl.state.input_mode = InputMode::NewFile;
        }
        ContextAction::DeleteRecycle => {
            let paths: Vec<PathBuf> = ctrl
                .state
                .active()
                .selected_entries()
                .into_iter()
                .map(|e| e.path.clone())
                .collect();
            if !paths.is_empty() {
                match snappy_shell::delete_files(hwnd, &paths, false) {
                    Ok(()) => ctrl.state.trigger_load_visible(),
                    Err(e) => ctrl.state.show_toast(e),
                }
            }
        }
    }
}

fn handle_key_down(ctrl: &mut WindowController, hwnd: HWND, vk: u16) -> bool {
    let ctrl_down = key_down(VK_CONTROL.0);
    let shift_down = key_down(VK_SHIFT.0);
    let alt_down = key_down(VK_MENU.0);

    if !matches!(ctrl.state.tool_modal, ToolModal::None) {
        return crate::tool_modal::handle_modal_key(&mut ctrl.state, vk);
    }

    if vk == windows::Win32::UI::Input::KeyboardAndMouse::VK_F1.0 {
        ctrl.state.tool_modal = ToolModal::Shortcuts;
        return true;
    }
    if ctrl_down && vk == windows::Win32::UI::Input::KeyboardAndMouse::VK_OEM_COMMA.0 {
        ctrl.state.tool_modal = ToolModal::Settings;
        return true;
    }
    if ctrl_down && vk == b'P' as u16 {
        if ctrl.state.config.recent_folders.is_empty() {
            ctrl.state.show_toast("No recent folders yet.");
        } else {
            ctrl.state.context_menu = None;
            ctrl.state.input_mode = InputMode::None;
            ctrl.state
                .cmd_palette
                .open_recent_folders(&ctrl.state.config.recent_folders);
        }
        return true;
    }

    if ctrl_down && vk == b'K' as u16 {
        if ctrl.state.cmd_palette.open {
            ctrl.state.cmd_palette.close();
        } else {
            ctrl.state.context_menu = None;
            ctrl.state.input_mode = InputMode::None;
            let avail = ctrl
                .state
                .update_available
                .as_ref()
                .map(|u| u.latest_version.as_str());
            ctrl.state.cmd_palette.open_with(
                &ctrl.state.places,
                &ctrl.state.drives,
                ctrl.state.config.dual_pane,
                avail,
                ctrl.state.is_elevated,
            );
        }
        return true;
    }

    if ctrl.state.cmd_palette.open {
        match vk {
            x if x == VK_ESCAPE.0 => {
                ctrl.state.cmd_palette.close();
                return true;
            }
            x if x == VK_BACK.0 => {
                ctrl.state.cmd_palette.query.pop();
                ctrl.state.cmd_palette.rebuild_filter();
                return true;
            }
            x if x == VK_DOWN.0 => {
                let len = ctrl.state.cmd_palette.filtered.len();
                if len > 0 {
                    ctrl.state.cmd_palette.selected = (ctrl.state.cmd_palette.selected + 1) % len;
                }
                return true;
            }
            x if x == VK_UP.0 => {
                let len = ctrl.state.cmd_palette.filtered.len();
                if len > 0 {
                    ctrl.state.cmd_palette.selected =
                        (ctrl.state.cmd_palette.selected + len - 1) % len;
                }
                return true;
            }
            x if x == VK_RETURN.0 => {
                if let Some(action) = ctrl.state.cmd_palette.selected_action() {
                    ctrl.state.cmd_palette.close();
                    execute_palette_action(ctrl, hwnd, action);
                } else {
                    ctrl.state.cmd_palette.close();
                }
                return true;
            }
            _ => return true,
        }
    }

    if vk == VK_ESCAPE.0 && ctrl.state.context_menu.is_some() {
        ctrl.state.context_menu = None;
        return true;
    }

    if ctrl.state.preview_find_open {
        if vk == VK_ESCAPE.0 {
            ctrl.state.preview_find_open = false;
            return true;
        }
        if vk == VK_BACK.0 {
            ctrl.state.preview_find_edit.backspace();
            return true;
        }
        if vk == VK_DELETE.0 {
            ctrl.state.preview_find_edit.delete();
            return true;
        }
        if vk == VK_LEFT.0 {
            ctrl.state.preview_find_edit.move_left(shift_down);
            return true;
        }
        if vk == VK_RIGHT.0 {
            ctrl.state.preview_find_edit.move_right(shift_down);
            return true;
        }
        if vk == VK_HOME.0 {
            ctrl.state.preview_find_edit.move_home(shift_down);
            return true;
        }
        if vk == VK_END.0 {
            ctrl.state.preview_find_edit.move_end(shift_down);
            return true;
        }
        if ctrl_down && vk == b'A' as u16 {
            ctrl.state.preview_find_edit.select_all();
            return true;
        }
        if ctrl_down && vk == b'V' as u16 {
            if let Some(txt) = snappy_shell::read_clipboard_text(hwnd) {
                ctrl.state.preview_find_edit.insert_str(&txt);
            }
            return true;
        }
        if vk == VK_RETURN.0 {
            return true;
        }
    }

    if ctrl.state.input_mode != InputMode::None {
        if vk == VK_ESCAPE.0 {
            if ctrl.state.input_mode == InputMode::FilterBox {
                ctrl.state.active_mut().filter_text.clear();
                ctrl.state.active_mut().rebuild_filter();
            }
            ctrl.state.input_mode = InputMode::None;
            ctrl.state.input_buf.clear();
            ctrl.state.input_edit.clear();
            return true;
        }
        if ctrl_down && vk == b'A' as u16 {
            ctrl.state.input_edit.select_all();
            return true;
        }
        if ctrl_down && vk == b'V' as u16 {
            if let Some(txt) = snappy_shell::read_clipboard_text(hwnd) {
                ctrl.state.input_edit.insert_str(&txt);
                ctrl.state.input_buf = ctrl.state.input_edit.buf.clone();
                if ctrl.state.input_mode == InputMode::FilterBox {
                    ctrl.state.active_mut().filter_text = ctrl.state.input_buf.clone();
                    ctrl.state.active_mut().rebuild_filter();
                    ctrl.state.active_mut().scroll_y = 0.0;
                }
            }
            return true;
        }
        if vk == VK_LEFT.0 {
            ctrl.state.input_edit.move_left(shift_down);
            return true;
        }
        if vk == VK_RIGHT.0 {
            ctrl.state.input_edit.move_right(shift_down);
            return true;
        }
        if vk == VK_HOME.0 {
            ctrl.state.input_edit.move_home(shift_down);
            return true;
        }
        if vk == VK_END.0 {
            ctrl.state.input_edit.move_end(shift_down);
            return true;
        }
        if vk == VK_DELETE.0 {
            ctrl.state.input_edit.delete();
            ctrl.state.input_buf = ctrl.state.input_edit.buf.clone();
            if ctrl.state.input_mode == InputMode::FilterBox {
                ctrl.state.active_mut().filter_text = ctrl.state.input_buf.clone();
                ctrl.state.active_mut().rebuild_filter();
            }
            return true;
        }
        if vk == VK_BACK.0 {
            ctrl.state.input_edit.backspace();
            ctrl.state.input_buf = ctrl.state.input_edit.buf.clone();
            if ctrl.state.input_mode == InputMode::FilterBox {
                ctrl.state.active_mut().filter_text = ctrl.state.input_buf.clone();
                ctrl.state.active_mut().rebuild_filter();
                ctrl.state.active_mut().scroll_y = 0.0;
            }
            return true;
        }
        if vk == VK_RETURN.0 {
            let mode = std::mem::replace(&mut ctrl.state.input_mode, InputMode::None);
            let value = std::mem::take(&mut ctrl.state.input_buf);
            ctrl.state.input_edit.clear();
            match mode {
                InputMode::AddressBar => {
                    let target = PathBuf::from(value.trim());
                    ctrl.state.navigate_to(target, true);
                }
                InputMode::FilterBox => {}
                InputMode::RecursiveSearch => {
                    ctrl.state.start_recursive_search(value);
                }
                InputMode::Rename(from) => match snappy_shell::rename_item(&from, &value) {
                    Ok(to) => {
                        ctrl.state.push_undo(UndoOp::Rename { from, to });
                        ctrl.state
                            .show_undo_toast(format!("Renamed to {}", value.trim()));
                        ctrl.state.trigger_load_visible();
                    }
                    Err(e) => ctrl.state.show_toast(e),
                },
                InputMode::NewFolder => {
                    let dir = ctrl.state.active().path.clone();
                    match snappy_shell::create_folder(&dir, &value) {
                        Ok(path) => {
                            ctrl.state.push_undo(UndoOp::CreateFolder { path });
                            ctrl.state
                                .show_undo_toast(format!("Created folder {}", value.trim()));
                            ctrl.state.trigger_load_visible();
                        }
                        Err(e) => ctrl.state.show_toast(e),
                    }
                }
                InputMode::NewFile => {
                    let dir = ctrl.state.active().path.clone();
                    match snappy_shell::create_empty_file(&dir, &value) {
                        Ok(path) => {
                            ctrl.state.push_undo(UndoOp::CreateFile { path });
                            ctrl.state
                                .show_undo_toast(format!("Created file {}", value.trim()));
                            ctrl.state.trigger_load_visible();
                        }
                        Err(e) => ctrl.state.show_toast(e),
                    }
                }
                InputMode::None => {}
            }
            return true;
        }
        return false;
    }

    // View mode shortcuts: Ctrl+1 Details, Ctrl+2 Grid, Ctrl+3 Miller Columns
    if ctrl_down && !alt_down && vk == b'1' as u16 {
        ctrl.state.set_view_mode(ViewMode::Details);
        return true;
    }
    if ctrl_down && !alt_down && vk == b'2' as u16 {
        ctrl.state.set_view_mode(ViewMode::Grid);
        return true;
    }
    if ctrl_down && !alt_down && vk == b'3' as u16 {
        ctrl.state.set_view_mode(ViewMode::Columns);
        return true;
    }

    // Linux-style instant window snapping: Ctrl+Alt+Arrows, Ctrl+Alt+1..4, Ctrl+Alt+C/M
    if ctrl_down && alt_down {
        let zone = match vk {
            x if x == VK_LEFT.0 => Some(crate::snap::SnapZone::LeftHalf),
            x if x == VK_RIGHT.0 => Some(crate::snap::SnapZone::RightHalf),
            x if x == VK_UP.0 => Some(crate::snap::SnapZone::TopHalf),
            x if x == VK_DOWN.0 => Some(crate::snap::SnapZone::BottomHalf),
            x if x == b'1' as u16 => Some(crate::snap::SnapZone::TopLeft),
            x if x == b'2' as u16 => Some(crate::snap::SnapZone::TopRight),
            x if x == b'3' as u16 => Some(crate::snap::SnapZone::BottomLeft),
            x if x == b'4' as u16 => Some(crate::snap::SnapZone::BottomRight),
            x if x == b'C' as u16 => Some(crate::snap::SnapZone::Center),
            x if x == b'M' as u16 => Some(crate::snap::SnapZone::MaximizeToggle),
            _ => None,
        };
        if let Some(z) = zone {
            crate::snap::snap_window(hwnd, z);
            ctrl.state.show_toast(format!("Snapped: {}", z.label()));
            return true;
        }
    }
    if ctrl_down && vk == b'J' as u16 {
        ctrl.state.show_transfer_queue = !ctrl.state.show_transfer_queue;
        return true;
    }
    if ctrl_down && vk == b'Z' as u16 {
        if shift_down {
            ctrl.state.perform_redo();
        } else {
            ctrl.state.perform_undo();
        }
        return true;
    }
    if ctrl_down && vk == b'Y' as u16 {
        ctrl.state.perform_redo();
        return true;
    }

    if ctrl_down && shift_down && vk == b'T' as u16 {
        ctrl.state.reopen_closed_tab();
        return true;
    }
    if ctrl_down && vk == b'T' as u16 {
        ctrl.state.new_tab(None);
        return true;
    }
    if ctrl_down && vk == b'W' as u16 {
        let idx = ctrl.state.active_tab;
        ctrl.state.close_tab(idx);
        return true;
    }
    if ctrl_down && vk == VK_TAB.0 {
        let n = ctrl.state.tabs.len();
        if n > 1 {
            ctrl.state.active_tab = if shift_down {
                (ctrl.state.active_tab + n - 1) % n
            } else {
                (ctrl.state.active_tab + 1) % n
            };
            ctrl.state.active_pane = PaneId::Primary;
            if ctrl.state.tabs[ctrl.state.active_tab].entries.is_empty()
                && !ctrl.state.tabs[ctrl.state.active_tab].loading
            {
                ctrl.state.trigger_load_pane(PaneId::Primary);
            }
            ctrl.state.sync_watchers();
            ctrl.state.request_preview_for_focused();
        }
        return true;
    }
    if !ctrl_down && !alt_down && vk == VK_TAB.0 && ctrl.state.config.dual_pane {
        ctrl.state.active_pane = ctrl.state.opposite_pane_id();
        ctrl.state.request_preview_for_focused();
        return true;
    }
    if (ctrl_down && vk == VK_OEM_5.0) || vk == VK_F3.0 {
        ctrl.state.toggle_dual_pane();
        return true;
    }
    if vk == VK_F6.0 {
        transfer_to_other_pane(ctrl, hwnd, shift_down);
        return true;
    }
    if ctrl_down && vk == b'B' as u16 {
        ctrl.state.toggle_sidebar();
        return true;
    }
    if ctrl_down && vk == b'L' as u16 {
        ctrl.state.input_mode = InputMode::AddressBar;
        let p_str = ctrl.state.active().path.display().to_string();
        ctrl.state.input_edit.set_all(p_str.clone());
        ctrl.state.input_buf = p_str;
        return true;
    }
    if ctrl_down && shift_down && vk == b'F' as u16 {
        ctrl.state.input_mode = InputMode::RecursiveSearch;
        let q = ctrl.state.active().search_query.clone();
        ctrl.state.input_edit.set_all(q.clone());
        ctrl.state.input_buf = q;
        return true;
    }
    if ctrl_down && shift_down && vk == b'B' as u16 {
        ctrl.state.toggle_flat_view();
        return true;
    }
    if ctrl_down && vk == b'F' as u16 {
        ctrl.state.input_mode = InputMode::FilterBox;
        let f = ctrl.state.active().filter_text.clone();
        ctrl.state.input_edit.set_end(f.clone());
        ctrl.state.input_buf = f;
        return true;
    }
    if ctrl_down && vk == b'H' as u16 {
        ctrl.state.config.show_hidden = !ctrl.state.config.show_hidden;
        ctrl.state.config.save();
        ctrl.state.trigger_load_visible();
        return true;
    }
    if ctrl_down && shift_down && vk == b'N' as u16 {
        execute_context_action(ctrl, hwnd, ContextAction::NewFolder);
        return true;
    }
    if ctrl_down && shift_down && vk == b'C' as u16 {
        execute_context_action(ctrl, hwnd, ContextAction::CopyPath);
        return true;
    }
    if ctrl_down && shift_down && vk == 0x7B {
        ctrl.state.config.show_perf_hud = !ctrl.state.config.show_perf_hud;
        ctrl.state.config.save();
        return true;
    }
    if ctrl_down && vk == b'C' as u16 {
        execute_context_action(ctrl, hwnd, ContextAction::Copy);
        return true;
    }
    if ctrl_down && vk == b'X' as u16 {
        execute_context_action(ctrl, hwnd, ContextAction::Cut);
        return true;
    }
    if ctrl_down && vk == b'V' as u16 {
        execute_context_action(ctrl, hwnd, ContextAction::Paste);
        return true;
    }
    if ctrl_down && vk == b'A' as u16 {
        let tab = ctrl.state.active_mut();
        tab.selected.clear();
        for &idx in &tab.filtered {
            tab.selected.insert(idx);
        }
        return true;
    }
    if alt_down && vk == VK_LEFT.0 {
        ctrl.state.go_back();
        return true;
    }
    if alt_down && vk == VK_RIGHT.0 {
        ctrl.state.go_forward();
        return true;
    }
    if alt_down && vk == VK_UP.0 {
        ctrl.state.go_up();
        return true;
    }
    if alt_down && vk == b'P' as u16 {
        ctrl.state.toggle_preview();
        return true;
    }
    if ctrl_down && vk == b'R' as u16 {
        if shift_down {
            ctrl.state.rotate_preview_90();
        } else {
            ctrl.state.open_batch_rename();
        }
        return true;
    }
    if alt_down && vk == b'D' as u16 {
        let root = ctrl.state.active().path.clone();
        ctrl.state.open_treemap(root);
        return true;
    }
    if alt_down && vk == b'S' as u16 {
        ctrl.state.toggle_folder_sizes();
        return true;
    }
    if alt_down && vk == VK_RETURN.0 {
        execute_context_action(ctrl, hwnd, ContextAction::Properties);
        return true;
    }

    match vk {
        x if x == VK_SPACE.0 => {
            ctrl.state.toggle_preview();
            true
        }
        x if x == VK_F5.0 => {
            ctrl.state.drives = snappy_fs::enumerate_drives();
            ctrl.state.trigger_load_visible();
            ctrl.state.force_refresh_preview();
            true
        }
        x if x == VK_F2.0 => {
            execute_context_action(ctrl, hwnd, ContextAction::Rename);
            true
        }
        x if x == VK_BACK.0 => {
            ctrl.state.go_up();
            true
        }
        x if x == VK_RETURN.0 => {
            open_focused_entry(ctrl);
            true
        }
        x if x == VK_DELETE.0 => {
            let paths: Vec<PathBuf> = ctrl
                .state
                .active()
                .selected_entries()
                .into_iter()
                .map(|e| e.path.clone())
                .collect();
            if !paths.is_empty() {
                match snappy_shell::delete_files(hwnd, &paths, shift_down) {
                    Ok(()) => ctrl.state.trigger_load_visible(),
                    Err(e) => ctrl.state.show_toast(e),
                }
            }
            true
        }
        x if x == VK_DOWN.0
            || x == VK_UP.0
            || x == VK_LEFT.0
            || x == VK_RIGHT.0
            || x == VK_HOME.0
            || x == VK_END.0
            || x == VK_PRIOR.0
            || x == VK_NEXT.0 =>
        {
            let mode = ctrl.state.config.view_mode;
            if mode == ViewMode::Details && (vk == VK_LEFT.0 || vk == VK_RIGHT.0) {
                return false;
            }
            let layout = ctrl.state.compute_layout();
            let pl = pane_layout_for(&layout, ctrl.state.active_pane);
            let vp_h = pl.viewport.h;
            let cols = if mode == ViewMode::Grid {
                pl.grid_cols()
            } else {
                1
            };
            let page = if mode == ViewMode::Grid {
                ((vp_h / crate::layout::GRID_CELL_H) as usize).max(1) * cols
            } else {
                ((vp_h / ROW_H) as usize).max(1)
            };

            let tab = ctrl.state.active_mut();
            let count = tab.filtered.len();
            if count == 0 {
                return true;
            }
            let cur = tab.focused_row.unwrap_or(0);
            let next = if vk == VK_DOWN.0 {
                (cur + cols).min(count - 1)
            } else if vk == VK_UP.0 {
                cur.saturating_sub(cols)
            } else if vk == VK_RIGHT.0 {
                (cur + 1).min(count - 1)
            } else if vk == VK_LEFT.0 {
                cur.saturating_sub(1)
            } else if vk == VK_HOME.0 {
                0
            } else if vk == VK_END.0 {
                count - 1
            } else if vk == VK_PRIOR.0 {
                cur.saturating_sub(page)
            } else {
                (cur + page).min(count - 1)
            };

            tab.focused_row = Some(next);
            tab.anchor_row = Some(next);
            tab.selected.clear();
            tab.selected.insert(tab.filtered[next]);
            tab.ensure_item_visible(next, mode, cols, vp_h);
            ctrl.state.request_preview_for_focused();
            true
        }
        x if x == VK_ESCAPE.0 => {
            if ctrl.state.active().index_mode.is_some() {
                ctrl.state.exit_index_mode();
                return true;
            }
            if !ctrl.state.active().filter_text.is_empty() {
                ctrl.state.active_mut().filter_text.clear();
                ctrl.state.active_mut().rebuild_filter();
                return true;
            }
            false
        }
        _ => false,
    }
}

fn handle_char(ctrl: &mut WindowController, ch: char) -> bool {
    if ch.is_control() {
        return false;
    }

    if !matches!(ctrl.state.tool_modal, ToolModal::None) {
        return crate::tool_modal::handle_modal_char(&mut ctrl.state, ch);
    }

    if ctrl.state.cmd_palette.open {
        ctrl.state.cmd_palette.query.push(ch);
        ctrl.state.cmd_palette.rebuild_filter();
        return true;
    }

    if ctrl.state.preview_find_open {
        ctrl.state.preview_find_edit.insert_char(ch);
        return true;
    }

    if ctrl.state.input_mode != InputMode::None {
        ctrl.state.input_edit.insert_char(ch);
        ctrl.state.input_buf = ctrl.state.input_edit.buf.clone();
        if ctrl.state.input_mode == InputMode::FilterBox {
            ctrl.state.active_mut().filter_text = ctrl.state.input_buf.clone();
            ctrl.state.active_mut().rebuild_filter();
            ctrl.state.active_mut().scroll_y = 0.0;
        }
        return true;
    }

    if ch == '/' {
        ctrl.state.input_mode = InputMode::FilterBox;
        let f = ctrl.state.active().filter_text.clone();
        ctrl.state.input_edit.set_end(f.clone());
        ctrl.state.input_buf = f;
        return true;
    }

    if ch == '?' {
        ctrl.state.tool_modal = ToolModal::Shortcuts;
        return true;
    }

    if ch == '[' {
        let layout = ctrl.state.compute_layout();
        let canvas_h = (layout.preview_body.h - layout.pdf_pager_bar.h).max(40.0);
        ctrl.state
            .preview_step_pdf_page(-1, layout.preview_body.w, canvas_h);
        return true;
    }
    if ch == ']' {
        let layout = ctrl.state.compute_layout();
        let canvas_h = (layout.preview_body.h - layout.pdf_pager_bar.h).max(40.0);
        ctrl.state
            .preview_step_pdf_page(1, layout.preview_body.w, canvas_h);
        return true;
    }

    if ch.is_alphanumeric() || ch == '.' || ch == '_' || ch == '-' || ch == ' ' {
        let layout = ctrl.state.compute_layout();
        ctrl.state.typeahead_jump(ch, &layout);
        return true;
    }

    false
}
