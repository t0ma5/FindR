//! Reads the NTFS file table ($MFT) straight from the volume, in pieces, on several threads.

use crate::sys::{AlignedBuf, Volume};
use crate::wire::State;
use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

pub const DIR: u8 = 1;
pub const LIVE: u8 = 2;
/// Not empty, although nothing is known to be in it: a link to somewhere else, or a folder that can't be read.
pub const CLOSED: u8 = 4;
pub const ROOT: u32 = 5;
pub const NONE: u32 = u32::MAX;

const PIECE: u64 = 4 << 20;

/// NTFS lets the list of the records of one file grow to 256 KB. A damaged or made-up drive can claim any size, and
/// the service must not ask for that much memory.
const LIST_MOST: u64 = 1 << 20;
const READERS: usize = 4;

/// One name of one file. A file with several names (hard links) has several of these.
#[derive(Clone, Copy, Debug)]
pub struct RawName {
    pub rec: u32,
    pub parent: u32,
    pub off: u32,
    pub len: u16,
}

#[derive(Clone, Copy)]
pub struct Meta {
    pub rec: u32,
    pub mtime: u32,
    pub size: u64,
    pub flags: u8,
}

/// What one piece of the table holds.
#[derive(Default)]
pub struct Piece {
    pub metas: Vec<Meta>,
    /// Sizes found in extension records: they belong to another record.
    pub far_sizes: Vec<(u32, u64)>,
    pub names: Vec<RawName>,
    pub text: Vec<u8>,
    /// Records that were being written while we read them. They have to be asked for again.
    pub torn: Vec<u32>,
}

/// The whole table of one volume, by record number.
#[derive(Default)]
pub struct RawVolume {
    pub size: Vec<u64>,
    pub mtime: Vec<u32>,
    pub flags: Vec<u8>,
    pub names: Vec<RawName>,
    pub text: Vec<u8>,
}

fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
fn u64_at(b: &[u8], o: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(o..o + 8)?.try_into().ok()?))
}

/// Windows file time to seconds since 1970. Dates outside 1970 to 2106 are cut off.
pub fn unix_seconds(filetime: u64) -> u32 {
    (filetime / 10_000_000).saturating_sub(11_644_473_600).min(u32::MAX as u64) as u32
}

/// UTF-16 to UTF-8. Broken surrogates are kept as three bytes, so no name is lost.
pub fn push_utf8(units: impl Iterator<Item = u16>, out: &mut Vec<u8>) {
    for c in char::decode_utf16(units) {
        match c {
            Ok(c) => {
                let mut b = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
            }
            Err(e) => {
                let u = e.unpaired_surrogate();
                out.extend_from_slice(&[
                    0xE0 | (u >> 12) as u8,
                    0x80 | ((u >> 6) & 0x3F) as u8,
                    0x80 | (u & 0x3F) as u8,
                ]);
            }
        }
    }
}

/// NTFS puts a check number at the end of every sector and keeps the real bytes in the header.
/// False when a sector doesn't fit: the record was being written at that moment.
fn fix_sectors(rec: &mut [u8]) -> Option<bool> {
    let off = u16_at(rec, 4)? as usize;
    let count = u16_at(rec, 6)? as usize;
    let check = u16_at(rec, off)?;
    for i in 1..count {
        let end = i * 512 - 2;
        let real = u16_at(rec, off + i * 2)?;
        if u16_at(rec, end)? != check {
            return Some(false);
        }
        rec[end..end + 2].copy_from_slice(&real.to_le_bytes());
    }
    Some(true)
}

/// Calls `f(type, attribute bytes)` for each attribute.
fn attributes(rec: &[u8], mut f: impl FnMut(u32, &[u8]) -> Option<()>) -> Option<()> {
    let used = (u32_at(rec, 0x18)? as usize).min(rec.len());
    let mut o = u16_at(rec, 0x14)? as usize;
    while o + 16 <= used {
        let kind = u32_at(rec, o)?;
        if kind == 0xFFFF_FFFF {
            break;
        }
        let len = u32_at(rec, o + 4)? as usize;
        if len < 16 || o + len > used {
            return None;
        }
        f(kind, &rec[o..o + len]);
        o += len;
    }
    Some(())
}

fn resident(a: &[u8]) -> Option<&[u8]> {
    let len = u32_at(a, 0x10)? as usize;
    let off = u16_at(a, 0x14)? as usize;
    a.get(off..off + len)
}

/// `raw`: straight from the disk, where sector ends still hold check numbers.
fn parse_record(rec: &mut [u8], number: u32, raw: bool, out: &mut Piece) {
    if rec.get(..4) != Some(b"FILE") {
        return;
    }
    let flags = u16_at(rec, 0x16).unwrap_or(0);
    if flags & 1 == 0 {
        return;
    }
    let base = (u64_at(rec, 0x20).unwrap_or(0) & 0xFFFF_FFFF_FFFF) as u32;
    // asking again for an extension record alone gives nothing: it is read with the file it belongs to
    let owner = if base != 0 { base } else { number };
    if raw && fix_sectors(rec) != Some(true) {
        out.torn.push(owner);
        return;
    }
    let mut mtime = 0u32;
    let mut size = None;
    let mut closed = 0;
    let whole = attributes(rec, |kind, a| {
        let far = a[8] != 0;
        match kind {
            0x10 if !far => {
                let v = resident(a)?;
                mtime = unix_seconds(u64_at(v, 8)?);
                const REPARSE_POINT: u32 = 0x400;
                if u32_at(v, 0x20)? & REPARSE_POINT != 0 {
                    closed = CLOSED;
                }
            }
            0xC0 => closed = CLOSED,
            0x30 if !far => {
                let v = resident(a)?;
                // 2 = a short 8.3 name that comes on top of the real one
                if *v.get(0x41)? != 2 {
                    let units = *v.get(0x40)? as usize;
                    let bytes = v.get(0x42..0x42 + units * 2)?;
                    let off = out.text.len();
                    push_utf8(
                        bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)),
                        &mut out.text,
                    );
                    out.names.push(RawName {
                        rec: owner,
                        parent: (u64_at(v, 0)? & 0xFFFF_FFFF_FFFF) as u32,
                        off: off as u32,
                        len: (out.text.len() - off) as u16,
                    });
                }
            }
            // the unnamed stream, first part only
            0x80 if a[9] == 0 => {
                if !far {
                    size = Some(u32_at(a, 0x10)? as u64);
                } else if u64_at(a, 0x10)? == 0 {
                    size = Some(u64_at(a, 0x30)?);
                }
            }
            _ => {}
        }
        Some(())
    });
    if whole.is_none() {
        out.torn.push(owner);
    }
    if base == 0 {
        let dir = if flags & 2 != 0 { DIR } else { 0 };
        out.metas.push(Meta { rec: number, mtime, size: size.unwrap_or(0), flags: LIVE | dir | closed });
    } else if let Some(s) = size {
        out.far_sizes.push((base, s));
    }
}

/// Decodes where a non-resident attribute lies: (first cluster on disk, clusters).
fn runs(a: &[u8], out: &mut Vec<(u64, u64)>) -> Option<()> {
    let mut o = u16_at(a, 0x20)? as usize;
    let mut lcn = 0i64;
    loop {
        let head = *a.get(o)?;
        if head == 0 {
            return Some(());
        }
        let (nlen, noff) = ((head & 15) as usize, (head >> 4) as usize);
        let mut len = 0u64;
        for (i, b) in a.get(o + 1..o + 1 + nlen)?.iter().enumerate() {
            len |= (*b as u64) << (8 * i);
        }
        let raw = a.get(o + 1 + nlen..o + 1 + nlen + noff)?;
        if noff == 0 || noff > 8 {
            return None; // the file table has no holes
        }
        let mut delta = 0i64;
        for (i, b) in raw.iter().enumerate() {
            delta |= (*b as i64) << (8 * i);
        }
        let shift = 64 - 8 * noff as u32;
        lcn += (delta << shift) >> shift;
        out.push((lcn as u64, len));
        o += 1 + nlen + noff;
    }
}

fn has_far_list(rec: &[u8]) -> bool {
    let mut far = false;
    attributes(rec, |kind, a| {
        far |= kind == 0x20 && a[8] != 0;
        Some(())
    });
    far
}

fn bad(text: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text)
}

/// Reads `len` bytes at `pos` of the file table through the parts known so far.
fn read_table(vol: &Volume, parts: &[(u64, u64)], cluster: u64, pos: u64, buf: &mut [u8]) -> io::Result<()> {
    let mut start = 0u64;
    for &(lcn, n) in parts {
        let bytes = n * cluster;
        if pos >= start && pos + buf.len() as u64 <= start + bytes {
            return vol.read_at(lcn * cluster + pos - start, buf);
        }
        start += bytes;
    }
    Err(bad("file table part not found"))
}

/// Where the file table lies on the disk. A fragmented table continues in extension records.
fn table_parts(vol: &Volume, first: u64, cluster: u64, rec_size: u64, want: u64) -> io::Result<Vec<(u64, u64)>> {
    let mut buf = AlignedBuf::new(4096.max(rec_size as usize));
    vol.read_at(first * cluster, buf.get())?;
    let rec = &mut buf.get()[..rec_size as usize];
    if rec.get(..4) != Some(b"FILE") || fix_sectors(rec) != Some(true) {
        return Err(bad("first file record is not readable"));
    }
    let mut parts = Vec::new();
    let mut list = Vec::new();
    attributes(rec, |kind, a| {
        if kind == 0x80 && a[9] == 0 && a[8] != 0 {
            runs(a, &mut parts)?;
        }
        if kind == 0x20 {
            if a[8] == 0 {
                list = resident(a)?.to_vec();
            } else {
                let mut r = Vec::new();
                runs(a, &mut r)?;
                let size = u64_at(a, 0x30)?.min(LIST_MOST) as usize;
                for (lcn, n) in r {
                    let bytes = n.checked_mul(cluster).filter(|&b| b <= LIST_MOST)?;
                    let mut b = AlignedBuf::new(bytes as usize);
                    vol.read_at(lcn.checked_mul(cluster)?, b.get()).ok()?;
                    list.extend_from_slice(b.get());
                }
                list.truncate(size);
            }
        }
        Some(())
    });

    // (first cluster number in the table, record that describes it)
    let mut more = Vec::new();
    let mut o = 0usize;
    while let (Some(kind), Some(len)) = (u32_at(&list, o), u16_at(&list, o + 4)) {
        if len < 26 {
            break;
        }
        let named = list.get(o + 6).copied().unwrap_or(0) != 0;
        if kind == 0x80 && !named {
            if let (Some(vcn), Some(r)) = (u64_at(&list, o + 8), u64_at(&list, o + 16)) {
                let r = r & 0xFFFF_FFFF_FFFF;
                if r != 0 {
                    more.push((vcn, r));
                }
            }
        }
        o += len as usize;
    }
    more.sort_unstable();
    for (_, r) in more {
        let pos = r * rec_size;
        let page = pos & !4095;
        let mut b = AlignedBuf::new(4096.max(rec_size as usize));
        read_table(vol, &parts, cluster, page, b.get())?;
        let at = (pos - page) as usize;
        let rec = &mut b.get()[at..at + rec_size as usize];
        if fix_sectors(rec) != Some(true) {
            return Err(bad("file table extension is not readable"));
        }
        attributes(rec, |kind, a| {
            if kind == 0x80 && a[9] == 0 && a[8] != 0 {
                runs(a, &mut parts)?;
            }
            Some(())
        });
    }
    let have: u64 = parts.iter().map(|p| p.1 * cluster).sum();
    if have < want {
        return Err(bad(&format!("only {have} of {want} bytes of the file table found")));
    }
    Ok(parts)
}

pub struct Table {
    vol: Volume,
    /// (place on disk, bytes, first record number)
    work: Vec<(u64, usize, u32)>,
    rec_size: usize,
    cluster: u64,
    pub records: u32,
}

impl Table {
    pub fn open(drive: &str) -> io::Result<Table> {
        let vol = Volume::open(drive)?;
        let d = vol.ntfs_data()?;
        let cluster = u32_at(&d, 44).unwrap() as u64;
        let rec_size = u32_at(&d, 48).unwrap() as u64;
        let want = u64_at(&d, 56).unwrap();
        let first = u64_at(&d, 64).unwrap();
        if rec_size == 0 || cluster % rec_size != 0 || cluster % 4096 != 0 {
            return Err(bad("this drive has a cluster size that isn't supported yet"));
        }
        let parts = table_parts(&vol, first, cluster, rec_size, want)?;
        let mut work = Vec::new();
        let mut pos = 0u64;
        for (lcn, n) in parts {
            let bytes = n * cluster;
            let mut at = 0;
            while at < bytes && pos + at < want {
                let len = PIECE.min(bytes - at);
                work.push((lcn * cluster + at, len as usize, ((pos + at) / rec_size) as u32));
                at += len;
            }
            pos += bytes;
        }
        Ok(Table { vol, work, rec_size: rec_size as usize, cluster, records: (want / rec_size) as u32 })
    }

    /// Reads the whole table on several threads. `take` gets the pieces in any order, one at a time.
    pub fn read(&self, take: impl FnMut(Piece) -> io::Result<()> + Send) -> io::Result<()> {
        let next = AtomicUsize::new(0);
        let take = Mutex::new(take);
        let failed: Mutex<Option<io::Error>> = Mutex::new(None);
        std::thread::scope(|s| {
            for _ in 0..READERS {
                s.spawn(|| {
                    let mut buf = AlignedBuf::new(PIECE as usize);
                    while failed.lock().unwrap().is_none() {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(&(at, len, first_rec)) = self.work.get(i) else { break };
                        let bytes = &mut buf.get()[..len];
                        let done = self.vol.read_at(at, bytes).and_then(|()| {
                            let mut piece = Piece::default();
                            for (k, rec) in bytes.chunks_exact_mut(self.rec_size).enumerate() {
                                let number = first_rec + k as u32;
                                if number < self.records {
                                    parse_record(rec, number, true, &mut piece);
                                }
                            }
                            take.lock().unwrap()(piece)
                        });
                        if let Err(e) = done {
                            *failed.lock().unwrap() = Some(e);
                        }
                    }
                });
            }
        });
        failed.into_inner().unwrap().map_or(Ok(()), Err)
    }

    /// How one file looks right now.
    pub fn state(&self, number: u32) -> io::Result<State> {
        let mut buf = vec![0u8; self.rec_size + 16];
        let gone = State { rec: number, ..Default::default() };
        let Some(rec) = self.vol.file_record(number as u64, &mut buf)? else { return Ok(gone) };
        let mut p = Piece::default();
        parse_record(rec, number, false, &mut p);
        let Some(&meta) = p.metas.first() else { return Ok(gone) }; // free, or part of another record
        let closed = meta.flags & CLOSED != 0;
        if has_far_list(rec) {
            // Files with very many names. That list lies outside the record, and on the disk it can be old.
            let id = number as u64 | (u16_at(rec, 0x10).unwrap_or(0) as u64) << 48;
            if let Ok((size, date, links)) = self.vol.links(id) {
                let name = |units: Vec<u16>| {
                    let mut b = Vec::new();
                    push_utf8(units.into_iter(), &mut b);
                    b
                };
                let names = links.into_iter().map(|(p, n)| (p, name(n))).collect();
                let dir = meta.flags & DIR != 0;
                return Ok(State { rec: number, dir, closed, size, mtime: unix_seconds(date), names });
            }
        }
        for more in self.extensions(rec, number)? {
            let mut buf = vec![0u8; self.rec_size + 16];
            if let Some(rec) = self.vol.file_record(more, &mut buf)? {
                // it can have gone to another file in the meantime
                if u64_at(rec, 0x20).is_some_and(|b| b & 0xFFFF_FFFF_FFFF == number as u64) {
                    parse_record(rec, more as u32, false, &mut p);
                }
            }
        }
        // What comes into a folder or leaves it changes its date. Windows writes that into the record a while later,
        // and the journal doesn't tell when: without asking, the folder would keep its old date here.
        let dir = meta.flags & DIR != 0;
        let id = number as u64 | (u16_at(rec, 0x10).unwrap_or(0) as u64) << 48;
        let now = if dir { self.vol.date(id).ok().map(unix_seconds) } else { None };
        Ok(State {
            rec: number,
            dir,
            closed,
            size: p.far_sizes.last().map_or(meta.size, |s| s.1),
            mtime: now.unwrap_or(meta.mtime),
            names: p
                .names
                .iter()
                .map(|n| (n.parent, p.text[n.off as usize..n.off as usize + n.len as usize].to_vec()))
                .collect(),
        })
    }

    /// The other records a file needs when its names or data don't fit into one.
    fn extensions(&self, rec: &[u8], number: u32) -> io::Result<Vec<u64>> {
        let mut list = Vec::new();
        let mut far = Vec::new();
        attributes(rec, |kind, a| {
            if kind == 0x20 {
                if a[8] == 0 {
                    list = resident(a)?.to_vec();
                } else {
                    runs(a, &mut far)?;
                    list = vec![0; u64_at(a, 0x30)?.min(LIST_MOST) as usize];
                }
            }
            Some(())
        });
        let mut at = 0;
        for (lcn, n) in far {
            let place = lcn.checked_mul(self.cluster).ok_or_else(|| bad("list of records is not readable"))?;
            let bytes = n.checked_mul(self.cluster).filter(|&b| b <= LIST_MOST);
            let mut b = AlignedBuf::new(bytes.ok_or_else(|| bad("list of records is too long"))? as usize);
            self.vol.read_at(place, b.get())?;
            let len = b.get().len().min(list.len() - at);
            list[at..at + len].copy_from_slice(&b.get()[..len]);
            at += len;
        }
        let mut out = Vec::new();
        let mut o = 0;
        while let (Some(len), Some(r)) = (u16_at(&list, o + 4), u64_at(&list, o + 16)) {
            if len < 26 {
                break;
            }
            let r = r & 0xFFFF_FFFF_FFFF;
            if r != number as u64 && r != 0 && !out.contains(&r) {
                out.push(r);
            }
            o += len as usize;
        }
        Ok(out)
    }
}

/// Puts the pieces together as they come, in any order: so they don't all wait in memory beside the whole.
pub struct Merger {
    raw: RawVolume,
    far: Vec<(u32, u64)>,
}

impl Merger {
    pub fn new(records: usize) -> Merger {
        let raw = RawVolume {
            size: vec![0; records],
            mtime: vec![0; records],
            flags: vec![0; records],
            ..Default::default()
        };
        Merger { raw, far: Vec::new() }
    }

    pub fn add(&mut self, p: &Piece) {
        let raw = &mut self.raw;
        for m in &p.metas {
            let r = m.rec as usize;
            if r >= raw.flags.len() {
                continue;
            }
            raw.size[r] = m.size;
            raw.mtime[r] = m.mtime;
            raw.flags[r] = m.flags;
        }
        self.far.extend_from_slice(&p.far_sizes);
        let shift = raw.text.len() as u32;
        raw.names.extend(p.names.iter().map(|n: &RawName| RawName { off: n.off + shift, ..*n }));
        raw.text.extend_from_slice(&p.text);
    }

    pub fn finish(mut self) -> RawVolume {
        for (r, s) in self.far {
            if let Some(slot) = self.raw.size.get_mut(r as usize) {
                *slot = s;
            }
        }
        self.raw
    }
}

/// Puts the pieces together, in any order.
pub fn merge(records: usize, pieces: impl Iterator<Item = Piece>) -> RawVolume {
    let mut m = Merger::new(records);
    pieces.for_each(|p: Piece| m.add(&p));
    m.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attr(kind: u32, value: &[u8]) -> Vec<u8> {
        let len = (24 + value.len() + 7) & !7;
        let mut a = vec![0u8; len];
        a[0..4].copy_from_slice(&kind.to_le_bytes());
        a[4..8].copy_from_slice(&(len as u32).to_le_bytes());
        a[0x10..0x14].copy_from_slice(&(value.len() as u32).to_le_bytes());
        a[0x14..0x16].copy_from_slice(&24u16.to_le_bytes());
        a[24..24 + value.len()].copy_from_slice(value);
        a
    }

    fn name_value(parent: u64, space: u8, name: &str) -> Vec<u8> {
        let units: Vec<u16> = name.encode_utf16().collect();
        let mut v = vec![0u8; 0x42];
        v[0..8].copy_from_slice(&(parent | 7 << 48).to_le_bytes());
        v[0x40] = units.len() as u8;
        v[0x41] = space;
        v.extend(units.iter().flat_map(|u| u.to_le_bytes()));
        v
    }

    fn record(flags: u16, base: u64, attrs: &[Vec<u8>]) -> Vec<u8> {
        let mut r = vec![0u8; 1024];
        r[0..4].copy_from_slice(b"FILE");
        r[4..6].copy_from_slice(&0x30u16.to_le_bytes());
        r[6..8].copy_from_slice(&3u16.to_le_bytes());
        r[0x14..0x16].copy_from_slice(&0x38u16.to_le_bytes());
        r[0x16..0x18].copy_from_slice(&flags.to_le_bytes());
        r[0x20..0x28].copy_from_slice(&base.to_le_bytes());
        let mut o = 0x38;
        for a in attrs {
            r[o..o + a.len()].copy_from_slice(a);
            o += a.len();
        }
        r[o..o + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        r[0x18..0x1C].copy_from_slice(&((o + 8) as u32).to_le_bytes());
        // sector check: move the real bytes to the header
        r[0x30..0x32].copy_from_slice(&0xABCDu16.to_le_bytes());
        for i in 1..3 {
            let end = i * 512 - 2;
            let real = [r[end], r[end + 1]];
            r[0x30 + i * 2..0x32 + i * 2].copy_from_slice(&real);
            r[end..end + 2].copy_from_slice(&0xABCDu16.to_le_bytes());
        }
        r
    }

    fn info(seconds: u64) -> Vec<u8> {
        let mut v = vec![0u8; 48];
        v[8..16].copy_from_slice(&((seconds + 11_644_473_600) * 10_000_000).to_le_bytes());
        v
    }

    #[test]
    fn reads_names_size_date_and_hard_links() {
        let mut p = Piece::default();
        let long = "ä".repeat(200); // crosses a sector end
        let mut r = record(
            1,
            0,
            &[
                attr(0x10, &info(1_700_000_000)),
                attr(0x30, &name_value(5, 2, "SHORT~1.TXT")),
                attr(0x30, &name_value(5, 1, &long)),
                attr(0x30, &name_value(40, 1, "b.txt")),
                attr(0x80, &[1; 33]),
            ],
        );
        parse_record(&mut r, 30, true, &mut p);
        let raw = merge(64, [p].into_iter());
        assert_eq!((raw.size[30], raw.mtime[30], raw.flags[30]), (33, 1_700_000_000, LIVE));
        let names: Vec<_> = raw
            .names
            .iter()
            .map(|n| (n.parent, &raw.text[n.off as usize..][..n.len as usize]))
            .collect();
        assert_eq!(names, [(5, long.as_bytes()), (40, &b"b.txt"[..])]);
    }

    #[test]
    fn extension_records_belong_to_their_base() {
        let mut p = Piece::default();
        parse_record(&mut record(1, 0, &[attr(0x10, &info(9))]), 30, true, &mut p);
        let mut ext = record(
            1,
            30 | 3 << 48,
            &[attr(0x30, &name_value(5, 1, "late.bin")), attr(0x80, &[0; 10])],
        );
        parse_record(&mut ext, 31, true, &mut p);
        let raw = merge(64, [p].into_iter());
        assert_eq!((raw.names[0].rec, raw.size[30], raw.flags[31]), (30, 10, 0));
    }

    #[test]
    fn links_to_elsewhere_are_closed() {
        let mut p = Piece::default();
        let mut link = info(9);
        link[0x20..0x24].copy_from_slice(&0x410u32.to_le_bytes());
        parse_record(&mut record(3, 0, &[attr(0x10, &link), attr(0x30, &name_value(5, 1, "a"))]), 30, true, &mut p);
        parse_record(&mut record(3, 0, &[attr(0x10, &info(9)), attr(0xC0, &[0; 12])]), 31, true, &mut p);
        parse_record(&mut record(3, 0, &[attr(0x10, &info(9))]), 32, true, &mut p);
        let flags: Vec<u8> = p.metas.iter().map(|m| m.flags).collect();
        assert_eq!(flags, [LIVE | DIR | CLOSED, LIVE | DIR | CLOSED, LIVE | DIR]);
    }

    #[test]
    fn torn_and_deleted_records_are_skipped() {
        let mut p = Piece::default();
        let mut torn = record(1, 0, &[attr(0x30, &name_value(5, 1, "x"))]);
        torn[510] ^= 1;
        parse_record(&mut torn, 30, true, &mut p);
        parse_record(&mut record(0, 0, &[attr(0x30, &name_value(5, 1, "y"))]), 31, true, &mut p);
        assert_eq!((&p.torn[..], p.names.len(), p.metas.len()), (&[30][..], 0, 0));
    }

    #[test]
    fn decodes_runs_with_negative_steps() {
        let mut a = vec![0u8; 0x40];
        a[0x20..0x22].copy_from_slice(&0x30u16.to_le_bytes());
        // 16 clusters at 1000, then 8 clusters at 1000 - 24
        a[0x30..0x37].copy_from_slice(&[0x21, 16, 0xE8, 0x03, 0x11, 8, 0xE8]);
        let mut out = Vec::new();
        runs(&a, &mut out).unwrap();
        assert_eq!(out, [(1000, 16), (976, 8)]);
    }
}
