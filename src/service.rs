//! The part that runs with full rights. It can do two things: send the names, sizes and dates of a drive, and keep
//! sending what changes. It takes one letter from outside and writes no files; only on a drive that has no change
//! journal it turns the journal on.

use crate::ntfs::Table;
use crate::setup;
use crate::sys::{self, wide, Changes, Handle, Journal, Pipe, Volume};
use crate::wire;
use std::ffi::c_void;
use std::io;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const NAME: &str = "FindR";

/// Changed contents, created, deleted, renamed, other date or attributes, hard links, made a link to elsewhere.
const REASONS: u32 = 0x1 | 0x2 | 0x4 | 0x100 | 0x200 | 0x1000 | 0x2000 | 0x8000 | 0x1_0000 | 0x10_0000;

/// Those of them that add or take away a name.
const NAMES: u32 = 0x100 | 0x200 | 0x1000 | 0x2000 | 0x1_0000;

/// The file table on the disk can lag behind: Windows writes it out some seconds later. So changes from this long
/// before the reading started are looked at again.
const LOOK_BACK_SECONDS: u64 = 120;

/// On a drive where nothing changes, the service says so this often. Only by sending it learns that the app has gone.
const QUIET_MS: u32 = 20_000;

/// Errors of the change journal: it is being deleted, switched off, or the entries asked for are already overwritten.
const DELETING: i32 = 1178;
const NO_JOURNAL: i32 = 1179;
const OVERWRITTEN: i32 = 1181;

fn filetime_now() -> u64 {
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    (d.as_secs() + 11_644_473_600) * 10_000_000
}

/// Record numbers in a block of the change journal, each once, in the order they first appear. A folder's date changes
/// with what is in it, but the journal doesn't say so: folders are added when a name in them comes or goes.
fn changed(block: &[u8], not_before: u64, out: &mut Vec<u32>) {
    let mut seen: std::collections::HashSet<u32> = out.iter().copied().collect();
    let mut o = 0;
    while let Some(len) = block.get(o..o + 4) {
        let len = u32::from_le_bytes(len.try_into().unwrap()) as usize;
        let Some(r) = block.get(o..o + len) else { break };
        if len < 60 {
            break;
        }
        let n = |i: usize| u64::from_le_bytes(r[i..i + 8].try_into().unwrap());
        let rec = (n(8) & 0xFFFF_FFFF_FFFF) as u32;
        let reason = u32::from_le_bytes(r[40..44].try_into().unwrap());
        if n(32) >= not_before {
            if seen.insert(rec) {
                out.push(rec);
            }
            let folder = (n(16) & 0xFFFF_FFFF_FFFF) as u32;
            if reason & NAMES != 0 && seen.insert(folder) {
                out.push(folder);
            }
        }
        o += len;
    }
}

/// A place in the journal from which nothing that happened at or after `since` is missed, without reading all the
/// megabytes before it.
///
/// Reading can only begin where an entry begins. Entries never cross a border of 4096 bytes, so an entry begins at
/// each such border, and the entries are in the order of their times: the border is looked for by halving. If
/// Windows takes one of these places not, the answer is the start of the journal, as safe as it is slow.
fn start(watch: &Volume, journal: &Journal, since: u64) -> i64 {
    const PAGE: i64 = 4096;
    // the time of the first entry from `at` on
    let mut buf = vec![0u8; 4096];
    let mut time = |at: i64| -> io::Result<Option<u64>> {
        let n = watch.read_journal(journal.id, at, REASONS, &mut buf)?;
        let entry = buf.get(8..n).unwrap_or_default();
        Ok(entry.get(32..40).map(|t: &[u8]| u64::from_le_bytes(t.try_into().unwrap())))
    };
    // everything before `low` is older than `since`
    let (mut low, mut high) = (journal.first, journal.next);
    loop {
        let mid = (low + (high - low) / 2) & !(PAGE - 1);
        if mid <= low {
            return low;
        }
        match time(mid) {
            Ok(Some(t)) if t < since => low = mid,
            // newer, or nothing that counts from here on: earlier is always right
            Ok(_) => high = mid,
            Err(_) => return journal.first,
        }
    }
}

fn send_states(pipe: &Pipe, table: &Table, records: &[u32]) -> io::Result<()> {
    for some in records.chunks(2000) {
        let mut body = Vec::new();
        for &r in some {
            wire::put_state(&table.state(r)?, &mut body);
        }
        wire::send(pipe, wire::CHANGES, &body)?;
    }
    Ok(())
}

fn serve(pipe: &Pipe) -> io::Result<()> {
    let mut hello = [0u8; 8];
    pipe.read_exact(&mut hello)?;
    if hello[..7] != wire::HELLO || !hello[7].is_ascii_uppercase() {
        return Err(wire::broken());
    }
    let drive = format!("{}:", hello[7] as char);
    let step = std::cell::Cell::new("");
    let result = follow(pipe, &drive, &step);
    if let Err(e) = &result {
        const JOURNAL: [i32; 3] = [DELETING, NO_JOURNAL, OVERWRITTEN];
        let kind = if e.raw_os_error().is_some_and(|c| JOURNAL.contains(&c)) { wire::AGAIN } else { wire::FAILED };
        let _ = wire::send(pipe, kind, format!("{}: {e}", step.get()).as_bytes());
    }
    result
}

fn follow(pipe: &Pipe, drive: &str, step: &std::cell::Cell<&str>) -> io::Result<()> {
    step.set("opening the drive");
    // its own handle: a waiting read would hold up every other call on the same one
    let watch = Volume::open(drive)?;
    let waiting = Changes::open(drive)?;
    // before the long reading, so a drive that can have no journal fails at once and not again and again
    step.set("opening the change journal");
    let journal = match watch.journal() {
        Err(e) if e.raw_os_error() == Some(NO_JOURNAL) => {
            step.set("turning on the change journal");
            watch.create_journal(32 << 20, 8 << 20)?;
            // without the number of the error: it must not look like a journal that only has to be read again
            watch.journal().map_err(|e| io::Error::other(e.to_string()))?
        }
        j => j?,
    };
    step.set("opening the drive");
    let table = Table::open(drive)?;
    let since = filetime_now().saturating_sub(LOOK_BACK_SECONDS * 10_000_000);

    wire::send(pipe, wire::HEAD, &table.records.to_le_bytes())?;
    step.set("reading the file table");
    let torn = Mutex::new(Vec::new());
    table.read(|p| {
        torn.lock().unwrap().extend_from_slice(&p.torn);
        wire::send(pipe, wire::PIECE, &wire::put_piece(&p))
    })?;
    send_states(pipe, &table, &torn.into_inner().unwrap())?;

    step.set("reading the change journal");
    let mut buf = vec![0u8; 64 << 10];
    // The journal is asked again, because its oldest entries can have gone while the table was read.
    let now = watch.journal()?;
    if now.id != journal.id {
        return Err(io::Error::from_raw_os_error(OVERWRITTEN));
    }
    let mut at = start(&watch, &now, since);
    let mut records = Vec::new();
    // what happened shortly before and while we were reading
    loop {
        let n = watch.read_journal(journal.id, at, REASONS, &mut buf)?;
        let next = i64::from_le_bytes(buf[..8].try_into().unwrap());
        changed(buf.get(8..n).unwrap_or_default(), since, &mut records);
        if next == at {
            break;
        }
        at = next;
    }
    step.set("reading changed files");
    send_states(pipe, &table, &records)?;
    wire::send(pipe, wire::READY, &[])?;

    step.set("following changes");
    loop {
        let Some(n) = waiting.next(journal.id, at, REASONS, QUIET_MS, &mut buf)? else {
            wire::send(pipe, wire::CHANGES, &[])?;
            continue;
        };
        at = i64::from_le_bytes(buf[..8].try_into().unwrap());
        records.clear();
        changed(buf.get(8..n).unwrap_or_default(), 0, &mut records);
        send_states(pipe, &table, &records)?;
        // one look at many changes is cheaper than many looks at one
        if n < buf.len() / 2 {
            std::thread::sleep(Duration::from_millis(150));
        }
    }
}

/// Answers the app until the process ends.
pub fn run(sid: &str) -> ! {
    let mut first = true;
    loop {
        match Pipe::accept(sid, first) {
            Ok(pipe) => {
                first = false;
                let _ = std::thread::Builder::new().spawn(move || serve(&pipe));
            }
            // For example another program holds the name of the pipe. A service that gave up here would be gone
            // until Windows starts again, so it tries again.
            Err(_) => std::thread::sleep(Duration::from_secs(1)),
        }
    }
}

// ---- Windows service ----

#[repr(C)]
struct Status {
    kind: u32,
    state: u32,
    accepts: u32,
    exit: u32,
    specific: u32,
    check: u32,
    wait: u32,
}

#[repr(C)]
struct Entry {
    name: *const u16,
    main: Option<extern "system" fn(u32, *const *const u16)>,
}

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn StartServiceCtrlDispatcherW(table: *const Entry) -> i32;
    fn RegisterServiceCtrlHandlerExW(
        name: *const u16,
        f: extern "system" fn(u32, u32, *const c_void, *const c_void) -> u32,
        ctx: *const c_void,
    ) -> Handle;
    fn SetServiceStatus(h: Handle, s: *const Status) -> i32;
    fn OpenSCManagerW(machine: *const u16, db: *const u16, access: u32) -> Handle;
    fn OpenServiceW(m: Handle, name: *const u16, access: u32) -> Handle;
    fn CreateServiceW(
        m: Handle,
        name: *const u16,
        display: *const u16,
        access: u32,
        kind: u32,
        start: u32,
        error: u32,
        path: *const u16,
        group: *const u16,
        tag: *mut u32,
        deps: *const u16,
        user: *const u16,
        password: *const u16,
    ) -> Handle;
    fn ChangeServiceConfigW(
        s: Handle,
        kind: u32,
        start: u32,
        error: u32,
        path: *const u16,
        group: *const u16,
        tag: *mut u32,
        deps: *const u16,
        user: *const u16,
        password: *const u16,
        display: *const u16,
    ) -> i32;
    fn ChangeServiceConfig2W(s: Handle, level: u32, info: *const c_void) -> i32;
    fn StartServiceW(s: Handle, n: u32, args: *const *const u16) -> i32;
    fn ControlService(s: Handle, control: u32, status: *mut Status) -> i32;
    fn QueryServiceStatus(s: Handle, status: *mut Status) -> i32;
    fn QueryServiceStatusEx(s: Handle, level: u32, out: *mut [u32; 9], len: u32, need: *mut u32) -> i32;
    fn DeleteService(s: Handle) -> i32;
    fn CloseServiceHandle(h: Handle) -> i32;
}

static STATUS: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static SID: OnceLock<String> = OnceLock::new();

const STOPPED: u32 = 1;
const RUNNING: u32 = 4;

fn report(state: u32, exit: u32) {
    let s = Status { kind: 0x10, state, accepts: if state == RUNNING { 1 } else { 0 }, exit, specific: 0, check: 0, wait: 0 };
    unsafe { SetServiceStatus(STATUS.load(Ordering::Relaxed), &s) };
}

extern "system" fn control(code: u32, _: u32, _: *const c_void, _: *const c_void) -> u32 {
    match code {
        1 => {
            report(STOPPED, 0);
            std::process::exit(0)
        }
        4 => 0,
        _ => 120, // not supported
    }
}

extern "system" fn service_main(_: u32, _: *const *const u16) {
    let h = unsafe { RegisterServiceCtrlHandlerExW(wide(NAME).as_ptr(), control, null()) };
    STATUS.store(h, Ordering::Relaxed);
    report(RUNNING, 0);
    run(SID.get().unwrap())
}

/// Called by Windows when it starts the service.
pub fn service(sid: &str) -> io::Result<()> {
    let _ = SID.set(sid.to_string());
    let name = wide(NAME);
    let table = [Entry { name: name.as_ptr(), main: Some(service_main) }, Entry { name: null(), main: None }];
    if unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

struct Service(Handle);
impl Drop for Service {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}
impl Service {
    fn new(h: Handle) -> io::Result<Service> {
        if h.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Service(h))
        }
    }
    fn stop(&self) -> io::Result<()> {
        let mut s: Status = unsafe { std::mem::zeroed() };
        unsafe { ControlService(self.0, 1, &mut s) };
        for _ in 0..100 {
            unsafe { QueryServiceStatus(self.0, &mut s) };
            if s.state == STOPPED {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err(io::Error::new(io::ErrorKind::TimedOut, "the service didn't stop"))
    }
}

const ALL: u32 = 0xF_01FF;

fn manager() -> io::Result<Service> {
    Service::new(unsafe { OpenSCManagerW(null(), null(), 0xF_003F) })
}

/// `findr.exe` in the folder FindR of the program files: normal programs can't write there, so they can't swap the
/// service.
pub fn installed_exe() -> PathBuf {
    static EXE: OnceLock<PathBuf> = OnceLock::new();
    EXE.get_or_init(|| sys::program_files().join("FindR").join("findr.exe")).clone()
}

/// The process the service runs in, 0 when it doesn't run. Every user may ask this.
pub fn process_id() -> io::Result<u32> {
    const CONNECT: u32 = 1;
    const QUERY_STATUS: u32 = 4;
    let m = Service::new(unsafe { OpenSCManagerW(null(), null(), CONNECT) })?;
    let s = Service::new(unsafe { OpenServiceW(m.0, wide(NAME).as_ptr(), QUERY_STATUS) })?;
    // the seven numbers of `Status`, then the process
    let (mut out, mut need) = ([0u32; 9], 0);
    if unsafe { QueryServiceStatusEx(s.0, 0, &mut out, 36, &mut need) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(out[7])
}

/// What Windows does when the service ends without being told to.
#[repr(C)]
struct Failure {
    reset_seconds: u32,
    message: *const u16,
    command: *const u16,
    count: u32,
    actions: *const [u32; 2],
}

fn configure<T>(s: &Service, level: u32, info: &T) -> io::Result<()> {
    if unsafe { ChangeServiceConfig2W(s.0, level, (info as *const T).cast()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn valid_sid(sid: &str) -> bool {
    sid.starts_with("S-1-") && sid.len() < 190 && sid[1..].bytes().all(|b| b == b'-' || b.is_ascii_digit())
}

/// Copies the program and sets up the service for the user `sid`. Needs admin rights. Also updates an older one.
pub fn install(sid: &str) -> io::Result<()> {
    if !valid_sid(sid) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a user"));
    }
    let m = manager()?;
    let name = wide(NAME);
    let old = Service::new(unsafe { OpenServiceW(m.0, name.as_ptr(), ALL) }).ok();
    if let Some(s) = &old {
        s.stop()?;
    }

    let to = installed_exe();
    let from = std::env::current_exe()?;
    std::fs::create_dir_all(to.parent().unwrap())?;
    if from != to {
        // This program lies where the user can write. While it is held open like this, nobody can put another file
        // in its place, and what is installed are the bytes that were read through this handle.
        use std::os::windows::fs::OpenOptionsExt;
        const SHARE_READ: u32 = 1;
        let mut held = std::fs::OpenOptions::new().read(true).share_mode(SHARE_READ).open(&from)?;
        let mut program = Vec::new();
        io::Read::read_to_end(&mut held, &mut program)?;
        // a running program can't be overwritten, but it can be renamed
        let aside = to.with_extension("old");
        let _ = std::fs::remove_file(&aside);
        if to.exists() {
            std::fs::rename(&to, &aside)?;
        }
        std::fs::write(&to, &program)?;
        if std::fs::read(&to)? != program {
            let _ = std::fs::remove_file(&to);
            return Err(io::Error::other("the copy of the program is not the same as the program"));
        }
        let _ = std::fs::remove_file(&aside);
    }

    const OWN_PROCESS: u32 = 0x10;
    const AUTOMATIC: u32 = 2;
    const LOG_ERRORS: u32 = 1;
    let path = wide(&format!("\"{}\" service {sid}", to.display()));
    let display = wide("FindR index");
    let s = match old {
        Some(s) => {
            let ok = unsafe {
                ChangeServiceConfigW(
                    s.0, OWN_PROCESS, AUTOMATIC, LOG_ERRORS, path.as_ptr(), null(), null_mut(), null(), null(), null(),
                    display.as_ptr(),
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            s
        }
        None => Service::new(unsafe {
            CreateServiceW(
                m.0, name.as_ptr(), display.as_ptr(), ALL, OWN_PROCESS, AUTOMATIC, LOG_ERRORS, path.as_ptr(), null(),
                null_mut(), null(), null(), null(),
            )
        })?,
    };
    // the service keeps only these two rights of the many that SYSTEM has
    let rights = wide("SeChangeNotifyPrivilege\0SeManageVolumePrivilege\0");
    configure(&s, 6, &rights.as_ptr())?;
    let about = wide("Reads the names, sizes and dates of files for FindR.");
    configure(&s, 1, &about.as_ptr())?;
    // If it ever ends by itself, Windows starts it again after 5 seconds, twice in a day. More often would only
    // repeat an error that doesn't go away.
    const RESTART: u32 = 1;
    let actions = [[RESTART, 5000], [RESTART, 5000], [0, 0]];
    let failure = Failure { reset_seconds: 86_400, message: null(), command: null(), count: 3, actions: actions.as_ptr() };
    configure(&s, 2, &failure)?;

    if unsafe { StartServiceW(s.0, 0, null()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    setup::register()
}

/// Stops and removes the service and the program. Needs admin rights.
pub fn uninstall() -> io::Result<()> {
    const NO_SUCH_SERVICE: i32 = 1060;
    let m = manager()?;
    match Service::new(unsafe { OpenServiceW(m.0, wide(NAME).as_ptr(), ALL) }) {
        Ok(s) => {
            s.stop()?;
            if unsafe { DeleteService(s.0) } == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        // an install that broke off half way: the rest still has to go
        Err(e) if e.raw_os_error() == Some(NO_SUCH_SERVICE) => {}
        Err(e) => return Err(e),
    }
    setup::unregister();
    let (exe, folder) = (installed_exe(), installed_exe().parent().unwrap().to_path_buf());
    // the old one stays when it was still running during an update
    for (i, file) in [exe.with_extension("old"), exe].into_iter().enumerate() {
        if !file.exists() || std::fs::remove_file(&file).is_ok() {
            continue;
        }
        // It runs still, but it can be moved. Left in its place, Windows would delete it at the next start, and with it
        // a FindR that was installed again until then.
        let aside = sys::windows_folder().join("Temp").join(format!("findr-{}-{i}.old", std::process::id()));
        let moved = std::fs::rename(&file, &aside).is_ok();
        setup::delete_later(if moved { &aside } else { &file });
    }
    if std::fs::remove_dir(&folder).is_err() {
        setup::delete_later(&folder);
    }
    Ok(())
}

pub fn own_sid() -> io::Result<String> {
    sys::user_sid()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_blocks() {
        let rec = |r: u64, time: u64| {
            let mut b = vec![0u8; 72];
            b[0..4].copy_from_slice(&72u32.to_le_bytes());
            b[8..16].copy_from_slice(&(r | 3 << 48).to_le_bytes());
            b[32..40].copy_from_slice(&time.to_le_bytes());
            b
        };
        let block = [rec(40, 9), rec(41, 1), rec(40, 9), rec(42, 5)].concat();
        let mut out = vec![];
        changed(&block, 5, &mut out);
        assert_eq!(out, [40, 42]);
        changed(&block[..100], 0, &mut out); // cut off in the middle
        assert_eq!(out, [40, 42]);

        let mut new = rec(50, 9);
        new[16] = 49;
        new[41] = 1; // created
        out.clear();
        changed(&new, 0, &mut out);
        assert_eq!(out, [50, 49]);
    }

    #[test]
    fn only_real_users() {
        assert!(valid_sid("S-1-5-21-1-2-3-1001"));
        assert!(!valid_sid("S-1-5-21)(A;;GA;;;WD"));
        assert!(!valid_sid("\" evil"));
    }
}
