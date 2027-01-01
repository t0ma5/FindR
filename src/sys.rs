//! Windows calls for the index, the service and the pipe, declared by hand.

use std::ffi::c_void;
use std::io;
use std::ptr::{null, null_mut};

pub type Handle = *mut c_void;
pub const INVALID: Handle = -1isize as Handle;

#[repr(C)]
struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: u32,
    offset_high: u32,
    event: Handle,
}

#[repr(C)]
#[derive(Default)]
struct MemoryCounters {
    cb: u32,
    page_faults: u32,
    peak_working_set: usize,
    working_set: usize,
    quota: [usize; 4],
    pagefile: usize,
    peak_pagefile: usize,
    private: usize,
}

#[repr(C)]
struct SecurityAttributes {
    len: u32,
    descriptor: *mut c_void,
    inherit: i32,
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(n: *const u16, access: u32, share: u32, s: *const c_void, disp: u32, flags: u32, t: Handle) -> Handle;
    fn CloseHandle(h: Handle) -> i32;
    fn ReadFile(h: Handle, buf: *mut u8, len: u32, read: *mut u32, ov: *mut Overlapped) -> i32;
    fn WriteFile(h: Handle, buf: *const u8, len: u32, done: *mut u32, ov: *mut Overlapped) -> i32;
    fn DeviceIoControl(
        h: Handle,
        code: u32,
        input: *const c_void,
        input_len: u32,
        output: *mut c_void,
        output_len: u32,
        returned: *mut u32,
        ov: *mut Overlapped,
    ) -> i32;
    fn GetCurrentProcess() -> Handle;
    fn K32GetProcessMemoryInfo(h: Handle, out: *mut MemoryCounters, len: u32) -> i32;
    fn FoldStringW(flags: u32, src: *const u16, len: i32, dst: *mut u16, cap: i32) -> i32;
    fn CreateNamedPipeW(
        name: *const u16,
        open: u32,
        mode: u32,
        max: u32,
        out_buf: u32,
        in_buf: u32,
        timeout: u32,
        s: *const SecurityAttributes,
    ) -> Handle;
    fn ConnectNamedPipe(h: Handle, ov: *mut Overlapped) -> i32;
    fn WaitNamedPipeW(name: *const u16, ms: u32) -> i32;
    fn GetLogicalDrives() -> u32;
    fn QueryDosDeviceW(name: *const u16, out: *mut u16, n: u32) -> u32;
    fn GetLocalTime(t: *mut [u16; 8]);
    fn TzSpecificLocalTimeToSystemTime(zone: *const c_void, local: *const [u16; 8], utc: *mut [u16; 8]) -> i32;
    fn SystemTimeToFileTime(t: *const [u16; 8], f: *mut u64) -> i32;
    fn CreateEventW(s: *const c_void, manual: i32, on: i32, name: *const u16) -> Handle;
    fn ReadDirectoryChangesW(
        h: Handle,
        out: *mut c_void,
        len: u32,
        below: i32,
        filter: u32,
        got: *mut u32,
        ov: *mut Overlapped,
        f: *const c_void,
    ) -> i32;
    fn GetOverlappedResultEx(h: Handle, ov: *mut Overlapped, got: *mut u32, ms: u32, alert: i32) -> i32;
    fn CancelIoEx(h: Handle, ov: *mut Overlapped) -> i32;
    fn GetDriveTypeW(root: *const u16) -> u32;
    fn GetVolumeInformationW(
        root: *const u16,
        label: *mut u16,
        label_len: u32,
        serial: *mut u32,
        max: *mut u32,
        flags: *mut u32,
        fs: *mut u16,
        fs_len: u32,
    ) -> i32;
    fn CreatePipe(read: *mut Handle, write: *mut Handle, s: *const SecurityAttributes, size: u32) -> i32;
    fn SetHandleInformation(h: Handle, mask: u32, flags: u32) -> i32;
    fn CreateJobObjectW(s: *const c_void, name: *const u16) -> Handle;
    fn SetInformationJobObject(h: Handle, class: u32, info: *const c_void, len: u32) -> i32;
    fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
    fn ResumeThread(h: Handle) -> u32;
    fn TerminateProcess(h: Handle, code: u32) -> i32;
    fn LocalFree(p: *mut c_void) -> *mut c_void;
    fn OpenFileById(v: Handle, id: *const FileId, access: u32, share: u32, s: *const c_void, flags: u32) -> Handle;
    fn GetFileInformationByHandle(h: Handle, out: *mut [u32; 13]) -> i32;
    fn GetNamedPipeServerProcessId(pipe: Handle, id: *mut u32) -> i32;
}

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: Handle, out: *mut *mut u16) -> i32;
}

#[repr(C)]
struct FileId {
    len: u32,
    kind: u32,
    id: u64,
    unused: u64,
}

#[link(name = "ntdll")]
extern "system" {
    fn NtQueryInformationFile(h: Handle, status: *mut [usize; 2], out: *mut c_void, len: u32, class: u32) -> i32;
}

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        text: *const u16,
        revision: u32,
        out: *mut *mut c_void,
        size: *mut u32,
    ) -> i32;
    fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
    fn GetTokenInformation(t: Handle, class: u32, out: *mut c_void, len: u32, need: *mut u32) -> i32;
    fn CreateRestrictedToken(
        t: Handle,
        flags: u32,
        n1: u32,
        disable: *const c_void,
        n2: u32,
        delete: *const c_void,
        n3: u32,
        restrict: *const c_void,
        out: *mut Handle,
    ) -> i32;
    fn SetTokenInformation(t: Handle, class: u32, info: *const c_void, len: u32) -> i32;
    fn CreateProcessAsUserW(
        t: Handle,
        app: *const u16,
        line: *mut u16,
        ps: *const c_void,
        ts: *const c_void,
        inherit: i32,
        flags: u32,
        env: *const c_void,
        dir: *const u16,
        start: *const StartupInfo,
        out: *mut ProcessInfo,
    ) -> i32;
    fn ConvertSidToStringSidW(sid: *const c_void, out: *mut *mut u16) -> i32;
}

#[repr(C)]
struct StartupInfo {
    cb: u32,
    names: [*const u16; 3],
    place: [u32; 7],
    flags: u32,
    show: [u16; 2],
    more: *const u8,
    std: [Handle; 3],
}

#[repr(C)]
struct ProcessInfo {
    process: Handle,
    thread: Handle,
    ids: [u32; 2],
}

#[repr(C)]
#[derive(Default)]
struct JobLimits {
    times: [i64; 2],
    flags: u32,
    working_set: [usize; 2],
    processes: u32,
    affinity: usize,
    priority: u32,
    scheduling: u32,
    io: [u64; 6],
    process_memory: usize,
    job_memory: usize,
    peaks: [usize; 2],
}

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoInitializeEx(p: *const c_void, how: u32) -> i32;
    fn CoTaskMemFree(p: *mut c_void);
}

/// A folder of Windows, asked from Windows itself: what the environment says can be changed by any program.
fn known_folder(id: &Guid) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    unsafe {
        let mut text = null_mut();
        let code = SHGetKnownFolderPath(id, 0, null_mut(), &mut text);
        let path = (code == 0 && !text.is_null()).then(|| {
            let len = (0..).take_while(|&i| *text.add(i) != 0).count();
            std::ffi::OsString::from_wide(std::slice::from_raw_parts(text, len)).into()
        });
        CoTaskMemFree(text.cast());
        path
    }
}

/// Like `C:\Program Files`.
pub fn program_files() -> std::path::PathBuf {
    const ID: Guid = Guid(0x905E_63B6, 0xC1BF, 0x494E, [0xB2, 0x9C, 0x65, 0xB7, 0x32, 0xD3, 0xD2, 0x1A]);
    known_folder(&ID).unwrap_or_else(|| r"C:\Program Files".into())
}

/// Like `C:\Windows`.
pub fn windows_folder() -> std::path::PathBuf {
    const ID: Guid = Guid(0xF38B_F404, 0x1D43, 0x42F2, [0x93, 0x05, 0x67, 0xDE, 0x0B, 0x28, 0xFC, 0x23]);
    known_folder(&ID).unwrap_or_else(|| r"C:\Windows".into())
}

/// For threads that use parts of Windows that need it.
pub fn start_com() {
    const ON_ANY_THREAD: u32 = 0;
    unsafe { CoInitializeEx(null(), ON_ANY_THREAD) };
}

/// The process that looks inside files. It ends when this is dropped.
pub struct Child {
    pub input: std::fs::File,
    pub output: Option<std::fs::File>,
    _process: Owned,
    _job: Owned,
}

/// Starts `findr read` with low rights: it can read what the user can read, but write nearly nowhere, start no programs,
/// and use only so much memory.
pub fn start_reader(exe: &std::path::Path) -> io::Result<Child> {
    use std::os::windows::io::FromRawHandle;
    const MEMORY: usize = 1536 << 20;
    unsafe {
        const DUPLICATE_QUERY_CHANGE_ASSIGN: u32 = 2 | 8 | 0x80 | 1;
        let mut t = null_mut();
        check(OpenProcessToken(GetCurrentProcess(), DUPLICATE_QUERY_CHANGE_ASSIGN, &mut t))?;
        let t = Owned(t);
        const NO_PRIVILEGES: u32 = 1;
        let mut low = null_mut();
        check(CreateRestrictedToken(t.0, NO_PRIVILEGES, 0, null(), 0, null(), 0, null(), &mut low))?;
        let low = Owned(low);
        // S-1-16-4096: low integrity
        let sid: [u32; 3] = [0x0000_0101, 0x1000_0000, 4096];
        const INTEGRITY: usize = 0x20;
        let label: [usize; 2] = [sid.as_ptr() as usize, INTEGRITY];
        check(SetTokenInformation(low.0, 25, label.as_ptr().cast(), 16))?;

        // two pipes; only their far ends go to the new process
        let pass = SecurityAttributes { len: 24, descriptor: null_mut(), inherit: 1 };
        let pipe = || -> io::Result<(Owned, Owned)> {
            let (mut r, mut w) = (null_mut(), null_mut());
            check(CreatePipe(&mut r, &mut w, &pass, 1 << 16))?;
            Ok((Owned(r), Owned(w)))
        };
        let (their_in, our_in) = pipe()?;
        let (our_out, their_out) = pipe()?;
        check(SetHandleInformation(our_in.0, 1, 0))?;
        check(SetHandleInformation(our_out.0, 1, 0))?;

        let job = Owned::new(CreateJobObjectW(null(), null()))?;
        const ONE_PROCESS_MEMORY_QUIET_CLOSE: u32 = 8 | 0x100 | 0x400 | 0x2000;
        let limits = JobLimits {
            flags: ONE_PROCESS_MEMORY_QUIET_CLOSE,
            processes: 1,
            process_memory: MEMORY,
            ..Default::default()
        };
        let size = std::mem::size_of::<JobLimits>() as u32;
        check(SetInformationJobObject(job.0, 9, (&limits as *const JobLimits).cast(), size))?;

        const USE_STD_HANDLES: u32 = 0x100;
        let start = StartupInfo {
            cb: std::mem::size_of::<StartupInfo>() as u32,
            names: [null(); 3],
            place: [0; 7],
            flags: USE_STD_HANDLES,
            show: [0; 2],
            more: null(),
            std: [their_in.0, their_out.0, their_out.0],
        };
        let app: Vec<u16> = wide(&exe.to_string_lossy());
        let mut line = wide("findr read");
        const SUSPENDED_LOW_PRIORITY_NO_CONSOLE: u32 = 4 | 0x4000 | 0x0800_0000;
        let mut p = ProcessInfo { process: null_mut(), thread: null_mut(), ids: [0; 2] };
        check(CreateProcessAsUserW(
            low.0,
            app.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            1,
            SUSPENDED_LOW_PRIORITY_NO_CONSOLE,
            null(),
            null(),
            &start,
            &mut p,
        ))?;
        let (process, thread) = (Owned(p.process), Owned(p.thread));
        let in_job = check(AssignProcessToJobObject(job.0, process.0));
        if let Err(e) = in_job {
            TerminateProcess(process.0, 1);
            return Err(e);
        }
        ResumeThread(thread.0);
        let file = |h: Owned| {
            let f = std::fs::File::from_raw_handle(h.0);
            std::mem::forget(h);
            f
        };
        Ok(Child { input: file(our_in), output: Some(file(our_out)), _process: process, _job: job })
    }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// A handle that closes itself.
pub struct Owned(pub Handle);
unsafe impl Send for Owned {}
unsafe impl Sync for Owned {}
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

impl Owned {
    fn new(h: Handle) -> io::Result<Owned> {
        if h == INVALID || h.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Owned(h))
        }
    }

    fn control(&self, code: u32, input: &[u8], output: &mut [u8]) -> io::Result<usize> {
        let mut got = 0u32;
        check(unsafe {
            DeviceIoControl(
                self.0,
                code,
                input.as_ptr().cast(),
                input.len() as u32,
                output.as_mut_ptr().cast(),
                output.len() as u32,
                &mut got,
                null_mut(),
            )
        })?;
        Ok(got as usize)
    }
}

pub struct Journal {
    pub id: u64,
    pub first: i64,
    pub next: i64,
}

/// A volume opened for raw reading. Needs admin rights.
pub struct Volume(Owned);

impl Volume {
    /// `drive` is like "C:".
    pub fn open(drive: &str) -> io::Result<Volume> {
        const GENERIC_READ: u32 = 0x8000_0000;
        const SHARE_ALL: u32 = 7;
        const OPEN_EXISTING: u32 = 3;
        const NO_BUFFERING: u32 = 0x2000_0000;
        let path = wide(&format!(r"\\.\{drive}"));
        let h = unsafe {
            CreateFileW(path.as_ptr(), GENERIC_READ, SHARE_ALL, null(), OPEN_EXISTING, NO_BUFFERING, null_mut())
        };
        Ok(Volume(Owned::new(h)?))
    }

    /// Offset, length and buffer must be multiples of 4096.
    pub fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let mut ov = Overlapped {
            internal: 0,
            internal_high: 0,
            offset: offset as u32,
            offset_high: (offset >> 32) as u32,
            event: null_mut(),
        };
        let mut got = 0u32;
        check(unsafe { ReadFile(self.0 .0, buf.as_mut_ptr(), buf.len() as u32, &mut got, &mut ov) })?;
        if got as usize != buf.len() {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "short volume read"));
        }
        Ok(())
    }

    /// FSCTL_GET_NTFS_VOLUME_DATA
    pub fn ntfs_data(&self) -> io::Result<[u8; 128]> {
        let mut out = [0u8; 128];
        self.0.control(0x0009_0064, &[], &mut out)?;
        Ok(out)
    }

    /// FSCTL_GET_NTFS_FILE_RECORD. Gives the record as Windows sees it now, also when it isn't on the disk yet.
    /// None when the record is not in use. `out` must hold a record and 16 bytes more.
    pub fn file_record<'a>(&self, number: u64, out: &'a mut [u8]) -> io::Result<Option<&'a mut [u8]>> {
        const PAST_THE_END: [i32; 2] = [38, 87];
        let got = match self.0.control(0x0009_0068, &number.to_le_bytes(), out) {
            Err(e) if e.raw_os_error().is_some_and(|c| PAST_THE_END.contains(&c)) => return Ok(None),
            r => r?,
        };
        // Windows gives the nearest lower record when the asked one is free
        let have = u64::from_le_bytes(out[..8].try_into().unwrap()) & 0xFFFF_FFFF_FFFF;
        let len = u32::from_le_bytes(out[8..12].try_into().unwrap()) as usize;
        if got < 12 || have != number || len + 12 > out.len() {
            return Ok(None);
        }
        Ok(Some(&mut out[12..12 + len]))
    }

    /// When a file or folder was changed, as Windows knows it now. `id`: with its sequence number.
    pub fn date(&self, id: u64) -> io::Result<u64> {
        let info = self.look(id)?.1;
        Ok((info[6] as u64) << 32 | info[5] as u64)
    }

    fn look(&self, id: u64) -> io::Result<(Owned, [u32; 13])> {
        const READ_ATTRIBUTES: u32 = 0x80;
        const BACKUP_AND_NO_REPARSE: u32 = 0x0220_0000;
        let ask = FileId { len: 24, kind: 0, id, unused: 0 };
        let h = unsafe { OpenFileById(self.0 .0, &ask, READ_ATTRIBUTES, 7, null(), BACKUP_AND_NO_REPARSE) };
        let h = Owned::new(h)?;
        let mut info = [0u32; 13];
        check(unsafe { GetFileInformationByHandle(h.0, &mut info) })?;
        Ok((h, info))
    }

    /// Size, date (Windows file time) and all names of a file with the folders they are in, asked from Windows itself.
    /// `id` is the record number with its sequence number on top.
    pub fn links(&self, id: u64) -> io::Result<(u64, u64, Vec<(u32, Vec<u16>)>)> {
        const HARD_LINKS: u32 = 46;
        let (h, info) = self.look(id)?;
        let long = |high: u32, low: u32| (high as u64) << 32 | low as u64;

        // u64 for the alignment; 1024 names of 255 letters fit, which is the most NTFS allows
        let mut buf = vec![0u64; 80 << 10];
        let mut status = [0usize; 2];
        let len = buf.len() as u32 * 8;
        let code = unsafe { NtQueryInformationFile(h.0, &mut status, buf.as_mut_ptr().cast(), len, HARD_LINKS) };
        if code < 0 {
            return Err(io::Error::other(format!("names of a file, {code:#x}")));
        }
        let b: &[u8] = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast(), buf.len() * 8) };
        let n = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        let mut names = Vec::new();
        let mut at = 8;
        for _ in 0..n(4) {
            let letters = n(at + 16) as usize;
            let name = b[at + 20..at + 20 + letters * 2].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c));
            names.push((n(at + 8), name.collect()));
            at += n(at) as usize;
        }
        Ok((long(info[8], info[9]), long(info[6], info[5]), names))
    }

    /// FSCTL_QUERY_USN_JOURNAL
    pub fn journal(&self) -> io::Result<Journal> {
        let mut o = [0u8; 80];
        self.0.control(0x0009_00F4, &[], &mut o)?;
        let n = |i: usize| u64::from_le_bytes(o[i * 8..i * 8 + 8].try_into().unwrap());
        Ok(Journal { id: n(0), first: n(1) as i64, next: n(2) as i64 })
    }

    /// FSCTL_CREATE_USN_JOURNAL, for a drive that has none: its largest size, and by how much it grows.
    pub fn create_journal(&self, most: u64, step: u64) -> io::Result<()> {
        let q = [most.to_le_bytes(), step.to_le_bytes()].concat();
        self.0.control(0x0009_00E7, &q, &mut []).map(|_| ())
    }

    /// FSCTL_READ_USN_JOURNAL: what is there from `from` on, without waiting for more.
    pub fn read_journal(&self, id: u64, from: i64, reasons: u32, out: &mut [u8]) -> io::Result<usize> {
        self.0.control(READ_JOURNAL, &journal_question(id, from, reasons, false), out)
    }
}

const READ_JOURNAL: u32 = 0x0009_00BB;

fn journal_question(id: u64, from: i64, reasons: u32, wait: bool) -> [u8; 40] {
    let mut q = [0u8; 40];
    q[0..8].copy_from_slice(&from.to_le_bytes());
    q[8..12].copy_from_slice(&reasons.to_le_bytes());
    q[24..32].copy_from_slice(&(wait as u64).to_le_bytes());
    q[32..40].copy_from_slice(&id.to_le_bytes());
    q
}

/// A volume opened to wait for changes in its journal. The wait can give up after a time, which a plain handle
/// can't: so the service can look from time to time if the app is still there.
pub struct Changes {
    volume: Owned,
    event: Owned,
}

impl Changes {
    /// `drive` is like "C:".
    pub fn open(drive: &str) -> io::Result<Changes> {
        const GENERIC_READ: u32 = 0x8000_0000;
        const SHARE_ALL: u32 = 7;
        const OPEN_EXISTING: u32 = 3;
        const OVERLAPPED: u32 = 0x4000_0000;
        let path = wide(&format!(r"\\.\{drive}"));
        let h = unsafe { CreateFileW(path.as_ptr(), GENERIC_READ, SHARE_ALL, null(), OPEN_EXISTING, OVERLAPPED, null_mut()) };
        let volume = Owned::new(h)?;
        let event = Owned::new(unsafe { CreateEventW(null(), 1, 0, null()) })?;
        Ok(Changes { volume, event })
    }

    /// Waits up to `ms` for changes after `from`. None: nothing happened in this time.
    pub fn next(&self, id: u64, from: i64, reasons: u32, ms: u32, out: &mut [u8]) -> io::Result<Option<usize>> {
        const PENDING: i32 = 997;
        const TIMEOUT: i32 = 258;
        const NOT_YET: i32 = 996;
        const CANCELLED: i32 = 995;
        let q = journal_question(id, from, reasons, true);
        let mut ov = Overlapped { internal: 0, internal_high: 0, offset: 0, offset_high: 0, event: self.event.0 };
        let mut got = 0u32;
        let h = self.volume.0;
        let (len, room) = (q.len() as u32, out.len() as u32);
        unsafe {
            if DeviceIoControl(h, READ_JOURNAL, q.as_ptr().cast(), len, out.as_mut_ptr().cast(), room, &mut got, &mut ov) != 0 {
                return Ok(Some(got as usize));
            }
            let e = io::Error::last_os_error();
            if e.raw_os_error() != Some(PENDING) {
                return Err(e);
            }
            if GetOverlappedResultEx(h, &mut ov, &mut got, ms, 0) != 0 {
                return Ok(Some(got as usize));
            }
            let e = io::Error::last_os_error();
            if !matches!(e.raw_os_error(), Some(TIMEOUT | NOT_YET)) {
                return Err(e);
            }
            // Windows must let go of `out` and `ov` before we return. A change can still come in right now, and then
            // it must not get lost.
            CancelIoEx(h, &mut ov);
            if GetOverlappedResultEx(h, &mut ov, &mut got, u32::MAX, 0) != 0 {
                return Ok(Some(got as usize));
            }
            let e = io::Error::last_os_error();
            if e.raw_os_error() == Some(CANCELLED) {
                Ok(None)
            } else {
                Err(e)
            }
        }
    }
}

/// A byte buffer on a 4096 boundary, as unbuffered reads ask for.
pub struct AlignedBuf {
    raw: Vec<u8>,
    start: usize,
    len: usize,
}

impl AlignedBuf {
    pub fn new(len: usize) -> AlignedBuf {
        let raw = vec![0u8; len + 4096];
        let start = raw.as_ptr().align_offset(4096);
        AlignedBuf { raw, start, len }
    }
    pub fn get(&mut self) -> &mut [u8] {
        &mut self.raw[self.start..self.start + self.len]
    }
}

/// Private bytes now, and the most there ever were.
pub fn memory() -> (usize, usize) {
    let mut c = MemoryCounters { cb: std::mem::size_of::<MemoryCounters>() as u32, ..Default::default() };
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    (c.private, c.peak_pagefile)
}

/// Splits letters from their accents: "é" becomes "e" and a combining mark.
pub fn decompose(src: &[u16], dst: &mut Vec<u16>) {
    const MAP_COMPOSITE: u32 = 0x40;
    dst.clear();
    if src.is_empty() {
        return;
    }
    dst.resize(src.len() * 4 + 16, 0);
    let n = unsafe { FoldStringW(MAP_COMPOSITE, src.as_ptr(), src.len() as i32, dst.as_mut_ptr(), dst.len() as i32) };
    if n > 0 {
        dst.truncate(n as usize);
    } else {
        dst.clear();
        dst.extend_from_slice(src);
    }
}

/// Every drive letter that is in use, like "E:".
pub fn all_drives() -> Vec<String> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| mask >> i & 1 != 0).map(|i| format!("{}:", (b'A' + i) as char)).collect()
}

/// Built-in NTFS drives, like "C:".
pub fn ntfs_drives() -> Vec<String> {
    const FIXED: u32 = 3;
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask >> i & 1 != 0)
        .map(|i| format!("{}:", (b'A' + i) as char))
        // a letter that stands for a folder (subst): the service doesn't know it
        .filter(|d| {
            let mut to = [0u16; 512];
            unsafe { QueryDosDeviceW(wide(d).as_ptr(), to.as_mut_ptr(), 512) };
            !to.starts_with(&[b'\\' as u16, b'?' as u16, b'?' as u16])
        })
        .filter(|d| {
            let root = wide(&format!("{d}\\"));
            let mut fs = [0u16; 16];
            unsafe {
                GetDriveTypeW(root.as_ptr()) == FIXED
                    && GetVolumeInformationW(
                        root.as_ptr(),
                        null_mut(),
                        0,
                        null_mut(),
                        null_mut(),
                        null_mut(),
                        fs.as_mut_ptr(),
                        16,
                    ) != 0
                    && fs.starts_with(&[b'N' as u16, b'T' as u16, b'F' as u16, b'S' as u16, 0])
            }
        })
        .collect()
}

/// Runs with admin rights.
pub fn is_admin() -> bool {
    const QUERY: u32 = 8;
    const ELEVATION: u32 = 20;
    unsafe {
        let mut t = null_mut();
        if OpenProcessToken(GetCurrentProcess(), QUERY, &mut t) == 0 {
            return false;
        }
        let t = Owned(t);
        let (mut on, mut need) = (0u32, 0);
        GetTokenInformation(t.0, ELEVATION, (&mut on as *mut u32).cast(), 4, &mut need) != 0 && on != 0
    }
}

/// The user this process runs as, like "S-1-5-21-...".
pub fn user_sid() -> io::Result<String> {
    const TOKEN_QUERY: u32 = 8;
    const TOKEN_USER: u32 = 1;
    unsafe {
        let mut t = null_mut();
        check(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t))?;
        let t = Owned(t);
        let mut buf = [0u64; 32];
        let mut need = 0;
        check(GetTokenInformation(t.0, TOKEN_USER, buf.as_mut_ptr().cast(), 256, &mut need))?;
        let mut text = null_mut();
        check(ConvertSidToStringSidW(buf[0] as *const c_void, &mut text))?;
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        Ok(s)
    }
}

/// The form of a path that may be longer than 260 letters.
pub fn long(path: &str) -> String {
    if path.starts_with(r"\\?\") {
        path.to_string()
    } else if let Some(net) = path.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{net}")
    } else {
        format!(r"\\?\{path}")
    }
}

/// Seconds since 1970: now, and when it was last 3:00 at night here.
pub fn now_and_last_three() -> (u64, u64) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut t = [0u16; 8];
    unsafe { GetLocalTime(&mut t) };
    let today = t[4] as u64 * 3600 + t[5] as u64 * 60 + t[6] as u64;
    (now, now - (today + 21 * 3600) % 86_400)
}

/// Year, month and day, here.
pub fn today() -> (u32, u32, u32) {
    let mut t = [0u16; 8];
    unsafe { GetLocalTime(&mut t) };
    (t[0] as u32, t[1] as u32, t[3] as u32)
}

/// Seconds since 1970 when this day begins here. 0 for days before that.
pub fn midnight(year: u32, month: u32, day: u32) -> u64 {
    let local = [year as u16, month as u16, 0, day as u16, 0, 0, 0, 0];
    let (mut utc, mut f) = ([0u16; 8], 0u64);
    unsafe {
        if TzSpecificLocalTimeToSystemTime(null(), &local, &mut utc) == 0 || SystemTimeToFileTime(&utc, &mut f) == 0 {
            return 0;
        }
    }
    (f / 10_000_000).saturating_sub(11_644_473_600)
}

/// Tells what changes in a folder and below.
pub struct Watch {
    dir: Owned,
    event: Owned,
    // Windows writes into these two while it waits, so they must not move
    ov: Box<Overlapped>,
    buf: Vec<u32>,
    waiting: bool,
}

impl Watch {
    pub fn new(path: &str) -> io::Result<Watch> {
        const LIST_DIRECTORY: u32 = 1;
        const OPEN_EXISTING: u32 = 3;
        const FOLDER_AND_OVERLAPPED: u32 = 0x4200_0000;
        let name = wide(&long(&format!("{path}\\")));
        let dir = Owned::new(unsafe {
            CreateFileW(name.as_ptr(), LIST_DIRECTORY, 7, null(), OPEN_EXISTING, FOLDER_AND_OVERLAPPED, null_mut())
        })?;
        let event = Owned::new(unsafe { CreateEventW(null(), 1, 0, null()) })?;
        let ov = Box::new(Overlapped { internal: 0, internal_high: 0, offset: 0, offset_high: 0, event: event.0 });
        let mut w = Watch { dir, event, ov, buf: vec![0; 16 << 10], waiting: false };
        w.ask()?;
        Ok(w)
    }

    fn ask(&mut self) -> io::Result<()> {
        const NAMES_SIZE_DATE: u32 = 1 | 2 | 8 | 0x10;
        self.ov.event = self.event.0;
        let len = self.buf.len() as u32 * 4;
        check(unsafe {
            ReadDirectoryChangesW(
                self.dir.0,
                self.buf.as_mut_ptr().cast(),
                len,
                1,
                NAMES_SIZE_DATE,
                null_mut(),
                &mut *self.ov,
                null(),
            )
        })?;
        self.waiting = true;
        Ok(())
    }

    /// What happened, and to which path below the folder. None: nothing in this time. Empty: too much to tell.
    pub fn next(&mut self, ms: u32) -> io::Result<Option<Vec<(u32, String)>>> {
        const TIMEOUT: i32 = 258;
        const NOT_YET: i32 = 996;
        let mut got = 0;
        if unsafe { GetOverlappedResultEx(self.dir.0, &mut *self.ov, &mut got, ms, 0) } == 0 {
            let e = io::Error::last_os_error();
            return match e.raw_os_error() {
                Some(TIMEOUT | NOT_YET) => Ok(None),
                _ => {
                    self.waiting = false;
                    Err(e)
                }
            };
        }
        self.waiting = false;
        let b: Vec<u8> = self.buf[..(got as usize).div_ceil(4)].iter().flat_map(|w| w.to_le_bytes()).collect();
        self.ask()?;
        let n = |o: usize| b.get(o..o + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
        let mut out = Vec::new();
        let mut at = 0;
        while at + 12 <= b.len() {
            let name = b.get(at + 12..at + 12 + n(at + 8)).unwrap_or_default();
            let units: Vec<u16> = name.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
            out.push((n(at + 4) as u32, String::from_utf16_lossy(&units)));
            if n(at) == 0 {
                break;
            }
            at += n(at);
        }
        Ok(Some(out))
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if self.waiting {
            // Windows must let go of the buffer before it is freed
            let mut got = 0;
            unsafe {
                CancelIoEx(self.dir.0, &mut *self.ov);
                GetOverlappedResultEx(self.dir.0, &mut *self.ov, &mut got, u32::MAX, 0);
            }
        }
    }
}

const PIPE: &str = r"\\.\pipe\FindR.index";

/// One end of the pipe between the service and the app.
pub struct Pipe(Owned);

impl Pipe {
    /// Waits for the next client. Only SYSTEM and the user `sid` may connect, and never over the network.
    pub fn accept(sid: &str, first: bool) -> io::Result<Pipe> {
        const DUPLEX: u32 = 3;
        const FIRST_INSTANCE: u32 = 0x0008_0000;
        const REJECT_REMOTE: u32 = 8;
        const CONNECTED: i32 = 535;
        // protected list: SYSTEM everything; the user may read, write and nothing else (no new pipe of this name)
        let text = wide(&format!("D:P(A;;GA;;;SY)(A;;0x12019b;;;{sid})"));
        unsafe {
            let mut sd = null_mut();
            check(ConvertStringSecurityDescriptorToSecurityDescriptorW(text.as_ptr(), 1, &mut sd, null_mut()))?;
            let sa = SecurityAttributes { len: std::mem::size_of::<SecurityAttributes>() as u32, descriptor: sd, inherit: 0 };
            let open = DUPLEX | if first { FIRST_INSTANCE } else { 0 };
            // 255: as many as Windows has room for
            let h = CreateNamedPipeW(wide(PIPE).as_ptr(), open, REJECT_REMOTE, 255, 1 << 20, 4096, 0, &sa);
            let p = Owned::new(h);
            LocalFree(sd);
            let p = p?;
            if ConnectNamedPipe(p.0, null_mut()) == 0 {
                let e = io::Error::last_os_error();
                if e.raw_os_error() != Some(CONNECTED) {
                    return Err(e);
                }
            }
            Ok(Pipe(p))
        }
    }

    pub fn connect() -> io::Result<Pipe> {
        const READ_WRITE: u32 = 0xC000_0000;
        const OPEN_EXISTING: u32 = 3;
        // the other end may see who we are, but not act as us
        const IDENTIFY_ONLY: u32 = 0x0010_0000 | 0x0001_0000;
        const BUSY: i32 = 231;
        let name = wide(PIPE);
        loop {
            let h = unsafe { CreateFileW(name.as_ptr(), READ_WRITE, 0, null(), OPEN_EXISTING, IDENTIFY_ONLY, null_mut()) };
            match Owned::new(h) {
                Ok(p) => return Ok(Pipe(p)),
                Err(e) if e.raw_os_error() == Some(BUSY) => check(unsafe { WaitNamedPipeW(name.as_ptr(), 2000) })?,
                Err(e) => return Err(e),
            }
        }
    }

    /// The process at the other end, for the end that connected.
    pub fn server_process(&self) -> io::Result<u32> {
        let mut id = 0;
        check(unsafe { GetNamedPipeServerProcessId(self.0 .0, &mut id) })?;
        Ok(id)
    }

    pub fn write_all(&self, mut b: &[u8]) -> io::Result<()> {
        while !b.is_empty() {
            let mut n = 0;
            let len = b.len().min(1 << 20) as u32;
            check(unsafe { WriteFile(self.0 .0, b.as_ptr(), len, &mut n, null_mut()) })?;
            b = &b[n as usize..];
        }
        Ok(())
    }

    pub fn read_exact(&self, mut b: &mut [u8]) -> io::Result<()> {
        while !b.is_empty() {
            let mut n = 0;
            let len = b.len().min(1 << 20) as u32;
            check(unsafe { ReadFile(self.0 .0, b.as_mut_ptr(), len, &mut n, null_mut()) })?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            b = &mut b[n as usize..];
        }
        Ok(())
    }
}
