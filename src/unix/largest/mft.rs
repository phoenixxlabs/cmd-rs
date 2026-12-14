//! Optional NTFS metadata enumeration through the documented Windows volume API.
//! Read only. Never request elevation or modify a journal.
use super::{interrupted, Options, Relaxed, State};
use crate::win::*;
use std::path::Path;
use std::ptr::null_mut;

struct Volume(HANDLE);
impl Drop for Volume {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn field<const N: usize>(data: &[u8], at: usize) -> Option<[u8; N]> {
    data.get(at..)?.get(..N)?.try_into().ok()
}
fn number(data: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(field(data, at)?) as usize)
}

// Every linked offset in FILE_LAYOUT_ENTRY, FILE_LAYOUT_NAME_ENTRY and
// STREAM_LAYOUT_ENTRY is relative to the record containing that offset.
fn record(data: &[u8], next: usize, min: usize) -> Option<(&[u8], &[u8])> {
    let len = match number(data, next)? {
        0 => data.len(),
        n => n,
    };
    if len < min || len > data.len() {
        return None;
    }
    Some(data.split_at(len))
}

fn stream_sizes(file: &[u8]) -> Option<(u64, u64)> {
    let start = number(file, 28)?;
    if start == 0 {
        return None;
    }
    let mut rest = file.get(start..)?;
    while !rest.is_empty() {
        let (stream, tail) = record(rest, 4, 48)?;
        if number(stream, 36)? == 0x80 && number(stream, 44)? == 0 {
            return Some((u64::from_le_bytes(field(stream, 24)?), u64::from_le_bytes(field(stream, 16)?)));
        }
        rest = tail;
    }
    None
}

fn batch(buf: &[u8], drive: &str, s: &State, o: &Options) -> Option<usize> {
    let count = number(buf, 0)?;
    let mut rest = buf.get(number(buf, 4)?..)?;
    for _ in 0..count {
        let (file, tail) = record(rest, 4, 40)?;
        rest = tail;
        if number(file, 0)? != 1 {
            return None;
        }
        let attr = number(file, 12)? as u32;
        let id = u64::from_le_bytes(field(file, 16)?) & 0x0000_ffff_ffff_ffff;
        // The first 24 MFT records are reserved (including the volume's own $MFT).
        if id < 24 || attr & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            continue;
        }
        if attr & FILE_ATTRIBUTE_DIRECTORY != 0 {
            s.dirs.fetch_add(1, Relaxed);
            continue;
        }
        let (n, allocation) = stream_sizes(file)?;
        let start = number(file, 24)?;
        if start == 0 {
            return None;
        }
        let mut names = file.get(start..)?;
        while !names.is_empty() {
            let (entry, next) = record(names, 0, 24)?;
            names = next;
            // Ignore a DOS-only alias but keep every distinct hard link.
            if number(entry, 4)? & 3 == 2 {
                continue;
            }
            if !o.allocated && n < s.cutoff.load(Relaxed) {
                s.files.fetch_add(1, Relaxed);
                continue;
            }
            let bytes = entry.get(24..)?.get(..number(entry, 16)?)?;
            if bytes.len() % 2 != 0 {
                return None;
            }
            let wide: Vec<_> = bytes.as_chunks::<2>().0.iter().copied().map(u16::from_le_bytes).collect();
            let name = String::from_utf16(&wide).ok()?;
            if !name.starts_with('\\') || name.starts_with("\\\\") {
                return None;
            }
            if name.starts_with("\\$Extend\\") {
                continue;
            }
            s.files.fetch_add(1, Relaxed);
            s.consider(o, attr, n, Some(allocation), || format!("{drive}{name}").into());
        }
    }
    Some(count)
}

pub(super) fn scan(root: &Path, state: &State, o: &Options) -> Result<(), String> {
    let path = root.to_string_lossy();
    if path.len() != 3
        || !path.as_bytes()[0].is_ascii_alphabetic()
        || !path.ends_with(":\\")
        || unsafe { GetDriveTypeW(w(&path).as_ptr()) } != 3
    {
        return Err("requires a fixed drive root".into());
    }
    let drive = &path[..2];
    let mut fs = [0u16; 32];
    if unsafe { GetVolumeInformationW(w(&path).as_ptr(), null_mut(), 0, null_mut(), null_mut(), null_mut(), fs.as_mut_ptr(), 32) } == 0
        || !fs.starts_with(&w("NTFS"))
    {
        return Err("requires NTFS".into());
    }
    let handle = unsafe {
        CreateFileW(
            w(&format!(r"\\.\{drive}")).as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null_mut(),
            OPEN_EXISTING,
            0,
            0,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let volume = Volume(handle);
    if o.raw {
        return super::raw::scan(volume.0, root, state, o);
    }
    // QUERY_FILE_LAYOUT_INPUT: restart, names, streams, resident streams, full paths.
    let mut input = [0u32, 0x67, 0, 0, 0, 0, 0, 0];
    let mut buf = vec![0u8; 1024 * 1024];
    let mut total = 0;
    while !interrupted() {
        let mut returned = 0;
        const FSCTL_QUERY_FILE_LAYOUT: u32 = 0x90277;
        if unsafe {
            DeviceIoControl(
                volume.0,
                FSCTL_QUERY_FILE_LAYOUT,
                input.as_ptr().cast(),
                32,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut returned,
                null_mut(),
            )
        } == 0
        {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() == Some(38) && total > 0 {
                // ERROR_HANDLE_EOF
                break;
            }
            return Err(e.to_string());
        }
        let count = buf.get(..returned as usize).and_then(|b| batch(b, drive, state, o)).ok_or("unsupported layout record")?;
        if count == 0 {
            if total == 0 {
                return Err("empty layout".into());
            }
            break;
        }
        total += count as u64;
        input[1] &= !1;
    }
    Ok(())
}
