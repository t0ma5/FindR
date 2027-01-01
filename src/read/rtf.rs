//! RTF files.

use super::{plain, win, Out, Why};
use std::collections::HashMap;

/// Parts that hold no text of the document.
const HIDDEN: &str = " fonttbl colortbl stylesheet info pict objdata themedata datastore listtable listoverridetable \
    rsidtbl generator xmlnstbl latentstyles colorschememapping fldinst nonshppict filetbl revtbl bkmkstart bkmkend \
    pntxta pntxtb listtext ";

#[derive(Clone, Copy, Default)]
struct Group {
    hidden: bool,
    fonts: bool,
    /// How many letters after a \u are only for old programs.
    skip: usize,
    /// Code page of the font. 0: the one of the document.
    page: u32,
}

/// Code page for the number that RTF gives a set of letters.
fn page(set: i32) -> u32 {
    match set {
        128 => 932,
        129 => 949,
        134 => 936,
        136 => 950,
        161 => 1253,
        162 => 1254,
        163 => 1258,
        177 => 1255,
        178 => 1256,
        186 => 1257,
        204 => 1251,
        222 => 874,
        238 => 1250,
        _ => 0,
    }
}

pub fn text(b: &[u8], out: &mut Out) -> Result<(), Why> {
    if !b.starts_with(b"{\\rtf") {
        return Err(Why::Broken);
    }
    let mut g = Group { skip: 1, ..Group::default() };
    let mut groups = Vec::new();
    let mut fonts: HashMap<i32, u32> = HashMap::new();
    let mut font = 0;
    let mut document = 1252;
    // bytes of old letters, which may belong together in twos
    let mut old: Vec<u8> = Vec::new();
    let mut high = None;
    let mut ignore = 0;
    let mut at = 0;
    let mut star = false;
    while at < b.len() && !out.stop {
        let c = b[at];
        at += 1;
        let hex = c == b'\\' && b.get(at) == Some(&b'\'');
        if !hex && !old.is_empty() {
            flush(&mut old, if g.page == 0 { document } else { g.page }, out);
        }
        match c {
            b'{' => {
                // deeper groups than any program writes: count as broken
                if groups.len() > 10_000 {
                    return Err(Why::Broken);
                }
                groups.push(g);
            }
            b'}' => {
                let Some(before) = groups.pop() else { return Ok(()) };
                g = before;
                ignore = 0;
            }
            b'\r' | b'\n' => {}
            b'\\' => {
                let Some(&c) = b.get(at) else { break };
                if !c.is_ascii_alphabetic() {
                    at += 1;
                    match c {
                        b'\'' => {
                            let digit = |i: usize| b.get(i).and_then(|&c| (c as char).to_digit(16));
                            if let (Some(x), Some(y)) = (digit(at), digit(at + 1)) {
                                at += 2;
                                if ignore > 0 {
                                    ignore -= 1;
                                } else if !g.hidden {
                                    old.push((x * 16 + y) as u8);
                                }
                            }
                        }
                        b'*' => {
                            star = true;
                            continue;
                        }
                        b'~' if !g.hidden => out.push(" "),
                        b'_' if !g.hidden => out.push("-"),
                        b'\\' | b'{' | b'}' if ignore > 0 => ignore -= 1,
                        b'\\' | b'{' | b'}' if !g.hidden => out.letter(c as char),
                        b'\r' | b'\n' if !g.hidden => out.gap('\n'),
                        _ => {}
                    }
                    star = false;
                    continue;
                }
                let from = at;
                at += b[at..].iter().take_while(|c| c.is_ascii_alphabetic()).count();
                let word = &b[from..at];
                let digits = at;
                at += (b.get(at) == Some(&b'-')) as usize;
                at += b[at..].iter().take(10).take_while(|c| c.is_ascii_digit()).count();
                let n: Option<i32> = std::str::from_utf8(&b[digits..at]).ok().and_then(|s| s.parse().ok());
                at += (b.get(at) == Some(&b' ')) as usize;
                let word = std::str::from_utf8(word).unwrap_or_default();
                // \* in front: not to be read by programs that don't know it
                g.hidden |= std::mem::take(&mut star) && word != "shppict";
                match word {
                    "bin" => at = at.saturating_add(n.unwrap_or(0).max(0) as usize),
                    "ansicpg" => document = n.unwrap_or(1252) as u32,
                    "uc" => g.skip = n.unwrap_or(1).clamp(0, 100) as usize,
                    "f" if g.fonts => font = n.unwrap_or(0),
                    "f" => g.page = n.and_then(|n| fonts.get(&n)).copied().unwrap_or(0),
                    "fcharset" if g.fonts && fonts.len() < 10_000 => {
                        fonts.insert(font, page(n.unwrap_or(0)));
                    }
                    "fonttbl" => (g.fonts, g.hidden) = (true, true),
                    "u" => {
                        let unit = n.unwrap_or(0) as u16;
                        ignore = g.skip;
                        if !g.hidden {
                            match unit {
                                0xD800..=0xDBFF => high = Some(unit),
                                _ => {
                                    let units = high.take().into_iter().chain([unit]);
                                    char::decode_utf16(units).flatten().for_each(|c| out.letter(c));
                                }
                            }
                        }
                    }
                    _ if g.hidden => {}
                    "par" | "line" | "sect" | "page" | "column" => out.gap('\n'),
                    "row" | "cell" | "nestcell" | "nestrow" => out.gap('\n'),
                    "tab" | "emspace" | "enspace" | "qmspace" => out.gap(' '),
                    "emdash" => out.push("—"),
                    "endash" => out.push("–"),
                    "bullet" => out.push("•"),
                    "lquote" => out.push("‘"),
                    "rquote" => out.push("’"),
                    "ldblquote" => out.push("“"),
                    "rdblquote" => out.push("”"),
                    "fldrslt" => {}
                    w if w.len() > 3 && HIDDEN.contains(&format!(" {w} ")) => g.hidden = true,
                    _ => {}
                }
                continue;
            }
            _ if ignore > 0 => ignore -= 1,
            _ if g.hidden => {}
            _ => {
                // as much as goes on without any sign
                let n = b[at..].iter().take_while(|&&c| !b"\\{}\r\n".contains(&c)).count();
                let s = &b[at - 1..at + n];
                at += n;
                match std::str::from_utf8(s) {
                    Ok(s) => out.push(s),
                    Err(_) => s.iter().for_each(|&b| out.letter(plain::windows(b))),
                }
            }
        }
        star = false;
    }
    flush(&mut old, if g.page == 0 { document } else { g.page }, out);
    Ok(())
}

fn flush(old: &mut Vec<u8>, page: u32, out: &mut Out) {
    if old.is_empty() {
        return;
    }
    if page == 1252 {
        old.iter().for_each(|&b| out.letter(plain::windows(b)));
    } else {
        out.push(&win::letters(page, old));
    }
    old.clear();
}
