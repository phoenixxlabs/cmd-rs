//! Localized help for legacy scripts that parse or redirect the output of /?.
//! Map the installed message table as data only. No interpreter is started.
use crate::win::*;
use std::ptr::null;

// The first message is the base text. Remaining messages require extensions.
// These resource IDs are implementation details of Windows. A missing message
// makes the caller use built-in help for the whole command.
fn ids(name: &str) -> &'static [u32] {
    match name {
        "cd" | "chdir" => &[0x237d, 0x400023ae],
        "cls" => &[0x237e],
        "copy" => &[0x237f],
        "date" => &[0x2380, 0x400023b0],
        "del" | "erase" => &[0x2381, 0x400023ad],
        "dir" => &[0x2382],
        "exit" => &[0x2383, 0x4000274c],
        "md" | "mkdir" => &[0x2384, 0x400023af],
        "path" => &[0x2385],
        "prompt" => &[0x2386, 0x400023b2],
        "rd" | "rmdir" => &[0x2387],
        "ren" | "rename" => &[0x2388],
        "set" => &[0x2389, 0x400023b5, 0x400023b6, 0x400023b7, 0x400023b8],
        "time" => &[0x238a, 0x400023b1],
        "type" => &[0x238b],
        "ver" => &[0x238c],
        "verify" => &[0x238d],
        "vol" => &[0x238e],
        "call" => &[0x238f, 0x400023bb, 0x400023bc],
        "rem" => &[0x2390],
        "pause" => &[0x2391],
        "echo" => &[0x2392],
        "goto" => &[0x2393, 0x400023b9],
        "shift" => &[0x2394, 0x400023ba],
        "if" => &[0x2395, 0x400023c5, 0x400023c6],
        "for" => &[0x2396, 0x400023c1, 0x400023c2, 0x400023c3, 0x400023c4],
        "start" => &[0x40002397, 0x400023bf],
        "break" => &[0x40002398, 0x400023c0],
        "assoc" => &[0x400023a2],
        "ftype" => &[0x400023a4],
        "setlocal" => &[0x40002714, 0x400023bd],
        "endlocal" => &[0x40002715, 0x400023be],
        "title" => &[0x40002716],
        "dpath" => &[0x40002717],
        "move" => &[0x40002718],
        "pushd" => &[0x40002719, 0x400023b3],
        "popd" => &[0x4000271a, 0x400023b4],
        "color" => &[0x40002723],
        "mklink" => &[0x4000272a],
        _ => &[],
    }
}

pub fn localized(name: &str, extensions: bool) -> Option<String> {
    let messages = ids(name);
    if messages.is_empty() {
        return None;
    }
    let messages = if extensions { messages } else { &messages[..1] };
    Some(resources(messages)?.concat())
}

pub(super) fn resources(messages: &[u32]) -> Option<Vec<String>> {
    let mut path = vec![0u16; 32768];
    let n = unsafe { GetSystemDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
    if n == 0 || n >= path.len() {
        return None;
    }
    path.truncate(n);
    let system = String::from_utf16_lossy(&path);
    if let Some(text) = read_messages(&format!(r"{system}\cmd.exe"), messages) {
        return Some(text);
    }
    // When cmd-rs occupies the system path, its image has no Microsoft
    // message table. Read the installed language resources in UI order.
    let mut count = 0;
    let mut size = 0;
    const UI_NAMES: u32 = 0x08 | 0x10 | 0x20; // names with system and user fallback
    unsafe { GetThreadPreferredUILanguages(UI_NAMES, &mut count, std::ptr::null_mut(), &mut size) };
    if size == 0 {
        return None;
    }
    let mut names = vec![0u16; size as usize];
    if unsafe { GetThreadPreferredUILanguages(UI_NAMES, &mut count, names.as_mut_ptr(), &mut size) } == 0 {
        return None;
    }
    for name in names.split(|&c| c == 0).take(count as usize) {
        let lang = String::from_utf16_lossy(name);
        if lang.is_empty() || !lang.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            continue;
        }
        if let Some(text) = read_messages(&format!(r"{system}\{lang}\cmd.exe.mui"), messages) {
            return Some(text);
        }
    }
    None
}

fn read_messages(file: &str, messages: &[u32]) -> Option<Vec<String>> {
    let path = w(file);
    // LOAD_LIBRARY_AS_IMAGE_RESOURCE | LOAD_LIBRARY_AS_DATAFILE
    let module = unsafe { LoadLibraryExW(path.as_ptr(), 0, 0x22) };
    if module == 0 {
        return None;
    }
    let mut text = Vec::new();
    let mut buf = vec![0u16; 16384];
    let mut complete = true;
    for &id in messages {
        // FROM_HMODULE | IGNORE_INSERTS. Keep literal batch parameters intact.
        let len = unsafe {
            FormatMessageW(
                0xa00,
                module as *const _,
                id,
                0,
                buf.as_mut_ptr(),
                buf.len() as u32,
                null(),
            )
        };
        if len == 0 {
            complete = false;
            break;
        }
        text.push(String::from_utf16_lossy(&buf[..len as usize]).replace("%%", "%"));
    }
    unsafe { FreeLibrary(module) };
    complete.then_some(text)
}
