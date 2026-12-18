//! NTFS can return old lengths for aliases in a directory listing.
//! Check contenders via their file handles, then resolve other in-scope names.
use super::*;
use crate::win::{FindClose, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, HANDLE, INVALID_HANDLE_VALUE};
use std::ffi::OsString;
use std::os::windows::{
    ffi::{OsStrExt, OsStringExt},
    fs::OpenOptionsExt,
    io::AsRawHandle,
};

#[link(name = "kernel32")]
extern "system" {
    fn FindFirstFileNameW(path: *const u16, flags: u32, len: *mut u32, name: *mut u16) -> HANDLE;
    fn FindNextFileNameW(h: HANDLE, len: *mut u32, name: *mut u16) -> i32;
}

fn info(path: &Path) -> Option<BY_HANDLE_FILE_INFORMATION> {
    let file = fs::OpenOptions::new().access_mode(0).custom_flags(0x00200000).open(path).ok()?;
    let mut data = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as HANDLE, &mut data) } == 0
        || data.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
    {
        return None;
    }
    Some(data)
}

struct Names(HANDLE);
impl Drop for Names {
    fn drop(&mut self) {
        unsafe {
            FindClose(self.0);
        }
    }
}

pub(super) fn inspect(path: &Path, o: &Options, mut alias: impl FnMut(PathBuf)) -> Option<u64> {
    let id = info(path)?;
    let size = ((id.nFileSizeHigh as u64) << 32) | id.nFileSizeLow as u64;
    if id.nNumberOfLinks <= 1 {
        return Some(size);
    }
    let Some(std::path::Component::Prefix(prefix)) = path.components().next() else { return Some(size) };
    if !matches!(prefix.kind(), std::path::Prefix::Disk(_)) {
        return Some(size);
    }
    let mut drive = PathBuf::from(prefix.as_os_str());
    drive.push("\\");
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut buf = vec![0u16; 32768];
    let mut len = buf.len() as u32;
    let first = unsafe { FindFirstFileNameW(wide.as_ptr(), 0, &mut len, buf.as_mut_ptr()) };
    if first == INVALID_HANDLE_VALUE {
        return Some(size);
    }
    let names = Names(first);
    loop {
        let n = buf.iter().position(|x| *x == 0).unwrap_or(buf.len());
        if n > 1 && buf[0] == 92 {
            let relative = PathBuf::from(OsString::from_wide(&buf[1..n]));
            if relative.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
                let sibling = drive.join(relative);
                if sibling != path && o.roots.iter().any(|p| sibling.starts_with(p)) {
                    let safe = sibling
                        .ancestors()
                        .skip(1)
                        .take_while(|p| !o.roots.iter().any(|r| r == p))
                        // a folder the scan does not go into hides the names in it here too
                        .all(|p| {
                            p.file_name().is_none_or(|name| !o.skip_folder(name))
                                && fs::symlink_metadata(p).is_ok_and(|m| !o.skip(m.file_attributes()))
                        });
                    if safe
                        && info(&sibling).is_some_and(|s| {
                            s.dwVolumeSerialNumber == id.dwVolumeSerialNumber
                                && s.nFileIndexHigh == id.nFileIndexHigh
                                && s.nFileIndexLow == id.nFileIndexLow
                                && !o.skip(s.dwFileAttributes)
                        })
                    {
                        alias(sibling);
                    }
                }
            }
        }
        len = buf.len() as u32;
        if interrupted() || unsafe { FindNextFileNameW(names.0, &mut len, buf.as_mut_ptr()) } == 0 {
            break;
        }
    }
    Some(size)
}
