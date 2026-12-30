use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Storage::FileSystem::{
    FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
    FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    FILE_NOTIFY_CHANGE_SIZE,
};
use windows::Win32::System::Threading::{
    CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects, INFINITE,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

struct WatchCmd {
    path: PathBuf,
}

/// Zero-CPU kernel event-driven folder watcher (`FindFirstChangeNotificationW`).
/// Coalesces rapid filesystem bursts (160 ms debounce) and wakes the Win32 UI loop cleanly.
pub struct DirWatcher {
    cmd_tx: Option<Sender<WatchCmd>>,
    wake_event: isize,
    changed_rx: Receiver<PathBuf>,
}

impl DirWatcher {
    pub fn spawn(notify_hwnd: HWND, notify_msg: u32) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<WatchCmd>();
        let (changed_tx, changed_rx) = mpsc::channel::<PathBuf>();

        let wake_handle = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
            .expect("CreateEventW failed");
        let wake_raw = wake_handle.0 as isize;
        let hwnd_raw = notify_hwnd.0 as isize;

        let _ = thread::Builder::new()
            .name("snappy-dir-watcher".to_string())
            .spawn(move || {
                let wake_ev = HANDLE(wake_raw as *mut _);
                let mut current_path: Option<PathBuf> = None;
                let mut watch_handle: HANDLE = INVALID_HANDLE_VALUE;
                let mut last_notify = Instant::now() - Duration::from_secs(10);

                'outer: loop {
                    // Drain any queued path updates (always keep the newest path).
                    // Exit cleanly if sender was dropped.
                    let mut path_changed = false;
                    loop {
                        match cmd_rx.try_recv() {
                            Ok(cmd) => {
                                if current_path.as_ref() != Some(&cmd.path) {
                                    current_path = Some(cmd.path);
                                    path_changed = true;
                                }
                            }
                            Err(TryRecvError::Empty) => break,
                            Err(TryRecvError::Disconnected) => break 'outer,
                        }
                    }

                    unsafe {
                        let _ = ResetEvent(wake_ev);
                    }

                    if path_changed {
                        if watch_handle != INVALID_HANDLE_VALUE {
                            unsafe {
                                let _ = FindCloseChangeNotification(watch_handle);
                            }
                            watch_handle = INVALID_HANDLE_VALUE;
                        }
                        if let Some(ref p) = current_path {
                            let wide: Vec<u16> = OsStr::new(p.as_os_str())
                                .encode_wide()
                                .chain(std::iter::once(0))
                                .collect();
                            let flags = FILE_NOTIFY_CHANGE_FILE_NAME
                                | FILE_NOTIFY_CHANGE_DIR_NAME
                                | FILE_NOTIFY_CHANGE_SIZE
                                | FILE_NOTIFY_CHANGE_LAST_WRITE;
                            if let Ok(h) = unsafe {
                                FindFirstChangeNotificationW(PCWSTR(wide.as_ptr()), false, flags)
                            } {
                                if h != INVALID_HANDLE_VALUE {
                                    watch_handle = h;
                                }
                            }
                        }
                    }

                    if watch_handle == INVALID_HANDLE_VALUE {
                        // Wait cleanly until a valid watch path or shutdown arrives.
                        let handles = [wake_ev];
                        let wait = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
                        if wait != WAIT_OBJECT_0 {
                            break;
                        }
                        continue;
                    }

                    let handles = [wake_ev, watch_handle];
                    let wait = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };

                    if wait == WAIT_OBJECT_0 {
                        // Path update or shutdown signal — handled at top of loop.
                        continue;
                    } else if wait.0 == WAIT_OBJECT_0.0 + 1 {
                        // Kernel signaled a directory change! Debounce rapid bursts cleanly.
                        let _ = unsafe { FindNextChangeNotification(watch_handle) };
                        if last_notify.elapsed() >= Duration::from_millis(160) {
                            last_notify = Instant::now();
                            if let Some(ref p) = current_path {
                                let _ = changed_tx.send(p.clone());
                                if hwnd_raw != 0 {
                                    unsafe {
                                        let _ = PostMessageW(
                                            HWND(hwnd_raw as *mut _),
                                            notify_msg,
                                            WPARAM(0),
                                            LPARAM(0),
                                        );
                                    }
                                }
                            }
                        }
                    } else {
                        break;
                    }
                }

                unsafe {
                    if watch_handle != INVALID_HANDLE_VALUE {
                        let _ = FindCloseChangeNotification(watch_handle);
                    }
                    let _ = CloseHandle(wake_ev);
                }
            });

        Self {
            cmd_tx: Some(cmd_tx),
            wake_event: wake_raw,
            changed_rx,
        }
    }

    pub fn watch(&self, path: PathBuf) {
        if let Some(tx) = &self.cmd_tx {
            let _ = tx.send(WatchCmd { path });
            unsafe {
                let _ = SetEvent(HANDLE(self.wake_event as *mut _));
            }
        }
    }

    pub fn drain_changed(&self) -> Option<PathBuf> {
        let mut latest = None;
        while let Ok(p) = self.changed_rx.try_recv() {
            latest = Some(p);
        }
        latest
    }
}

impl Drop for DirWatcher {
    fn drop(&mut self) {
        // Drop sender BEFORE signaling so the worker sees TryRecvError::Disconnected and exits.
        drop(self.cmd_tx.take());
        unsafe {
            let _ = SetEvent(HANDLE(self.wake_event as *mut _));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watches_initial_directory_and_exits_cleanly() {
        let dir = std::env::temp_dir().join(format!("snappy_watcher_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");

        let watcher = DirWatcher::spawn(HWND::default(), 0);
        watcher.watch(dir.clone());
        thread::sleep(Duration::from_millis(80));

        std::fs::write(dir.join("ping.txt"), b"hi").expect("write");
        let mut detected = false;
        for _ in 0..40 {
            if watcher.drain_changed().is_some() {
                detected = true;
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert!(detected, "expected DirWatcher to detect file creation");
        drop(watcher);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
