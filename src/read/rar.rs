//! Names in RAR files, formats 4 and 5. They stand in front of each packed file, so nothing is unpacked.

use super::zip::{n16, n32, n64};
use super::{win, Entry, Source, Why, Window};

pub fn names(src: Source, tell: &mut dyn FnMut(Entry) -> bool) -> Result<(), Why> {
    // a file between two headers is mostly longer than this, so reading more would be for nothing
    let mut w = Window::new(src, 4 << 10);
    let Some(h) = w.get(0, 8)? else { return Err(Why::Broken) };
    if h == b"Rar!\x1A\x07\x01\x00" {
        new(&mut w, tell)
    } else if h.starts_with(b"Rar!\x1A\x07\x00") {
        old(&mut w, tell)
    } else {
        Err(Why::Broken)
    }
}

fn entry(name: String, size: u64, mtime: u32, dir: bool) -> Entry {
    Entry { name: name.replace('/', "\\").trim_matches('\\').to_string(), size, mtime, dir }
}

/// Takes numbers off the front. They have 7 bits in each byte, and the eighth says that there is more.
struct Numbers<'a>(&'a [u8]);

impl<'a> Numbers<'a> {
    fn next(&mut self) -> Option<u64> {
        let mut v = 0;
        for i in 0..10 {
            let (&b, rest) = self.0.split_first()?;
            self.0 = rest;
            v |= ((b & 0x7F) as u64) << (7 * i);
            if b < 0x80 {
                return Some(v);
            }
        }
        None
    }

    fn bytes(&mut self, n: u64) -> Option<&'a [u8]> {
        let n = usize::try_from(n).ok().filter(|&n| n <= self.0.len())?;
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
}

/// Format 5, since 2013.
fn new(w: &mut Window, tell: &mut dyn FnMut(Entry) -> bool) -> Result<(), Why> {
    const FILE: u64 = 2;
    const LOCKED: u64 = 4;
    const END: u64 = 5;
    let mut at = 8u64;
    loop {
        // checksum, then the length of the header in up to three bytes
        let (size, used) = match w.get(at, 7)? {
            Some(h) => {
                let mut n = Numbers(&h[4..]);
                (n.next().ok_or(Why::Broken)?, 3 - n.0.len() as u64)
            }
            // a part is missing at the end
            None => return if at > 8 && w.get(at, 1)?.is_none() { Ok(()) } else { Err(Why::Broken) },
        };
        let from = at + 4 + used;
        let Some(h) = w.get(from, size as usize)? else { return Err(Why::Broken) };
        let (kind, data, e) = header(h).ok_or(Why::Broken)?;
        match kind {
            LOCKED => return Err(Why::Password),
            END => return Ok(()),
            FILE => {
                if !tell(e.ok_or(Why::Broken)?) {
                    return Ok(());
                }
            }
            _ => {}
        }
        at = (from + size).checked_add(data).ok_or(Why::Broken)?;
    }
}

/// Kind, length of the data behind it, and the file it is for.
fn header(h: &[u8]) -> Option<(u64, u64, Option<Entry>)> {
    let mut n = Numbers(h);
    let (kind, flags) = (n.next()?, n.next()?);
    let extra = if flags & 1 != 0 { n.next()? } else { 0 };
    let data = if flags & 2 != 0 { n.next()? } else { 0 };
    Some((kind, data, if kind == 2 { file(n, extra) } else { None }))
}

fn file(mut n: Numbers, extra: u64) -> Option<Entry> {
    let flags = n.next()?;
    let size = n.next()?;
    n.next()?;
    let mut mtime = if flags & 2 != 0 { n32(n.bytes(4)?, 0) } else { 0 };
    if flags & 4 != 0 {
        n.bytes(4)?;
    }
    n.next()?;
    n.next()?;
    let len = n.next()?;
    let name = String::from_utf8_lossy(n.bytes(len)?).into_owned();
    // the last `extra` bytes are records; the one for times is number 3
    let mut x = Numbers(&n.0[n.0.len().saturating_sub(usize::try_from(extra).ok()?)..]);
    while let Some(b) = x.next().and_then(|len| x.bytes(len)) {
        let mut r = Numbers(b);
        if let (Some(3), Some(f)) = (r.next(), r.next()) {
            if f & 2 != 0 {
                mtime = if f & 1 != 0 { n32(r.0, 0) } else { win::unix(n64(r.0, 0)) };
            }
        }
    }
    let unknown = flags & 8 != 0;
    Some(entry(name, if unknown { 0 } else { size }, mtime, flags & 1 != 0))
}

/// Format 4 and before.
fn old(w: &mut Window, tell: &mut dyn FnMut(Entry) -> bool) -> Result<(), Why> {
    const MAIN: u8 = 0x73;
    const FILE: u8 = 0x74;
    const SERVICE: u8 = 0x7A;
    const END: u8 = 0x7B;
    let mut at = 7u64;
    loop {
        let Some(h) = w.get(at, 7)? else {
            return if at > 7 && w.get(at, 1)?.is_none() { Ok(()) } else { Err(Why::Broken) };
        };
        let (kind, flags, size) = (h[2], n16(h, 3), n16(h, 5) as usize);
        if size < 7 {
            return Err(Why::Broken);
        }
        let Some(h) = w.get(at, size)? else { return Err(Why::Broken) };
        let mut data = if flags & 0x8000 != 0 || kind == FILE || kind == SERVICE { n32(h, 7) as u64 } else { 0 };
        match kind {
            MAIN if flags & 0x80 != 0 => return Err(Why::Password),
            END => return Ok(()),
            FILE => {
                if size < 32 {
                    return Err(Why::Broken);
                }
                let big = flags & 0x100 != 0;
                let mut size = n32(h, 11) as u64;
                if big {
                    data |= (n32(h, 32) as u64) << 32;
                    size |= (n32(h, 36) as u64) << 32;
                }
                let from = if big { 40 } else { 32 };
                let raw = h.get(from..from + n16(h, 26) as usize).ok_or(Why::Broken)?;
                let name = old_name(raw, flags & 0x200 != 0);
                let dir = flags & 0xE0 == 0xE0;
                if !tell(entry(name, size, win::dos_time(n32(h, 20)), dir)) {
                    return Ok(());
                }
            }
            _ => {}
        }
        at = (at + size as u64).checked_add(data).ok_or(Why::Broken)?;
    }
}

/// The name in the letters of the old system, then a zero, then how to make the real one of it.
fn old_name(raw: &[u8], both: bool) -> String {
    let Some(zero) = raw.iter().position(|&b| b == 0).filter(|_| both) else {
        // without the second form it is plain ASCII, UTF-8 or unknown
        return String::from_utf8_lossy(raw).into_owned();
    };
    let (short, code) = (&raw[..zero], &raw[zero + 1..]);
    let mut c = code.iter().copied();
    let high = (c.next().unwrap_or(0) as u16) << 8;
    let mut units: Vec<u16> = Vec::new();
    let (mut flags, mut left) = (0u8, 0);
    while let Some(b) = {
        if left == 0 {
            flags = c.next().unwrap_or(0);
            left = 4;
        }
        c.next()
    } {
        match flags >> 6 {
            0 => units.push(b as u16),
            1 => units.push(b as u16 | high),
            2 => units.push(b as u16 | (c.next().unwrap_or(0) as u16) << 8),
            _ => {
                // a run that is the same as in the short name, or moved by a fixed number
                let add = if b & 0x80 != 0 { c.next() } else { None };
                for _ in 0..(b & 0x7F) + 2 {
                    let o = short.get(units.len()).copied().unwrap_or(b'_');
                    units.push(add.map_or(o as u16, |a| o.wrapping_add(a) as u16 | high));
                }
            }
        }
        flags <<= 2;
        left -= 1;
    }
    String::from_utf16_lossy(&units)
}
