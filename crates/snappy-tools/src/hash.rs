use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Instant;

use md5::{Digest as _, Md5};
use sha2::Sha256;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Debug, Clone)]
pub struct FileHashes {
    pub path: PathBuf,
    pub size: u64,
    pub crc32: String,
    pub md5: String,
    pub sha256: String,
    pub blake3: String,
    pub elapsed_ms: f64,
}

fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0F) as usize] as char);
    }
    out
}

/// Computes CRC32, MD5, SHA-256, and BLAKE3 in a single streaming 64 KB buffered pass.
pub fn compute_file_hashes(path: &Path) -> Result<FileHashes, String> {
    let started = Instant::now();
    let mut file = File::open(path).map_err(|e| format!("Cannot open file: {e}"))?;
    let mut crc = crc32fast::Hasher::new();
    let mut md5 = Md5::new();
    let mut sha = Sha256::new();
    let mut b3 = blake3::Hasher::new();

    let mut buf = vec![0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("Read error: {e}"))?;
        if n == 0 {
            break;
        }
        let slice = &buf[..n];
        crc.update(slice);
        md5.update(slice);
        sha.update(slice);
        b3.update(slice);
        size += n as u64;
    }

    Ok(FileHashes {
        path: path.to_path_buf(),
        size,
        crc32: format!("{:08x}", crc.finalize()),
        md5: to_hex(&md5.finalize()),
        sha256: to_hex(&sha.finalize()),
        blake3: b3.finalize().to_hex().to_string(),
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
    })
}

struct HashReq {
    generation: u64,
    path: PathBuf,
    hwnd: isize,
    msg: u32,
}

pub struct HashWorker {
    tx: Sender<HashReq>,
    rx: Receiver<(u64, Result<FileHashes, String>)>,
}

impl HashWorker {
    pub fn spawn() -> Self {
        let (req_tx, req_rx) = mpsc::channel::<HashReq>();
        let (res_tx, res_rx) = mpsc::channel::<(u64, Result<FileHashes, String>)>();

        thread::Builder::new()
            .name("snappy-hash-worker".to_string())
            .spawn(move || {
                while let Ok(mut req) = req_rx.recv() {
                    while let Ok(newer) = req_rx.try_recv() {
                        req = newer;
                    }
                    let res = compute_file_hashes(&req.path);
                    let _ = res_tx.send((req.generation, res));
                    if req.hwnd != 0 {
                        unsafe {
                            let _ = PostMessageW(
                                HWND(req.hwnd as *mut _),
                                req.msg,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                }
            })
            .expect("failed to spawn snappy-hash-worker");

        Self {
            tx: req_tx,
            rx: res_rx,
        }
    }

    pub fn request(&self, generation: u64, path: PathBuf, hwnd: isize, msg: u32) {
        let _ = self.tx.send(HashReq {
            generation,
            path,
            hwnd,
            msg,
        });
    }

    pub fn try_recv(&self) -> Option<(u64, Result<FileHashes, String>)> {
        self.rx.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_exact_known_digests() {
        let p = std::env::temp_dir().join(format!("snappy_hash_test_{}.txt", std::process::id()));
        std::fs::write(&p, b"hello").unwrap();
        let h = compute_file_hashes(&p).unwrap();
        let _ = std::fs::remove_file(&p);

        assert_eq!(h.size, 5);
        assert_eq!(h.crc32, "3610a686");
        assert_eq!(h.md5, "5d41402abc4b2a76b9719d911017c592");
        assert_eq!(
            h.sha256,
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        assert_eq!(h.blake3.len(), 64);
    }
}
