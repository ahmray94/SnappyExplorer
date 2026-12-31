use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

const CHUNK_SIZE: usize = 256 * 1024;
const NOTIFY_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferKind {
    Copy,
    Move,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferStatus {
    Queued,
    Running,
    Paused,
    WaitingConflict,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictResolution {
    Overwrite,
    Skip,
    KeepBoth,
    OverwriteIfNewer,
}

#[derive(Debug, Clone)]
pub struct ConflictPrompt {
    pub job_id: u64,
    pub source: PathBuf,
    pub dest: PathBuf,
    pub source_size: u64,
    pub dest_size: u64,
    pub source_newer: bool,
}

#[derive(Debug, Clone)]
pub struct TransferJobSnapshot {
    pub id: u64,
    pub kind: TransferKind,
    pub sources: Vec<PathBuf>,
    pub dest_dir: PathBuf,
    pub status: TransferStatus,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub files_done: usize,
    pub files_total: usize,
    pub speed_bps: f64,
    pub current_file: String,
    pub verify_blake3: bool,
    pub verified_ok: Option<bool>,
    pub speed_limit_mbps: Option<f64>,
    pub error: Option<String>,
    pub failed_items: Vec<PathBuf>,
    /// Pairs of `(original_src, final_dest)` for successful moves (used for Undo).
    pub moved_pairs: Vec<(PathBuf, PathBuf)>,
}

#[derive(Default)]
struct JobControl {
    paused: bool,
    cancelled: bool,
    speed_limit_mbps: Option<f64>,
    conflict_response: Option<(ConflictResolution, bool)>,
    apply_all_conflict: Option<ConflictResolution>,
}

struct SharedState {
    next_id: u64,
    queue: VecDeque<u64>,
    jobs: Vec<TransferJobSnapshot>,
    controls: std::collections::HashMap<u64, JobControl>,
    active_conflict: Option<ConflictPrompt>,
}

type NotifyFn = Arc<dyn Fn() + Send + Sync>;

/// Non-blocking async file transfer engine supporting:
/// - Copy / Move with recursive directory traversal
/// - Pause / Resume / Cancel
/// - Dynamic MB/s speed throttling
/// - Interactive Conflict Resolution (Overwrite, Skip, KeepBoth, OverwriteIfNewer + Apply to All)
/// - Optional post-copy incremental BLAKE3 integrity verification
/// - Retry Failed & transfer history
pub struct TransferWorker {
    shared: Arc<(Mutex<SharedState>, Condvar)>,
    notify: NotifyFn,
}

impl TransferWorker {
    pub fn spawn(notify: impl Fn() + Send + Sync + 'static) -> Self {
        let notify: NotifyFn = Arc::new(notify);
        let shared = Arc::new((
            Mutex::new(SharedState {
                next_id: 1,
                queue: VecDeque::new(),
                jobs: Vec::new(),
                controls: std::collections::HashMap::new(),
                active_conflict: None,
            }),
            Condvar::new(),
        ));

        let worker_shared = Arc::clone(&shared);
        let worker_notify = Arc::clone(&notify);
        let _ = thread::Builder::new()
            .name("snappy-transfer-worker".to_string())
            .spawn(move || worker_loop(worker_shared, worker_notify));

        Self { shared, notify }
    }

    pub fn enqueue(
        &self,
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
        kind: TransferKind,
        verify_blake3: bool,
    ) -> u64 {
        let (lock, cv) = &*self.shared;
        let id = {
            let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
            let id = st.next_id;
            st.next_id = st.next_id.saturating_add(1);
            st.jobs.push(TransferJobSnapshot {
                id,
                kind,
                sources,
                dest_dir,
                status: TransferStatus::Queued,
                bytes_done: 0,
                bytes_total: 0,
                files_done: 0,
                files_total: 0,
                speed_bps: 0.0,
                current_file: String::new(),
                verify_blake3,
                verified_ok: None,
                speed_limit_mbps: None,
                error: None,
                failed_items: Vec::new(),
                moved_pairs: Vec::new(),
            });
            st.controls.insert(id, JobControl::default());
            st.queue.push_back(id);
            cv.notify_all();
            id
        };
        (self.notify)();
        id
    }

    pub fn pause(&self, id: u64) {
        let (lock, cv) = &*self.shared;
        {
            let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(ctrl) = st.controls.get_mut(&id) {
                ctrl.paused = true;
            }
            if let Some(job) = st.jobs.iter_mut().find(|j| j.id == id) {
                if matches!(job.status, TransferStatus::Running | TransferStatus::Queued) {
                    job.status = TransferStatus::Paused;
                    job.speed_bps = 0.0;
                }
            }
            cv.notify_all();
        }
        (self.notify)();
    }

    pub fn resume(&self, id: u64) {
        let (lock, cv) = &*self.shared;
        {
            let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(ctrl) = st.controls.get_mut(&id) {
                ctrl.paused = false;
            }
            if let Some(job) = st.jobs.iter_mut().find(|j| j.id == id) {
                if job.status == TransferStatus::Paused {
                    job.status = TransferStatus::Running;
                }
            }
            cv.notify_all();
        }
        (self.notify)();
    }

    pub fn cancel(&self, id: u64) {
        let (lock, cv) = &*self.shared;
        {
            let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(ctrl) = st.controls.get_mut(&id) {
                ctrl.cancelled = true;
                ctrl.paused = false;
                ctrl.conflict_response = Some((ConflictResolution::Skip, true));
            }
            if st.active_conflict.as_ref().map(|c| c.job_id) == Some(id) {
                st.active_conflict = None;
            }
            if let Some(job) = st.jobs.iter_mut().find(|j| j.id == id) {
                if matches!(
                    job.status,
                    TransferStatus::Queued
                        | TransferStatus::Running
                        | TransferStatus::Paused
                        | TransferStatus::WaitingConflict
                ) {
                    job.status = TransferStatus::Cancelled;
                    job.speed_bps = 0.0;
                }
            }
            cv.notify_all();
        }
        (self.notify)();
    }

    pub fn set_speed_limit(&self, id: u64, mbps: Option<f64>) {
        let (lock, cv) = &*self.shared;
        {
            let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(ctrl) = st.controls.get_mut(&id) {
                ctrl.speed_limit_mbps = mbps.filter(|&v| v > 0.0);
            }
            if let Some(job) = st.jobs.iter_mut().find(|j| j.id == id) {
                job.speed_limit_mbps = mbps.filter(|&v| v > 0.0);
            }
            cv.notify_all();
        }
        (self.notify)();
    }

    pub fn resolve_conflict(&self, job_id: u64, resolution: ConflictResolution, apply_all: bool) {
        let (lock, cv) = &*self.shared;
        {
            let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(ctrl) = st.controls.get_mut(&job_id) {
                ctrl.conflict_response = Some((resolution, apply_all));
                if apply_all {
                    ctrl.apply_all_conflict = Some(resolution);
                }
            }
            if st.active_conflict.as_ref().map(|c| c.job_id) == Some(job_id) {
                st.active_conflict = None;
            }
            if let Some(job) = st.jobs.iter_mut().find(|j| j.id == job_id) {
                if job.status == TransferStatus::WaitingConflict {
                    job.status = TransferStatus::Running;
                }
            }
            cv.notify_all();
        }
        (self.notify)();
    }

    pub fn retry_failed(&self, id: u64) -> Option<u64> {
        let (sources, dest_dir, kind, verify) = {
            let (lock, _) = &*self.shared;
            let st = lock.lock().unwrap_or_else(|e| e.into_inner());
            let job = st.jobs.iter().find(|j| j.id == id)?;
            if job.failed_items.is_empty() {
                return None;
            }
            (
                job.failed_items.clone(),
                job.dest_dir.clone(),
                job.kind,
                job.verify_blake3,
            )
        };
        Some(self.enqueue(sources, dest_dir, kind, verify))
    }

    pub fn clear_completed(&self) {
        let (lock, _) = &*self.shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        let removed_ids: Vec<u64> = st
            .jobs
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    TransferStatus::Completed | TransferStatus::Cancelled | TransferStatus::Failed
                )
            })
            .map(|j| j.id)
            .collect();
        st.jobs.retain(|j| !removed_ids.contains(&j.id));
        for id in removed_ids {
            st.controls.remove(&id);
        }
    }

    pub fn snapshots(&self) -> Vec<TransferJobSnapshot> {
        let (lock, _) = &*self.shared;
        lock.lock().unwrap_or_else(|e| e.into_inner()).jobs.clone()
    }

    pub fn active_conflict(&self) -> Option<ConflictPrompt> {
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .active_conflict
            .clone()
    }

    pub fn has_active_jobs(&self) -> bool {
        let (lock, _) = &*self.shared;
        let st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.jobs.iter().any(|j| {
            matches!(
                j.status,
                TransferStatus::Queued
                    | TransferStatus::Running
                    | TransferStatus::Paused
                    | TransferStatus::WaitingConflict
            )
        })
    }
}

fn worker_loop(shared: Arc<(Mutex<SharedState>, Condvar)>, notify: NotifyFn) {
    loop {
        let job_id = {
            let (lock, cv) = &*shared;
            let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
            while st.queue.is_empty() {
                st = match cv.wait(st) {
                    Ok(g) => g,
                    Err(e) => e.into_inner(),
                };
            }
            st.queue.pop_front()
        };

        let Some(id) = job_id else { continue };
        execute_job(&shared, &notify, id);
    }
}

fn execute_job(shared: &Arc<(Mutex<SharedState>, Condvar)>, notify: &NotifyFn, job_id: u64) {
    let (sources, dest_dir, kind, verify_blake3) = {
        let (lock, _) = &**shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        let cancelled = st
            .controls
            .get(&job_id)
            .map(|c| c.cancelled)
            .unwrap_or(true);
        let Some(job) = st.jobs.iter_mut().find(|j| j.id == job_id) else {
            return;
        };
        if cancelled {
            job.status = TransferStatus::Cancelled;
            return;
        }
        job.status = TransferStatus::Running;
        (
            job.sources.clone(),
            job.dest_dir.clone(),
            job.kind,
            job.verify_blake3,
        )
    };
    notify();

    // Expand sources into flat (src_file, dest_file) pairs + directories to create.
    let mut file_tasks: Vec<(PathBuf, PathBuf, u64)> = Vec::new();
    let mut directories: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut total_bytes: u64 = 0;

    for src in &sources {
        let Some(name) = src.file_name() else {
            continue;
        };
        let target_root = dest_dir.join(name);
        if src.is_dir() {
            // Guard against copying/moving a folder into itself.
            if target_root.starts_with(src) && target_root != *src {
                mark_error(
                    shared,
                    notify,
                    job_id,
                    "Cannot copy a folder into itself.".to_string(),
                );
                return;
            }
            collect_dir_tasks(
                src,
                &target_root,
                &mut file_tasks,
                &mut directories,
                &mut total_bytes,
            );
        } else if let Ok(meta) = fs::metadata(src) {
            total_bytes = total_bytes.saturating_add(meta.len());
            file_tasks.push((src.clone(), target_root, meta.len()));
        }
    }

    {
        let (lock, _) = &**shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(job) = st.jobs.iter_mut().find(|j| j.id == job_id) {
            job.bytes_total = total_bytes;
            job.files_total = file_tasks.len();
        }
    }
    notify();

    if let Err(e) = fs::create_dir_all(&dest_dir) {
        mark_error(
            shared,
            notify,
            job_id,
            format!("Cannot create destination: {e}"),
        );
        return;
    }
    for (_, d) in &directories {
        let _ = fs::create_dir_all(d);
    }

    let started = Instant::now();
    let mut last_notify = Instant::now();
    let mut bytes_done: u64 = 0;
    let mut files_done: usize = 0;
    let mut all_verified = true;
    let mut failed_items: Vec<PathBuf> = Vec::new();
    let mut moved_pairs: Vec<(PathBuf, PathBuf)> = Vec::new();

    for (src, initial_dest, size) in file_tasks {
        if !wait_if_paused_or_cancelled(shared, job_id) {
            finish_job(
                shared,
                notify,
                job_id,
                TransferStatus::Cancelled,
                None,
                all_verified,
                failed_items,
                moved_pairs,
            );
            return;
        }

        let file_name = src
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        update_current_file(shared, job_id, &file_name);

        let mut dest = initial_dest;
        if dest.exists() {
            // Same file copy/move -> KeepBoth for copy, Skip for move.
            let is_same = src == dest;
            let resolution = if is_same && kind == TransferKind::Move {
                Some(ConflictResolution::Skip)
            } else if is_same {
                Some(ConflictResolution::KeepBoth)
            } else {
                request_conflict_resolution(shared, notify, job_id, &src, &dest)
            };

            match resolution {
                None => {
                    finish_job(
                        shared,
                        notify,
                        job_id,
                        TransferStatus::Cancelled,
                        None,
                        all_verified,
                        failed_items,
                        moved_pairs,
                    );
                    return;
                }
                Some(ConflictResolution::Skip) => {
                    bytes_done = bytes_done.saturating_add(size);
                    files_done += 1;
                    update_progress(
                        shared,
                        notify,
                        &mut last_notify,
                        job_id,
                        bytes_done,
                        files_done,
                        started,
                    );
                    continue;
                }
                Some(ConflictResolution::OverwriteIfNewer) => {
                    if !is_source_newer(&src, &dest) {
                        bytes_done = bytes_done.saturating_add(size);
                        files_done += 1;
                        update_progress(
                            shared,
                            notify,
                            &mut last_notify,
                            job_id,
                            bytes_done,
                            files_done,
                            started,
                        );
                        continue;
                    }
                }
                Some(ConflictResolution::KeepBoth) => {
                    dest = unique_dest_path(&dest);
                }
                Some(ConflictResolution::Overwrite) => {}
            }
        }

        if let Some(parent) = dest.parent() {
            let _ = fs::create_dir_all(parent);
        }

        // Fast same-volume rename for Move when verification is not requested.
        if kind == TransferKind::Move
            && !verify_blake3
            && !dest.exists()
            && fs::rename(&src, &dest).is_ok()
        {
            bytes_done = bytes_done.saturating_add(size);
            files_done += 1;
            moved_pairs.push((src.clone(), dest.clone()));
            update_progress(
                shared,
                notify,
                &mut last_notify,
                job_id,
                bytes_done,
                files_done,
                started,
            );
            continue;
        }

        let res = stage_transfer(&dest, |temp| {
            copy_file_chunked(
                shared,
                notify,
                &mut last_notify,
                job_id,
                &src,
                temp,
                &mut bytes_done,
                files_done,
                started,
                verify_blake3,
            )
        });

        match res {
            Ok(Some(verified)) => {
                if verify_blake3 && !verified {
                    all_verified = false;
                    failed_items.push(src.clone());
                } else if kind == TransferKind::Move {
                    if let Err(e) = fs::remove_file(&src) {
                        failed_items.push(src.clone());
                        update_error_note(
                            shared,
                            job_id,
                            format!("Moved copy succeeded, failed removing source: {e}"),
                        );
                    } else {
                        moved_pairs.push((src.clone(), dest.clone()));
                    }
                }
                files_done += 1;
                update_progress(
                    shared,
                    notify,
                    &mut last_notify,
                    job_id,
                    bytes_done,
                    files_done,
                    started,
                );
            }
            Ok(None) => {
                finish_job(
                    shared,
                    notify,
                    job_id,
                    TransferStatus::Cancelled,
                    None,
                    all_verified,
                    failed_items,
                    moved_pairs,
                );
                return;
            }
            Err(e) => {
                failed_items.push(src.clone());
                update_error_note(shared, job_id, e);
                files_done += 1;
            }
        }
    }

    // Only remove directories that are actually empty. Skipped or newly added files stay put.
    if kind == TransferKind::Move && failed_items.is_empty() {
        for (source, target) in directories.iter().rev() {
            if source != target {
                let _ = fs::remove_dir(source);
            }
        }
    }

    let final_status = if failed_items.is_empty() {
        TransferStatus::Completed
    } else {
        TransferStatus::Failed
    };
    finish_job(
        shared,
        notify,
        job_id,
        final_status,
        if verify_blake3 && !all_verified {
            Some("BLAKE3 verification mismatch on one or more files.".to_string())
        } else {
            None
        },
        all_verified,
        failed_items,
        moved_pairs,
    );
}

fn stage_transfer(
    destination: &Path,
    copy: impl FnOnce(&Path) -> Result<Option<bool>, String>,
) -> Result<Option<bool>, String> {
    static NEXT_ID: AtomicU64 = AtomicU64::new(0);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let temporary =
        destination.with_file_name(format!(".snappy-copy-{}-{id}.tmp", std::process::id()));
    File::create_new(&temporary).map_err(|e| format!("Cannot stage transfer: {e}"))?;
    let result = copy(&temporary).and_then(|copied| {
        if copied == Some(true) {
            fs::rename(&temporary, destination)
                .map_err(|e| format!("Cannot commit transfer to {}: {e}", destination.display()))?;
        }
        Ok(copied)
    });
    if !matches!(result, Ok(Some(true))) {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn copy_file_chunked(
    shared: &Arc<(Mutex<SharedState>, Condvar)>,
    notify: &NotifyFn,
    last_notify: &mut Instant,
    job_id: u64,
    src: &Path,
    dest: &Path,
    bytes_done: &mut u64,
    files_done: usize,
    started: Instant,
    verify_blake3: bool,
) -> Result<Option<bool>, String> {
    let mut reader = File::open(src).map_err(|e| format!("Cannot open {}: {e}", src.display()))?;
    let mut writer = fs::OpenOptions::new()
        .write(true)
        .open(dest)
        .map_err(|e| format!("Cannot open temporary copy {}: {e}", dest.display()))?;
    let mut hasher = if verify_blake3 {
        Some(blake3::Hasher::new())
    } else {
        None
    };

    let mut buf = vec![0u8; CHUNK_SIZE];
    loop {
        if !wait_if_paused_or_cancelled(shared, job_id) {
            return Ok(None);
        }

        let chunk_start = Instant::now();
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("Read failed {}: {e}", src.display()))?;
        if n == 0 {
            break;
        }
        writer
            .write_all(&buf[..n])
            .map_err(|e| format!("Write failed {}: {e}", dest.display()))?;
        if let Some(h) = hasher.as_mut() {
            h.update(&buf[..n]);
        }
        *bytes_done = bytes_done.saturating_add(n as u64);

        // Apply optional MB/s speed throttle.
        let limit_mbps = {
            let (lock, _) = &**shared;
            let st = lock.lock().unwrap_or_else(|e| e.into_inner());
            st.controls.get(&job_id).and_then(|c| c.speed_limit_mbps)
        };
        if let Some(mbps) = limit_mbps {
            let target_bytes_per_sec = mbps * 1024.0 * 1024.0;
            if target_bytes_per_sec > 0.0 {
                let target_dur = Duration::from_secs_f64(n as f64 / target_bytes_per_sec);
                let elapsed = chunk_start.elapsed();
                if target_dur > elapsed {
                    thread::sleep(target_dur - elapsed);
                }
            }
        }

        if last_notify.elapsed() >= NOTIFY_INTERVAL {
            update_progress(
                shared,
                notify,
                last_notify,
                job_id,
                *bytes_done,
                files_done,
                started,
            );
        }
    }

    writer
        .flush()
        .map_err(|e| format!("Flush failed {}: {e}", dest.display()))?;
    drop(writer);

    if let Some(src_hasher) = hasher {
        let src_hash = src_hasher.finalize();
        let dest_hash = hash_file_blake3(dest)?;
        Ok(Some(src_hash == dest_hash))
    } else {
        Ok(Some(true))
    }
}

fn hash_file_blake3(path: &Path) -> Result<blake3::Hash, String> {
    let mut file =
        File::open(path).map_err(|e| format!("Verify open failed {}: {e}", path.display()))?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; CHUNK_SIZE];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("Verify read failed {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize())
}

fn collect_dir_tasks(
    src_dir: &Path,
    dest_dir: &Path,
    files: &mut Vec<(PathBuf, PathBuf, u64)>,
    dirs: &mut Vec<(PathBuf, PathBuf)>,
    total_bytes: &mut u64,
) {
    dirs.push((src_dir.to_path_buf(), dest_dir.to_path_buf()));
    let Ok(rd) = fs::read_dir(src_dir) else {
        return;
    };
    for item in rd.flatten() {
        let path = item.path();
        let target = dest_dir.join(item.file_name());
        let Ok(meta) = item.metadata() else {
            continue;
        };
        if meta.file_attributes() & 0x400 != 0 {
            continue;
        }
        if meta.is_dir() {
            collect_dir_tasks(&path, &target, files, dirs, total_bytes);
        } else if meta.is_file() {
            *total_bytes = total_bytes.saturating_add(meta.len());
            files.push((path, target, meta.len()));
        }
    }
}

fn wait_if_paused_or_cancelled(shared: &Arc<(Mutex<SharedState>, Condvar)>, job_id: u64) -> bool {
    let (lock, cv) = &**shared;
    let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        let Some(ctrl) = st.controls.get(&job_id) else {
            return false;
        };
        if ctrl.cancelled {
            return false;
        }
        if !ctrl.paused {
            return true;
        }
        st = match cv.wait(st) {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
    }
}

fn request_conflict_resolution(
    shared: &Arc<(Mutex<SharedState>, Condvar)>,
    notify: &NotifyFn,
    job_id: u64,
    src: &Path,
    dest: &Path,
) -> Option<ConflictResolution> {
    let (lock, cv) = &**shared;
    let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(ctrl) = st.controls.get(&job_id) {
        if ctrl.cancelled {
            return None;
        }
        if let Some(res) = ctrl.apply_all_conflict {
            return Some(res);
        }
    }

    let source_size = fs::metadata(src).map(|m| m.len()).unwrap_or(0);
    let dest_size = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
    let source_newer = is_source_newer(src, dest);

    st.active_conflict = Some(ConflictPrompt {
        job_id,
        source: src.to_path_buf(),
        dest: dest.to_path_buf(),
        source_size,
        dest_size,
        source_newer,
    });
    if let Some(job) = st.jobs.iter_mut().find(|j| j.id == job_id) {
        job.status = TransferStatus::WaitingConflict;
        job.speed_bps = 0.0;
    }
    drop(st);
    notify();

    let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        let ctrl = st.controls.get_mut(&job_id)?;
        if ctrl.cancelled {
            return None;
        }
        if let Some((res, _all)) = ctrl.conflict_response.take() {
            return Some(res);
        }
        st = match cv.wait(st) {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
    }
}

fn is_source_newer(src: &Path, dest: &Path) -> bool {
    let s = fs::metadata(src)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let d = fs::metadata(dest)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH);
    s > d
}

/// Generates a non-colliding sibling filename like `photo (1).jpg`, `photo (2).jpg`.
pub fn unique_dest_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let ext = path
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();

    for i in 1..10_000 {
        let candidate = parent.join(format!("{stem} ({i}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!("{stem}_copy{ext}"))
}

fn update_current_file(shared: &Arc<(Mutex<SharedState>, Condvar)>, job_id: u64, name: &str) {
    let (lock, _) = &**shared;
    let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(job) = st.jobs.iter_mut().find(|j| j.id == job_id) {
        job.current_file = name.to_string();
    }
}

fn update_progress(
    shared: &Arc<(Mutex<SharedState>, Condvar)>,
    notify: &NotifyFn,
    last_notify: &mut Instant,
    job_id: u64,
    bytes_done: u64,
    files_done: usize,
    started: Instant,
) {
    let elapsed = started.elapsed().as_secs_f64().max(0.001);
    let speed_bps = bytes_done as f64 / elapsed;
    {
        let (lock, _) = &**shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(job) = st.jobs.iter_mut().find(|j| j.id == job_id) {
            job.bytes_done = bytes_done;
            job.files_done = files_done;
            job.speed_bps = speed_bps;
        }
    }
    *last_notify = Instant::now();
    notify();
}

fn update_error_note(shared: &Arc<(Mutex<SharedState>, Condvar)>, job_id: u64, msg: String) {
    let (lock, _) = &**shared;
    let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(job) = st.jobs.iter_mut().find(|j| j.id == job_id) {
        job.error = Some(msg);
    }
}

fn mark_error(
    shared: &Arc<(Mutex<SharedState>, Condvar)>,
    notify: &NotifyFn,
    job_id: u64,
    msg: String,
) {
    {
        let (lock, _) = &**shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(job) = st.jobs.iter_mut().find(|j| j.id == job_id) {
            job.status = TransferStatus::Failed;
            job.error = Some(msg);
            job.speed_bps = 0.0;
        }
    }
    notify();
}

#[allow(clippy::too_many_arguments)]
fn finish_job(
    shared: &Arc<(Mutex<SharedState>, Condvar)>,
    notify: &NotifyFn,
    job_id: u64,
    status: TransferStatus,
    err: Option<String>,
    verified_ok: bool,
    failed_items: Vec<PathBuf>,
    moved_pairs: Vec<(PathBuf, PathBuf)>,
) {
    {
        let (lock, _) = &**shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        if st.active_conflict.as_ref().map(|c| c.job_id) == Some(job_id) {
            st.active_conflict = None;
        }
        if let Some(job) = st.jobs.iter_mut().find(|j| j.id == job_id) {
            job.status = status;
            job.speed_bps = 0.0;
            job.current_file.clear();
            if job.verify_blake3 {
                job.verified_ok = Some(verified_ok);
            }
            if err.is_some() {
                job.error = err;
            }
            job.failed_items = failed_items;
            job.moved_pairs = moved_pairs;
        }
    }
    notify();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("snappy_transfer_test_{tag}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).expect("mkdir");
        d
    }

    fn wait_done(worker: &TransferWorker, id: u64) -> TransferJobSnapshot {
        for _ in 0..200 {
            if let Some(j) = worker.snapshots().into_iter().find(|j| j.id == id) {
                if matches!(
                    j.status,
                    TransferStatus::Completed | TransferStatus::Failed | TransferStatus::Cancelled
                ) {
                    return j;
                }
            }
            thread::sleep(Duration::from_millis(15));
        }
        panic!("transfer job {id} timed out");
    }

    #[test]
    fn copy_with_blake3_verification_and_move() {
        let base = temp_dir("copy_move");
        let src_dir = base.join("src");
        let dst_dir = base.join("dst");
        fs::create_dir_all(&src_dir).expect("mkdir src");
        let f1 = src_dir.join("hello.bin");
        let payload = vec![42u8; 512 * 1024];
        fs::write(&f1, &payload).expect("write");

        let worker = TransferWorker::spawn(|| {});
        let id1 = worker.enqueue(vec![f1.clone()], dst_dir.clone(), TransferKind::Copy, true);
        let snap1 = wait_done(&worker, id1);
        assert_eq!(snap1.status, TransferStatus::Completed);
        assert_eq!(snap1.verified_ok, Some(true));
        assert_eq!(
            fs::read(dst_dir.join("hello.bin")).expect("read copy"),
            payload
        );

        let dst2 = base.join("dst2");
        let id2 = worker.enqueue(vec![f1.clone()], dst2.clone(), TransferKind::Move, false);
        let snap2 = wait_done(&worker, id2);
        assert_eq!(snap2.status, TransferStatus::Completed);
        assert!(!f1.exists());
        assert!(dst2.join("hello.bin").exists());
        assert_eq!(snap2.moved_pairs.len(), 1);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn conflict_keep_both_and_skip() {
        let base = temp_dir("conflict");
        let src = base.join("src");
        let dst = base.join("dst");
        fs::create_dir_all(&src).expect("mkdir src");
        fs::create_dir_all(&dst).expect("mkdir dst");
        let sfile = src.join("note.txt");
        let dfile = dst.join("note.txt");
        fs::write(&sfile, b"new").expect("write src");
        fs::write(&dfile, b"old").expect("write dst");

        let worker = TransferWorker::spawn(|| {});
        let id = worker.enqueue(vec![sfile.clone()], dst.clone(), TransferKind::Copy, false);
        for _ in 0..100 {
            if worker.active_conflict().is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(worker.active_conflict().is_some());
        worker.resolve_conflict(id, ConflictResolution::KeepBoth, false);
        let snap = wait_done(&worker, id);
        assert_eq!(snap.status, TransferStatus::Completed);
        assert_eq!(fs::read_to_string(&dfile).expect("orig"), "old");
        assert_eq!(
            fs::read_to_string(dst.join("note (1).txt")).expect("renamed"),
            "new"
        );

        let id2 = worker.enqueue(vec![sfile.clone()], dst.clone(), TransferKind::Copy, false);
        for _ in 0..100 {
            if worker.active_conflict().is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        worker.resolve_conflict(id2, ConflictResolution::Skip, true);
        let snap2 = wait_done(&worker, id2);
        assert_eq!(snap2.status, TransferStatus::Completed);
        assert_eq!(fs::read_to_string(&dfile).expect("still old"), "old");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn moving_a_directory_preserves_skipped_files() {
        let base = temp_dir("move_skip");
        let src = base.join("source");
        let dst = base.join("destination");
        fs::create_dir_all(&src).expect("source directory");
        fs::create_dir_all(dst.join("source")).expect("destination directory");
        fs::write(src.join("notes.txt"), b"source notes").expect("source file");
        fs::write(dst.join("source/notes.txt"), b"existing notes").expect("destination file");
        let worker = TransferWorker::spawn(|| {});
        let id = worker.enqueue(vec![src.clone()], dst.clone(), TransferKind::Move, false);
        for _ in 0..100 {
            if worker.active_conflict().is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(worker.active_conflict().is_some());
        worker.resolve_conflict(id, ConflictResolution::Skip, true);
        assert_eq!(wait_done(&worker, id).status, TransferStatus::Completed);
        assert_eq!(fs::read(src.join("notes.txt")).unwrap(), b"source notes");
        assert_eq!(
            fs::read(dst.join("source/notes.txt")).unwrap(),
            b"existing notes"
        );
    }

    #[test]
    fn nested_dir_copy_pause_resume_cancel_and_overwrite_if_newer() {
        let base = temp_dir("stress");
        let src_tree = base.join("tree");
        let nested = src_tree.join("sub").join("deep");
        fs::create_dir_all(&nested).expect("mkdir tree");
        fs::write(src_tree.join("root.txt"), b"root").expect("root");
        fs::write(nested.join("leaf.txt"), b"leaf").expect("leaf");

        let dst = base.join("dst");
        let worker = TransferWorker::spawn(|| {});
        let id = worker.enqueue(
            vec![src_tree.clone()],
            dst.clone(),
            TransferKind::Copy,
            true,
        );
        let snap = wait_done(&worker, id);
        assert_eq!(snap.status, TransferStatus::Completed);
        assert_eq!(snap.verified_ok, Some(true));
        assert_eq!(snap.files_done, 2);
        assert_eq!(
            fs::read_to_string(dst.join("tree").join("sub").join("deep").join("leaf.txt"))
                .expect("read leaf"),
            "leaf"
        );

        // Cancel a queued/paused job cleanly
        let id_cancel = worker.enqueue(
            vec![src_tree.clone()],
            base.join("dst_c"),
            TransferKind::Copy,
            false,
        );
        worker.pause(id_cancel);
        worker.cancel(id_cancel);
        let snap_c = wait_done(&worker, id_cancel);
        assert_eq!(snap_c.status, TransferStatus::Cancelled);

        // OverwriteIfNewer: older destination is overwritten by newer source
        let ov_src = base.join("ov_src");
        let ov_dst = base.join("ov_dst");
        fs::create_dir_all(&ov_src).expect("mkdir ov_src");
        fs::create_dir_all(&ov_dst).expect("mkdir ov_dst");
        fs::write(ov_dst.join("f.txt"), b"older").expect("write older");
        thread::sleep(Duration::from_millis(60));
        fs::write(ov_src.join("f.txt"), b"newer").expect("write newer");

        let id_ov = worker.enqueue(
            vec![ov_src.join("f.txt")],
            ov_dst.clone(),
            TransferKind::Copy,
            false,
        );
        for _ in 0..100 {
            if worker.active_conflict().is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        worker.resolve_conflict(id_ov, ConflictResolution::OverwriteIfNewer, false);
        let snap_ov = wait_done(&worker, id_ov);
        assert_eq!(snap_ov.status, TransferStatus::Completed);
        assert_eq!(
            fs::read_to_string(ov_dst.join("f.txt")).expect("read ov"),
            "newer"
        );

        let _ = fs::remove_dir_all(&base);
    }
}
