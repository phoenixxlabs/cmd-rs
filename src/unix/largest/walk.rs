//! Read directory entries in batches. Keep a parent handle while its children
//! are queued so Windows can resolve one name instead of the whole path.
use super::{interrupted, Options, Relaxed, State};
use crate::win::{FILE_ATTRIBUTE_DIRECTORY, FILE_FLAG_BACKUP_SEMANTICS};
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::os::windows::{
    ffi::{OsStrExt, OsStringExt},
    fs::OpenOptionsExt,
    io::{AsRawHandle, FromRawHandle, RawHandle},
};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::Arc;

pub(super) const SPECIAL: u32 = 0x200 | 0x800; // sparse or compressed

pub(super) fn allocated(path: &Path, attr: u32) -> std::io::Result<u64> {
    use crate::win::{GetCompressedFileSizeW, GetFileInformationByHandleEx, SetLastError, HANDLE};
    if attr & SPECIAL != 0 {
        let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut high = 0;
        let low = unsafe {
            SetLastError(0);
            GetCompressedFileSizeW(name.as_ptr(), &mut high)
        };
        if low == u32::MAX {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() != Some(0) {
                return Err(err);
            }
        }
        return Ok((high as u64) << 32 | low as u64);
    }
    let file = OpenOptions::new().access_mode(0x80).custom_flags(0x00200000).open(path)?;
    // FILE_STANDARD_INFO begins with AllocationSize.
    let mut info = [0u64; 3];
    if unsafe { GetFileInformationByHandleEx(file.as_raw_handle() as HANDLE, 1, info.as_mut_ptr().cast(), 24) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(info[0])
}

#[repr(C)]
struct UnicodeString {
    len: u16,
    capacity: u16,
    data: *const u16,
}
#[repr(C)]
struct Attributes {
    length: u32,
    parent: RawHandle,
    name: *const UnicodeString,
    flags: u32,
    security: RawHandle,
    qos: RawHandle,
}
#[repr(C)]
#[derive(Default)]
struct Status {
    status: usize,
    bytes: usize,
}

#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" {
    fn NtOpenFile(handle: *mut RawHandle, access: u32, attrs: *const Attributes, result: *mut Status, share: u32, options: u32) -> i32;
    fn NtQueryDirectoryFile(
        handle: RawHandle,
        event: RawHandle,
        apc: RawHandle,
        context: RawHandle,
        result: *mut Status,
        buf: *mut u64,
        len: u32,
        class: u32,
        single: u8,
        pattern: *const UnicodeString,
        restart: u8,
    ) -> i32;
}

pub(super) struct Folder {
    path: PathBuf,
    handle: File,
}

// Most directories are leaves. Keep the component exactly as returned by
// NTFS and materialize a display path only for a hit, a parent or an error.
pub(super) enum Job {
    Root(PathBuf),
    Child { parent: Arc<Folder>, name: Box<[u16]> },
}

impl Job {
    pub fn root(path: PathBuf) -> Self {
        Self::Root(path)
    }
    pub fn path(&self) -> PathBuf {
        match self {
            Self::Root(p) => p.clone(),
            Self::Child { parent, name } => parent.path.join(OsString::from_wide(name)),
        }
    }
    fn open(&self) -> Option<File> {
        const LIST_SYNC: u32 = 0x100001; // FILE_LIST_DIRECTORY | SYNCHRONIZE
        let (parent, name) = match self {
            Self::Root(p) => {
                return OpenOptions::new().access_mode(LIST_SYNC).custom_flags(FILE_FLAG_BACKUP_SEMANTICS | 0x00200000).open(p).ok()
            }
            Self::Child { parent, name } => (&parent.handle, name),
        };
        let len = u16::try_from(name.len() * 2).ok()?;
        let text = UnicodeString { len, capacity: len, data: name.as_ptr() };
        let attrs = Attributes {
            length: size_of::<Attributes>() as u32,
            parent: parent.as_raw_handle(),
            name: &text,
            flags: 0, // Use the exact name from the parent, including in case-sensitive folders.
            security: null_mut(),
            qos: null_mut(),
        };
        let mut handle = null_mut();
        // FILE_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT | FILE_OPEN_REPARSE_POINT.
        // The returned handle is owned by this job, never borrowed from parent.
        let rc = unsafe { NtOpenFile(&mut handle, LIST_SYNC, &attrs, &mut Status::default(), 7, 0x00200021) };
        if rc != 0 {
            return None;
        }
        Some(unsafe { File::from_raw_handle(handle) })
    }
}

pub(super) struct Reader {
    buffer: Vec<u64>,
}
impl Reader {
    pub fn new() -> Self {
        Self { buffer: vec![0; 8192] }
    }

    // If a provider rejects the native query, let read_dir handle that folder.
    pub fn read(&mut self, job: &Job, children: &mut Vec<Job>, s: &State, o: &Options) -> Option<u64> {
        let handle = job.open()?;
        let mut dir = Some(handle);
        let mut parent: Option<Arc<Folder>> = None;
        let mut query_bytes = 4096;
        let mut count = 0;
        let mut first = true;
        while !interrupted() {
            let mut status = Status::default();
            let rc = unsafe {
                NtQueryDirectoryFile(
                    dir.as_ref().or_else(|| parent.as_ref().map(|p| &p.handle))?.as_raw_handle(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    &mut status,
                    self.buffer.as_mut_ptr(),
                    query_bytes,
                    1,
                    0,
                    null(),
                    first as u8,
                )
            };
            // STATUS_NO_MORE_FILES
            if rc == 0x80000006u32 as i32 {
                break;
            }
            if rc != 0 || status.bytes < 64 || status.bytes > query_bytes as usize {
                return None;
            }
            first = false;
            // Most folders fit in one page. Grow for crowded folders only.
            if status.bytes > 3072 {
                query_bytes = (self.buffer.len() * 8) as u32;
            }
            // FILE_DIRECTORY_INFORMATION is aligned to 8 bytes. Check the
            // returned byte count and each name before interpreting UTF-16.
            let mut offset = 0;
            loop {
                let header = self.buffer.get(offset / 8..)?.get(..8)?;
                let next = header[0] as u32 as usize;
                let size = header[5]; // EndOfFile at byte 40, AllocationSize at byte 48.
                let attr = header[7] as u32;
                let bytes = (header[7] >> 32) as usize;
                let extent = if next == 0 { status.bytes - offset } else { next };
                if extent > status.bytes - offset
                    || extent < 64
                    || bytes > extent - 64
                    || !bytes.is_multiple_of(2)
                    || !next.is_multiple_of(8)
                {
                    return None;
                }
                if !o.skip(attr) {
                    let directory = attr & FILE_ATTRIBUTE_DIRECTORY != 0;
                    if !directory {
                        count += 1
                    }
                    if directory
                        || (o.allocated && attr & SPECIAL != 0)
                        || (if o.allocated { header[6] } else { size }) >= s.cutoff.load(Relaxed)
                    {
                        // Pointer and byte count are within the aligned, initialized buffer.
                        let name = unsafe { std::slice::from_raw_parts(self.buffer.as_ptr().add(offset / 8 + 8).cast::<u16>(), bytes / 2) };

                        if directory {
                            if name != [46]
                                && name != [46, 46]
                                && (o.search_hidden.is_none()
                                    || name.len() != super::FOLDER_TRASH.len()
                                    || !o.skip_folder(&OsString::from_wide(name)))
                            {
                                // Skip . and ..
                                let folder =
                                    parent.get_or_insert_with(|| Arc::new(Folder { path: job.path(), handle: dir.take().unwrap() }));
                                children.push(Job::Child { parent: folder.clone(), name: name.into() });
                            }
                        } else if o.name.as_ref().is_none_or(|q| String::from_utf16_lossy(name).to_lowercase().contains(q)) {
                            s.consider(o, attr, size, Some(header[6]), || job.path().join(OsString::from_wide(name)))
                        }
                    }
                }
                if next == 0 {
                    break;
                }
                offset += next;
            }
        }
        Some(count)
    }
}
