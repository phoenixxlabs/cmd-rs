//! Output and input the way cmd.exe does it: UTF-16 straight to a console, the console code page (or raw
//! UTF-16 with /U) to files and pipes. Nothing is buffered, so output interleaves correctly with children.

use crate::win::*;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// `/U`: write UTF-16 to pipes and files instead of the console code page.
pub static UNICODE_OUT: AtomicBool = AtomicBool::new(false);

/// The code page for text written to files and pipes. It is the one the console had when the line being
/// run was read: `chcp 65001 & echo é` still writes in the old one, the next line in the new.
static OUT_CP: AtomicU32 = AtomicU32::new(0);

/// A line of commands has been read while the console uses this code page.
pub fn use_code_page(cp: u32) {
    OUT_CP.store(cp, Ordering::Relaxed);
}

/// The code page of the line being run.
pub fn code_page() -> u32 {
    match OUT_CP.load(Ordering::Relaxed) {
        0 => unsafe { GetConsoleOutputCP() },
        cp => cp,
    }
}

pub fn stdin() -> HANDLE {
    unsafe { GetStdHandle(STD_INPUT_HANDLE) }
}
pub fn stdout() -> HANDLE {
    unsafe { GetStdHandle(STD_OUTPUT_HANDLE) }
}
pub fn stderr() -> HANDLE {
    unsafe { GetStdHandle(STD_ERROR_HANDLE) }
}

pub fn is_console(h: HANDLE) -> bool {
    let mut mode = 0u32;
    unsafe { GetConsoleMode(h, &mut mode) != 0 }
}

pub fn encode(s: &str, cp: u32) -> Vec<u8> {
    if cp == CP_UTF8 {
        return s.as_bytes().to_vec();
    }
    let wide: Vec<u16> = s.encode_utf16().collect();
    if wide.is_empty() {
        return Vec::new();
    }
    unsafe {
        let n = WideCharToMultiByte(cp, 0, wide.as_ptr(), wide.len() as i32, null_mut(), 0, std::ptr::null(), null_mut());
        let mut out = vec![0u8; n.max(0) as usize];
        WideCharToMultiByte(cp, 0, wide.as_ptr(), wide.len() as i32, out.as_mut_ptr(), n, std::ptr::null(), null_mut());
        out
    }
}

pub fn decode(bytes: &[u8], cp: u32) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    if cp == CP_UTF8 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    unsafe {
        let n = MultiByteToWideChar(cp, 0, bytes.as_ptr(), bytes.len() as i32, null_mut(), 0);
        let mut out = vec![0u16; n.max(0) as usize];
        MultiByteToWideChar(cp, 0, bytes.as_ptr(), bytes.len() as i32, out.as_mut_ptr(), n);
        String::from_utf16_lossy(&out)
    }
}

pub fn write_bytes(h: HANDLE, mut bytes: &[u8]) -> bool {
    while !bytes.is_empty() {
        let mut n = 0u32;
        let chunk = bytes.len().min(1 << 20) as u32;
        if unsafe { WriteFile(h, bytes.as_ptr(), chunk, &mut n, null_mut()) } == 0 || n == 0 {
            return false;
        }
        bytes = &bytes[n as usize..];
    }
    true
}

/// Write text to a handle: UTF-16 to a console, otherwise converted to the code page of the current line.
pub fn write(h: HANDLE, s: &str) -> bool {
    if s.is_empty() {
        return true;
    }
    if is_console(h) {
        let wide: Vec<u16> = s.encode_utf16().collect();
        let mut rest = &wide[..];
        while !rest.is_empty() {
            let mut n = 0u32;
            let chunk = rest.len().min(16 * 1024) as u32;
            if unsafe { WriteConsoleW(h, rest.as_ptr(), chunk, &mut n, null_mut()) } == 0 || n == 0 {
                return false;
            }
            rest = &rest[n as usize..];
        }
        return true;
    }
    if UNICODE_OUT.load(Ordering::Relaxed) {
        let bytes: Vec<u8> = s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        return write_bytes(h, &bytes);
    }
    write_bytes(h, &encode(s, code_page()))
}

pub fn out(s: &str) {
    write(stdout(), s);
}
pub fn outln(s: &str) {
    let mut t = String::with_capacity(s.len() + 2);
    t.push_str(s);
    t.push_str("\r\n");
    write(stdout(), &t);
}
pub fn err(s: &str) {
    write(stderr(), s);
}
pub fn errln(s: &str) {
    let mut t = String::with_capacity(s.len() + 2);
    t.push_str(s);
    t.push_str("\r\n");
    write(stderr(), &t);
}

/// Read one line from a handle that is not a console. Disk files are read in blocks and the position put
/// back to just after the line; pipes are read a byte at a time, so input meant for a child is never taken.
fn read_line_bytes(h: HANDLE) -> Option<Vec<u8>> {
    let mut line: Vec<u8> = Vec::new();
    let seekable = unsafe { GetFileType(h) } == FILE_TYPE_DISK;
    if seekable {
        let mut buf = [0u8; 512];
        loop {
            let mut n = 0u32;
            if unsafe { ReadFile(h, buf.as_mut_ptr(), buf.len() as u32, &mut n, null_mut()) } == 0 || n == 0 {
                return if line.is_empty() { None } else { Some(line) };
            }
            let got = &buf[..n as usize];
            if let Some(p) = got.iter().position(|&b| b == b'\n') {
                line.extend_from_slice(&got[..=p]);
                let back = n as i64 - (p as i64 + 1);
                if back > 0 {
                    unsafe { SetFilePointerEx(h, -back, null_mut(), FILE_CURRENT) };
                }
                return Some(line);
            }
            line.extend_from_slice(got);
        }
    }
    loop {
        let mut b = 0u8;
        let mut n = 0u32;
        if unsafe { ReadFile(h, &mut b, 1, &mut n, null_mut()) } == 0 || n == 0 {
            return if line.is_empty() { None } else { Some(line) };
        }
        line.push(b);
        if b == b'\n' {
            return Some(line);
        }
    }
}

/// A line of input without its line ending; `None` at end of input. Works for consoles, files and pipes.
pub fn read_line() -> Option<String> {
    read_line_full().map(|(l, _, _)| l)
}

/// The answer to a question (Y/N, a new date). When it comes from a file or pipe cmd shows it, so that
/// the output reads like a console session.
pub fn read_reply() -> Option<String> {
    let l = read_line()?;
    if !is_console(stdin()) {
        out(&format!("{l}\r\n"));
    }
    Some(l)
}

/// Line text, whether it ended, and whether the original terminator was CRLF.
pub fn read_line_full() -> Option<(String, bool, bool)> {
    let h = stdin();
    if is_console(h) {
        let mut buf = vec![0u16; 8192];
        let mut n = 0u32;
        unsafe { SetLastError(0) };
        if unsafe { ReadConsoleW(h, buf.as_mut_ptr(), buf.len() as u32, &mut n, null_mut()) } == 0 {
            return None;
        }
        if n == 0 {
            // Ctrl+C. The handler thread raises its flag a moment after the read is abandoned: give it
            // that moment, so that whoever asked sees the interruption straight away.
            if last_error() == ERROR_OPERATION_ABORTED {
                let flag = &crate::shell::CTRL_C;
                let t0 = unsafe { GetTickCount64() };
                while !flag.load(std::sync::atomic::Ordering::SeqCst) && unsafe { GetTickCount64() } - t0 < 50 {
                    unsafe { Sleep(1) };
                }
            }
            return None;
        }
        let mut s = String::from_utf16_lossy(&buf[..n as usize]);
        while s.ends_with('\n') || s.ends_with('\r') {
            s.pop();
        }
        if let Some(z) = s.find('\x1a') {
            s.truncate(z);
        }
        return Some((s, true, true));
    }
    let bytes = read_line_bytes(h)?;
    let mut s = decode(&bytes, unsafe { GetConsoleCP() });
    let complete = s.ends_with('\n');
    if complete {
        s.pop();
    }
    // carriage returns are not part of a line, wherever they are
    s.retain(|c| c != '\r');
    Some((s, complete, bytes.ends_with(b"\r\n")))
}

/// The answer to SET /P. A console gives a line. A file or pipe is read the way cmd reads it: one block of
/// up to 1023 bytes, ended at the first carriage return (a lone line feed does not end it). A file is then
/// put back to just after that line; whatever else came out of a pipe is gone.
pub fn read_answer() -> Option<String> {
    let h = stdin();
    if is_console(h) {
        return read_line();
    }
    let mut buf = [0u8; 1023];
    let mut n = 0u32;
    if unsafe { ReadFile(h, buf.as_mut_ptr(), buf.len() as u32, &mut n, null_mut()) } == 0 || n == 0 {
        return None;
    }
    let got = &buf[..n as usize];
    let line = match got.iter().position(|&b| b == b'\r') {
        Some(i) => {
            if unsafe { GetFileType(h) } == FILE_TYPE_DISK {
                let used = if got.get(i + 1) == Some(&b'\n') { i + 2 } else { i + 1 };
                unsafe { SetFilePointerEx(h, used as i64 - n as i64, null_mut(), FILE_CURRENT) };
            }
            &got[..i]
        }
        None => got,
    };
    Some(decode(line, unsafe { GetConsoleCP() }))
}

/// Wait for one key press (PAUSE). From a file or pipe, one byte is consumed instead.
pub fn read_key() {
    let h = stdin();
    if is_console(h) {
        let mut old = 0u32;
        unsafe {
            GetConsoleMode(h, &mut old);
            // Ctrl+C is taken as a key here, so that it ends the wait even when a parent left the
            // Ctrl+C signal switched off; it is then handled as the interruption it is.
            SetConsoleMode(h, old & !(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT));
            let mut rec: INPUT_RECORD = std::mem::zeroed();
            loop {
                let mut n = 0u32;
                if ReadConsoleInputW(h, &mut rec, 1, &mut n) == 0 || n == 0 {
                    break;
                }
                // a real character or a non-modifier key going down
                if rec.EventType == KEY_EVENT
                    && rec.key.bKeyDown != 0
                    && !matches!(rec.key.wVirtualKeyCode, 0x10..=0x12 | 0x14 | 0x5B | 0x5C | 0x90 | 0x91)
                {
                    if rec.key.uChar == 3 {
                        crate::shell::CTRL_C.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                    break;
                }
            }
            SetConsoleMode(h, old);
        }
        return;
    }
    let mut b = 0u8;
    let mut n = 0u32;
    unsafe { ReadFile(h, &mut b, 1, &mut n, null_mut()) };
}

/// Console width in columns; 80 when output is not a console (as cmd assumes).
pub fn console_width() -> usize {
    let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
    if unsafe { GetConsoleScreenBufferInfo(stdout(), &mut info) } != 0 && info.dwSize.x > 0 {
        info.dwSize.x as usize
    } else {
        80
    }
}

/// Rows visible in the console window, for /P paging.
pub fn console_height() -> usize {
    let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
    if unsafe { GetConsoleScreenBufferInfo(stdout(), &mut info) } != 0 {
        (info.srWindow.bottom - info.srWindow.top + 1).max(2) as usize
    } else {
        25
    }
}

/// Read a whole file.
pub fn read_file(path: &str) -> Result<Vec<u8>, u32> {
    unsafe {
        let h = CreateFileW(
            w(path).as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            0,
        );
        if h == INVALID_HANDLE_VALUE {
            return Err(last_error());
        }
        let mut size = 0i64;
        GetFileSizeEx(h, &mut size);
        let mut data = Vec::with_capacity(size.max(0) as usize);
        let mut buf = [0u8; 16384];
        loop {
            let mut n = 0u32;
            if ReadFile(h, buf.as_mut_ptr(), buf.len() as u32, &mut n, null_mut()) == 0 || n == 0 {
                break;
            }
            data.extend_from_slice(&buf[..n as usize]);
        }
        CloseHandle(h);
        Ok(data)
    }
}

/// Read everything from a handle until it closes (a child's output pipe).
pub fn read_all(h: HANDLE) -> Vec<u8> {
    let mut data = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let mut n = 0u32;
        if unsafe { ReadFile(h, buf.as_mut_ptr(), buf.len() as u32, &mut n, null_mut()) } == 0 || n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n as usize]);
    }
    data
}
