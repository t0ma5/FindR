//! What Windows itself can read: fields of files, old Office files, and RAR.

use super::{Entry, Meta, Out, Source, Why};
use crate::sys::{long, wide};
use std::ffi::{c_char, c_void};
use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;
use std::ptr::{null, null_mut};

type H = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid(u32, u16, u16, [u8; 8]);

/// One of the fields that Windows knows.
#[repr(C)]
struct Key(Guid, u32);

/// A value of any type (PROPVARIANT).
#[repr(C)]
#[derive(Default)]
struct Value([u64; 3]);

#[repr(C)]
struct Found {
    attributes: u32,
    times: [u32; 6],
    size: [u32; 2],
    reserved: [u32; 2],
    name: [u16; 260],
    short: [u16; 14],
}

#[link(name = "kernel32")]
extern "system" {
    fn FindFirstFileW(path: *const u16, out: *mut Found) -> H;
    fn FindClose(h: H) -> i32;
    fn GetModuleHandleW(name: *const u16) -> H;
    fn LoadLibraryExW(name: *const u16, file: H, flags: u32) -> H;
    fn GetProcAddress(dll: H, name: *const c_char) -> H;
    fn MultiByteToWideChar(page: u32, flags: u32, s: *const u8, n: i32, out: *mut u16, max: i32) -> i32;
    fn TzSpecificLocalTimeToSystemTime(zone: *const c_void, t: *const [u16; 8], out: *mut [u16; 8]) -> i32;
    fn SystemTimeToFileTime(t: *const [u16; 8], out: *mut u64) -> i32;
}

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoInitializeEx(r: *const c_void, kind: u32) -> i32;
    fn CoCreateInstance(class: *const Guid, outer: H, place: u32, id: *const Guid, out: *mut Com) -> i32;
    fn CoTaskMemFree(p: H);
    fn PropVariantClear(v: *mut Value) -> i32;
}

#[link(name = "shlwapi", kind = "raw-dylib")]
extern "system" {
    fn SHCreateMemStream(p: *const u8, n: u32) -> Com;
}

#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn SHGetPropertyStoreFromParsingName(path: *const u16, bind: H, flags: u32, id: *const Guid, out: *mut Com) -> i32;
}

#[link(name = "propsys", kind = "raw-dylib")]
extern "system" {
    fn PropVariantToStringAlloc(v: *const Value, out: *mut *mut u16) -> i32;
    fn PropVariantToUInt64(v: *const Value, out: *mut u64) -> i32;
    fn PropVariantToFileTime(v: *const Value, flags: u32, out: *mut u64) -> i32;
}

/// Opens a file for reading, in the way of nobody else. Files that would have to be downloaded are not opened.
pub fn open(path: &str) -> Result<File, Why> {
    // offline, recall on open, recall on data access
    const ELSEWHERE: u32 = 0x1000 | 0x4_0000 | 0x40_0000;
    const DIRECTORY: u32 = 0x10;
    const NO_RECALL: u32 = 0x10_0000;
    let path = long(path);
    let mut f = Found { attributes: 0, times: [0; 6], size: [0; 2], reserved: [0; 2], name: [0; 260], short: [0; 14] };
    unsafe {
        // Windows hides from most programs that a file is in the cloud, unless they ask to see it
        let ntdll = GetModuleHandleW(wide("ntdll.dll").as_ptr());
        let show = GetProcAddress(ntdll, c"RtlSetThreadPlaceholderCompatibilityMode".as_ptr());
        let show: Option<extern "system" fn(i8) -> i8> = std::mem::transmute(show);
        const EXPOSE: i8 = 2;
        let before = show.map(|s| s(EXPOSE));
        // the listing of the folder is the only place where all three attributes are seen
        let h = FindFirstFileW(wide(&path).as_ptr(), &mut f);
        let e = std::io::Error::last_os_error();
        if let (Some(s), Some(b @ 0..)) = (show, before) {
            s(b);
        }
        if h as isize == -1 {
            return Err(e.into());
        }
        FindClose(h);
    }
    if f.attributes & (ELSEWHERE | DIRECTORY) != 0 {
        return Err(Why::Unsupported);
    }
    Ok(std::fs::OpenOptions::new().read(true).share_mode(7).custom_flags(NO_RECALL).open(path)?)
}

/// Unix seconds of a Windows file time. 0 when it doesn't fit.
pub fn unix(t: u64) -> u32 {
    (t / 10_000_000).checked_sub(11_644_473_600).and_then(|s| u32::try_from(s).ok()).unwrap_or(0)
}

/// Unix seconds of a date as in ZIP files: local time, the day in the upper half.
pub fn dos_time(t: u32) -> u32 {
    let n = |shift: u32, bits: u32| (t >> shift & ((1 << bits) - 1)) as u16;
    let local = [1980 + n(25, 7), n(21, 4), 0, n(16, 5), n(11, 5), n(5, 6), n(0, 5) * 2, 0];
    let (mut utc, mut file) = ([0u16; 8], 0u64);
    unsafe {
        if TzSpecificLocalTimeToSystemTime(null(), &local, &mut utc) != 0 {
            SystemTimeToFileTime(&utc, &mut file);
        }
    }
    unix(file)
}

/// Text in one of the old sets of letters that Windows knows by number.
pub fn letters(page: u32, b: &[u8]) -> String {
    let n = b.len().min(1 << 20);
    // never more UTF-16 units than bytes, apart from a few rare pairs
    let mut out = vec![0u16; n * 2];
    let most = out.len() as i32;
    let n = unsafe { MultiByteToWideChar(page, 0, b.as_ptr(), n as i32, out.as_mut_ptr(), most) };
    String::from_utf16_lossy(&out[..n.max(0) as usize])
}

/// A COM object. The numbers of its functions are their places in the Windows headers.
#[repr(transparent)]
struct Com(*mut *const *const c_void);

impl Com {
    fn none() -> Com {
        Com(null_mut())
    }

    /// # Safety
    /// `F` must be the type of function number `i`, and the object must be there.
    unsafe fn call<F: Copy>(&self, i: usize) -> F {
        std::mem::transmute_copy(&*(*self.0).add(i))
    }

    fn there(self) -> Option<Com> {
        if self.0.is_null() { None } else { Some(self) }
    }

    fn other(&self, id: &Guid) -> Option<Com> {
        let mut out = Com::none();
        unsafe { self.call::<extern "system" fn(H, *const Guid, *mut Com) -> i32>(0)(self.0.cast(), id, &mut out) };
        out.there()
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { self.call::<extern "system" fn(H) -> u32>(2)(self.0.cast()) };
        }
    }
}

/// Every thread that uses COM has to say so once.
fn start_com() {
    thread_local!(static STARTED: i32 = {
        const APARTMENT: u32 = 2;
        // an error means that the caller has started it in the other way, which is as good
        unsafe { CoInitializeEx(null(), APARTMENT) }
    });
    STARTED.with(|_| {});
}

const FILTER: Guid = Guid(0x89BCB740, 0x6119, 0x101A, [0xBC, 0xB7, 0, 0xDD, 1, 6, 0x55, 0xAF]);
const PERSIST_STREAM: Guid = Guid(0x109, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const WITH_STREAM: Guid = Guid(0xB824B49D, 0x22AC, 0x4161, [0xAC, 0x8A, 0x99, 0x16, 0xE8, 0xFA, 0x3F, 0x7F]);
const OFFICE: Guid = Guid(0xF07F3920, 0x7B8C, 0x11CF, [0x9B, 0xE8, 0, 0xAA, 0, 0x4B, 0x99, 0x86]);

const PDF: Guid = Guid(0x6C337B26, 0x3E38, 0x4F98, [0x81, 0x3B, 0xFB, 0xA1, 0x8B, 0xAB, 0x64, 0xF5]);

/// Text of a PDF that is locked. Many of them only forbid printing or copying, and open without a password.
pub fn locked_pdf(b: &[u8], out: &mut Out) -> Result<(), Why> {
    match filter(&PDF, b, out) {
        Ok(()) if out.any || !out.buf.trim().is_empty() => Ok(()),
        _ => Err(Why::Password),
    }
}

/// Text of .doc, .xls and .ppt, through the filter that the search of Windows uses.
pub fn old_office(b: &[u8], out: &mut Out) -> Result<(), Why> {
    filter(&OFFICE, b, out)
}

fn filter(class: &Guid, b: &[u8], out: &mut Out) -> Result<(), Why> {
    const IN_PROCESS: u32 = 1;
    const PASSWORD: i32 = 0x8004_170Bu32 as i32;
    const NO_MORE_CHUNKS: i32 = 0x8004_1700u32 as i32;
    const LINKS: [i32; 2] = [0x8004_1707u32 as i32, 0x8004_1708u32 as i32];
    // all kinds of breaks as line ends, usual hyphens and spaces, and the text that is meant for a search
    const CLEAN: u32 = 1 | 2 | 4 | 8 | 16;
    const LAST_TEXT: i32 = 0x0004_1709;
    let check = |r: i32| match r {
        PASSWORD => Err(Why::Password),
        r if r < 0 => Err(Why::Broken),
        r => Ok(r),
    };
    start_com();
    unsafe {
        let mut f = Com::none();
        CoCreateInstance(class, null_mut(), IN_PROCESS, &FILTER, &mut f);
        let f = f.there().ok_or(Why::Unsupported)?;
        let stream = SHCreateMemStream(b.as_ptr(), b.len() as u32).there().ok_or(Why::TooLarge)?;
        if let Some(p) = f.other(&WITH_STREAM) {
            check(p.call::<extern "system" fn(H, H, u32) -> i32>(3)(p.0.cast(), stream.0.cast(), 0))?;
        } else {
            let p = f.other(&PERSIST_STREAM).ok_or(Why::Unsupported)?;
            check(p.call::<extern "system" fn(H, H) -> i32>(5)(p.0.cast(), stream.0.cast()))?;
        }
        let mut flags = 0;
        type Init = extern "system" fn(H, u32, u32, H, *mut u32) -> i32;
        check(f.call::<Init>(3)(f.0.cast(), CLEAN, 0, null_mut(), &mut flags))?;
        let next = f.call::<extern "system" fn(H, *mut [u64; 8]) -> i32>(4);
        let get = f.call::<extern "system" fn(H, *mut u32, *mut u16) -> i32>(5);
        let mut buf = vec![0u16; 16 << 10];
        // a filter that never ends must not keep us
        for _ in 0..1_000_000 {
            let mut chunk = [0u64; 8];
            let r = next(f.0.cast(), &mut chunk);
            if r == NO_MORE_CHUNKS || out.stop {
                return Ok(());
            }
            if LINKS.contains(&r) {
                continue;
            }
            check(r)?;
            let (how, what) = ((chunk[0] >> 32) as u32, chunk[1] as u32);
            if how != 0 {
                out.gap(if how == 1 { ' ' } else { '\n' });
            }
            const TEXT: u32 = 1;
            if what & TEXT == 0 {
                continue;
            }
            let mut half = None;
            for _ in 0..1_000_000 {
                let mut n = buf.len() as u32 - 1;
                let r = get(f.0.cast(), &mut n, buf.as_mut_ptr());
                if r < 0 || out.stop {
                    break;
                }
                let units = half.take().into_iter().chain(buf[..(n as usize).min(buf.len())].iter().copied());
                let mut s = String::new();
                for c in char::decode_utf16(units) {
                    match c {
                        Ok('\0') => s.push(' '),
                        Ok(c) => s.push(c),
                        Err(e) => half = Some(e.unpaired_surrogate()),
                    }
                }
                out.push(&s);
                if r == LAST_TEXT || n == 0 {
                    break;
                }
            }
        }
    }
    Err(Why::Broken)
}

const MUSIC: Guid = Guid(0x56A3372E, 0xCE9C, 0x11D2, [0x9F, 0x0E, 0, 0x60, 0x97, 0xC6, 0x86, 0xF6]);
const SUMMARY: Guid = Guid(0xF29F85E0, 0x4FF9, 0x1068, [0xAB, 0x91, 8, 0, 0x2B, 0x27, 0xB3, 0xD9]);
const IMAGE: Guid = Guid(0x14B81DA1, 0x0135, 0x4D31, [0x96, 0xD9, 0x6C, 0xBF, 0xC9, 0x67, 0x1A, 0x99]);
const AUDIO: Guid = Guid(0x64440490, 0x4C8B, 0x11D1, [0x8B, 0x70, 8, 0, 0x36, 0xB1, 0x1A, 3]);
const STORE: Guid = Guid(0x886D8EEB, 0x8CF2, 0x4446, [0x8D, 2, 0xCD, 0xBA, 0x1D, 0xBD, 0xCF, 0x99]);

struct Store(Com);

impl Store {
    fn value(&self, set: Guid, id: u32) -> Value {
        let mut v = Value::default();
        type Get = extern "system" fn(H, *const Key, *mut Value) -> i32;
        unsafe { self.0.call::<Get>(5)(self.0 .0.cast(), &Key(set, id), &mut v) };
        v
    }

    fn text(&self, set: Guid, id: u32) -> String {
        let v = self.value(set, id);
        let mut p = null_mut();
        unsafe {
            // several artists come as one text with "; " between them
            if v.0[0] as u16 == 0 || PropVariantToStringAlloc(&v, &mut p) < 0 || p.is_null() {
                return String::new();
            }
            let n = (0..).take_while(|&i| *p.add(i) != 0).count();
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            CoTaskMemFree(p.cast());
            s.trim().to_string()
        }
    }

    fn number(&self, set: Guid, id: u32) -> u64 {
        let v = self.value(set, id);
        let mut n = 0;
        if v.0[0] as u16 != 0 {
            unsafe { PropVariantToUInt64(&v, &mut n) };
        }
        n
    }

    fn time(&self, set: Guid, id: u32) -> u32 {
        let v = self.value(set, id);
        let mut t = 0;
        if v.0[0] as u16 != 0 {
            unsafe { PropVariantToFileTime(&v, 0, &mut t) };
        }
        unix(t)
    }
}

impl Drop for Value {
    fn drop(&mut self) {
        unsafe { PropVariantClear(self) };
    }
}

/// The fields that Windows shows in the properties of a file.
pub fn meta(path: &str) -> Result<Meta, Why> {
    start_com();
    // read only, and nothing slow: that would be a download
    const DEFAULT: u32 = 0;
    let mut s = Com::none();
    let r = unsafe { SHGetPropertyStoreFromParsingName(wide(path).as_ptr(), null_mut(), DEFAULT, &STORE, &mut s) };
    let Some(s) = s.there() else {
        let from_system = r as u32 >> 16 == 0x8007;
        return Err(if from_system { Why::Io(std::io::Error::from_raw_os_error(r & 0xFFFF)) } else { Why::Unsupported });
    };
    let s = Store(s);
    let (maker, model) = (s.text(IMAGE, 271), s.text(IMAGE, 272));
    // many models have the name of the maker in front already
    let twice = model.to_lowercase().starts_with(&maker.to_lowercase());
    Ok(Meta {
        artist: s.text(MUSIC, 2),
        album: s.text(MUSIC, 4),
        title: s.text(SUMMARY, 2),
        genre: s.text(MUSIC, 11),
        year: s.number(MUSIC, 5) as u32,
        camera: if twice { model } else { format!("{maker} {model}") },
        taken: s.time(IMAGE, 36867),
        length: (s.number(AUDIO, 3) / 10_000_000) as u32,
        author: s.text(SUMMARY, 4),
    })
}

/// Functions of archiveint.dll, which is libarchive. It is loaded when the first RAR file is unpacked.
struct Archive {
    dll: H,
    a: H,
}

impl Archive {
    /// # Safety
    /// `F` must be the type of the function.
    unsafe fn get<F: Copy>(&self, name: &std::ffi::CStr) -> Result<F, Why> {
        let p = GetProcAddress(self.dll, name.as_ptr());
        if p.is_null() {
            return Err(Why::Unsupported);
        }
        Ok(std::mem::transmute_copy(&p))
    }
}

impl Drop for Archive {
    fn drop(&mut self) {
        if let Ok(free) = unsafe { self.get::<extern "C" fn(H) -> i32>(c"archive_read_free") } {
            free(self.a);
        }
    }
}

struct Feed<'a> {
    src: Source<'a>,
    len: i64,
    at: i64,
    buf: Vec<u8>,
}

extern "C" fn feed_read(_: H, f: *mut Feed, out: *mut *const u8) -> isize {
    let f = unsafe { &mut *f };
    let n = f.src.read_at(f.at as u64, &mut f.buf);
    unsafe { *out = f.buf.as_ptr() };
    n.map_or(-1, |n| {
        f.at += n as i64;
        n as isize
    })
}

extern "C" fn feed_skip(_: H, f: *mut Feed, n: i64) -> i64 {
    let f = unsafe { &mut *f };
    let n = n.clamp(0, f.len - f.at);
    f.at += n;
    n
}

extern "C" fn feed_seek(_: H, f: *mut Feed, by: i64, from: i32) -> i64 {
    let f = unsafe { &mut *f };
    let start = [0, f.at, f.len].get(from as usize).copied().unwrap_or(0);
    f.at = start.saturating_add(by).clamp(0, f.len);
    f.at
}

/// Unpacks the files that `want` picks, each in one piece. `tell` gives false to stop.
pub fn unpack_rar(
    src: Source,
    want: &dyn Fn(&Entry) -> bool,
    tell: &mut dyn FnMut(&Entry, Result<Vec<u8>, Why>) -> Result<bool, Why>,
) -> Result<(), Why> {
    const SYSTEM32_ONLY: u32 = 0x800;
    const END: i32 = 1;
    const WARNING: i32 = -20;
    type Make = extern "C" fn() -> H;
    type Set = extern "C" fn(H) -> i32;
    type Long = extern "C" fn(H) -> i64;
    type Read = extern "C" fn(H, *mut Feed, *mut *const u8) -> isize;
    type Skip = extern "C" fn(H, *mut Feed, i64) -> i64;
    type Seek = extern "C" fn(H, *mut Feed, i64, i32) -> i64;
    let mut feed = Feed { src, len: src.len()? as i64, at: 0, buf: vec![0; 64 << 10] };
    unsafe {
        let dll = LoadLibraryExW(wide("archiveint.dll").as_ptr(), null_mut(), SYSTEM32_ONLY);
        if dll.is_null() {
            return Err(Why::Unsupported);
        }
        let mut x = Archive { dll, a: null_mut() };
        x.a = x.get::<Make>(c"archive_read_new")?();
        if x.a.is_null() {
            return Err(Why::Unsupported);
        }
        let ok = x.get::<Set>(c"archive_read_support_format_rar")?(x.a) >= WARNING
            && x.get::<Set>(c"archive_read_support_format_rar5")?(x.a) >= WARNING;
        x.get::<extern "C" fn(H, Seek) -> i32>(c"archive_read_set_seek_callback")?(x.a, feed_seek);
        type Open = extern "C" fn(H, *mut Feed, H, Read, Skip, H) -> i32;
        let open = x.get::<Open>(c"archive_read_open2")?;
        if !ok || open(x.a, &mut feed, null_mut(), feed_read, feed_skip, null_mut()) < WARNING {
            return Err(Why::Broken);
        }
        let next = x.get::<extern "C" fn(H, *mut H) -> i32>(c"archive_read_next_header")?;
        let data = x.get::<extern "C" fn(H, *mut u8, usize) -> isize>(c"archive_read_data")?;
        let name = x.get::<extern "C" fn(H) -> *const u16>(c"archive_entry_pathname_w")?;
        let size = x.get::<Long>(c"archive_entry_size")?;
        let mtime = x.get::<Long>(c"archive_entry_mtime")?;
        let mode = x.get::<extern "C" fn(H) -> u16>(c"archive_entry_filetype")?;
        let locked = x.get::<Set>(c"archive_entry_is_encrypted")?;
        loop {
            let mut e = null_mut();
            match next(x.a, &mut e) {
                END => return Ok(()),
                r if r < WARNING || e.is_null() => {
                    let all = x.get::<Set>(c"archive_read_has_encrypted_entries")?(x.a) > 0;
                    return Err(if all { Why::Password } else { Why::Broken });
                }
                _ => {}
            }
            let p = name(e);
            if p.is_null() {
                continue;
            }
            let n = (0..).take_while(|&i| *p.add(i) != 0).count();
            let path = String::from_utf16_lossy(std::slice::from_raw_parts(p, n)).replace('/', "\\");
            const FOLDER: u16 = 0o040000;
            let entry = Entry {
                name: path.trim_matches('\\').to_string(),
                size: size(e).max(0) as u64,
                mtime: mtime(e).clamp(0, u32::MAX as i64) as u32,
                dir: mode(e) & 0o170000 == FOLDER,
            };
            if !want(&entry) {
                continue;
            }
            let r = if locked(e) > 0 {
                Err(Why::Password)
            } else if entry.size > super::MOST as u64 {
                Err(Why::TooLarge)
            } else {
                let mut v = Vec::new();
                let mut part = vec![0u8; 64 << 10];
                loop {
                    match data(x.a, part.as_mut_ptr(), part.len()) {
                        0 => break Ok(v),
                        n if n < 0 => break Err(Why::Broken),
                        n => v.extend_from_slice(&part[..(n as usize).min(part.len())]),
                    }
                    if v.len() > super::MOST {
                        break Err(Why::TooLarge);
                    }
                }
            };
            if !tell(&entry, r)? {
                return Ok(());
            }
        }
    }
}
