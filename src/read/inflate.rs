//! Unpacks deflate, the packing used in ZIP and PDF files.

#[derive(Debug, PartialEq)]
pub enum Bad {
    Broken,
    Large,
}

struct Bits<'a> {
    src: &'a [u8],
    at: usize,
    bits: u64,
    n: u32,
}

impl Bits<'_> {
    #[inline(always)]
    fn fill(&mut self) {
        if let Some(b) = self.src.get(self.at..self.at + 8) {
            self.bits |= u64::from_le_bytes(b.try_into().unwrap()) << self.n;
            self.at += (63 - self.n as usize) >> 3;
            self.n |= 56;
        } else {
            while self.n <= 56 && self.at < self.src.len() {
                self.bits |= (self.src[self.at] as u64) << self.n;
                self.at += 1;
                self.n += 8;
            }
        }
    }

    /// At most 16 bits.
    #[inline(always)]
    fn take(&mut self, k: u32) -> Result<usize, Bad> {
        if self.n < k {
            self.fill();
        }
        let v = self.bits & ((1 << k) - 1);
        self.drop(k)?;
        Ok(v as usize)
    }

    #[inline(always)]
    fn drop(&mut self, k: u32) -> Result<(), Bad> {
        if self.n < k {
            return Err(Bad::Broken);
        }
        self.bits >>= k;
        self.n -= k;
        Ok(())
    }
}

const FAST: u32 = 10;

/// Codes up to 10 bits are looked up at once (symbol and length), longer ones bit by bit.
struct Codes {
    fast: [u16; 1 << FAST],
    count: [u16; 16],
    symbols: [u16; 288],
}

impl Codes {
    fn new(lengths: &[u8]) -> Result<Codes, Bad> {
        let mut c = Codes { fast: [0; 1 << FAST], count: [0; 16], symbols: [0; 288] };
        for &l in lengths {
            c.count[l as usize] += 1;
        }
        c.count[0] = 0;
        let mut start = [0u16; 16];
        let mut code = [0u32; 16];
        for l in 1..16 {
            start[l] = start[l - 1] + c.count[l - 1];
            code[l] = (code[l - 1] + c.count[l - 1] as u32) << 1;
            if code[l] + c.count[l] as u32 > 1 << l {
                return Err(Bad::Broken);
            }
        }
        for (symbol, &l) in lengths.iter().enumerate().filter(|(_, &l)| l > 0) {
            let l = l as usize;
            c.symbols[start[l] as usize] = symbol as u16;
            start[l] += 1;
            let back = (code[l] << (32 - l)).reverse_bits() as usize;
            code[l] += 1;
            if l as u32 <= FAST {
                for i in (back..1 << FAST).step_by(1 << l) {
                    c.fast[i] = (symbol << 4 | l) as u16;
                }
            }
        }
        Ok(c)
    }

    #[inline(always)]
    fn next(&self, b: &mut Bits) -> Result<usize, Bad> {
        if b.n < 15 {
            b.fill();
        }
        let f = self.fast[b.bits as usize & ((1 << FAST) - 1)];
        if f != 0 {
            b.drop(f as u32 & 15)?;
            return Ok(f as usize >> 4);
        }
        let (mut code, mut first, mut index) = (0, 0, 0);
        for l in 1..16 {
            code |= (b.bits >> (l - 1)) as i32 & 1;
            let count = self.count[l as usize] as i32;
            if code - count < first {
                b.drop(l)?;
                return Ok(self.symbols[(index + code - first) as usize] as usize);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(Bad::Broken)
    }
}

const LENGTH: [(u16, u8); 29] = [
    (3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 0), (11, 1), (13, 1), (15, 1), (17, 1), (19,
    2), (23, 2), (27, 2), (31, 2), (35, 3), (43, 3), (51, 3), (59, 3), (67, 4), (83, 4), (99, 4), (115, 4),
    (131, 5), (163, 5), (195, 5), (227, 5), (258, 0),
];

/// Unpacks `src` to `out`, which holds at most `max` bytes. What came before an error stays in `out`.
pub fn inflate(src: &[u8], out: &mut Vec<u8>, max: usize) -> Result<(), Bad> {
    let mut b = Bits { src, at: 0, bits: 0, n: 0 };
    loop {
        let last = b.take(1)? == 1;
        match b.take(2)? {
            0 => stored(&mut b, out, max)?,
            1 => {
                let mut l = [8u8; 288];
                l[144..256].fill(9);
                l[256..280].fill(7);
                packed(&mut b, out, max, &Codes::new(&l)?, &Codes::new(&[5; 30])?)?;
            }
            2 => {
                let (lit, dist) = tables(&mut b)?;
                packed(&mut b, out, max, &lit, &dist)?;
            }
            _ => return Err(Bad::Broken),
        }
        if last {
            return Ok(());
        }
    }
}

fn stored(b: &mut Bits, out: &mut Vec<u8>, max: usize) -> Result<(), Bad> {
    b.drop(b.n & 7)?;
    let len = b.take(16)?;
    if b.take(16)? != len ^ 0xFFFF {
        return Err(Bad::Broken);
    }
    // bytes that were fetched already go back
    b.at -= (b.n / 8) as usize;
    (b.bits, b.n) = (0, 0);
    let s = b.src.get(b.at..b.at + len).ok_or(Bad::Broken)?;
    if out.len() + len > max {
        return Err(Bad::Large);
    }
    out.extend_from_slice(s);
    b.at += len;
    Ok(())
}

fn tables(b: &mut Bits) -> Result<(Codes, Codes), Bad> {
    const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
    let (lits, dists, n) = (b.take(5)? + 257, b.take(5)? + 1, b.take(4)? + 4);
    if lits > 286 || dists > 30 {
        return Err(Bad::Broken);
    }
    let mut l = [0u8; 320];
    for &o in &ORDER[..n] {
        l[o] = b.take(3)? as u8;
    }
    let codes = Codes::new(&l[..19])?;
    l = [0; 320];
    let mut i = 0;
    while i < lits + dists {
        let (value, times) = match codes.next(b)? {
            s @ 0..=15 => (s as u8, 1),
            16 if i == 0 => return Err(Bad::Broken),
            16 => (l[i - 1], 3 + b.take(2)?),
            17 => (0, 3 + b.take(3)?),
            _ => (0, 11 + b.take(7)?),
        };
        if i + times > lits + dists {
            return Err(Bad::Broken);
        }
        l[i..i + times].fill(value);
        i += times;
    }
    Ok((Codes::new(&l[..lits])?, Codes::new(&l[lits..lits + dists])?))
}

fn packed(b: &mut Bits, out: &mut Vec<u8>, max: usize, lit: &Codes, dist: &Codes) -> Result<(), Bad> {
    loop {
        let s = lit.next(b)?;
        if s < 256 {
            if out.len() >= max {
                return Err(Bad::Large);
            }
            out.push(s as u8);
            continue;
        }
        if s == 256 {
            return Ok(());
        }
        let &(base, extra) = LENGTH.get(s - 257).ok_or(Bad::Broken)?;
        let len = base as usize + b.take(extra as u32)?;
        let d = dist.next(b)?;
        let back = match d {
            0..=3 => d + 1,
            4..=29 => {
                let extra = d as u32 / 2 - 1;
                ((2 + (d & 1)) << extra) + 1 + b.take(extra)?
            }
            _ => return Err(Bad::Broken),
        };
        let from = out.len().checked_sub(back).ok_or(Bad::Broken)?;
        if out.len() + len > max {
            return Err(Bad::Large);
        }
        if back >= len {
            out.extend_from_within(from..from + len);
        } else {
            // the copy overlaps itself: it repeats the last `back` bytes
            for i in from..from + len {
                out.push(out[i]);
            }
        }
    }
}

/// The same with the two bytes in front that PDF files have.
pub fn zlib(src: &[u8], out: &mut Vec<u8>, max: usize) -> Result<(), Bad> {
    let wrapped = src.len() > 2 && src[0] & 15 == 8 && (src[0] as u32 * 256 + src[1] as u32) % 31 == 0;
    inflate(if wrapped { &src[2..] } else { src }, out, max)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn hex(s: &str) -> Vec<u8> {
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap()).collect()
    }

    /// `"".join(f"line {i} {i*i}\n" for i in range(60))`, packed by zlib with its own tables.
    const LINES: &str = include_str!("lines.hex");

    #[test]
    fn unpacks_all_kinds_of_blocks() {
        let mut o = Vec::new();
        assert_eq!(inflate(&[1, 3, 0, 0xFC, 0xFF, b'a', b'b', b'c'], &mut o, 10), Ok(()));
        assert_eq!(o, b"abc");
        o.clear();
        // fixed tables, and a copy that overlaps itself
        assert_eq!(inflate(&hex("4b4cc40400"), &mut o, 100), Ok(()));
        assert_eq!(o, [b'a'; 20]);
        o.clear();
        let want: String = (0..60).map(|i| format!("line {i} {}\n", i * i)).collect();
        assert_eq!(zlib(&hex(LINES.trim()), &mut o, 1 << 20), Ok(()));
        assert_eq!(String::from_utf8(o).unwrap(), want);
    }

    #[test]
    fn stops_at_the_limit_and_at_the_end() {
        let mut o = Vec::new();
        assert_eq!(zlib(&hex(LINES.trim()), &mut o, 100), Err(Bad::Large));
        assert!(o.len() <= 100);
        let all = hex(LINES.trim());
        for cut in 2..all.len() - 5 {
            o.clear();
            assert_eq!(zlib(&all[..cut], &mut o, 1 << 20), Err(Bad::Broken), "{cut}");
        }
    }
}
