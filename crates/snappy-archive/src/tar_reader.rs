use std::io::{self, Read};

/// Lightweight, zero-dependency pure-Rust TAR stream reader (supports POSIX ustar, GNU LongName,
/// and standard octal header fields).
pub struct TarEntryInfo {
    pub path: String,
    pub size: u64,
    pub mtime: u64,
    pub is_dir: bool,
    pub is_file: bool,
}

fn parse_octal(field: &[u8]) -> u64 {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    let s = std::str::from_utf8(&field[..end]).unwrap_or("").trim();
    u64::from_str_radix(s, 8).unwrap_or(0)
}

fn cstr_utf8(field: &[u8]) -> String {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

fn read_exact_or_eof(r: &mut dyn Read, buf: &mut [u8]) -> io::Result<bool> {
    let mut filled = 0;
    while filled < buf.len() {
        match r.read(&mut buf[filled..])? {
            0 => {
                if filled == 0 {
                    return Ok(false);
                }
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "truncated tar block",
                ));
            }
            n => filled += n,
        }
    }
    Ok(true)
}

fn skip_bytes(r: &mut dyn Read, mut remaining: u64) -> io::Result<()> {
    let mut scratch = [0u8; 4096];
    while remaining > 0 {
        let to_read = (remaining as usize).min(scratch.len());
        let n = r.read(&mut scratch[..to_read])?;
        if n == 0 {
            break;
        }
        remaining -= n as u64;
    }
    Ok(())
}

/// Iterates every entry in a TAR stream, invoking `on_entry(info, reader_for_payload)` for each.
/// The callback may read up to `info.size` bytes from `reader`; any unread bytes and padding
/// are skipped automatically. Returning `Ok(false)` stops iteration early.
pub fn for_each_tar_entry<F>(reader: &mut dyn Read, mut on_entry: F) -> Result<(), String>
where
    F: FnMut(TarEntryInfo, &mut dyn Read) -> Result<bool, String>,
{
    let mut header = [0u8; 512];
    let mut pending_long_name: Option<String> = None;

    loop {
        let got = read_exact_or_eof(reader, &mut header)
            .map_err(|e| format!("TAR read error: {e}"))?;
        if !got || header.iter().all(|&b| b == 0) {
            break;
        }

        let name = cstr_utf8(&header[0..100]);
        let size = parse_octal(&header[124..136]);
        let mtime = parse_octal(&header[136..148]);
        let typeflag = header[156];
        let magic = &header[257..263];
        let prefix = if magic.starts_with(b"ustar") {
            cstr_utf8(&header[345..500])
        } else {
            String::new()
        };

        let pad = (512 - (size % 512)) % 512;

        // GNU long filename extension ('L').
        if typeflag == b'L' {
            let mut buf = vec![0u8; (size as usize).min(4096)];
            let mut take = reader.take(size);
            let _ = take.read_to_end(&mut buf);
            let _ = skip_bytes(reader, pad);
            let trimmed = cstr_utf8(&buf);
            if !trimmed.is_empty() {
                pending_long_name = Some(trimmed);
            }
            continue;
        }

        let full_path = if let Some(long) = pending_long_name.take() {
            long
        } else if !prefix.is_empty() {
            format!("{}/{}", prefix.trim_end_matches('/'), name)
        } else {
            name
        };

        // Ignore PAX extended metadata headers ('x', 'g').
        if typeflag == b'x' || typeflag == b'g' {
            skip_bytes(reader, size + pad).map_err(|e| format!("TAR skip error: {e}"))?;
            continue;
        }

        let is_dir = typeflag == b'5' || full_path.ends_with('/');
        let is_file = matches!(typeflag, 0 | b'0' | b'7') && !is_dir;

        let info = TarEntryInfo {
            path: full_path,
            size,
            mtime,
            is_dir,
            is_file,
        };

        let mut limited = reader.take(size);
        let keep_going = on_entry(info, &mut limited)?;
        let leftover = limited.limit();
        drop(limited);

        if !keep_going {
            break;
        }
        if leftover + pad > 0 {
            skip_bytes(reader, leftover + pad).map_err(|e| format!("TAR skip error: {e}"))?;
        }
    }

    Ok(())
}

/// Minimal TAR writer helper for unit tests.
#[cfg(test)]
pub fn write_tar_file_entry<W: io::Write>(
    w: &mut W,
    path: &str,
    data: &[u8],
) -> io::Result<()> {
    let mut header = [0u8; 512];
    let pbytes = path.as_bytes();
    let len = pbytes.len().min(100);
    header[..len].copy_from_slice(&pbytes[..len]);
    header[100..108].copy_from_slice(b"0000644\0");
    header[108..116].copy_from_slice(b"0000000\0");
    header[116..124].copy_from_slice(b"0000000\0");
    let size_oct = format!("{:011o}\0", data.len());
    header[124..136].copy_from_slice(size_oct.as_bytes());
    header[136..148].copy_from_slice(b"00000000000\0");
    header[148..156].copy_from_slice(b"        ");
    header[156] = b'0';
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    let cksum: u32 = header.iter().map(|&b| b as u32).sum();
    let cksum_str = format!("{cksum:06o}\0 ");
    header[148..156].copy_from_slice(cksum_str.as_bytes());
    w.write_all(&header)?;
    w.write_all(data)?;
    let pad = (512 - (data.len() % 512)) % 512;
    if pad > 0 {
        w.write_all(&vec![0u8; pad])?;
    }
    Ok(())
}
