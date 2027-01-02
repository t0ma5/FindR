//! Searching inside files, in a process of its own with few rights. A broken or harmful file can only take that one down:
//! then it is started again, and the file that did it is left out.
//!
//! Both ways: length (u32), kind (u8), body. Numbers are little-endian, texts are UTF-8 with their length before them.

use crate::copies::Depth;
use crate::read::{self, Why};
use crate::search::{Item, Query, TextSearch};
use crate::sys;
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

// to the reader
const JOB: u8 = 1; // job, what to do, main words, text words
const FILES: u8 = 2; // job, then number and path of each
                     // from the reader
const START: u8 = 3; // job, file
const HIT: u8 = 4; // job, file, the text around it, and for something in an archive: size, date, folder, name
const DONE: u8 = 5; // job, file, problem
const PRINT: u8 = 6; // job, file, size, drive, number, fingerprint

// what to do with the files
const LOOK_INSIDE: u8 = 0;
const PRINT_START: u8 = 1;
const PRINT_WHOLE: u8 = 2;

const LARGEST: usize = 64 << 20;
const MOST_HITS: usize = 100_000;

/// What to look for.
#[derive(Clone, Default)]
pub struct Job {
    /// What is typed into the search field.
    pub main: String,
    /// What is typed into "Text inside". Empty: only names and metadata.
    pub text: String,
    /// Not to look for anything in the files, but to make their fingerprints.
    pub prints: Option<Depth>,
    pub files: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Problem {
    None,
    Password,
    NoText,
    Unsupported,
    TooLarge,
    Broken,
    NotOpened,
}
pub const PROBLEMS: usize = 7;

impl From<&Why> for Problem {
    fn from(w: &Why) -> Problem {
        match w {
            Why::Password => Problem::Password,
            Why::NoText => Problem::NoText,
            Why::Unsupported => Problem::Unsupported,
            Why::TooLarge => Problem::TooLarge,
            Why::Broken => Problem::Broken,
            Why::Io(_) => Problem::NotOpened,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    pub mtime: u32,
    pub dir: bool,
}

#[derive(Debug)]
pub struct Hit {
    /// Its place in `Job::files`.
    pub file: u32,
    /// Something in an archive.
    pub entry: Option<Entry>,
    /// The text around what was found in it. Empty when no text was looked for.
    pub around: String,
    /// When these were asked for.
    pub print: Option<read::Print>,
}

#[derive(Debug, Default)]
pub struct Progress {
    pub job: u32,
    pub hits: Vec<Hit>,
    pub done: usize,
    pub total: usize,
    /// How many files had which `Problem`.
    pub problems: [u32; PROBLEMS],
    pub over: bool,
    /// Stopped because there were too many.
    pub full: bool,
}

// ---- frames ----

fn put(b: &mut Vec<u8>, n: u32) {
    b.extend_from_slice(&n.to_le_bytes());
}

fn put_text(b: &mut Vec<u8>, t: &str) {
    put(b, t.len() as u32);
    b.extend_from_slice(t.as_bytes());
}

fn frame(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(body.len() + 5);
    put(&mut b, body.len() as u32);
    b.push(kind);
    b.extend_from_slice(body);
    b
}

fn receive(from: &mut impl Read) -> io::Result<(u8, Vec<u8>)> {
    let mut head = [0u8; 5];
    from.read_exact(&mut head)?;
    let len = u32::from_le_bytes(head[..4].try_into().unwrap()) as usize;
    if len > LARGEST {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut body = vec![0; len];
    from.read_exact(&mut body)?;
    Ok((head[4], body))
}

struct Cut<'a>(&'a [u8]);

impl Cut<'_> {
    fn bytes(&mut self, n: usize) -> Option<&[u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn number(&mut self) -> Option<u32> {
        self.bytes(4).map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    }
    fn text(&mut self) -> Option<String> {
        let n = self.number()? as usize;
        self.bytes(n).map(|b| String::from_utf8_lossy(b).into_owned())
    }
}

// ---- the process that reads ----

struct Now {
    id: u32,
    what: u8,
    main: Query,
    text: Query,
    in_text: bool,
}

#[derive(Default)]
struct Work {
    now: Option<Arc<Now>>,
    files: VecDeque<(u32, String)>,
}

type Names = Arc<Vec<read::Entry>>;

#[derive(Default)]
struct Shared {
    work: Mutex<Work>,
    more: Condvar,
    job: AtomicU32,
    /// What archives hold, so that the next key press doesn't read them again. By path, with date and size.
    archives: Mutex<HashMap<String, (u64, u64, Names)>>,
    metas: Mutex<HashMap<String, (u64, u64, Arc<read::Meta>)>>,
    /// Of whole files only: their beginnings are read quickly.
    prints: Mutex<HashMap<String, (u64, u64, read::Print)>>,
}

const MOST_KEPT: usize = 20_000;

/// Changes when the file does.
fn stamp(path: &str) -> (u64, u64) {
    use std::os::windows::fs::MetadataExt;
    std::fs::metadata(path).map_or((0, 0), |m| (m.last_write_time(), m.len()))
}

fn say(kind: u8, body: &[u8]) {
    let mut out = io::stdout().lock();
    // nobody listens any more
    if out.write_all(&frame(kind, body)).and_then(|_| out.flush()).is_err() {
        std::process::exit(0);
    }
}

/// `findr read`: until the other end closes.
pub fn serve() {
    let shared = Arc::new(Shared::default());
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 4);
    for _ in 0..threads {
        let s = shared.clone();
        std::thread::spawn(move || {
            sys::start_com();
            loop {
                let mut w = s.work.lock().unwrap();
                let (file, path, now) = loop {
                    if let (Some(now), Some((file, path))) = (w.now.clone(), w.files.pop_front()) {
                        break (file, path, now);
                    }
                    w = s.more.wait(w).unwrap();
                };
                drop(w);
                look(&s, &now, file, &path);
            }
        });
    }
    let mut input = io::stdin().lock();
    while let Ok((kind, body)) = receive(&mut input) {
        let mut c = Cut(&body);
        let Some(id) = c.number() else { break };
        let mut w = shared.work.lock().unwrap();
        if kind == JOB {
            let Some(what) = c.bytes(1).map(|b| b[0]) else { break };
            let (Some(main), Some(text)) = (c.text(), c.text()) else { break };
            shared.job.store(id, Ordering::Relaxed);
            w.files.clear();
            let words = Query::parse_text(&text);
            let in_text = !words.is_empty();
            let mut main = Query::parse(&main);
            // as in the window: with a text to look for, the other words say where
            main.anywhere |= in_text;
            w.now = Some(Arc::new(Now { id, what, main, text: words, in_text }));
        } else if kind == FILES && shared.job.load(Ordering::Relaxed) == id {
            while let (Some(n), Some(path)) = (c.number(), c.text()) {
                w.files.push_back((n, path));
            }
            shared.more.notify_all();
        }
    }
    std::process::exit(0);
}

fn look(s: &Shared, now: &Now, file: u32, path: &str) {
    let mut head = Vec::new();
    put(&mut head, now.id);
    put(&mut head, file);
    say(START, &head);
    let hit = |e: Option<&read::Entry>, around: &str| {
        let mut b = head.clone();
        put_text(&mut b, around);
        if let Some(e) = e {
            b.extend_from_slice(&e.size.to_le_bytes());
            put(&mut b, e.mtime);
            b.push(e.dir as u8);
            put_text(&mut b, &e.name);
        }
        say(HIT, &b);
    };
    let stopped = || s.job.load(Ordering::Relaxed) != now.id;
    // a large file takes its time: said again now and then, so that it isn't taken for one that hangs
    let sign: std::rc::Rc<dyn Fn()> = {
        let (last, head) = (Cell::new(Instant::now()), head.clone());
        std::rc::Rc::new(move || {
            if last.get().elapsed() > SIGN_OF_LIFE {
                last.set(Instant::now());
                say(START, &head);
            }
        })
    };
    let alive = || (*sign)();
    // also while one long read from a slow drive goes on, where nothing else is called
    let during = sign.clone();
    read::while_reading(Some(Box::new(move || (*during)())));
    let mut problem = Problem::None;
    let mut told = |r: Result<(), Why>| {
        if let Err(w) = &r {
            problem = Problem::from(w);
        }
        r.is_ok()
    };
    // the words of the main field count for what lies in an archive, too, but one of them must be about the thing itself
    let wanted = |e: &read::Entry, all: bool| {
        now.main.fits(&Item::new(&format!("{path}\\{}", e.name), e.dir, e.size, e.mtime))
            && (all || now.main.touches(&Item::new(&e.name, e.dir, e.size, e.mtime)))
    };
    if now.what != LOOK_INSIDE {
        let whole = now.what == PRINT_WHOLE;
        let (date, size) = stamp(path);
        let kept = s.prints.lock().unwrap().get(path).filter(|k| (k.0, k.1) == (date, size)).map(|k| k.2.clone());
        let print = match kept.filter(|_| whole) {
            Some(p) => Ok(Some(p)),
            None => read::print(path, whole, &|| {
                alive();
                !stopped()
            }),
        };
        match print {
            Ok(Some(p)) => {
                let mut b = head.clone();
                b.extend_from_slice(&p.size.to_le_bytes());
                put(&mut b, p.file.0);
                b.extend_from_slice(&p.file.1.to_le_bytes());
                b.extend_from_slice(&p.digest);
                say(PRINT, &b);
                // not when it was written to while it was read
                if whole && stamp(path) == (date, size) {
                    let mut all = s.prints.lock().unwrap();
                    if all.len() > MOST_KEPT {
                        all.clear();
                    }
                    all.insert(path.to_string(), (date, size, p));
                }
            }
            Ok(None) => {}
            // no matter why: nothing else is known of any kind of file here
            Err(_) => problem = Problem::NotOpened,
        }
    } else if read::is_archive(path) && now.in_text {
        let mut open: Option<(read::Entry, TextSearch, bool)> = None;
        let close = |o: Option<(read::Entry, TextSearch, bool)>| {
            if let Some((e, mut t, yes)) = o {
                if yes || t.end() {
                    hit(Some(&e), &t.shown());
                }
            }
        };
        let mut inner = Problem::None;
        let r = read::texts_in(path, &|e| {
            alive();
            !e.dir && read::is_document(&e.name) && wanted(e, true)
        }, &mut |e, t| {
            alive();
            if open.as_ref().is_none_or(|o| o.0.name != e.name) {
                close(open.take());
                let e = read::Entry { name: e.name.clone(), size: e.size, mtime: e.mtime, dir: false };
                open = Some((e, TextSearch::new(&now.text), false));
            }
            match (t, &mut open) {
                (Ok(t), Some(o)) => o.2 = o.2 || o.1.feed(t),
                (Err(w), _) => {
                    // what was found before it broke off counts
                    close(open.take().filter(|o| o.2));
                    if inner == Problem::None || matches!(w, Why::Password) {
                        inner = Problem::from(&w);
                    }
                }
                _ => {}
            }
            !stopped()
        });
        if !stopped() {
            close(open);
        }
        // what is wrong with one thing in it is told, too: "nothing found" alone would not be true
        if told(r) {
            problem = inner;
        }
    } else if read::is_archive(path) {
        let (date, size) = stamp(path);
        let kept = s.archives.lock().unwrap().get(path).filter(|k| (k.0, k.1) == (date, size)).map(|k| k.2.clone());
        let list = kept.or_else(|| {
            let mut v = Vec::new();
            let good = told(read::names(path, &mut |e| {
                alive();
                v.push(e);
                !stopped()
            }));
            let v = Arc::new(v);
            if good && !stopped() {
                let mut all = s.archives.lock().unwrap();
                if all.values().map(|k| k.2.len() + 1).sum::<usize>() > 50 * MOST_KEPT {
                    all.clear();
                }
                all.insert(path.to_string(), (date, size, v.clone()));
            }
            Some(v)
        });
        for e in list.iter().flat_map(|l| l.iter()) {
            if stopped() {
                break;
            }
            if wanted(e, false) {
                hit(Some(e), "");
            }
        }
    } else {
        let mut around = String::new();
        let mut yes = true;
        if !now.main.meta.is_empty() {
            let (date, size) = stamp(path);
            let kept = s.metas.lock().unwrap().get(path).filter(|k| (k.0, k.1) == (date, size)).map(|k| k.2.clone());
            let m = kept.or_else(|| match read::meta(path) {
                Ok(m) => {
                    let m = Arc::new(m);
                    let mut all = s.metas.lock().unwrap();
                    if all.len() > MOST_KEPT {
                        all.clear();
                    }
                    all.insert(path.to_string(), (date, size, m.clone()));
                    Some(m)
                }
                Err(w) => {
                    told(Err(w));
                    None
                }
            });
            yes = m.is_some_and(|m| now.main.meta.iter().all(|t| t.fits(&m)));
        }
        if yes && now.in_text {
            let mut t = TextSearch::new(&now.text);
            let mut sure = false;
            let r = read::text(path, &mut |piece| {
                alive();
                sure = t.feed(piece);
                !sure && !stopped()
            });
            let whole = told(r);
            yes = sure || whole && t.end();
            around = t.shown();
        }
        if yes && !stopped() {
            hit(None, &around);
        }
    }
    read::while_reading(None);
    head.push(problem as u8);
    say(DONE, &head);
}

// ---- the other end, in the app ----

enum In {
    Job(u32, Job),
    Cancel,
    /// Which process, what it said.
    From(u32, u8, Vec<u8>),
    Gone(u32),
}

/// The reader ends when this is dropped.
pub struct Link(Sender<In>);

impl Link {
    /// Takes the place of the job before.
    pub fn search(&self, id: u32, job: Job) {
        let _ = self.0.send(In::Job(id, job));
    }
    pub fn cancel(&self) {
        let _ = self.0.send(In::Cancel);
    }
}

struct Current {
    id: u32,
    job: Job,
    done: Vec<bool>,
    /// Begun, but not done.
    begun: BTreeSet<u32>,
    /// One of these took the process down. They are tried again one at a time.
    suspects: VecDeque<u32>,
    alone: Option<u32>,
    new: Progress,
    count: usize,
    hits: usize,
    heard: Instant,
    failures: u32,
}

const PATIENCE: Duration = Duration::from_secs(20);
const SIGN_OF_LIFE: Duration = Duration::from_secs(3);
const FILES_AT_ONCE: usize = 1000;

struct Manager {
    exe: PathBuf,
    back: Sender<In>,
    child: Option<sys::Child>,
    number: u32,
    now: Option<Current>,
}

pub fn start(exe: PathBuf, tell: impl Fn(Progress) + Send + 'static) -> Link {
    let (to, from) = channel();
    let back = to.clone();
    std::thread::spawn(move || {
        let mut m = Manager { exe, back, child: None, number: 0, now: None };
        let mut told = Instant::now();
        // `back` keeps the channel open, so the app says goodbye with a last `Cancel` and a closed link: see `Drop`
        loop {
            match from.recv_timeout(Duration::from_millis(100)) {
                Ok(In::Job(u32::MAX, _)) => return,
                Ok(i) => m.take(i),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            m.check_time();
            if let Some(n) = &mut m.now {
                if n.new.over || told.elapsed() > Duration::from_millis(100) {
                    told = Instant::now();
                    let fresh = Progress {
                        job: n.id,
                        done: n.count,
                        total: n.job.files.len(),
                        problems: n.new.problems,
                        ..Default::default()
                    };
                    let p = std::mem::replace(&mut n.new, fresh);
                    let over = p.over;
                    tell(Progress { done: n.count, ..p });
                    if over {
                        m.now = None;
                    }
                }
            }
        }
    });
    Link(to)
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.0.send(In::Job(u32::MAX, Job::default()));
    }
}

impl Manager {
    fn take(&mut self, i: In) {
        match i {
            In::Job(id, job) => {
                let n = job.files.len();
                let new = Progress { job: id, total: n, over: n == 0, ..Default::default() };
                self.now = Some(Current {
                    id,
                    done: vec![false; n],
                    begun: BTreeSet::new(),
                    suspects: VecDeque::new(),
                    alone: None,
                    new,
                    count: 0,
                    hits: 0,
                    heard: Instant::now(),
                    failures: 0,
                    job,
                });
                if n > 0 {
                    self.send_all();
                }
            }
            // the process goes too: the file it has open could be a slow one
            In::Cancel => {
                self.child = None;
                self.now = None;
            }
            In::From(p, kind, body) if p == self.number => self.hear(kind, &body),
            In::Gone(p) if p == self.number && self.child.is_some() => self.restart(),
            _ => {}
        }
    }

    fn ready(&mut self) -> io::Result<()> {
        if self.child.is_some() {
            return Ok(());
        }
        let mut child = sys::start_reader(&self.exe)?;
        self.number += 1;
        let (number, back) = (self.number, self.back.clone());
        let mut out = child.output.take().unwrap();
        std::thread::spawn(move || {
            while let Ok((kind, body)) = receive(&mut out) {
                if back.send(In::From(number, kind, body)).is_err() {
                    return;
                }
            }
            let _ = back.send(In::Gone(number));
        });
        self.child = Some(child);
        Ok(())
    }

    fn send(&mut self, files: &[u32]) -> io::Result<()> {
        self.ready()?;
        let (Some(n), Some(c)) = (&mut self.now, &mut self.child) else { return Ok(()) };
        n.heard = Instant::now();
        let mut b = Vec::new();
        put(&mut b, n.id);
        b.push(match n.job.prints {
            None => LOOK_INSIDE,
            Some(Depth::Start) => PRINT_START,
            Some(Depth::Whole) => PRINT_WHOLE,
        });
        put_text(&mut b, &n.job.main);
        put_text(&mut b, &n.job.text);
        c.input.write_all(&frame(JOB, &b))?;
        for part in files.chunks(FILES_AT_ONCE) {
            b.clear();
            put(&mut b, n.id);
            for &f in part {
                put(&mut b, f);
                put_text(&mut b, &n.job.files[f as usize]);
            }
            c.input.write_all(&frame(FILES, &b))?;
        }
        Ok(())
    }

    /// All that is left, without the suspects.
    fn send_all(&mut self) {
        let Some(n) = &self.now else { return };
        let left: Vec<u32> =
            (0..n.done.len() as u32).filter(|f| !n.done[*f as usize] && !n.suspects.contains(f)).collect();
        if left.is_empty() {
            return self.next_suspect();
        }
        if self.send(&left).is_err() {
            self.restart();
        }
    }

    fn next_suspect(&mut self) {
        let Some(n) = &mut self.now else { return };
        n.alone = n.suspects.pop_front();
        if let Some(f) = n.alone {
            if self.send(&[f]).is_err() {
                self.restart();
            }
        }
    }

    fn finish(n: &mut Current, file: u32, problem: u8) {
        if let Some(d) = n.done.get_mut(file as usize).filter(|d| !**d) {
            *d = true;
            n.count += 1;
            if let Some(p) = n.new.problems.get_mut(problem as usize).filter(|_| problem != 0) {
                *p += 1;
            }
        }
        n.begun.remove(&file);
        n.new.over |= n.count == n.done.len();
    }

    fn hear(&mut self, kind: u8, body: &[u8]) {
        let Some(n) = &mut self.now else { return };
        let mut c = Cut(body);
        let (Some(id), Some(file)) = (c.number(), c.number()) else { return };
        if id != n.id || file as usize >= n.done.len() {
            return;
        }
        n.heard = Instant::now();
        match kind {
            START => {
                n.begun.insert(file);
            }
            HIT => {
                let Some(around) = c.text() else { return };
                let entry = (|| {
                    let size = u64::from_le_bytes(c.bytes(8)?.try_into().ok()?);
                    let mtime = c.number()?;
                    let dir = c.bytes(1)?[0] != 0;
                    Some(Entry { name: c.text()?, size, mtime, dir })
                })();
                n.new.hits.push(Hit { file, entry, around, print: None });
                n.hits += 1;
                if n.hits >= MOST_HITS {
                    n.new.over = true;
                    n.new.full = true;
                    self.child = None;
                }
            }
            PRINT => {
                let print = (|| {
                    let size = u64::from_le_bytes(c.bytes(8)?.try_into().ok()?);
                    let drive = c.number()?;
                    let number = u64::from_le_bytes(c.bytes(8)?.try_into().ok()?);
                    Some(read::Print { size, file: (drive, number), digest: c.bytes(32)?.try_into().ok()? })
                })();
                // each file once, so there is no limit like the one for hits
                n.new.hits.push(Hit { file, entry: None, around: String::new(), print });
            }
            DONE => {
                n.failures = 0;
                let problem = c.bytes(1).map_or(0, |b| b[0]);
                Self::finish(n, file, problem);
                if !n.new.over && (n.alone.is_some() || n.count + n.suspects.len() == n.done.len()) {
                    self.next_suspect();
                }
            }
            _ => {}
        }
    }

    /// The process is gone, or has to go.
    fn restart(&mut self) {
        self.child = None;
        let Some(n) = &mut self.now else { return };
        n.failures += 1;
        if let Some(f) = n.alone.take() {
            Self::finish(n, f, Problem::Broken as u8);
        }
        let begun = std::mem::take(&mut n.begun);
        n.suspects.extend(begun.into_iter().filter(|f| !n.done[*f as usize]));
        if n.failures > 5 {
            // it isn't the files: it doesn't start at all
            for f in 0..n.done.len() as u32 {
                Self::finish(n, f, Problem::NotOpened as u8);
            }
        }
        if !n.new.over {
            self.send_all();
        }
    }

    fn check_time(&mut self) {
        if self.child.is_some() && self.now.as_ref().is_some_and(|n| !n.new.over && n.heard.elapsed() > PATIENCE) {
            self.restart();
        }
    }
}
