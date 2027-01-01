//! Archives that Windows itself can read: 7z, tar, cab and iso, and the contents of RAR files.
//!
//! Windows 11 has the library libarchive as archiveint.dll. It is loaded when it is needed for the first time. Where it
//! is missing (Windows 10), these archives are Unsupported.

use super::{plain, Entry, Pack, Source, Why, MOST};
use crate::sys::wide;
use std::ffi::{c_char, c_void, CStr};
use std::mem::transmute_copy;
use std::ptr::null_mut;

type H = *mut c_void;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(name: *const u16, file: H, flags: u32) -> H;
    fn GetProcAddress(dll: H, name: *const c_char) -> H;
}

type Set = extern "C" fn(H) -> i32;
type Long = extern "C" fn(H) -> i64;
type Read = extern "C" fn(H, *mut Feed, *mut *const u8) -> isize;
type Skip = extern "C" fn(H, *mut Feed, i64) -> i64;
type Seek = extern "C" fn(H, *mut Feed, i64, i32) -> i64;
type Open = extern "C" fn(H, *mut Feed, H, Read, Skip, H) -> i32;

const WARNING: i32 = -20;

/// An open archive of the library.
struct Library {
    dll: H,
    a: H,
}

impl Library {
    fn new() -> Result<Library, Why> {
        const SYSTEM32_ONLY: u32 = 0x800;
        let dll = unsafe { LoadLibraryExW(wide("archiveint.dll").as_ptr(), null_mut(), SYSTEM32_ONLY) };
        if dll.is_null() {
            return Err(Why::Unsupported);
        }
        let mut l = Library { dll, a: null_mut() };
        l.a = unsafe { l.get::<extern "C" fn() -> H>(c"archive_read_new") }?();
        if l.a.is_null() { Err(Why::Unsupported) } else { Ok(l) }
    }

    /// # Safety
    /// `F` must be the type of the function.
    unsafe fn get<F: Copy>(&self, name: &CStr) -> Result<F, Why> {
        let p = GetProcAddress(self.dll, name.as_ptr());
        if p.is_null() {
            return Err(Why::Unsupported);
        }
        Ok(transmute_copy(&p))
    }

    /// Switches one type of archive or packing on.
    fn on(&self, what: &CStr) -> Result<(), Why> {
        let r = unsafe { self.get::<Set>(what) }?(self.a);
        if r < WARNING { Err(Why::Unsupported) } else { Ok(()) }
    }

    /// What the last error was about.
    fn why(&self, feed: &mut Feed, opened: bool) -> Why {
        if let Some(e) = feed.error.take() {
            return e;
        }
        // when no type fits, the library would look for the answer behind the end of its list and crash
        let ask = || unsafe { self.get::<Set>(c"archive_read_has_encrypted_entries") }.is_ok_and(|f| f(self.a) > 0);
        if opened && ask() {
            return Why::Password;
        }
        let text = unsafe {
            match self.get::<extern "C" fn(H) -> *const c_char>(c"archive_error_string").map(|f| f(self.a)) {
                Ok(p) if !p.is_null() => CStr::from_ptr(p).to_string_lossy().to_lowercase(),
                _ => String::new(),
            }
        };
        if text.contains("encrypt") {
            Why::Password
        } else if text.contains("support") {
            Why::Unsupported
        } else {
            Why::Broken
        }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // the library itself stays loaded for the next archive
        if let Ok(free) = unsafe { self.get::<Set>(c"archive_read_free") } {
            if !self.a.is_null() {
                free(self.a);
            }
        }
    }
}

/// Gives the library the bytes of the file, so that it opens nothing itself.
struct Feed<'a> {
    src: Source<'a>,
    len: i64,
    at: i64,
    buf: Vec<u8>,
    error: Option<Why>,
}

extern "C" fn read(_: H, f: *mut Feed, out: *mut *const u8) -> isize {
    let f = unsafe { &mut *f };
    match f.src.read_at(f.at as u64, &mut f.buf) {
        Ok(n) => {
            f.at += n as i64;
            unsafe { *out = f.buf.as_ptr() };
            n as isize
        }
        Err(e) => {
            f.error = Some(e);
            -1
        }
    }
}

extern "C" fn skip(_: H, f: *mut Feed, n: i64) -> i64 {
    let f = unsafe { &mut *f };
    let n = n.clamp(0, f.len - f.at);
    f.at += n;
    n
}

extern "C" fn seek(_: H, f: *mut Feed, by: i64, from: i32) -> i64 {
    let f = unsafe { &mut *f };
    let start = [0, f.at, f.len].get(from as usize).copied().unwrap_or(0);
    f.at = start.saturating_add(by).clamp(0, f.len);
    f.at
}

/// If an image has only the newer list of files (UDF), which the library can't read.
fn only_udf(src: Source) -> bool {
    let mark = |sector: u64| src.part(sector * 2048 + 1, 5).unwrap_or_default();
    let marks: Vec<_> = (16..48).map(mark).collect();
    marks.iter().any(|m| m.starts_with(b"NSR0")) && !marks.iter().any(|m| m == b"CD001")
}

/// Goes through an archive and gives each entry, with a function that unpacks it. `tell` gives false to stop.
pub fn each(
    pack: Pack,
    src: Source,
    tell: &mut dyn FnMut(Entry, &mut dyn FnMut() -> Result<Vec<u8>, Why>) -> Result<bool, Why>,
) -> Result<(), Why> {
    let on: &[&CStr] = match pack {
        Pack::Zip => return Err(Why::Unsupported),
        Pack::Rar => &[c"archive_read_support_format_rar", c"archive_read_support_format_rar5"],
        Pack::Seven => &[c"archive_read_support_format_7zip"],
        Pack::Cab => &[c"archive_read_support_format_cab"],
        Pack::Iso if only_udf(src) => return Err(Why::Unsupported),
        Pack::Iso => &[c"archive_read_support_format_iso9660"],
        // not all types of packing that it knows: for some it would start other programs
        Pack::Tar => &[
            c"archive_read_support_format_tar",
            c"archive_read_support_filter_gzip",
            c"archive_read_support_filter_bzip2",
            c"archive_read_support_filter_xz",
            c"archive_read_support_filter_zstd",
        ],
    };
    let l = Library::new()?;
    on.iter().try_for_each(|what| l.on(what))?;
    let len = src.len()?;
    // all files together: a small archive can't have gigabytes in it, unless it is made to do harm
    let most = super::most_inside(len);
    let mut feed = Feed { src, len: len as i64, at: 0, buf: vec![0; 64 << 10], error: None };
    let feed: *mut Feed = &mut feed;
    unsafe {
        l.get::<extern "C" fn(H, Seek) -> i32>(c"archive_read_set_seek_callback")?(l.a, seek);
        if l.get::<Open>(c"archive_read_open2")?(l.a, feed, null_mut(), read, skip, null_mut()) < WARNING {
            return Err(l.why(&mut *feed, false));
        }
        // the first type of packing around a tar is always "none"
        let packed = pack == Pack::Tar && l.get::<Set>(c"archive_filter_count")?(l.a) > 1;
        let next = l.get::<extern "C" fn(H, *mut H) -> i32>(c"archive_read_next_header")?;
        let data = l.get::<extern "C" fn(H, *mut u8, usize) -> isize>(c"archive_read_data")?;
        let wide_name = l.get::<extern "C" fn(H) -> *const u16>(c"archive_entry_pathname_w")?;
        let raw_name = l.get::<extern "C" fn(H) -> *const c_char>(c"archive_entry_pathname")?;
        let size = l.get::<Long>(c"archive_entry_size")?;
        let mtime = l.get::<Long>(c"archive_entry_mtime")?;
        let mode = l.get::<extern "C" fn(H) -> u16>(c"archive_entry_filetype")?;
        let locked = l.get::<Set>(c"archive_entry_is_encrypted")?;
        let mut before = 0u64;
        loop {
            const END: i32 = 1;
            let mut e = null_mut();
            match next(l.a, &mut e) {
                END => return Ok(()),
                r if r < WARNING || e.is_null() => return Err(l.why(&mut *feed, true)),
                _ => {}
            }
            let (w, r) = (wide_name(e), raw_name(e));
            let raw = if r.is_null() { &[] } else { CStr::from_ptr(r).to_bytes() };
            let name = match std::str::from_utf8(raw) {
                // a tar doesn't say which letters it uses, and the library doesn't think of UTF-8
                Ok(s) if !s.is_ascii() || w.is_null() => s.to_string(),
                _ if !w.is_null() => {
                    let n = (0..).take_while(|&i| *w.add(i) != 0).count();
                    String::from_utf16_lossy(std::slice::from_raw_parts(w, n))
                }
                _ => plain::decode(raw).into_owned(),
            };
            let name = name.replace('/', "\\");
            let name = name.trim_start_matches(".\\").trim_matches('\\');
            // the folder that everything is in
            if name.is_empty() || name == "." {
                continue;
            }
            const FOLDER: u16 = 0o040000;
            let dir = mode(e) & 0o170000 == FOLDER;
            let entry = Entry {
                name: name.to_string(),
                size: if dir { 0 } else { size(e).max(0) as u64 },
                mtime: mtime(e).clamp(0, u32::MAX as i64) as u32,
                dir,
            };
            let long = entry.size;
            let mut done = 0;
            // gives the contents in parts, and ends when there are too many
            let mut parts = |most: u64, f: &mut dyn FnMut(&[u8])| {
                let mut part = vec![0u8; 64 << 10];
                while done <= most {
                    match data(l.a, part.as_mut_ptr(), part.len()) {
                        0 => return Ok(()),
                        n if n < 0 => return Err(l.why(&mut *feed, true)),
                        n => {
                            f(&part[..(n as usize).min(part.len())]);
                            done += n as u64;
                        }
                    }
                }
                Err(Why::TooLarge)
            };
            let mut unpack = || {
                if locked(e) > 0 {
                    return Err(Why::Password);
                }
                // files in one block: all before this one are unpacked as well
                if long > MOST as u64 || before > most {
                    return Err(Why::TooLarge);
                }
                let mut v = Vec::new();
                parts(MOST as u64, &mut |p| v.extend_from_slice(p))?;
                Ok(v)
            };
            if !tell(entry, &mut unpack)? {
                return Ok(());
            }
            if packed {
                // the library would do the same to get to the next file, but without an end
                parts(most.saturating_sub(before), &mut |_| {})?;
            }
            before = before.saturating_add(long.max(done));
        }
    }
}
