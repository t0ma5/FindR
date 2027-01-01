//! What Windows is told about FindR: the list of installed apps, the start menu, and starting with Windows.
//!
//! The program is its own setup. Started from anywhere else than its place in Program Files, it offers to go there.

use crate::lang::pick;
use crate::service::{installed_exe, uninstall};
use crate::sys::{self, wide};
use std::ffi::c_void;
use std::io;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

type Key = isize;
const OF_USER: Key = 0x8000_0001u32 as i32 as isize;
const OF_MACHINE: Key = 0x8000_0002u32 as i32 as isize;
const APPS: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\FindR";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "FindR";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegSetKeyValueW(k: Key, sub: *const u16, name: *const u16, kind: u32, data: *const c_void, len: u32) -> i32;
    fn RegGetValueW(
        k: Key,
        sub: *const u16,
        name: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut c_void,
        len: *mut u32,
    ) -> i32;
    fn RegDeleteKeyValueW(k: Key, sub: *const u16, name: *const u16) -> i32;
    fn RegDeleteTreeW(k: Key, sub: *const u16) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    fn WaitForSingleObject(h: sys::Handle, ms: u32) -> u32;
    fn GetExitCodeProcess(h: sys::Handle, code: *mut u32) -> i32;
}

#[repr(C)]
struct Execute {
    size: u32,
    mask: u32,
    window: sys::Handle,
    verb: *const u16,
    file: *const u16,
    args: *const u16,
    dir: *const u16,
    show: i32,
    instance: sys::Handle,
    list: *mut c_void,
    class: *const u16,
    key: sys::Handle,
    hot_key: u32,
    icon: sys::Handle,
    process: sys::Handle,
}

#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn ShellExecuteExW(e: *mut Execute) -> i32;
}

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn FindWindowExW(parent: sys::Handle, after: sys::Handle, class: *const u16, title: *const u16) -> sys::Handle;
    fn PostMessageW(h: sys::Handle, m: u32, w: usize, l: isize) -> i32;
    fn MessageBoxW(h: sys::Handle, text: *const u16, title: *const u16, kind: u32) -> i32;
}

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);
const LINK: Guid = Guid(0x0002_1401, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const I_LINK: Guid = Guid(0x0002_14F9, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const I_FILE: Guid = Guid(0x0000_010B, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoCreateInstance(class: *const Guid, outer: *mut c_void, how: u32, id: *const Guid, out: *mut Object) -> i32;
}

/// A COM object: the first thing in it is its table of functions.
type Object = *mut *const *const c_void;

fn ok(code: i32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code))
    }
}

fn set_text(k: Key, sub: &str, name: &str, text: &str) -> io::Result<()> {
    let t = wide(text);
    const TEXT: u32 = 1;
    ok(unsafe {
        RegSetKeyValueW(k, wide(sub).as_ptr(), wide(name).as_ptr(), TEXT, t.as_ptr().cast(), t.len() as u32 * 2)
    })
}

fn set_number(k: Key, sub: &str, name: &str, n: u32) -> io::Result<()> {
    const NUMBER: u32 = 4;
    ok(unsafe {
        RegSetKeyValueW(k, wide(sub).as_ptr(), wide(name).as_ptr(), NUMBER, (&n as *const u32).cast(), 4)
    })
}

fn text(k: Key, sub: &str, name: &str) -> Option<String> {
    let mut b = [0u16; 1024];
    let mut len = 2048u32;
    const ONLY_TEXT: u32 = 2;
    let r = unsafe {
        RegGetValueW(
            k, wide(sub).as_ptr(), wide(name).as_ptr(), ONLY_TEXT, null_mut(), b.as_mut_ptr().cast(), &mut len,
        )
    };
    let n = b.iter().position(|c| *c == 0)?;
    (r == 0).then(|| String::from_utf16_lossy(&b[..n]))
}

// ---- with admin rights ----

fn shortcut() -> PathBuf {
    let base = std::env::var_os("ProgramData").unwrap_or_else(|| r"C:\ProgramData".into());
    Path::new(&base).join(r"Microsoft\Windows\Start Menu\Programs\FindR.lnk")
}

fn make_shortcut(to: &Path, exe: &Path) -> io::Result<()> {
    type Text = unsafe extern "system" fn(Object, *const u16) -> i32;
    type Ask = unsafe extern "system" fn(Object, *const Guid, *mut Object) -> i32;
    type Save = unsafe extern "system" fn(Object, *const u16, i32) -> i32;
    type Release = unsafe extern "system" fn(Object) -> u32;
    const IN_PROCESS: u32 = 1;
    sys::start_com();
    let good = |r: i32| if r < 0 { Err(io::Error::from_raw_os_error(r)) } else { Ok(()) };
    // SAFETY: the numbers are the places in the tables of IShellLinkW and IPersistFile, which never change
    unsafe {
        let mut link: Object = null_mut();
        good(CoCreateInstance(&LINK, null_mut(), IN_PROCESS, &I_LINK, &mut link))?;
        let f = |o: Object, i: usize| *(*o).add(i);
        let set_path: Text = std::mem::transmute(f(link, 20));
        let set_about: Text = std::mem::transmute(f(link, 7));
        let ask: Ask = std::mem::transmute(f(link, 0));
        let release: Release = std::mem::transmute(f(link, 2));
        set_about(link, wide(pick("Finds files and folders by name", "Busca archivos y carpetas por nombre")).as_ptr());
        let mut file: Object = null_mut();
        let r = good(set_path(link, wide(&exe.to_string_lossy()).as_ptr()))
            .and_then(|_| good(ask(link, &I_FILE, &mut file)))
            .and_then(|_| {
                let save: Save = std::mem::transmute(f(file, 6));
                let r = good(save(file, wide(&to.to_string_lossy()).as_ptr(), 1));
                let release: Release = std::mem::transmute(f(file, 2));
                release(file);
                r
            });
        release(link);
        r
    }
}

/// Puts FindR into the start menu and the list of installed apps.
pub fn register() -> io::Result<()> {
    let exe = installed_exe();
    let path = exe.display().to_string();
    for (name, value) in [
        ("DisplayName", NAME),
        ("DisplayVersion", VERSION),
        ("Publisher", "t0ma5"),
        ("DisplayIcon", &path),
        ("InstallLocation", &exe.parent().unwrap().display().to_string()),
        ("UninstallString", &format!("\"{path}\" uninstall")),
        ("URLInfoAbout", "https://github.com/t0ma5/FindR"),
    ] {
        set_text(OF_MACHINE, APPS, name, value)?;
    }
    let size = std::fs::metadata(&exe).map_or(0, |m| m.len() / 1024) as u32;
    for (name, n) in [("NoModify", 1), ("NoRepair", 1), ("EstimatedSize", size)] {
        set_number(OF_MACHINE, APPS, name, n)?;
    }
    make_shortcut(&shortcut(), &exe)
}

pub fn unregister() {
    unsafe { RegDeleteTreeW(OF_MACHINE, wide(APPS).as_ptr()) };
    let _ = std::fs::remove_file(shortcut());
}

/// A program can't delete itself while it runs: Windows does it at the next start.
pub fn delete_later(path: &Path) {
    const AT_NEXT_START: u32 = 4;
    unsafe { MoveFileExW(wide(&path.to_string_lossy()).as_ptr(), null(), AT_NEXT_START) };
}

// ---- as the user ----

pub fn starts_with_windows() -> bool {
    text(OF_USER, RUN, NAME).is_some()
}

pub fn start_with_windows(on: bool) -> io::Result<()> {
    if on {
        return set_text(OF_USER, RUN, NAME, &format!("\"{}\" --hidden", installed_exe().display()));
    }
    const NOT_THERE: i32 = 2;
    match unsafe { RegDeleteKeyValueW(OF_USER, wide(RUN).as_ptr(), wide(NAME).as_ptr()) } {
        NOT_THERE => Ok(()),
        r => ok(r),
    }
}

/// Where this program stands.
pub enum Standing {
    /// In its place, or there is none yet: the window offers to install it.
    Ready,
    /// The same program is installed: that one should run.
    Copy,
    /// Another version is installed, this one if known.
    Other(Option<String>),
}

pub fn standing() -> Standing {
    let (Ok(here), there) = (std::env::current_exe(), installed_exe()) else { return Standing::Ready };
    if here == there || !there.exists() {
        return Standing::Ready;
    }
    match (std::fs::read(here), std::fs::read(there)) {
        (Ok(a), Ok(b)) if a == b => Standing::Copy,
        _ => Standing::Other(text(OF_MACHINE, APPS, "DisplayVersion")),
    }
}

/// Runs this program with admin rights and waits for it. Windows asks the user first.
pub fn as_admin(args: &str) -> io::Result<()> {
    let exe = wide(&std::env::current_exe()?.to_string_lossy());
    let (verb, args) = (wide("runas"), wide(args));
    const KEEP_PROCESS: u32 = 0x40;
    let mut e: Execute = unsafe { std::mem::zeroed() };
    e.size = std::mem::size_of::<Execute>() as u32;
    e.mask = KEEP_PROCESS;
    (e.verb, e.file, e.args) = (verb.as_ptr(), exe.as_ptr(), args.as_ptr());
    unsafe {
        if ShellExecuteExW(&mut e) == 0 {
            return Err(io::Error::last_os_error());
        }
        let p = sys::Owned(e.process);
        let mut code = 1;
        WaitForSingleObject(p.0, u32::MAX);
        GetExitCodeProcess(p.0, &mut code);
        ok(code as i32)
    }
}

/// Ends all windows of FindR, except `but`.
pub fn close_others(but: sys::Handle) {
    const ENDS: u32 = 2;
    let class = wide("FindR.window");
    let mut h = null_mut();
    for _ in 0..20 {
        h = unsafe { FindWindowExW(null_mut(), h, class.as_ptr(), null()) };
        if h.is_null() {
            return;
        }
        if h != but {
            unsafe { PostMessageW(h, ENDS, 0, 0) };
        }
    }
}

/// `findr uninstall`, also what the list of installed apps starts. The settings stay.
pub fn remove() -> io::Result<()> {
    close_others(null_mut());
    if sys::is_admin() {
        // without the question of Windows there is only this one process
        let _ = start_with_windows(false);
        return uninstall();
    }
    let r = as_admin("uninstall");
    const SAID_NO: i32 = 1223;
    let text = match &r {
        Ok(()) => {
            let _ = start_with_windows(false);
            pick(
                "FindR is removed. Your settings are still there, in %APPDATA%\\FindR.",
                "FindR se ha desinstalado. Tu configuración sigue en %APPDATA%\\FindR.",
            )
            .to_string()
        }
        Err(e) if e.raw_os_error() == Some(SAID_NO) => return Ok(()),
        Err(e) => format!("{}: {e}", pick("FindR could not be removed", "No se pudo desinstalar FindR")),
    };
    unsafe { MessageBoxW(null_mut(), wide(&text).as_ptr(), wide(NAME).as_ptr(), 0) };
    r
}
