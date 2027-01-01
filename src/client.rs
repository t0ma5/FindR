//! The app's end of the pipe: one thread for each drive that reads it, builds the index and passes changes on.

use crate::index::Index;
use crate::ntfs::merge;
use crate::sys::Pipe;
use crate::wire::{self, State};
use std::io;
use std::time::Duration;

pub enum Event {
    /// The whole drive was read.
    Drive(Box<Index>),
    Changes(String, Vec<State>),
    /// The service isn't there.
    NoService,
    /// This drive can't be read, and why.
    Failed(String, String),
}

/// Reads a drive and then waits for changes until the service goes away. `tell` returns false to stop.
pub fn follow(drive: &str, exclude: &[String], tell: &mut dyn FnMut(Event) -> bool) -> io::Result<()> {
    let pipe = Pipe::connect()?;
    let mut hello = wire::HELLO.to_vec();
    hello.push(drive.as_bytes()[0]);
    pipe.write_all(&hello)?;

    let mut records = 0;
    let mut pieces = Vec::new();
    // changes that came while the drive was still being read
    let mut early = Vec::new();
    let mut reading = true;
    let mut body = Vec::new();
    loop {
        let kind = wire::receive(&pipe, &mut body)?;
        match kind {
            wire::HEAD if body.len() == 4 => records = u32::from_le_bytes(body[..4].try_into().unwrap()) as usize,
            wire::PIECE => pieces.push(wire::get_piece(&body).ok_or_else(wire::broken)?),
            wire::CHANGES => {
                let states = wire::get_states(&body).ok_or_else(wire::broken)?;
                if reading {
                    early.extend(states);
                } else if !states.is_empty() && !tell(Event::Changes(drive.to_string(), states)) {
                    return Ok(());
                }
            }
            wire::READY => {
                let raw = merge(records, std::mem::take(&mut pieces).into_iter());
                let mut x = Index::build(raw, drive, exclude);
                let mut touched = Vec::new();
                std::mem::take(&mut early).iter().for_each(|s| x.apply(s, &mut touched));
                x.refresh();
                reading = false;
                body = Vec::new();
                if !tell(Event::Drive(Box::new(x))) {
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

/// Keeps a drive up to date for as long as the app runs.
pub fn watch(drive: String, exclude: Vec<String>, tell: impl Fn(Event) + Send + 'static) {
    std::thread::spawn(move || loop {
        let result = follow(&drive, &exclude, &mut |e| {
            tell(e);
            true
        });
        if let Err(e) = result {
            const NOT_THERE: i32 = 2;
            const CLOSED: [i32; 2] = [109, 232];
            match e.raw_os_error() {
                Some(NOT_THERE) => tell(Event::NoService),
                Some(c) if CLOSED.contains(&c) => {} // the service restarts, for example after an update
                _ => tell(Event::Failed(drive.clone(), e.to_string())),
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    });
}
