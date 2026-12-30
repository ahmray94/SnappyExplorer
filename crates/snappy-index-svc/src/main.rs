use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::Duration;

use snappy_fs::enumerate_drives;
use snappy_index::{
    run_pipe_server, wake_pipe_server, MultiVolumeIndex, NtfsVolumeIndex, INDEX_PIPE_NAME,
};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::System::Services::{
    RegisterServiceCtrlHandlerExW, SetServiceStatus, StartServiceCtrlDispatcherW,
    SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_CONTROL_INTERROGATE,
    SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP, SERVICE_RUNNING, SERVICE_START_PENDING,
    SERVICE_STATUS, SERVICE_STATUS_HANDLE, SERVICE_STOPPED, SERVICE_STOP_PENDING,
    SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
};

const SERVICE_NAME: &str = "SnappyExplorerIndex";
const ERROR_CALL_NOT_IMPLEMENTED: u32 = 120;

static STATUS_HANDLE: AtomicIsize = AtomicIsize::new(0);
static STOP_FLAG: AtomicBool = AtomicBool::new(false);

fn wide_z(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--console") {
        let stop = Arc::new(AtomicBool::new(false));
        if let Err(e) = run_service_body(INDEX_PIPE_NAME.to_string(), None, stop) {
            eprintln!("snappy-index-svc failed: {e}");
            std::process::exit(1);
        }
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "--test-pipe") {
        let pipe_name = args
            .get(pos + 1)
            .cloned()
            .unwrap_or_else(|| INDEX_PIPE_NAME.to_string());
        let seed_dir = args
            .iter()
            .position(|a| a == "--seed-dir")
            .and_then(|i| args.get(i + 1))
            .map(PathBuf::from);
        let stop = Arc::new(AtomicBool::new(false));
        if let Err(e) = run_service_body(pipe_name, seed_dir, stop) {
            eprintln!("snappy-index-svc test pipe failed: {e}");
            std::process::exit(1);
        }
        return;
    }

    let mut name_w = wide_z(SERVICE_NAME);
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: PWSTR(name_w.as_mut_ptr()),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];

    let res = unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
    if res.is_err() {
        eprintln!(
            "StartServiceCtrlDispatcherW failed. Run with --console or install as a Windows Service ({SERVICE_NAME})."
        );
        std::process::exit(1);
    }
}

fn report_status(current_state: windows::Win32::System::Services::SERVICE_STATUS_CURRENT_STATE) {
    let raw = STATUS_HANDLE.load(Ordering::Relaxed);
    if raw == 0 {
        return;
    }
    let controls_accepted = if current_state == SERVICE_RUNNING {
        SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
    } else {
        0
    };
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: current_state,
        dwControlsAccepted: controls_accepted,
        dwWin32ExitCode: 0,
        dwServiceSpecificExitCode: 0,
        dwCheckPoint: 0,
        dwWaitHint: 2000,
    };
    unsafe {
        let _ = SetServiceStatus(SERVICE_STATUS_HANDLE(raw as *mut c_void), &status);
    }
}

unsafe extern "system" fn service_ctrl_handler(
    control: u32,
    _event_type: u32,
    _event_data: *mut c_void,
    _context: *mut c_void,
) -> u32 {
    match control {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            STOP_FLAG.store(true, Ordering::SeqCst);
            report_status(SERVICE_STOP_PENDING);
            wake_pipe_server(INDEX_PIPE_NAME);
            0
        }
        SERVICE_CONTROL_INTERROGATE => 0,
        _ => ERROR_CALL_NOT_IMPLEMENTED,
    }
}

unsafe extern "system" fn service_main(_argc: u32, _argv: *mut PWSTR) {
    let name_w = wide_z(SERVICE_NAME);
    let Ok(handle) =
        RegisterServiceCtrlHandlerExW(PCWSTR(name_w.as_ptr()), Some(service_ctrl_handler), None)
    else {
        return;
    };
    STATUS_HANDLE.store(handle.0 as isize, Ordering::SeqCst);
    STOP_FLAG.store(false, Ordering::SeqCst);

    report_status(SERVICE_START_PENDING);
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bridge = Arc::clone(&stop);
    let bridge = thread::spawn(move || {
        while !stop_bridge.load(Ordering::Relaxed) {
            if STOP_FLAG.load(Ordering::Relaxed) {
                stop_bridge.store(true, Ordering::SeqCst);
                wake_pipe_server(INDEX_PIPE_NAME);
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
    });

    report_status(SERVICE_RUNNING);
    let _ = run_service_body(INDEX_PIPE_NAME.to_string(), None, Arc::clone(&stop));
    stop.store(true, Ordering::SeqCst);
    let _ = bridge.join();
    report_status(SERVICE_STOPPED);
}

fn run_service_body(
    pipe_name: String,
    seed_dir: Option<PathBuf>,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    let index = Arc::new(RwLock::new(MultiVolumeIndex::default()));

    if let Some(dir) = seed_dir {
        let vol = NtfsVolumeIndex::build_from_directory_for_test(&dir)?;
        if let Ok(mut guard) = index.write() {
            guard.insert(vol);
        }
        return run_pipe_server(&pipe_name, index, stop);
    }

    // Background indexer + USN delta poller so the named pipe responds immediately.
    let bg_index = Arc::clone(&index);
    let bg_stop = Arc::clone(&stop);
    let poller = thread::Builder::new()
        .name("snappy-usn-poller".to_string())
        .spawn(move || {
            for drv in enumerate_drives() {
                if bg_stop.load(Ordering::Relaxed) {
                    return;
                }
                let Some(drive_ch) = drv
                    .letter
                    .chars()
                    .next()
                    .filter(|c| c.is_ascii_alphabetic())
                else {
                    continue;
                };
                if let Ok(vol) = NtfsVolumeIndex::build_from_volume(drive_ch) {
                    if let Ok(mut guard) = bg_index.write() {
                        guard.insert(vol);
                    }
                }
            }

            while !bg_stop.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(1500));
                if bg_stop.load(Ordering::Relaxed) {
                    break;
                }
                if let Ok(mut guard) = bg_index.write() {
                    let _ = guard.poll_all_deltas();
                }
            }
        })
        .map_err(|e| format!("Failed to spawn USN poller: {e}"))?;

    let res = run_pipe_server(&pipe_name, index, Arc::clone(&stop));
    stop.store(true, Ordering::SeqCst);
    let _ = poller.join();
    res
}
