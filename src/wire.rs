//! What goes through the pipe: names, sizes and dates, never the contents of a file.
//!
//! The app sends one letter, the drive. The service answers with frames: length (u32), kind (u8), body.

use crate::ntfs::{Meta, Piece, RawName};
use crate::sys::Pipe;
use std::io;

pub const HELLO: [u8; 7] = *b"FindR1:";

pub const HEAD: u8 = 1; // number of records
pub const PIECE: u8 = 2; // a part of the file table
pub const READY: u8 = 3; // that was all of it
pub const CHANGES: u8 = 4; // how some files look now
pub const AGAIN: u8 = 5; // changes were missed, connect again
pub const FAILED: u8 = 6; // text

/// Pieces of the table are a few megabytes, changes come 2000 files at a time.
const LARGEST: usize = 64 << 20;

/// How one file looks now. No names: it is gone.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct State {
    pub rec: u32,
    pub dir: bool,
    /// See `ntfs::CLOSED`.
    pub closed: bool,
    pub size: u64,
    pub mtime: u32,
    /// Parent record and name.
    pub names: Vec<(u32, Vec<u8>)>,
}

pub fn send(pipe: &Pipe, kind: u8, body: &[u8]) -> io::Result<()> {
    let mut b = Vec::with_capacity(body.len() + 5);
    b.extend_from_slice(&(body.len() as u32).to_le_bytes());
    b.push(kind);
    b.extend_from_slice(body);
    pipe.write_all(&b)
}

pub fn receive(pipe: &Pipe, body: &mut Vec<u8>) -> io::Result<u8> {
    let mut head = [0u8; 5];
    pipe.read_exact(&mut head)?;
    let len = u32::from_le_bytes(head[..4].try_into().unwrap()) as usize;
    if len > LARGEST {
        return Err(broken());
    }
    body.clear();
    body.resize(len, 0);
    pipe.read_exact(body)?;
    Ok(head[4])
}

pub fn broken() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "the service sent something unreadable")
}

pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    pub fn u8(&mut self) -> Option<u8> {
        Some(self.bytes(1)?[0])
    }
    pub fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.bytes(2)?.try_into().ok()?))
    }
    pub fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.bytes(4)?.try_into().ok()?))
    }
    pub fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.bytes(8)?.try_into().ok()?))
    }
}

pub fn put_piece(p: &Piece) -> Vec<u8> {
    let mut b = Vec::with_capacity(p.metas.len() * 17 + p.names.len() * 10 + p.text.len() + 64);
    for n in [p.metas.len(), p.far_sizes.len(), p.names.len(), p.text.len()] {
        b.extend_from_slice(&(n as u32).to_le_bytes());
    }
    for m in &p.metas {
        b.extend_from_slice(&m.rec.to_le_bytes());
        b.extend_from_slice(&m.mtime.to_le_bytes());
        b.extend_from_slice(&m.size.to_le_bytes());
        b.push(m.flags);
    }
    for (r, s) in &p.far_sizes {
        b.extend_from_slice(&r.to_le_bytes());
        b.extend_from_slice(&s.to_le_bytes());
    }
    for n in &p.names {
        b.extend_from_slice(&n.rec.to_le_bytes());
        b.extend_from_slice(&n.parent.to_le_bytes());
        b.extend_from_slice(&n.len.to_le_bytes());
    }
    b.extend_from_slice(&p.text);
    b
}

pub fn get_piece(b: &[u8]) -> Option<Piece> {
    let mut r = Reader(b);
    let (metas, sizes, names, text) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
    let mut p = Piece::default();
    for _ in 0..metas {
        p.metas.push(Meta { rec: r.u32()?, mtime: r.u32()?, size: r.u64()?, flags: r.u8()? });
    }
    for _ in 0..sizes {
        p.far_sizes.push((r.u32()?, r.u64()?));
    }
    let mut off = 0u32;
    for _ in 0..names {
        let n = RawName { rec: r.u32()?, parent: r.u32()?, len: r.u16()?, off };
        off = off.checked_add(n.len as u32)?;
        p.names.push(n);
    }
    p.text = r.bytes(text as usize)?.to_vec();
    (off == text && r.0.is_empty()).then_some(p)
}

pub fn put_state(s: &State, b: &mut Vec<u8>) {
    b.extend_from_slice(&s.rec.to_le_bytes());
    b.push(s.dir as u8 | (s.closed as u8) << 1);
    b.extend_from_slice(&s.size.to_le_bytes());
    b.extend_from_slice(&s.mtime.to_le_bytes());
    b.extend_from_slice(&(s.names.len() as u16).to_le_bytes());
    for (parent, name) in &s.names {
        b.extend_from_slice(&parent.to_le_bytes());
        b.extend_from_slice(&(name.len() as u16).to_le_bytes());
        b.extend_from_slice(name);
    }
}

pub fn get_states(b: &[u8]) -> Option<Vec<State>> {
    let mut r = Reader(b);
    let mut out = Vec::new();
    while !r.0.is_empty() {
        let (rec, flags) = (r.u32()?, r.u8()?);
        let (dir, closed) = (flags & 1 != 0, flags & 2 != 0);
        let mut s = State { rec, dir, closed, size: r.u64()?, mtime: r.u32()?, names: Vec::new() };
        for _ in 0..r.u16()? {
            let parent = r.u32()?;
            let len = r.u16()? as usize;
            s.names.push((parent, r.bytes(len)?.to_vec()));
        }
        out.push(s);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_come_back_as_they_were() {
        let states = vec![
            State { rec: 9, ..Default::default() },
            State { rec: 10, closed: true, ..Default::default() },
            State { rec: 77, dir: true, closed: true, size: 1 << 40, mtime: 5, names: vec![(5, "ä".into()), (6, b"b".to_vec())] },
        ];
        let mut b = Vec::new();
        states.iter().for_each(|s| put_state(s, &mut b));
        assert_eq!(get_states(&b).unwrap(), states);
        assert!(get_states(&b[..b.len() - 1]).is_none());

        let p = Piece {
            metas: vec![Meta { rec: 30, mtime: 4, size: 99, flags: 2 }],
            far_sizes: vec![(31, 7)],
            names: vec![RawName { rec: 30, parent: 5, off: 0, len: 2 }, RawName { rec: 30, parent: 6, off: 2, len: 1 }],
            text: b"abc".to_vec(),
            torn: Vec::new(),
        };
        let b = put_piece(&p);
        let q = get_piece(&b).unwrap();
        assert_eq!((q.metas[0].size, q.far_sizes[0].1, q.names[1].off, &q.text[..]), (99, 7, 2, &b"abc"[..]));
        assert!(get_piece(&b[..b.len() - 1]).is_none());
    }
}
