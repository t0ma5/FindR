//! The app's end of the pipe: one thread for each drive that reads it, builds the index and passes changes on.

use crate::index::Index;
use crate::ntfs::Merger;
use crate::places::{self, Listing};
use crate::service;
use crate::sys::Pipe;
use crate::wire::{self, State};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub enum Event {
    /// A place was read as a whole. A file list can hold several drives.
    Put(String, Vec<Index>),
    Changes(String, Vec<State>),
    /// What some folders hold now.
    Folders(String, Vec<Listing>),
    /// The place isn't there at the moment.
    Gone(String),
    /// The service isn't there.
    NoService,
    /// This place can't be read, and why.
    Failed(String, String),
}

/// Reads a drive and then waits for changes until the service goes away. `tell` returns false to stop.
pub fn follow(drive: &str, exclude: &[String], tell: &mut dyn FnMut(Event) -> bool) -> io::Result<()> {
    let pipe = Pipe::connect()?;
    // Any program can make a pipe of this name while the service is not there, and it could tell of files that
    // don't exist. So the other end must be the process that Windows runs as the service.
    if service::process_id().ok().filter(|&p| p != 0) != Some(pipe.server_process()?) {
        return Err(io::Error::other("the other end of the pipe is not the FindR service"));
    }
    let mut hello = wire::HELLO.to_vec();
    hello.push(drive.as_bytes()[0]);
    pipe.write_all(&hello)?;

    let mut records = 0;
    // a drive has at most so many names, and a piece of it is smaller than the records it was read from
    const MOST_RECORDS: usize = 1 << 28;
    let mut room = 1 << 20;
    let mut whole = Merger::new(0);
    // changes that came while the drive was still being read
    let mut early = Vec::new();
    let mut reading = true;
    let mut body = Vec::new();
    loop {
        let kind = wire::receive(&pipe, &mut body)?;
        match kind {
            wire::HEAD if body.len() == 4 && reading && records == 0 => {
                records = u32::from_le_bytes(body[..4].try_into().unwrap()) as usize;
                if records > MOST_RECORDS {
                    return Err(wire::broken());
                }
                room += records * 4096;
                whole = Merger::new(records);
            }
            wire::PIECE if reading && body.len() <= room => {
                room -= body.len();
                whole.add(&wire::get_piece(&body).ok_or_else(wire::broken)?);
            }
            wire::CHANGES => {
                let states = wire::get_states(&body).ok_or_else(wire::broken)?;
                if reading {
                    early.extend(states);
                // also an empty one, which the service sends on a quiet drive: so a stop is seen soon
                } else if !tell(Event::Changes(drive.to_string(), states)) {
                    return Ok(());
                }
            }
            wire::READY => {
                let raw = std::mem::replace(&mut whole, Merger::new(0)).finish();
                let mut x = Index::build(raw, drive, exclude);
                let mut touched = Vec::new();
                std::mem::take(&mut early).iter().for_each(|s| x.apply(s, &mut touched));
                x.refresh();
                reading = false;
                body = Vec::new();
                if !tell(Event::Put(drive.to_string(), vec![x])) {
                    return Ok(());
                }
            }
            wire::AGAIN => return Ok(()),
            wire::FAILED => return Err(io::Error::other(String::from_utf8_lossy(&body).into_owned())),
            _ => return Err(wire::broken()),
        }
        // the buffer grew for the big pieces; changes are small
        if !reading && body.capacity() > 1 << 20 {
            body = Vec::new();
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Place {
    /// A built-in drive, read by the service.
    Drive(String),
    Folder(String),
    List(String),
}

impl Place {
    pub fn source(&self) -> &str {
        match self {
            Place::Drive(s) | Place::Folder(s) | Place::List(s) => s,
        }
    }
}

/// Set it to true and the thread ends, and what it still has to say is not wanted.
pub type Stop = Arc<AtomicBool>;

/// Keeps a place up to date until it is stopped.
pub fn watch(place: Place, exclude: Vec<String>, daily: bool, tell: impl Fn(Event) + Send + 'static) -> Stop {
    let stop = Stop::default();
    let s = stop.clone();
    std::thread::spawn(move || {
        let stopped = || s.load(Ordering::Relaxed);
        let tell = |e| {
            if !stopped() {
                tell(e);
            }
        };
        match place {
            Place::Folder(f) => places::follow_folder(&f, &exclude, daily, &stopped, &tell),
            Place::List(f) => places::follow_list(&f, &stopped, &tell),
            Place::Drive(drive) => {
                // how often in a row the drive could not be read
                let mut failures = 0usize;
                while !stopped() {
                    let mut read = false;
                    let result = follow(&drive, &exclude, &mut |e: Event| {
                        read |= matches!(e, Event::Put(..));
                        if !matches!(&e, Event::Changes(_, s) if s.is_empty()) {
                            tell(e);
                        }
                        !stopped()
                    });
                    failures = if read { 0 } else { failures + 1 };
                    if let Err(e) = result {
                        const NOT_THERE: i32 = 2;
                        const CLOSED: [i32; 2] = [109, 232];
                        match e.raw_os_error() {
                            Some(NOT_THERE) => {
                                // asking again costs nothing, and the service may be installed any moment
                                failures = 0;
                                tell(Event::NoService)
                            }
                            Some(c) if CLOSED.contains(&c) => {} // the service restarts, for example after an update
                            _ => tell(Event::Failed(drive.clone(), e.to_string())),
                        }
                    }
                    // Each try reads the whole drive. Once more soon is right, for example when the journal was
                    // overwritten, but an error that stays must not keep the disk busy.
                    let seconds = [2, 2, 10, 30, 60][failures.min(4)];
                    let end = std::time::Instant::now() + Duration::from_secs(seconds);
                    while std::time::Instant::now() < end && !stopped() {
                        std::thread::sleep(Duration::from_millis(500));
                    }
                }
            }
        }
    });
    stop
}
