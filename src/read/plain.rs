//! Plain text in UTF-8, UTF-16 or the old Windows letters.

use super::{Out, Source, Why};
use std::borrow::Cow;

const UPPER: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8D}Ž\u{8F}\u{90}‘’“”•–—˜™š›œ\u{9D}žŸ";

/// A letter of Windows-1252.
pub fn windows(b: u8) -> char {
    match b {
        0x80..=0x9F => UPPER.chars().nth(b as usize - 0x80).unwrap_or(' '),
        _ => b as char,
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Letters {
    /// Only ASCII so far, which is the same in both.
    Unknown,
    Utf8,
    Windows,
    Utf16 { big: bool },
}

/// Tells UTF-16 by its mark, or by a zero in every other byte. Gives the length of the mark as well.
fn look(b: &[u8]) -> (Letters, usize) {
    match b {
        [0xFF, 0xFE, ..] => (Letters::Utf16 { big: false }, 2),
        [0xFE, 0xFF, ..] => (Letters::Utf16 { big: true }, 2),
        [0xEF, 0xBB, 0xBF, ..] => (Letters::Utf8, 3),
        [a, 0, b, 0, ..] if *a != 0 && *b != 0 => (Letters::Utf16 { big: false }, 0),
        [0, a, 0, b, ..] if *a != 0 && *b != 0 => (Letters::Utf16 { big: true }, 0),
        _ => (Letters::Unknown, 0),
    }
}

/// UTF-8 if it has more good letters with several bytes than bad ones.
fn guess(b: &[u8]) -> Letters {
    if b.is_ascii() {
        return Letters::Unknown;
    }
    let (mut good, mut bad) = (0, 0);
    for c in b.utf8_chunks() {
        good += c.valid().chars().filter(|c| !c.is_ascii()).count();
        bad += !c.invalid().is_empty() as usize;
    }
    if good > bad { Letters::Utf8 } else { Letters::Windows }
}

fn utf16(b: &[u8], big: bool) -> String {
    let unit = if big { u16::from_be_bytes } else { u16::from_le_bytes };
    let units = b.chunks_exact(2).map(|c| unit([c[0], c[1]]));
    char::decode_utf16(units).map(|c| c.unwrap_or('\u{FFFD}')).collect()
}

fn change(b: &[u8], letters: Letters) -> Cow<'_, str> {
    match letters {
        Letters::Unknown | Letters::Utf8 => String::from_utf8_lossy(b),
        Letters::Windows => b.iter().map(|&b| windows(b)).collect(),
        Letters::Utf16 { big } => utf16(b, big).into(),
    }
}

pub fn decode(b: &[u8]) -> Cow<'_, str> {
    let (letters, mark) = look(b);
    let b = &b[mark..];
    change(b, if letters == Letters::Unknown { guess(b) } else { letters })
}

/// Reads plain text of any length in parts.
pub fn stream(src: Source, out: &mut Out) -> Result<(), Why> {
    const PART: usize = 256 << 10;
    let mut buf = vec![0; PART];
    let n = src.read_at(0, &mut buf[..4])?;
    let (mut letters, mark) = look(&buf[..n]);
    let mut at = mark as u64;
    while !out.stop {
        let n = src.read_at(at, &mut buf)?;
        if n == 0 {
            break;
        }
        // a letter that is cut at the end is read again with the next part
        let cut = if n < PART { n } else { n - cut_letter(&buf[..n], letters) };
        let b = &buf[..cut];
        if letters == Letters::Unknown {
            letters = guess(b);
        }
        out.push(&change(b, letters));
        at += cut as u64;
    }
    Ok(())
}

/// How many bytes at the end belong to a letter that goes on behind it.
fn cut_letter(b: &[u8], letters: Letters) -> usize {
    match letters {
        Letters::Windows => 0,
        Letters::Utf16 { big } => {
            let odd = b.len() % 2;
            let last = b.len() - odd;
            let high = last >= 2 && b[if big { last - 2 } else { last - 1 }] & 0xFC == 0xD8;
            odd + if high { 2 } else { 0 }
        }
        _ => {
            let back = b.iter().rev().take(3).take_while(|&&c| c & 0xC0 == 0x80).count();
            let first = b.len().checked_sub(back + 1).map_or(0, |i| b[i]);
            let whole = if first >= 0xF0 { 4 } else if first >= 0xE0 { 3 } else if first >= 0xC0 { 2 } else { 1 };
            if whole > back + 1 { back + 1 } else { 0 }
        }
    }
}
