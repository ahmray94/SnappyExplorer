use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::{
    SHFileOperationW, ShellExecuteExW, ShellExecuteW, FOF_ALLOWUNDO, FOF_NOCONFIRMMKDIR,
    FOF_RENAMEONCOLLISION, FO_COPY, FO_DELETE, FO_MOVE, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW,
    SHFILEOPSTRUCTW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

pub(crate) fn to_wide_null(s: &OsStr) -> Vec<u16> {
    let mut v: Vec<u16> = s.encode_wide().collect();
    v.push(0);
    v
}

pub(crate) fn to_double_null_paths(paths: &[PathBuf]) -> Vec<u16> {
    let mut out = Vec::new();
    for p in paths {
        out.extend(p.as_os_str().encode_wide());
        out.push(0);
    }
    out.push(0);
    out
}

pub fn open_item(path: &Path) -> Result<(), String> {
    let verb = to_wide_null(OsStr::new("open"));
    let target = to_wide_null(path.as_os_str());
    let dir = path.parent().map(|p| to_wide_null(p.as_os_str()));

    let res = unsafe {
        ShellExecuteW(
            HWND::default(),
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            dir.as_ref()
                .map(|d| PCWSTR(d.as_ptr()))
                .unwrap_or(PCWSTR::null()),
            SW_SHOWNORMAL,
        )
    };

    if (res.0 as isize) <= 32 {
        Err(format!("Failed to open {}", path.display()))
    } else {
        Ok(())
    }
}

pub fn open_properties(hwnd: HWND, path: &Path) -> Result<(), String> {
    let verb = to_wide_null(OsStr::new("properties"));
    let file = to_wide_null(path.as_os_str());

    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST,
        hwnd,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };

    unsafe {
        ShellExecuteExW(&mut info).map_err(|e| format!("Properties failed: {e}"))?;
    }
    Ok(())
}

pub fn open_in_terminal(dir: &Path) -> Result<(), String> {
    let verb = to_wide_null(OsStr::new("open"));
    let wt = to_wide_null(OsStr::new("wt.exe"));
    let args_str = format!("-d \"{}\"", dir.display());
    let args = to_wide_null(OsStr::new(&args_str));

    let res = unsafe {
        ShellExecuteW(
            HWND::default(),
            PCWSTR(verb.as_ptr()),
            PCWSTR(wt.as_ptr()),
            PCWSTR(args.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };

    if (res.0 as isize) > 32 {
        return Ok(());
    }

    // Fallback to PowerShell if Windows Terminal is not installed.
    let ps = to_wide_null(OsStr::new("powershell.exe"));
    let cwd = to_wide_null(dir.as_os_str());
    let res2 = unsafe {
        ShellExecuteW(
            HWND::default(),
            PCWSTR(verb.as_ptr()),
            PCWSTR(ps.as_ptr()),
            PCWSTR::null(),
            PCWSTR(cwd.as_ptr()),
            SW_SHOWNORMAL,
        )
    };
    if (res2.0 as isize) <= 32 {
        Err("Unable to launch terminal".to_string())
    } else {
        Ok(())
    }
}

pub fn delete_files(hwnd: HWND, paths: &[PathBuf], permanent: bool) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    let from = to_double_null_paths(paths);
    let flags = if permanent {
        0u16
    } else {
        FOF_ALLOWUNDO.0 as u16
    };

    let mut op = SHFILEOPSTRUCTW {
        hwnd,
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        pTo: PCWSTR::null(),
        fFlags: flags,
        ..Default::default()
    };

    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 && !op.fAnyOperationsAborted.as_bool() {
        Err(format!("Delete failed (Win32 error {code})"))
    } else {
        Ok(())
    }
}

pub fn transfer_files(
    hwnd: HWND,
    sources: &[PathBuf],
    target_dir: &Path,
    is_move: bool,
) -> Result<(), String> {
    shell_transfer(hwnd, sources, target_dir, is_move)
}

pub(crate) fn shell_transfer(
    hwnd: HWND,
    sources: &[PathBuf],
    target_dir: &Path,
    is_move: bool,
) -> Result<(), String> {
    if sources.is_empty() {
        return Ok(());
    }
    let from = to_double_null_paths(sources);
    let to = to_double_null_paths(&[target_dir.to_path_buf()]);

    let mut op = SHFILEOPSTRUCTW {
        hwnd,
        wFunc: if is_move { FO_MOVE } else { FO_COPY },
        pFrom: PCWSTR(from.as_ptr()),
        pTo: PCWSTR(to.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_RENAMEONCOLLISION | FOF_NOCONFIRMMKDIR).0 as u16,
        ..Default::default()
    };

    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 && !op.fAnyOperationsAborted.as_bool() {
        Err(format!("Transfer failed (Win32 error {code})"))
    } else {
        Ok(())
    }
}

fn validate_filename(name: &str) -> Result<&str, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err("Name cannot be empty.".to_string());
    }
    const INVALID: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
    if trimmed
        .chars()
        .any(|c| INVALID.contains(&c) || c.is_control())
    {
        return Err("Name contains invalid Windows filename characters.".to_string());
    }
    Ok(trimmed)
}

pub fn rename_item(from: &Path, new_name: &str) -> Result<PathBuf, String> {
    let clean = validate_filename(new_name)?;
    let parent = from
        .parent()
        .ok_or_else(|| "Cannot rename root path.".to_string())?;
    let target = parent.join(clean);
    if target == from {
        return Ok(target);
    }
    if target.exists() {
        return Err(format!("'{}' already exists.", clean));
    }
    std::fs::rename(from, &target).map_err(|e| format!("Rename failed: {e}"))?;
    Ok(target)
}

pub fn create_folder(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let clean = validate_filename(name)?;
    let target = dir.join(clean);
    if target.exists() {
        return Err(format!("Folder '{}' already exists.", clean));
    }
    std::fs::create_dir(&target).map_err(|e| format!("Create folder failed: {e}"))?;
    Ok(target)
}

pub fn create_empty_file(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let clean = validate_filename(name)?;
    let target = dir.join(clean);
    if target.exists() {
        return Err(format!("File '{}' already exists.", clean));
    }
    std::fs::File::create(&target).map_err(|e| format!("Create file failed: {e}"))?;
    Ok(target)
}

/// Opens Windows Explorer with `path` selected in its parent folder.
pub fn reveal_in_explorer(path: &Path) -> Result<(), String> {
    let verb = to_wide_null(OsStr::new("open"));
    let exe = to_wide_null(OsStr::new("explorer.exe"));
    let arg_str = format!("/select,\"{}\"", path.display());
    let args = to_wide_null(OsStr::new(&arg_str));
    let res = unsafe {
        ShellExecuteW(
            HWND::default(),
            PCWSTR(verb.as_ptr()),
            PCWSTR(exe.as_ptr()),
            PCWSTR(args.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as isize) <= 32 {
        Err("Failed to open Windows Explorer.".to_string())
    } else {
        Ok(())
    }
}

/// Displays the native classic Windows `IContextMenu` popup on demand for 3rd-party shell
/// extensions (7-Zip, Git, VS Code, etc.) without slowing down SnappyExplorer's primary right-click.
/// Falls back cleanly to `reveal_in_explorer` if any COM interface fails.
pub fn show_classic_shell_menu(
    hwnd: HWND,
    path: &Path,
    screen_x: i32,
    screen_y: i32,
) -> Result<(), String> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        IContextMenu, IShellFolder, SHBindToParent, SHParseDisplayName, CMF_NORMAL,
        CMINVOKECOMMANDINFO,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreatePopupMenu, DestroyMenu, TrackPopupMenuEx, TPM_LEFTALIGN, TPM_RETURNCMD,
        TPM_RIGHTBUTTON, TPM_TOPALIGN,
    };

    const ID_CMD_FIRST: u32 = 1;
    const ID_CMD_LAST: u32 = 0x7FFF;

    let path_w = to_wide_null(path.as_os_str());
    let mut pidl_abs: *mut ITEMIDLIST = std::ptr::null_mut();
    let parse_ok =
        unsafe { SHParseDisplayName(PCWSTR(path_w.as_ptr()), None, &mut pidl_abs, 0, None) };
    if parse_ok.is_err() || pidl_abs.is_null() {
        return reveal_in_explorer(path);
    }

    let mut pidl_child: *mut ITEMIDLIST = std::ptr::null_mut();
    let folder_res: windows::core::Result<IShellFolder> =
        unsafe { SHBindToParent(pidl_abs, Some(&mut pidl_child)) };
    let Ok(folder) = folder_res else {
        unsafe { CoTaskMemFree(Some(pidl_abs.cast())) };
        return reveal_in_explorer(path);
    };
    if pidl_child.is_null() {
        unsafe { CoTaskMemFree(Some(pidl_abs.cast())) };
        return reveal_in_explorer(path);
    }

    let child_arr = [pidl_child as *const ITEMIDLIST];
    let ctx_res: windows::core::Result<IContextMenu> =
        unsafe { folder.GetUIObjectOf(hwnd, &child_arr, None) };
    let Ok(ctx) = ctx_res else {
        unsafe { CoTaskMemFree(Some(pidl_abs.cast())) };
        return reveal_in_explorer(path);
    };

    let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
        unsafe { CoTaskMemFree(Some(pidl_abs.cast())) };
        return reveal_in_explorer(path);
    };

    let q_res = unsafe { ctx.QueryContextMenu(hmenu, 0, ID_CMD_FIRST, ID_CMD_LAST, CMF_NORMAL) };
    if q_res.is_ok() {
        let cmd = unsafe {
            TrackPopupMenuEx(
                hmenu,
                (TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RIGHTBUTTON).0,
                screen_x,
                screen_y,
                hwnd,
                None,
            )
        };
        if cmd.0 > 0 && (cmd.0 as u32) >= ID_CMD_FIRST {
            let offset = (cmd.0 as u32 - ID_CMD_FIRST) as usize;
            let invoke = CMINVOKECOMMANDINFO {
                cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
                hwnd,
                lpVerb: windows::core::PCSTR(offset as *const u8),
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            let _ = unsafe { ctx.InvokeCommand(&invoke) };
        }
    }

    unsafe {
        let _ = DestroyMenu(hmenu);
        CoTaskMemFree(Some(pidl_abs.cast()));
    }
    Ok(())
}

/// Returns `true` if the current process token is elevated (running as Administrator).
pub fn is_process_elevated() -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut ret_len: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

/// Relaunches the current SnappyExplorer executable elevated via UAC (`runas`).
/// Passes `--new-instance` so the elevated window does not forward to the non-elevated instance.
pub fn relaunch_as_administrator(dir: Option<&Path>) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("Cannot locate executable: {e}"))?;
    let exe_w = to_wide_null(exe.as_os_str());
    let verb_w = to_wide_null(OsStr::new("runas"));
    let real_dir = dir.filter(|p| p.exists());
    let args_str = match real_dir {
        Some(p) => format!("--new-instance \"{}\"", p.display()),
        None => "--new-instance".to_string(),
    };
    let args_w = to_wide_null(OsStr::new(&args_str));
    let cwd_w = real_dir.map(|p| to_wide_null(p.as_os_str()));

    let res = unsafe {
        ShellExecuteW(
            HWND::default(),
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(exe_w.as_ptr()),
            PCWSTR(args_w.as_ptr()),
            cwd_w
                .as_ref()
                .map(|w| PCWSTR(w.as_ptr()))
                .unwrap_or(PCWSTR::null()),
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as isize) > 32 {
        Ok(())
    } else {
        Err("Administrator launch was cancelled or blocked.".to_string())
    }
}

/// Configures and starts (or stops and resets to manual) the optional `SnappyExplorerIndex`
/// Windows Service via a single UAC prompt.
pub fn manage_index_service_elevated(enable_and_start: bool) -> Result<(), String> {
    let verb_w = to_wide_null(OsStr::new("runas"));
    let cmd_w = to_wide_null(OsStr::new("cmd.exe"));
    let args_str = if enable_and_start {
        "/c sc config SnappyExplorerIndex start= auto && sc start SnappyExplorerIndex"
    } else {
        "/c sc stop SnappyExplorerIndex & sc config SnappyExplorerIndex start= demand"
    };
    let args_w = to_wide_null(OsStr::new(args_str));

    let res = unsafe {
        ShellExecuteW(
            HWND::default(),
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(cmd_w.as_ptr()),
            PCWSTR(args_w.as_ptr()),
            PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::SW_HIDE,
        )
    };
    if (res.0 as isize) > 32 {
        Ok(())
    } else {
        Err("Service elevation was cancelled or blocked.".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_windows_filenames() {
        assert!(validate_filename("notes.txt").is_ok());
        assert!(validate_filename("bad:name.txt").is_err());
        assert!(validate_filename("   ").is_err());
    }

    #[test]
    fn detects_elevation_status_without_error() {
        let _elevated: bool = is_process_elevated();
    }

    #[test]
    fn queries_native_icontextmenu_for_real_file_and_dir() {
        use windows::Win32::System::Com::{
            CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED,
        };
        use windows::Win32::UI::Shell::Common::ITEMIDLIST;
        use windows::Win32::UI::Shell::{
            IContextMenu, IShellFolder, SHBindToParent, SHParseDisplayName, CMF_NORMAL,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            CreatePopupMenu, DestroyMenu, GetMenuItemCount,
        };

        let dir = std::env::temp_dir().join(format!("snappy_ctx_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let file = dir.join("sample.txt");
        std::fs::write(&file, b"hello").expect("write");

        unsafe {
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            assert!(hr.is_ok() || hr.0 == 0x00000001 || hr.0 == -2147417850_i32); // S_OK, S_FALSE, RPC_E_CHANGED_MODE

            for target in [&file, &dir] {
                let path_w = to_wide_null(target.as_os_str());
                let mut pidl_abs: *mut ITEMIDLIST = std::ptr::null_mut();
                SHParseDisplayName(PCWSTR(path_w.as_ptr()), None, &mut pidl_abs, 0, None)
                    .expect("SHParseDisplayName");
                assert!(!pidl_abs.is_null());

                let mut pidl_child: *mut ITEMIDLIST = std::ptr::null_mut();
                let folder: IShellFolder =
                    SHBindToParent(pidl_abs, Some(&mut pidl_child)).expect("SHBindToParent");
                assert!(!pidl_child.is_null());

                let child_arr = [pidl_child as *const ITEMIDLIST];
                let ctx: IContextMenu = folder
                    .GetUIObjectOf(HWND::default(), &child_arr, None)
                    .expect("GetUIObjectOf IContextMenu");
                let hmenu = CreatePopupMenu().expect("CreatePopupMenu");
                ctx.QueryContextMenu(hmenu, 0, 1, 0x7FFF, CMF_NORMAL)
                    .expect("QueryContextMenu");
                let count = GetMenuItemCount(hmenu);
                let _ = DestroyMenu(hmenu);
                CoTaskMemFree(Some(pidl_abs.cast()));
                assert!(
                    count > 0,
                    "expected native IContextMenu items for {}",
                    target.display()
                );
            }

            if hr.is_ok() || hr.0 == 0x00000001 {
                CoUninitialize();
            }
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
