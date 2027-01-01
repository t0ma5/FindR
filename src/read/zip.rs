//! ZIP files: the list at the end, and unpacking.

use super::{inflate, win, Entry, Source, Why, Window};

const CP437: &str = "\
    ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴\
    ┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{A0}";

pub struct Item {
    pub entry: Entry,
    method: u16,
    locked: bool,
    packed: u64,
    offset: u64,
}

pub struct Zip<'a> {
    src: Source<'a>,
    /// What was put in front of the archive, for example an unpacking program.
    front: u64,
    list: u64,
    end: u64,
}

pub fn n16(b: &[u8], at: usize) -> u16 {
    b.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}

pub fn n32(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()))
}

pub fn n64(b: &[u8], at: usize) -> u64 {
    b.get(at..at + 8).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap()))
}

fn crc(b: &[u8]) -> u32 {
    !b.iter().fold(!0u32, |c, &b| (0..8).fold(c ^ b as u32, |c, _| c >> 1 ^ (0xEDB8_8320 & (c & 1).wrapping_neg())))
}

impl<'a> Zip<'a> {
    pub fn open(src: Source<'a>) -> Result<Zip<'a>, Why> {
        let len = src.len()?;
        // the end record, and behind it a comment of up to 64 KB
        let from = len.saturating_sub(22 + 0xFFFF);
        let tail = src.part(from, (len - from) as usize)?;
        let note = |i: usize| n16(&tail, i + 20) as usize;
        let fits = |&i: &usize| tail[i..].starts_with(b"PK\x05\x06") && i + 22 + note(i) <= tail.len();
        let i = (0..tail.len().saturating_sub(21)).rev().find(fits).ok_or(Why::Broken)?;
        let mut end = from + i as u64;
        let (mut size, mut list) = (n32(&tail, i + 12) as u64, n32(&tail, i + 16) as u64);
        if i >= 20 && tail[i - 20..].starts_with(b"PK\x06\x07") {
            // ZIP64: the place written there is wrong when something was put in front, then it is right before
            for at in [n64(&tail, i - 12), (end - 20).saturating_sub(56)] {
                match src.part(at, 56) {
                    Ok(b) if b.starts_with(b"PK\x06\x06") => {
                        (size, list, end) = (n64(&b, 40), n64(&b, 48), at);
                        break;
                    }
                    _ => {}
                }
            }
        }
        let real = end.checked_sub(size).ok_or(Why::Broken)?;
        // a wrong size, but the place is right
        let trusted = |at: u64| src.part(at, 4).is_ok_and(|b| b == b"PK\x01\x02");
        if size > 0 && !trusted(real) && trusted(list) {
            return Ok(Zip { src, front: 0, list, end });
        }
        Ok(Zip { src, front: real.saturating_sub(list), list: real, end })
    }

    /// Everything on the list, until `tell` gives false.
    pub fn each(&self, tell: &mut dyn FnMut(Item) -> bool) -> Result<(), Why> {
        let mut w = Window::new(self.src, 256 << 10);
        let mut at = self.list;
        while at < self.end {
            let Some(h) = w.get(at, 46)? else { return Err(Why::Broken) };
            if !h.starts_with(b"PK\x01\x02") {
                // a signature may stand behind the list
                return if h.starts_with(b"PK\x05\x05") { Ok(()) } else { Err(Why::Broken) };
            }
            let (name, extra, note) = (n16(h, 28) as usize, n16(h, 30) as usize, n16(h, 32) as usize);
            let Some(b) = w.get(at, 46 + name + extra)? else { return Err(Why::Broken) };
            let item = item(&b[..46], &b[46..46 + name], &b[46 + name..]);
            if !tell(item) {
                return Ok(());
            }
            at += (46 + name + extra + note) as u64;
        }
        Ok(())
    }

    /// Unpacks one file, if it is not longer than `most`.
    pub fn unpack(&self, i: &Item, most: usize) -> Result<Vec<u8>, Why> {
        if i.locked {
            return Err(Why::Password);
        }
        if i.method != 0 && i.method != 8 {
            return Err(Why::Unsupported);
        }
        // packing makes nothing bigger, apart from a few bytes
        let room = (most as u64).saturating_add(most as u64 / 1000 + 1000);
        // what is stored as it is comes out as long as it lies there, whatever the list says
        if i.entry.size > most as u64 || i.packed > if i.method == 0 { most as u64 } else { room } {
            return Err(Why::TooLarge);
        }
        let at = self.front.checked_add(i.offset).ok_or(Why::Broken)?;
        let h = self.src.part(at, 30)?;
        if !h.starts_with(b"PK\x03\x04") {
            return Err(Why::Broken);
        }
        let data = self.src.part(at + 30 + n16(&h, 26) as u64 + n16(&h, 28) as u64, i.packed as usize)?;
        if i.method == 0 {
            return Ok(data);
        }
        let mut out = Vec::with_capacity((i.entry.size as usize).min(data.len() * 8));
        inflate::inflate(&data, &mut out, most)?;
        Ok(out)
    }
}

fn item(h: &[u8], raw: &[u8], extra: &[u8]) -> Item {
    let (mut packed, mut size, mut offset) = (n32(h, 20) as u64, n32(h, 24) as u64, n32(h, 42) as u64);
    let flags = n16(h, 8);
    let mut name = match std::str::from_utf8(raw) {
        // some programs write UTF-8 and don't say so
        Ok(s) => s.to_string(),
        Err(_) if flags & 0x800 != 0 => String::from_utf8_lossy(raw).into_owned(),
        Err(_) => raw.iter().map(|&b| if b < 0x80 { b as char } else { upper(b) }).collect(),
    };
    let mut mtime = None;
    let mut x = extra;
    while x.len() >= 4 {
        let Some(b) = x.get(4..4 + n16(x, 2) as usize) else { break };
        match n16(x, 0) {
            // ZIP64: only those fields that did not fit
            1 => {
                let mut at = 0;
                for v in [&mut size, &mut packed, &mut offset] {
                    if *v == u32::MAX as u64 && at + 8 <= b.len() {
                        *v = n64(b, at);
                        at += 8;
                    }
                }
            }
            0x5455 if b.len() >= 5 && b[0] & 1 != 0 => mtime = Some(n32(b, 1)),
            0x000A if b.len() >= 32 && n16(b, 4) == 1 => mtime = Some(win::unix(n64(b, 8))),
            0x7075 if b.len() > 5 && n32(b, 1) == crc(raw) => {
                if let Ok(s) = std::str::from_utf8(&b[5..]) {
                    name = s.to_string();
                }
            }
            _ => {}
        }
        x = &x[4 + b.len()..];
    }
    let dir = name.ends_with(['/', '\\']);
    let name = name.replace('/', "\\").trim_matches('\\').to_string();
    let mtime = mtime.unwrap_or_else(|| win::dos_time(n32(h, 12)));
    Item { entry: Entry { name, size, mtime, dir }, method: n16(h, 10), locked: flags & 1 != 0, packed, offset }
}

fn upper(b: u8) -> char {
    CP437.chars().nth(b as usize - 0x80).unwrap_or('_')
}
