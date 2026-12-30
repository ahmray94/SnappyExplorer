use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use crate::{compress_to_zip, extract_archive};

pub enum ArchiveJob {
    Extract {
        archive: PathBuf,
        dest_dir: PathBuf,
        inner_prefix: Option<String>,
        notify: Box<dyn FnOnce() + Send>,
    },
    ExtractMany {
        items: Vec<(PathBuf, String)>,
        dest_dir: PathBuf,
        notify: Box<dyn FnOnce() + Send>,
    },
    CompressZip {
        sources: Vec<PathBuf>,
        dest_zip: PathBuf,
        notify: Box<dyn FnOnce() + Send>,
    },
}

#[derive(Debug, Clone)]
pub struct ArchiveEvent {
    pub summary: String,
    pub ok: bool,
}

/// Dedicated background worker for archive compression & extraction so multi-GB archives
/// never freeze the UI thread.
pub struct ArchiveWorker {
    tx: Sender<ArchiveJob>,
    rx: Receiver<ArchiveEvent>,
}

impl ArchiveWorker {
    pub fn spawn() -> Self {
        let (req_tx, req_rx) = mpsc::channel::<ArchiveJob>();
        let (res_tx, res_rx) = mpsc::channel::<ArchiveEvent>();

        let _ = thread::Builder::new()
            .name("snappy-archive-worker".to_string())
            .spawn(move || {
                while let Ok(job) = req_rx.recv() {
                    match job {
                        ArchiveJob::Extract {
                            archive,
                            dest_dir,
                            inner_prefix,
                            notify,
                        } => {
                            let ev = match extract_archive(
                                &archive,
                                &dest_dir,
                                inner_prefix.as_deref(),
                            ) {
                                Ok(n) => ArchiveEvent {
                                    summary: format!(
                                        "Extracted {n} file(s) → {}",
                                        dest_dir
                                            .file_name()
                                            .map(|s| s.to_string_lossy().into_owned())
                                            .unwrap_or_else(|| dest_dir.display().to_string())
                                    ),
                                    ok: true,
                                },
                                Err(e) => ArchiveEvent {
                                    summary: format!("Extract failed: {e}"),
                                    ok: false,
                                },
                            };
                            let _ = res_tx.send(ev);
                            notify();
                        }
                        ArchiveJob::ExtractMany {
                            items,
                            dest_dir,
                            notify,
                        } => {
                            let mut total = 0usize;
                            let mut err_msg = None;
                            for (arch, inner) in items {
                                let prefix = if inner.is_empty() {
                                    None
                                } else {
                                    Some(inner.as_str())
                                };
                                match extract_archive(&arch, &dest_dir, prefix) {
                                    Ok(n) => total += n,
                                    Err(e) => {
                                        err_msg = Some(e);
                                        break;
                                    }
                                }
                            }
                            let ev = if let Some(e) = err_msg {
                                ArchiveEvent {
                                    summary: format!("Extract failed: {e}"),
                                    ok: false,
                                }
                            } else {
                                ArchiveEvent {
                                    summary: format!("Extracted {total} file(s) from archive"),
                                    ok: true,
                                }
                            };
                            let _ = res_tx.send(ev);
                            notify();
                        }
                        ArchiveJob::CompressZip {
                            sources,
                            dest_zip,
                            notify,
                        } => {
                            let name = dest_zip
                                .file_name()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_else(|| "archive.zip".to_string());
                            let ev = match compress_to_zip(&sources, &dest_zip) {
                                Ok(n) => ArchiveEvent {
                                    summary: format!("Created {name} ({n} file(s))"),
                                    ok: true,
                                },
                                Err(e) => ArchiveEvent {
                                    summary: format!("ZIP failed: {e}"),
                                    ok: false,
                                },
                            };
                            let _ = res_tx.send(ev);
                            notify();
                        }
                    }
                }
            });

        Self {
            tx: req_tx,
            rx: res_rx,
        }
    }

    pub fn submit(&self, job: ArchiveJob) {
        let _ = self.tx.send(job);
    }

    pub fn try_recv(&self) -> Option<ArchiveEvent> {
        self.rx.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::Duration;

    #[test]
    fn compresses_and_extracts_in_background() {
        let base = std::env::temp_dir().join(format!(
            "snappy_arch_worker_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).expect("mkdir");
        let f = base.join("hello.txt");
        std::fs::write(&f, b"async archive ok").expect("write");
        let z = base.join("pack.zip");
        let out = base.join("out");

        let worker = ArchiveWorker::spawn();
        let sig = Arc::new((Mutex::new(false), Condvar::new()));
        let sig_c = Arc::clone(&sig);
        worker.submit(ArchiveJob::CompressZip {
            sources: vec![f],
            dest_zip: z.clone(),
            notify: Box::new(move || {
                let (m, cv) = &*sig_c;
                if let Ok(mut done) = m.lock() {
                    *done = true;
                    cv.notify_all();
                }
            }),
        });
        let (m, cv) = &*sig;
        let g = m.lock().expect("lock");
        let _ = cv.wait_timeout_while(g, Duration::from_secs(5), |done| !*done);
        let ev = worker.try_recv().expect("zip event");
        assert!(ev.ok, "{}", ev.summary);
        assert!(z.exists());

        let sig2 = Arc::new((Mutex::new(false), Condvar::new()));
        let sig2_c = Arc::clone(&sig2);
        worker.submit(ArchiveJob::ExtractMany {
            items: vec![(z, "hello.txt".to_string())],
            dest_dir: out.clone(),
            notify: Box::new(move || {
                let (m, cv) = &*sig2_c;
                if let Ok(mut done) = m.lock() {
                    *done = true;
                    cv.notify_all();
                }
            }),
        });
        let (m2, cv2) = &*sig2;
        let g2 = m2.lock().expect("lock2");
        let _ = cv2.wait_timeout_while(g2, Duration::from_secs(5), |done| !*done);
        let ev2 = worker.try_recv().expect("extract event");
        assert!(ev2.ok, "{}", ev2.summary);
        assert_eq!(
            std::fs::read_to_string(out.join("hello.txt")).expect("read"),
            "async archive ok"
        );

        let _ = std::fs::remove_dir_all(&base);
    }
}
