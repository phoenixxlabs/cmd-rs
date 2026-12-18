//! The Windows API, declared by hand. Everything is imported straight from kernel32 / kernelbase / ntdll
//! (already in every process), so starting the shell loads no extra DLLs. The few functions that live
//! elsewhere (shell32, advapi32) are looked up the first time they are needed.
#![allow(non_snake_case, non_camel_case_types, dead_code, clippy::upper_case_acronyms, clippy::too_many_arguments)]

use core::ffi::c_void;
use std::ptr::{null, null_mut};

pub type HANDLE = isize;
pub type BOOL = i32;
pub const INVALID_HANDLE_VALUE: HANDLE = -1;

pub const STD_INPUT_HANDLE: u32 = -10i32 as u32;
pub const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
pub const STD_ERROR_HANDLE: u32 = -12i32 as u32;

pub const GENERIC_READ: u32 = 0x8000_0000;
pub const GENERIC_WRITE: u32 = 0x4000_0000;
pub const FILE_SHARE_READ: u32 = 1;
pub const FILE_SHARE_WRITE: u32 = 2;
pub const FILE_SHARE_DELETE: u32 = 4;
pub const CREATE_NEW: u32 = 1;
pub const CREATE_ALWAYS: u32 = 2;
pub const OPEN_EXISTING: u32 = 3;
pub const OPEN_ALWAYS: u32 = 4;
pub const FILE_ATTRIBUTE_READONLY: u32 = 0x1;
pub const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
pub const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
pub const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
pub const FILE_ATTRIBUTE_ARCHIVE: u32 = 0x20;
pub const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
pub const FILE_ATTRIBUTE_TEMPORARY: u32 = 0x100;
pub const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
pub const FILE_ATTRIBUTE_COMPRESSED: u32 = 0x800;
pub const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;
pub const FILE_ATTRIBUTE_NOT_CONTENT_INDEXED: u32 = 0x2000;
pub const FILE_ATTRIBUTE_INTEGRITY_STREAM: u32 = 0x8000;
pub const FILE_ATTRIBUTE_NO_SCRUB_DATA: u32 = 0x2_0000;
pub const FILE_ATTRIBUTE_ENCRYPTED: u32 = 0x4000;
pub const INVALID_FILE_ATTRIBUTES: u32 = u32::MAX;
pub const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
pub const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
pub const FILE_TYPE_DISK: u32 = 1;
pub const FILE_APPEND_DATA: u32 = 4;
pub const FILE_TYPE_CHAR: u32 = 2;
pub const FILE_TYPE_PIPE: u32 = 3;
pub const FILE_BEGIN: u32 = 0;
pub const FILE_CURRENT: u32 = 1;
pub const FILE_END: u32 = 2;
pub const MOVEFILE_REPLACE_EXISTING: u32 = 1;
pub const MOVEFILE_COPY_ALLOWED: u32 = 2;

pub const ERROR_FILE_NOT_FOUND: u32 = 2;
pub const ERROR_PATH_NOT_FOUND: u32 = 3;
pub const ERROR_ACCESS_DENIED: u32 = 5;
pub const ERROR_INVALID_DRIVE: u32 = 15;
pub const ERROR_NO_MORE_FILES: u32 = 18;
pub const ERROR_NOT_READY: u32 = 21;
pub const ERROR_SHARING_VIOLATION: u32 = 32;
pub const ERROR_FILE_EXISTS: u32 = 80;
pub const ERROR_INVALID_PARAMETER: u32 = 87;
pub const ERROR_HANDLE_EOF: u32 = 38;
pub const ERROR_BROKEN_PIPE: u32 = 109;
pub const ERROR_INVALID_NAME: u32 = 123;
pub const ERROR_DIR_NOT_EMPTY: u32 = 145;
pub const ERROR_ALREADY_EXISTS: u32 = 183;
pub const ERROR_BAD_EXE_FORMAT: u32 = 193;
pub const ERROR_NO_DATA: u32 = 232;
pub const ERROR_PIPE_NOT_CONNECTED: u32 = 233;
pub const ERROR_DIRECTORY: u32 = 267;
pub const ERROR_ELEVATION_REQUIRED: u32 = 740;
pub const ERROR_OPERATION_ABORTED: u32 = 995;
pub const ERROR_PRIVILEGE_NOT_HELD: u32 = 1314;

pub const ENABLE_PROCESSED_INPUT: u32 = 0x1;
pub const ENABLE_LINE_INPUT: u32 = 0x2;
pub const ENABLE_ECHO_INPUT: u32 = 0x4;
pub const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x4;
pub const KEY_EVENT: u16 = 1;
pub const SHIFT_PRESSED: u32 = 0x10;

pub const STARTF_USESHOWWINDOW: u32 = 0x1;
pub const STARTF_USESTDHANDLES: u32 = 0x100;
pub const CREATE_NEW_CONSOLE: u32 = 0x10;
pub const CREATE_SUSPENDED: u32 = 0x4;
pub const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;
pub const CREATE_UNICODE_ENVIRONMENT: u32 = 0x400;
pub const INFINITE: u32 = u32::MAX;
pub const DUPLICATE_SAME_ACCESS: u32 = 2;
pub const HANDLE_FLAG_INHERIT: u32 = 1;

pub const CP_UTF8: u32 = 65001;
pub const LOCALE_USER_DEFAULT: u32 = 0x400;
pub const LOCALE_STHOUSAND: u32 = 0xF;
pub const LOCALE_SDECIMAL: u32 = 0xE;
pub const LOCALE_SDATE: u32 = 0x1D;
pub const LOCALE_STIME: u32 = 0x1E;
pub const LOCALE_IDATE: u32 = 0x21;
pub const LOCALE_SABBREVDAYNAME1: u32 = 0x31;
pub const TIME_NOSECONDS: u32 = 2;

pub const HKEY_CLASSES_ROOT: isize = 0x8000_0000u32 as i32 as isize;
pub const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
pub const HKEY_LOCAL_MACHINE: isize = 0x8000_0002u32 as i32 as isize;
pub const KEY_READ: u32 = 0x20019;
pub const KEY_WRITE: u32 = 0x20006;
pub const REG_SZ: u32 = 1;
pub const REG_EXPAND_SZ: u32 = 2;
pub const REG_DWORD: u32 = 4;

#[repr(C)]
pub struct SECURITY_ATTRIBUTES {
    pub nLength: u32,
    pub lpSecurityDescriptor: *mut c_void,
    pub bInheritHandle: BOOL,
}
#[repr(C)]
pub struct STARTUPINFOW {
    pub cb: u32,
    pub lpReserved: *mut u16,
    pub lpDesktop: *mut u16,
    pub lpTitle: *mut u16,
    pub dwX: u32,
    pub dwY: u32,
    pub dwXSize: u32,
    pub dwYSize: u32,
    pub dwXCountChars: u32,
    pub dwYCountChars: u32,
    pub dwFillAttribute: u32,
    pub dwFlags: u32,
    pub wShowWindow: u16,
    pub cbReserved2: u16,
    pub lpReserved2: *mut u8,
    pub hStdInput: HANDLE,
    pub hStdOutput: HANDLE,
    pub hStdError: HANDLE,
}
#[repr(C)]
pub struct STARTUPINFOEXW {
    pub info: STARTUPINFOW,
    pub attributes: *mut c_void,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct GROUP_AFFINITY {
    pub mask: usize,
    pub group: u16,
    pub reserved: [u16; 3],
}

#[derive(Default)]
pub struct Placement {
    pub node: Option<u16>,
    pub machine: Option<u16>,
    pub affinity: Option<GROUP_AFFINITY>,
}

// Attribute values must outlive the list and the CreateProcessW call.
pub struct LaunchAttributes<'a> {
    storage: Vec<usize>,
    _placement: &'a Placement,
}

impl<'a> LaunchAttributes<'a> {
    pub fn new(p: &'a Placement) -> Result<Self, u32> {
        let count = p.node.is_some() as u32 + p.machine.is_some() as u32;
        let mut list = Self { storage: Vec::new(), _placement: p };
        if count == 0 {
            return Ok(list);
        }
        let mut size = 0;
        unsafe { InitializeProcThreadAttributeList(null_mut(), count, 0, &mut size) };
        if size == 0 {
            return Err(last_error());
        }
        let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
        if unsafe { InitializeProcThreadAttributeList(storage.as_mut_ptr().cast(), count, 0, &mut size) } == 0 {
            return Err(last_error());
        }
        list.storage = storage;
        list.add(0x20004, p.node.as_ref())?;
        list.add(0x20019, p.machine.as_ref())?;
        Ok(list)
    }

    fn add<T>(&mut self, key: usize, value: Option<&'a T>) -> Result<(), u32> {
        if let Some(v) = value {
            let ok = unsafe {
                UpdateProcThreadAttribute(self.ptr(), 0, key, std::ptr::from_ref(v).cast(), size_of::<T>(), null_mut(), null_mut())
            };
            if ok == 0 {
                return Err(last_error());
            }
        }
        Ok(())
    }

    pub fn ptr(&mut self) -> *mut c_void {
        if self.storage.is_empty() {
            null_mut()
        } else {
            self.storage.as_mut_ptr().cast()
        }
    }
}

impl Drop for LaunchAttributes<'_> {
    fn drop(&mut self) {
        if !self.storage.is_empty() {
            unsafe { DeleteProcThreadAttributeList(self.ptr()) };
        }
    }
}

#[repr(C)]
pub struct PROCESS_INFORMATION {
    pub hProcess: HANDLE,
    pub hThread: HANDLE,
    pub dwProcessId: u32,
    pub dwThreadId: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FILETIME {
    pub lo: u32,
    pub hi: u32,
}
impl FILETIME {
    pub fn as_u64(self) -> u64 {
        (self.hi as u64) << 32 | self.lo as u64
    }
    pub fn from_u64(v: u64) -> FILETIME {
        FILETIME { lo: v as u32, hi: (v >> 32) as u32 }
    }
}
#[repr(C)]
pub struct WIN32_FIND_DATAW {
    pub dwFileAttributes: u32,
    pub ftCreationTime: FILETIME,
    pub ftLastAccessTime: FILETIME,
    pub ftLastWriteTime: FILETIME,
    pub nFileSizeHigh: u32,
    pub nFileSizeLow: u32,
    pub dwReserved0: u32,
    pub dwReserved1: u32,
    pub cFileName: [u16; 260],
    pub cAlternateFileName: [u16; 14],
}
#[repr(C)]
#[derive(Default)]
pub struct WIN32_FILE_ATTRIBUTE_DATA {
    pub dwFileAttributes: u32,
    pub ftCreationTime: FILETIME,
    pub ftLastAccessTime: FILETIME,
    pub ftLastWriteTime: FILETIME,
    pub nFileSizeHigh: u32,
    pub nFileSizeLow: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SYSTEMTIME {
    pub wYear: u16,
    pub wMonth: u16,
    pub wDayOfWeek: u16,
    pub wDay: u16,
    pub wHour: u16,
    pub wMinute: u16,
    pub wSecond: u16,
    pub wMilliseconds: u16,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct COORD {
    pub x: i16,
    pub y: i16,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SMALL_RECT {
    pub left: i16,
    pub top: i16,
    pub right: i16,
    pub bottom: i16,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CONSOLE_SCREEN_BUFFER_INFO {
    pub dwSize: COORD,
    pub dwCursorPosition: COORD,
    pub wAttributes: u16,
    pub srWindow: SMALL_RECT,
    pub dwMaximumWindowSize: COORD,
}
#[repr(C)]
pub struct CONSOLE_READCONSOLE_CONTROL {
    pub nLength: u32,
    pub nInitialChars: u32,
    pub dwCtrlWakeupMask: u32,
    pub dwControlKeyState: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct KEY_EVENT_RECORD {
    pub bKeyDown: BOOL,
    pub wRepeatCount: u16,
    pub wVirtualKeyCode: u16,
    pub wVirtualScanCode: u16,
    pub uChar: u16,
    pub dwControlKeyState: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct INPUT_RECORD {
    pub EventType: u16,
    pub _pad: u16,
    pub key: KEY_EVENT_RECORD,
}
#[repr(C)]
pub struct SHELLEXECUTEINFOW {
    pub cbSize: u32,
    pub fMask: u32,
    pub hwnd: isize,
    pub lpVerb: *const u16,
    pub lpFile: *const u16,
    pub lpParameters: *const u16,
    pub lpDirectory: *const u16,
    pub nShow: i32,
    pub hInstApp: isize,
    pub lpIDList: *mut c_void,
    pub lpClass: *const u16,
    pub hkeyClass: isize,
    pub dwHotKey: u32,
    pub hIconOrMonitor: isize,
    pub hProcess: HANDLE,
}
#[repr(C)]
pub struct OSVERSIONINFOW {
    pub dwOSVersionInfoSize: u32,
    pub dwMajorVersion: u32,
    pub dwMinorVersion: u32,
    pub dwBuildNumber: u32,
    pub dwPlatformId: u32,
    pub szCSDVersion: [u16; 128],
}
#[repr(C)]
pub struct WIN32_FIND_STREAM_DATA {
    pub StreamSize: i64,
    pub cStreamName: [u16; 296],
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    pub fn GetStdHandle(n: u32) -> HANDLE;
    pub fn SetStdHandle(n: u32, h: HANDLE) -> BOOL;
    pub fn GetConsoleMode(h: HANDLE, mode: *mut u32) -> BOOL;
    pub fn SetConsoleMode(h: HANDLE, mode: u32) -> BOOL;
    pub fn WriteConsoleW(h: HANDLE, buf: *const u16, n: u32, written: *mut u32, reserved: *mut c_void) -> BOOL;
    pub fn ReadConsoleW(h: HANDLE, buf: *mut u16, n: u32, read: *mut u32, ctl: *mut CONSOLE_READCONSOLE_CONTROL) -> BOOL;
    pub fn ReadConsoleInputW(h: HANDLE, rec: *mut INPUT_RECORD, n: u32, read: *mut u32) -> BOOL;
    pub fn GetConsoleOutputCP() -> u32;
    pub fn GetConsoleCP() -> u32;
    pub fn SetConsoleTitleW(title: *const u16) -> BOOL;
    pub fn GetConsoleTitleW(buf: *mut u16, n: u32) -> u32;
    pub fn GetConsoleScreenBufferInfo(h: HANDLE, info: *mut CONSOLE_SCREEN_BUFFER_INFO) -> BOOL;
    pub fn SetConsoleCursorPosition(h: HANDLE, pos: COORD) -> BOOL;
    pub fn FillConsoleOutputCharacterW(h: HANDLE, ch: u16, n: u32, at: COORD, written: *mut u32) -> BOOL;
    pub fn FillConsoleOutputAttribute(h: HANDLE, attr: u16, n: u32, at: COORD, written: *mut u32) -> BOOL;
    pub fn SetConsoleTextAttribute(h: HANDLE, attr: u16) -> BOOL;
    pub fn SetConsoleCtrlHandler(handler: Option<unsafe extern "system" fn(u32) -> BOOL>, add: BOOL) -> BOOL;
    pub fn FlushConsoleInputBuffer(h: HANDLE) -> BOOL;
    pub fn GetNumberOfConsoleInputEvents(h: HANDLE, n: *mut u32) -> BOOL;
    pub fn PeekConsoleInputW(h: HANDLE, rec: *mut INPUT_RECORD, n: u32, read: *mut u32) -> BOOL;

    pub fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        sa: *const SECURITY_ATTRIBUTES,
        disp: u32,
        flags: u32,
        template: HANDLE,
    ) -> HANDLE;
    pub fn ReadFile(h: HANDLE, buf: *mut u8, n: u32, read: *mut u32, ov: *mut c_void) -> BOOL;
    pub fn WriteFile(h: HANDLE, buf: *const u8, n: u32, written: *mut u32, ov: *mut c_void) -> BOOL;
    pub fn CloseHandle(h: HANDLE) -> BOOL;
    pub fn SetFilePointerEx(h: HANDLE, dist: i64, new: *mut i64, method: u32) -> BOOL;
    pub fn SetEndOfFile(h: HANDLE) -> BOOL;
    pub fn GetFileType(h: HANDLE) -> u32;
    pub fn GetFileSizeEx(h: HANDLE, size: *mut i64) -> BOOL;
    pub fn GetFileAttributesW(name: *const u16) -> u32;
    pub fn SetFileAttributesW(name: *const u16, attr: u32) -> BOOL;
    pub fn GetFileAttributesExW(name: *const u16, level: u32, data: *mut c_void) -> BOOL;
    pub fn FindFirstFileW(pattern: *const u16, data: *mut WIN32_FIND_DATAW) -> HANDLE;
    pub fn FindNextFileW(h: HANDLE, data: *mut WIN32_FIND_DATAW) -> BOOL;
    pub fn FindClose(h: HANDLE) -> BOOL;
    pub fn FindFirstStreamW(name: *const u16, level: u32, data: *mut c_void, flags: u32) -> HANDLE;
    pub fn FindNextStreamW(h: HANDLE, data: *mut c_void) -> BOOL;
    pub fn CreateDirectoryW(name: *const u16, sa: *const SECURITY_ATTRIBUTES) -> BOOL;
    pub fn RemoveDirectoryW(name: *const u16) -> BOOL;
    pub fn DeleteFileW(name: *const u16) -> BOOL;
    pub fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> BOOL;
    pub fn ReplaceFileW(
        replaced: *const u16,
        replacement: *const u16,
        backup: *const u16,
        flags: u32,
        exclude: *mut c_void,
        reserved: *mut c_void,
    ) -> BOOL;
    pub fn CopyFileW(from: *const u16, to: *const u16, fail_if_exists: BOOL) -> BOOL;
    pub fn CopyFileExW(
        from: *const u16,
        to: *const u16,
        progress: Option<unsafe extern "system" fn(i64, i64, i64, i64, u32, u32, HANDLE, HANDLE, *const core::ffi::c_void) -> u32>,
        data: *const core::ffi::c_void,
        cancel: *mut BOOL,
        flags: u32,
    ) -> BOOL;
    pub fn GetFullPathNameW(name: *const u16, n: u32, buf: *mut u16, file_part: *mut *mut u16) -> u32;
    pub fn GetCurrentDirectoryW(n: u32, buf: *mut u16) -> u32;
    pub fn GetWindowsDirectoryW(buf: *mut u16, size: u32) -> u32;
    pub fn SetCurrentDirectoryW(name: *const u16) -> BOOL;
    pub fn GetVolumeInformationW(
        root: *const u16,
        name: *mut u16,
        name_n: u32,
        serial: *mut u32,
        max_comp: *mut u32,
        flags: *mut u32,
        fs: *mut u16,
        fs_n: u32,
    ) -> BOOL;
    pub fn GetDiskFreeSpaceExW(dir: *const u16, avail: *mut u64, total: *mut u64, free: *mut u64) -> BOOL;
    pub fn GetShortPathNameW(long: *const u16, short: *mut u16, n: u32) -> u32;
    pub fn GetDriveTypeW(root: *const u16) -> u32;
    pub fn CreateHardLinkW(new: *const u16, existing: *const u16, sa: *mut SECURITY_ATTRIBUTES) -> BOOL;
    pub fn CreateSymbolicLinkW(link: *const u16, target: *const u16, flags: u32) -> u8;
    pub fn DeviceIoControl(
        h: HANDLE,
        code: u32,
        inbuf: *const c_void,
        in_n: u32,
        outbuf: *mut c_void,
        out_n: u32,
        ret: *mut u32,
        ov: *mut c_void,
    ) -> BOOL;
    pub fn DuplicateHandle(
        src_proc: HANDLE,
        h: HANDLE,
        dst_proc: HANDLE,
        out: *mut HANDLE,
        access: u32,
        inherit: BOOL,
        options: u32,
    ) -> BOOL;
    pub fn CreatePipe(read: *mut HANDLE, write: *mut HANDLE, sa: *const SECURITY_ATTRIBUTES, size: u32) -> BOOL;
    pub fn SetHandleInformation(h: HANDLE, mask: u32, flags: u32) -> BOOL;
    pub fn SetFileTime(h: HANDLE, c: *const FILETIME, a: *const FILETIME, w: *const FILETIME) -> BOOL;

    pub fn FileTimeToLocalFileTime(ft: *const FILETIME, local: *mut FILETIME) -> BOOL;
    pub fn FileTimeToSystemTime(ft: *const FILETIME, st: *mut SYSTEMTIME) -> BOOL;
    pub fn SystemTimeToTzSpecificLocalTime(tz: *const c_void, utc: *const SYSTEMTIME, local: *mut SYSTEMTIME) -> BOOL;
    pub fn GetLocalTime(st: *mut SYSTEMTIME);
    pub fn SetLocalTime(st: *const SYSTEMTIME) -> BOOL;
    pub fn GetSystemTimeAsFileTime(ft: *mut FILETIME);
    pub fn GetLocaleInfoW(lcid: u32, lctype: u32, buf: *mut u16, n: i32) -> i32;
    pub fn GetTimeFormatW(lcid: u32, flags: u32, st: *const SYSTEMTIME, fmt: *const u16, buf: *mut u16, n: i32) -> i32;

    pub fn CreateProcessW(
        app: *const u16,
        cmdline: *mut u16,
        pa: *const SECURITY_ATTRIBUTES,
        ta: *const SECURITY_ATTRIBUTES,
        inherit: BOOL,
        flags: u32,
        env: *const c_void,
        cwd: *const u16,
        si: *const STARTUPINFOW,
        pi: *mut PROCESS_INFORMATION,
    ) -> BOOL;
    pub fn WaitForSingleObject(h: HANDLE, ms: u32) -> u32;
    pub fn GetExitCodeProcess(h: HANDLE, code: *mut u32) -> BOOL;
    pub fn GetCurrentProcess() -> HANDLE;
    pub fn GetProcessAffinityMask(process: HANDLE, process_mask: *mut usize, system_mask: *mut usize) -> BOOL;
    pub fn SetProcessAffinityMask(process: HANDLE, mask: usize) -> BOOL;
    pub fn SetThreadGroupAffinity(thread: HANDLE, affinity: *const GROUP_AFFINITY, old: *mut GROUP_AFFINITY) -> BOOL;
    pub fn ResumeThread(thread: HANDLE) -> u32;
    pub fn GetNumaNodeProcessorMaskEx(node: u16, mask: *mut GROUP_AFFINITY) -> BOOL;
    fn InitializeProcThreadAttributeList(list: *mut c_void, count: u32, flags: u32, size: *mut usize) -> BOOL;
    fn UpdateProcThreadAttribute(
        list: *mut c_void,
        flags: u32,
        key: usize,
        value: *const c_void,
        size: usize,
        prev: *mut c_void,
        returned: *mut usize,
    ) -> BOOL;
    fn DeleteProcThreadAttributeList(list: *mut c_void);
    pub fn GetCurrentProcessId() -> u32;
    pub fn ExitProcess(code: u32) -> !;
    pub fn GetCommandLineW() -> *const u16;
    pub fn GetModuleFileNameW(module: HANDLE, buf: *mut u16, n: u32) -> u32;
    pub fn QueryFullProcessImageNameW(h: HANDLE, flags: u32, buf: *mut u16, n: *mut u32) -> BOOL;

    pub fn GetEnvironmentVariableW(name: *const u16, buf: *mut u16, n: u32) -> u32;
    pub fn SetEnvironmentVariableW(name: *const u16, value: *const u16) -> BOOL;
    pub fn GetEnvironmentStringsW() -> *mut u16;
    pub fn FreeEnvironmentStringsW(block: *mut u16) -> BOOL;

    pub fn GetLastError() -> u32;
    pub fn SetLastError(code: u32);
    pub fn FormatMessageW(flags: u32, src: *const c_void, id: u32, lang: u32, buf: *mut u16, n: u32, args: *const c_void) -> u32;
    pub fn MultiByteToWideChar(cp: u32, flags: u32, src: *const u8, n: i32, dst: *mut u16, dst_n: i32) -> i32;
    pub fn WideCharToMultiByte(
        cp: u32,
        flags: u32,
        src: *const u16,
        n: i32,
        dst: *mut u8,
        dst_n: i32,
        default: *const u8,
        used: *mut BOOL,
    ) -> i32;
    pub fn Sleep(ms: u32);
    pub fn GetTickCount64() -> u64;
    pub fn QueryPerformanceCounter(v: *mut i64) -> BOOL;
    pub fn lstrcmpW(a: *const u16, b: *const u16) -> i32;
    pub fn lstrcmpiW(a: *const u16, b: *const u16) -> i32;
    pub fn GetSystemDirectoryW(buf: *mut u16, size: u32) -> u32;
    pub fn GetThreadPreferredUILanguages(flags: u32, count: *mut u32, names: *mut u16, size: *mut u32) -> BOOL;
    pub fn LoadLibraryExW(name: *const u16, file: HANDLE, flags: u32) -> HANDLE;
    pub fn FreeLibrary(module: HANDLE) -> BOOL;
    pub fn GetProcAddress(module: HANDLE, name: *const u8) -> *const c_void;
    pub fn SetErrorMode(mode: u32) -> u32;
}

// Windows 7 lacks the precise clock export. The legacy build uses the same
// FILETIME epoch with coarser resolution for the time and top utilities.
#[cfg(target_vendor = "win7")]
pub use self::GetSystemTimeAsFileTime as GetSystemTimePreciseAsFileTime;

// On x86 the stdcall linker names carry a byte count (e.g. _RegCloseKey@4),
// but Windows exports the plain names. Use the SDK import library on x86.
#[cfg_attr(target_arch = "x86", link(name = "advapi32"))]
#[cfg_attr(not(target_arch = "x86"), link(name = "kernelbase", kind = "raw-dylib"))]
extern "system" {
    pub fn RegOpenKeyExW(key: isize, sub: *const u16, opt: u32, sam: u32, out: *mut isize) -> i32;
    pub fn RegQueryValueExW(key: isize, name: *const u16, reserved: *mut u32, kind: *mut u32, data: *mut u8, cb: *mut u32) -> i32;
    pub fn RegCloseKey(key: isize) -> i32;
    pub fn RegEnumKeyExW(
        key: isize,
        idx: u32,
        name: *mut u16,
        cch: *mut u32,
        reserved: *mut u32,
        class: *mut u16,
        cch_class: *mut u32,
        ft: *mut FILETIME,
    ) -> i32;
    pub fn RegCreateKeyExW(
        key: isize,
        sub: *const u16,
        reserved: u32,
        class: *const u16,
        opt: u32,
        sam: u32,
        sa: *const c_void,
        out: *mut isize,
        disp: *mut u32,
    ) -> i32;
    pub fn RegSetValueExW(key: isize, name: *const u16, reserved: u32, kind: u32, data: *const u8, cb: u32) -> i32;
    pub fn RegDeleteValueW(key: isize, name: *const u16) -> i32;
    pub fn RegDeleteTreeW(key: isize, sub: *const u16) -> i32;
}

#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" {
    pub fn RtlGetVersion(info: *mut OSVERSIONINFOW) -> i32;
}

// ---- helpers -------------------------------------------------------------------------------------

/// UTF-16, NUL-terminated.
pub fn w(s: &str) -> Vec<u16> {
    let mut v: Vec<u16> = Vec::with_capacity(s.len() + 1);
    v.extend(s.encode_utf16());
    v.push(0);
    v
}

pub fn from_w(s: &[u16]) -> String {
    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..end])
}

/// # Safety
/// `p` must be null or point to a NUL-terminated UTF-16 string.
pub unsafe fn from_wptr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

pub fn last_error() -> u32 {
    unsafe { GetLastError() }
}

/// The system's own text for a Win32 error, e.g. "The system cannot find the file specified."
pub fn error_text(code: u32) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { FormatMessageW(0x1000 | 0x200, null(), code, 0, buf.as_mut_ptr(), buf.len() as u32, null()) };
    let s = String::from_utf16_lossy(&buf[..n as usize]);
    let s = s.trim_end();
    if s.is_empty() {
        format!("Error {code}.")
    } else {
        s.to_string()
    }
}

pub fn get_env(name: &str) -> Option<String> {
    let wn = w(name);
    let mut buf = [0u16; 512];
    unsafe {
        SetLastError(0);
        let n = GetEnvironmentVariableW(wn.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) as usize;
        if n == 0 {
            return if GetLastError() == 203 { None } else { Some(String::new()) };
        }
        if n < buf.len() {
            return Some(String::from_utf16_lossy(&buf[..n]));
        }
        let mut big = vec![0u16; n + 1];
        let n2 = GetEnvironmentVariableW(wn.as_ptr(), big.as_mut_ptr(), big.len() as u32) as usize;
        Some(String::from_utf16_lossy(&big[..n2.min(big.len())]))
    }
}

pub fn set_env(name: &str, value: Option<&str>) -> bool {
    let wn = w(name);
    unsafe {
        match value {
            Some(v) => SetEnvironmentVariableW(wn.as_ptr(), w(v).as_ptr()) != 0,
            None => SetEnvironmentVariableW(wn.as_ptr(), null()) != 0,
        }
    }
}

/// The raw environment block (double-NUL terminated UTF-16), for snapshots.
pub fn env_block() -> Vec<u16> {
    unsafe {
        let p = GetEnvironmentStringsW();
        if p.is_null() {
            return vec![0, 0];
        }
        let mut n = 0;
        while !(*p.add(n) == 0 && *p.add(n + 1) == 0) {
            n += 1;
        }
        let v = std::slice::from_raw_parts(p, n + 2).to_vec();
        FreeEnvironmentStringsW(p);
        v
    }
}

/// Every `NAME=value` in a block, hidden `=X:` entries included.
pub fn env_entries(block: &[u16]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for item in block.split(|&c| c == 0) {
        if item.is_empty() {
            continue;
        }
        // Skip the leading '=' of hidden drive entries. Locate the delimiter
        // in the native block before decoding either side.
        if let Some(i) = item[1..].iter().position(|&c| c == b'=' as u16) {
            out.push((String::from_utf16_lossy(&item[..i + 1]), String::from_utf16_lossy(&item[i + 2..])));
        }
    }
    out
}

pub fn cwd() -> String {
    let mut buf = [0u16; 600];
    let n = unsafe { GetCurrentDirectoryW(buf.len() as u32, buf.as_mut_ptr()) } as usize;
    if n < buf.len() {
        return String::from_utf16_lossy(&buf[..n]);
    }
    let mut big = vec![0u16; n + 1];
    let n = unsafe { GetCurrentDirectoryW(big.len() as u32, big.as_mut_ptr()) } as usize;
    String::from_utf16_lossy(&big[..n])
}

pub fn full_path(p: &str) -> String {
    let wp = w(p);
    let mut buf = [0u16; 600];
    let n = unsafe { GetFullPathNameW(wp.as_ptr(), buf.len() as u32, buf.as_mut_ptr(), null_mut()) } as usize;
    if n == 0 {
        return p.to_string();
    }
    if n < buf.len() {
        return String::from_utf16_lossy(&buf[..n]);
    }
    let mut big = vec![0u16; n + 1];
    let n = unsafe { GetFullPathNameW(wp.as_ptr(), big.len() as u32, big.as_mut_ptr(), null_mut()) } as usize;
    String::from_utf16_lossy(&big[..n])
}

pub fn attrs(p: &str) -> Option<u32> {
    let a = unsafe { GetFileAttributesW(w(p).as_ptr()) };
    (a != INVALID_FILE_ATTRIBUTES).then_some(a)
}
pub fn is_dir(p: &str) -> bool {
    attrs(p).is_some_and(|a| a & FILE_ATTRIBUTE_DIRECTORY != 0)
}
pub fn is_file(p: &str) -> bool {
    attrs(p).is_some_and(|a| a & FILE_ATTRIBUTE_DIRECTORY == 0)
}
pub fn exists(p: &str) -> bool {
    attrs(p).is_some()
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub short: String,
    pub attr: u32,
    pub size: u64,
    pub ctime: u64,
    pub atime: u64,
    pub mtime: u64,
}
impl Entry {
    pub fn is_dir(&self) -> bool {
        self.attr & FILE_ATTRIBUTE_DIRECTORY != 0
    }
    pub fn is_dots(&self) -> bool {
        self.name == "." || self.name == ".."
    }
}

/// Directory enumeration (FindFirstFile/FindNextFile) as an iterator.
pub struct Find {
    h: HANDLE,
    data: Box<WIN32_FIND_DATAW>,
    first: bool,
}
impl Find {
    /// `Err(code)` when nothing matches or the path is bad.
    pub fn new(pattern: &str) -> Result<Find, u32> {
        let mut data: Box<WIN32_FIND_DATAW> = Box::new(unsafe { std::mem::zeroed() });
        let h = unsafe { FindFirstFileW(w(pattern).as_ptr(), &mut *data) };
        if h == INVALID_HANDLE_VALUE {
            return Err(last_error());
        }
        Ok(Find { h, data, first: true })
    }
}
impl Iterator for Find {
    type Item = Entry;
    fn next(&mut self) -> Option<Entry> {
        if !self.first && unsafe { FindNextFileW(self.h, &mut *self.data) } == 0 {
            return None;
        }
        self.first = false;
        let d = &self.data;
        Some(Entry {
            name: from_w(&d.cFileName),
            short: from_w(&d.cAlternateFileName),
            attr: d.dwFileAttributes,
            size: (d.nFileSizeHigh as u64) << 32 | d.nFileSizeLow as u64,
            ctime: d.ftCreationTime.as_u64(),
            atime: d.ftLastAccessTime.as_u64(),
            mtime: d.ftLastWriteTime.as_u64(),
        })
    }
}
impl Drop for Find {
    fn drop(&mut self) {
        unsafe { FindClose(self.h) };
    }
}

/// One file's metadata without enumerating its folder.
pub fn stat(p: &str) -> Option<Entry> {
    let mut d = WIN32_FILE_ATTRIBUTE_DATA::default();
    if unsafe { GetFileAttributesExW(w(p).as_ptr(), 0, &mut d as *mut _ as *mut c_void) } == 0 {
        return None;
    }
    Some(Entry {
        name: String::new(),
        short: String::new(),
        attr: d.dwFileAttributes,
        size: (d.nFileSizeHigh as u64) << 32 | d.nFileSizeLow as u64,
        ctime: d.ftCreationTime.as_u64(),
        atime: d.ftLastAccessTime.as_u64(),
        mtime: d.ftLastWriteTime.as_u64(),
    })
}

thread_local! {
    static STACK_TOP: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Call this first on the thread that runs commands; `stack_used` measures from here.
pub fn mark_stack() {
    let here = 0u8;
    STACK_TOP.set(std::hint::black_box(&here) as *const u8 as usize);
}

/// The stack in use on this thread, in bytes; 0 when it was not marked.
pub fn stack_used() -> usize {
    let here = 0u8;
    STACK_TOP.get().saturating_sub(std::hint::black_box(&here) as *const u8 as usize)
}

/// The reparse tag of a file or folder that is a reparse point, as its folder lists it.
pub fn reparse_tag(path: &str) -> Option<u32> {
    let mut d: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    let h = unsafe { FindFirstFileW(w(path).as_ptr(), &mut d) };
    if h == INVALID_HANDLE_VALUE {
        return None;
    }
    unsafe { FindClose(h) };
    (d.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0).then_some(d.dwReserved0)
}

/// A UTC file time as DIR and `%~t` show it: with the offset from UTC that is in force now, whatever the
/// clocks said on that date.
pub fn wall_time(ft: u64) -> SYSTEMTIME {
    let mut local = FILETIME::default();
    let mut st = SYSTEMTIME::default();
    unsafe {
        FileTimeToLocalFileTime(&FILETIME::from_u64(ft), &mut local);
        FileTimeToSystemTime(&local, &mut st);
    }
    st
}

/// A UTC file time as local wall-clock time, with the daylight-saving rule of that date.
pub fn local_time(ft: u64) -> SYSTEMTIME {
    let f = FILETIME::from_u64(ft);
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    unsafe {
        FileTimeToSystemTime(&f, &mut utc);
        if SystemTimeToTzSpecificLocalTime(null(), &utc, &mut local) == 0 {
            local = utc;
        }
    }
    local
}

pub fn now() -> SYSTEMTIME {
    let mut st = SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut st) };
    st
}

pub fn locale_str(lctype: u32) -> String {
    let mut buf = [0u16; 96];
    let n = unsafe { GetLocaleInfoW(LOCALE_USER_DEFAULT, lctype, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 1 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize - 1])
}

pub fn inheritable() -> SECURITY_ATTRIBUTES {
    SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: null_mut(), bInheritHandle: 1 }
}

/// Read a string value from the registry; `None` when the key or value is missing.
pub fn reg_string(root: isize, key: &str, value: &str) -> Option<String> {
    unsafe {
        let mut h = 0isize;
        if RegOpenKeyExW(root, w(key).as_ptr(), 0, KEY_READ, &mut h) != 0 {
            return None;
        }
        let wv = w(value);
        let mut kind = 0u32;
        let mut cb = 0u32;
        let mut out = None;
        if RegQueryValueExW(h, wv.as_ptr(), null_mut(), &mut kind, null_mut(), &mut cb) == 0 && (kind == REG_SZ || kind == REG_EXPAND_SZ) {
            let mut buf = vec![0u16; cb as usize / 2 + 1];
            let mut cb2 = (buf.len() * 2) as u32;
            if RegQueryValueExW(h, wv.as_ptr(), null_mut(), &mut kind, buf.as_mut_ptr() as *mut u8, &mut cb2) == 0 {
                out = Some(from_w(&buf));
            }
        }
        RegCloseKey(h);
        out
    }
}

pub fn reg_dword(root: isize, key: &str, value: &str) -> Option<u32> {
    unsafe {
        let mut h = 0isize;
        if RegOpenKeyExW(root, w(key).as_ptr(), 0, KEY_READ, &mut h) != 0 {
            return None;
        }
        let mut kind = 0u32;
        let mut data = 0u32;
        let mut cb = 4u32;
        let ok = RegQueryValueExW(h, w(value).as_ptr(), null_mut(), &mut kind, &mut data as *mut u32 as *mut u8, &mut cb) == 0
            && kind == REG_DWORD;
        RegCloseKey(h);
        ok.then_some(data)
    }
}

/// Look a function up in a DLL that is only loaded when first needed.
pub fn lazy_fn(dll: &str, name: &[u8]) -> *const c_void {
    unsafe {
        // LOAD_LIBRARY_SEARCH_SYSTEM32. Never a DLL that lies beside the executable.
        let h = LoadLibraryExW(w(dll).as_ptr(), 0, 0x800);
        if h == 0 {
            return null();
        }
        GetProcAddress(h, name.as_ptr())
    }
}

/// "10.0.26300.9974" (the update revision comes from the registry, as `ver` shows it).
pub fn windows_version() -> String {
    let mut v: OSVERSIONINFOW = unsafe { std::mem::zeroed() };
    v.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOW>() as u32;
    unsafe { RtlGetVersion(&mut v) };
    let ubr = reg_dword(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", "UBR").unwrap_or(0);
    format!("{}.{}.{}.{}", v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber, ubr)
}

// ---- used by the Unix commands ---------------------------------------------------------------------

#[repr(C)]
#[derive(Default)]
pub struct BY_HANDLE_FILE_INFORMATION {
    pub dwFileAttributes: u32,
    pub ftCreationTime: FILETIME,
    pub ftLastAccessTime: FILETIME,
    pub ftLastWriteTime: FILETIME,
    pub dwVolumeSerialNumber: u32,
    pub nFileSizeHigh: u32,
    pub nFileSizeLow: u32,
    pub nNumberOfLinks: u32,
    pub nFileIndexHigh: u32,
    pub nFileIndexLow: u32,
}
#[repr(C)]
#[derive(Default)]
pub struct FILE_BASIC_INFO {
    pub CreationTime: i64,
    pub LastAccessTime: i64,
    pub LastWriteTime: i64,
    pub ChangeTime: i64,
    pub FileAttributes: u32,
}
#[repr(C)]
#[derive(Default)]
pub struct MEMORYSTATUSEX {
    pub dwLength: u32,
    pub dwMemoryLoad: u32,
    pub ullTotalPhys: u64,
    pub ullAvailPhys: u64,
    pub ullTotalPageFile: u64,
    pub ullAvailPageFile: u64,
    pub ullTotalVirtual: u64,
    pub ullAvailVirtual: u64,
    pub ullAvailExtendedVirtual: u64,
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    pub fn GetFileInformationByHandle(h: HANDLE, info: *mut BY_HANDLE_FILE_INFORMATION) -> BOOL;
    pub fn GetFileInformationByHandleEx(h: HANDLE, class: u32, buf: *mut c_void, size: u32) -> BOOL;
    pub fn LocalFree(mem: isize) -> isize;
    pub fn OpenProcess(access: u32, inherit: BOOL, pid: u32) -> HANDLE;
    pub fn TerminateProcess(h: HANDLE, code: u32) -> BOOL;
    pub fn GlobalMemoryStatusEx(status: *mut MEMORYSTATUSEX) -> BOOL;
    pub fn GetLogicalDrives() -> u32;
    pub fn GetConsoleProcessList(list: *mut u32, n: u32) -> u32;
    pub fn GetActiveProcessorCount(group: u16) -> u32;
    pub fn GetProcessTimes(h: HANDLE, created: *mut FILETIME, exited: *mut FILETIME, kernel: *mut FILETIME, user: *mut FILETIME) -> BOOL;
    pub fn GetCompressedFileSizeW(name: *const u16, high: *mut u32) -> u32;
    pub fn GetDiskFreeSpaceW(
        root: *const u16,
        sectors_per_cluster: *mut u32,
        bytes_per_sector: *mut u32,
        free_clusters: *mut u32,
        clusters: *mut u32,
    ) -> BOOL;
    #[cfg(not(target_vendor = "win7"))]
    pub fn GetSystemTimePreciseAsFileTime(ft: *mut FILETIME);
    pub fn LCMapStringEx(
        locale: *const u16,
        flags: u32,
        src: *const u16,
        n: i32,
        dest: *mut u8,
        size: i32,
        version: *mut c_void,
        reserved: *mut c_void,
        handle: isize,
    ) -> i32;
    pub fn CompareStringEx(
        locale: *const u16,
        flags: u32,
        a: *const u16,
        na: i32,
        b: *const u16,
        nb: i32,
        version: *mut c_void,
        reserved: *mut c_void,
        param: isize,
    ) -> i32;
}

#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" {
    pub fn NtQuerySystemInformation(class: u32, buf: *mut c_void, len: u32, ret: *mut u32) -> i32;
    pub fn NtQueryInformationProcess(h: HANDLE, class: u32, buf: *mut c_void, len: u32, ret: *mut u32) -> i32;
}
