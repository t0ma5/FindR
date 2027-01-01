//! What was opened with FindR, the newest first: `%APPDATA%\FindR\opened.dat`.
//!
//! Only paths, no search words and no times. Names on an encrypted drive must not be readable outside it, so Windows
//! encrypts the file with the account of the user.

use crate::settings;
use crate::sys::Handle;
use std::ffi::c_void;
use std::io;
use std::path::PathBuf;
use std::ptr::{null, null_mut};

/// So many are remembered.
pub const MOST: usize = 100;
/// So many are shown above the other results.
pub const SHOWN: usize = 3;

#[repr(C)]
struct Blob {
    len: u32,
    data: *mut u8,
}

#[link(name = "crypt32", kind = "raw-dylib")]
extern "system" {
    fn CryptProtectData(
        from: *const Blob,
        about: *const u16,
        more: *const Blob,
        reserved: *mut c_void,
        ask: *const c_void,
        flags: u32,
        to: *mut Blob,
    ) -> i32;
    fn CryptUnprotectData(
        from: *const Blob,
        about: *mut *mut u16,
        more: *const Blob,
        reserved: *mut c_void,
        ask: *const c_void,
        flags: u32,
        to: *mut Blob,
    ) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn LocalFree(h: Handle) -> Handle;
}

fn crypt(data: &[u8], lock: bool) -> io::Result<Vec<u8>> {
    const NO_WINDOWS: u32 = 1;
    let from = Blob { len: data.len() as u32, data: data.as_ptr().cast_mut() };
    let mut to = Blob { len: 0, data: null_mut() };
    // SAFETY: Windows only reads `from`, and `to` is its own memory until LocalFree
    unsafe {
        let ok = if lock {
            CryptProtectData(&from, null(), null(), null_mut(), null(), NO_WINDOWS, &mut to)
        } else {
            CryptUnprotectData(&from, null_mut(), null(), null_mut(), null(), NO_WINDOWS, &mut to)
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let out = std::slice::from_raw_parts(to.data, to.len as usize).to_vec();
        LocalFree(to.data.cast());
        Ok(out)
    }
}

fn file() -> PathBuf {
    settings::file().with_file_name("opened.dat")
}

/// Empty when there is none, or when it can't be read, for example on another PC.
pub fn load() -> Vec<String> {
    read().unwrap_or_default()
}

/// Empty when there is none. An error when it is there and can't be read.
pub fn read() -> io::Result<Vec<String>> {
    let text = match std::fs::read(file()) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        r => crypt(&r?, false)?,
    };
    Ok(String::from_utf8_lossy(&text).lines().filter(|l| !l.is_empty()).take(MOST).map(String::from).collect())
}

/// An empty list takes the file away.
pub fn save(list: &[String]) -> io::Result<()> {
    let to = file();
    if list.is_empty() {
        return match std::fs::remove_file(to) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    settings::write_whole(&to, &crypt(list.join("\n").as_bytes(), true)?)
}

/// Puts a path in front, also one that was in the list already.
pub fn add(list: &mut Vec<String>, path: String) {
    list.retain(|p| *p != path);
    list.insert(0, path);
    list.truncate(MOST);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_and_not_twice() {
        let mut l = Vec::new();
        for p in ["a", "b", "a", "c"] {
            add(&mut l, p.to_string());
        }
        assert_eq!(l, ["c", "a", "b"]);
        for n in 0..MOST + 5 {
            add(&mut l, n.to_string());
        }
        assert_eq!((l.len(), l[0].as_str()), (MOST, "104"));
    }

    #[test]
    fn nobody_can_read_it() {
        let text = "C:\\Küche\\Plan.pdf".as_bytes();
        let locked = crypt(text, true).unwrap();
        assert!(!locked.windows(4).any(|w| w == b"Plan"));
        assert_eq!(crypt(&locked, false).unwrap(), text);
        assert!(crypt(b"something else", false).is_err());
    }
}
