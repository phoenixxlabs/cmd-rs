//! Temporary drive owned by one successful UNC PUSHD.
use crate::win::{cwd, lazy_fn, w, GetLogicalDrives, GetWindowsDirectoryW, SetCurrentDirectoryW};
use std::ffi::c_void;
use std::ptr::null;

#[repr(C)]
struct NetResource {
    scope: u32,
    kind: u32,
    display: u32,
    usage: u32,
    local: *const u16,
    remote: *const u16,
    comment: *const u16,
    provider: *const u16,
}

type AddConnection = unsafe extern "system" fn(resource: *const NetResource, password: *const u16, user: *const u16, flags: u32) -> u32;
type GetConnection = unsafe extern "system" fn(local: *const u16, remote: *mut u16, size: *mut u32) -> u32;
type CancelConnection = unsafe extern "system" fn(local: *const u16, flags: u32, force: i32) -> u32;

// mpr.dll is not one of the DLLs Windows always takes from System32. Linked
// normally, a file of that name beside a portable copy would load at startup.
struct Mpr {
    add: AddConnection,
    get: GetConnection,
    cancel: CancelConnection,
}

fn mpr() -> Option<Mpr> {
    let f = |name: &[u8]| Some(lazy_fn("mpr.dll", name)).filter(|f| !f.is_null());
    let (add, get, cancel) = (f(b"WNetAddConnection2W\0")?, f(b"WNetGetConnectionW\0")?, f(b"WNetCancelConnection2W\0")?);
    unsafe {
        Some(Mpr {
            add: std::mem::transmute::<*const c_void, AddConnection>(add),
            get: std::mem::transmute::<*const c_void, GetConnection>(get),
            cancel: std::mem::transmute::<*const c_void, CancelConnection>(cancel),
        })
    }
}

pub(crate) struct Drive {
    local: String,
    remote: String,
}

impl Drive {
    pub fn connect(path: &str) -> Result<(Self, String), u32> {
        let mut parts = path[2..].splitn(3, '\\');
        let host = parts.next().unwrap_or_default();
        let share = parts.next().unwrap_or_default();
        if matches!(host, "" | "." | "?") || share.is_empty() {
            return Err(67); // ERROR_BAD_NET_NAME
        }
        let remote = format!(r"\\{host}\{share}");
        let target = w(&remote);
        let mpr = mpr().ok_or(126u32)?; // ERROR_MOD_NOT_FOUND
        let used = unsafe { GetLogicalDrives() };
        for letter in (b'A'..=b'Z').rev() {
            if used & (1 << (letter - b'A')) != 0 {
                continue;
            }
            let local = format!("{}:", letter as char);
            let name = w(&local);
            let resource = NetResource {
                scope: 0,
                kind: 1,
                display: 0,
                usage: 0,
                local: name.as_ptr(),
                remote: target.as_ptr(),
                comment: null(),
                provider: null(),
            };
            // CONNECT_TEMPORARY, current identity, no interactive prompts.
            match unsafe { (mpr.add)(&resource, null(), null(), 4) } {
                0 => {
                    let mapped = format!(r"{local}\{}", parts.next().unwrap_or_default());
                    return Ok((Self { local, remote }, mapped));
                }
                85 | 1202 => continue, // assigned or remembered drive
                code => return Err(code),
            }
        }
        Err(15)
    }
}

impl Drop for Drive {
    fn drop(&mut self) {
        // A child may have reassigned the letter. Never cancel by share name
        // or force a disconnect while another process has open files.
        let Some(mpr) = mpr() else { return };
        let name = w(&self.local);
        let mut buf = vec![0u16; 32768];
        let mut size = buf.len() as u32;
        if unsafe { (mpr.get)(name.as_ptr(), buf.as_mut_ptr(), &mut size) } != 0 {
            return;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        if !String::from_utf16_lossy(&buf[..end]).eq_ignore_ascii_case(&self.remote) {
            return;
        }
        // On shell exit without POPD, release the current directory handle.
        if cwd().get(..2).is_some_and(|d| d.eq_ignore_ascii_case(&self.local)) {
            let n = unsafe { GetWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
            if n > 0 && n < buf.len() {
                unsafe { SetCurrentDirectoryW(buf.as_ptr()) };
            }
        }
        unsafe { (mpr.cancel)(name.as_ptr(), 0, 0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_the_network_functions_on_demand() {
        let mpr = mpr().expect("mpr.dll in System32");
        let (mut buf, mut size) = ([0u16; 8], 8);
        // ERROR_BAD_DEVICE for a name that cannot be a drive. No network involved.
        assert_eq!(unsafe { (mpr.get)(w("nodrive").as_ptr(), buf.as_mut_ptr(), &mut size) }, 1200);
    }
}
