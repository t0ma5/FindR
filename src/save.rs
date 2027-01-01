//! Writes results to a file: TXT, CSV, HTML or a file list (.findr).

use crate::lang::{pick, spanish};
use std::io::{self, Write};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Txt,
    Csv,
    Html,
    /// The columns are those of Everything's .efu, so one reader does for both.
    List,
}

pub struct Item {
    pub name: String,
    pub folder: String,
    pub dir: bool,
    /// None when it is not known: a folder inside an archive.
    pub size: Option<u64>,
    /// Seconds since 1970, 0 when unknown.
    pub mtime: u32,
}

impl Kind {
    pub const ALL: [(Kind, &str); 4] = [(Kind::Txt, "txt"), (Kind::Csv, "csv"), (Kind::Html, "html"), (Kind::List, "findr")];

    pub fn of(path: &str) -> Option<Kind> {
        let end = path.rsplit_once('.')?.1;
        Kind::ALL.iter().find(|k| k.1.eq_ignore_ascii_case(end)).map(|k| k.0)
    }
}

fn path(i: &Item) -> String {
    match (i.folder.is_empty(), i.name.ends_with(':')) {
        (true, true) => format!("{}\\", i.name),
        (true, false) => i.name.clone(),
        _ => format!("{}\\{}", i.folder, i.name),
    }
}

fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

fn html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// What the columns are called, in the window and in saved tables. A file list has names of its own that never change,
/// because other programs read it.
pub fn columns() -> [&'static str; 4] {
    if spanish() { ["Nombre", "Ruta", "Tamaño", "Modificado"] } else { ["Name", "Path", "Size", "Date modified"] }
}

/// `separator`: what the lists of this Windows use, "," or ";". `date`: how to write a date.
pub fn write(
    out: &mut dyn Write,
    kind: Kind,
    items: &mut dyn Iterator<Item = Item>,
    separator: &str,
    date: &dyn Fn(u32) -> String,
) -> io::Result<()> {
    match kind {
        Kind::Txt => {
            for i in items {
                write!(out, "{}\r\n", path(&i))?;
            }
        }
        Kind::Csv => {
            let s = separator;
            // the mark in front tells Excel that this is UTF-8
            write!(out, "\u{FEFF}{}\r\n", columns().join(s))?;
            for i in items {
                // Excel would run a name that begins with one of these as a formula
                let name = if i.name.starts_with(['=', '+', '-', '@']) { format!("'{}", i.name) } else { i.name };
                let size = i.size.map_or(String::new(), |b| b.to_string());
                write!(out, "{}{s}{}{s}{size}{s}{}\r\n", quoted(&name), quoted(&i.folder), date(i.mtime))?;
            }
        }
        Kind::Html => {
            let [name, folder, size, changed] = columns();
            let title = pick("FindR results", "Resultados de FindR");
            write!(out, "<!doctype html>\n<html lang=\"{}\">\n<meta charset=\"utf-8\">\n", pick("en", "es"))?;
            write!(out, "<title>{title}</title>\n<style>\n")?;
            out.write_all(
                b"\
                body { margin: 20px; background: #111; color: #e6e6e6; font: 14px/21px Montserrat, sans-serif }\n\
                table { border-collapse: collapse }\n\
                th, td { padding: 6px 16px 6px 0; border-bottom: 1px solid #2c2c2c; text-align: left }\n\
                td + td { color: #8c8c8c } .n { text-align: right }\n</style>\n\
                <table>\n",
            )?;
            writeln!(out, "<tr><th>{name}<th>{folder}<th class=\"n\">{size}<th>{changed}")?;
            for i in items {
                let size = i.size.map_or(String::new(), |b| b.to_string());
                writeln!(
                    out,
                    "<tr><td>{}<td>{}<td class=\"n\">{size}<td>{}",
                    html(&i.name),
                    html(&i.folder),
                    date(i.mtime)
                )?;
            }
            out.write_all(b"</table>\n</html>\n")?;
        }
        Kind::List => {
            out.write_all(b"Filename,Size,Date Modified,Date Created,Attributes\r\n")?;
            for i in items {
                let time = match i.mtime {
                    0 => String::new(),
                    t => ((t as u64 + 11_644_473_600) * 10_000_000).to_string(),
                };
                let size = i.size.map_or(String::new(), |b| b.to_string());
                let attributes = if i.dir { 16 } else { 32 };
                write!(out, "{},{size},{time},,{attributes}\r\n", quoted(path(&i).trim_end_matches('\\')))?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items() -> impl Iterator<Item = Item> {
        let i = |name: &str, folder: &str, dir: bool, size: Option<u64>, mtime: u32| {
            Item { name: name.into(), folder: folder.into(), dir, size, mtime }
        };
        vec![
            i("a \"b\", c.txt", "E:\\x", false, Some(5), 1_700_000_000),
            // the list doesn't hold all that is in these two
            i("x", "E:", true, Some(9), 0),
            i("y", "E:", true, Some(2), 0),
            i("E:", "", true, None, 0),
            i("=<1>&.txt", "E:\\x", false, Some(0), 1),
        ]
        .into_iter()
    }

    fn text(k: Kind) -> String {
        let mut b = Vec::new();
        write(&mut b, k, &mut items(), ";", &|t| t.to_string()).unwrap();
        String::from_utf8(b).unwrap()
    }

    #[test]
    fn all_kinds() {
        crate::lang::choose(false);
        assert_eq!(text(Kind::Txt), "E:\\x\\a \"b\", c.txt\r\nE:\\x\r\nE:\\y\r\nE:\\\r\nE:\\x\\=<1>&.txt\r\n");
        let csv = text(Kind::Csv);
        assert!(csv.contains("\"a \"\"b\"\", c.txt\";\"E:\\x\";5;1700000000\r\n") && csv.contains("\"'=<1>&.txt\""));
        assert!(csv.contains("\"x\";\"E:\";9;0\r\n") && csv.contains("\"E:\";\"\";;0\r\n"));
        let html = text(Kind::Html);
        assert!(html.contains("<td>=&lt;1&gt;&amp;.txt<td>E:\\x<td class=\"n\">0<td>1\n"));
        assert!(html.contains("<td>x<td>E:<td class=\"n\">9<td>0\n") && html.contains("<td>E:<td><td class=\"n\"><td>0\n"));
        let list = text(Kind::List);
        assert!(list.contains("\"E:\\x\",9,,,16\r\n") && list.contains("\"E:\",,,,16\r\n") && list.contains(".txt\",5,"));
        assert_eq!((Kind::of("D:\\a.b\\r.CSV"), Kind::of("r.doc")), (Some(Kind::Csv), None));
    }

    #[test]
    fn own_lists_can_be_read_again() {
        let x = crate::places::read_list("l", &text(Kind::List)).unwrap();
        let mut p: Vec<_> = (0..x[0].len()).map(|i| (x[0].path(i), x[0].size(i), x[0].is_dir(i))).collect();
        p.sort();
        let s = |t: &str| t.as_bytes().to_vec();
        // a folder keeps its size from the list, and the drive has what its folders have
        let want = [
            (s("E:"), 11, true),
            (s("E:\\x"), 9, true),
            (s("E:\\x\\=<1>&.txt"), 0, false),
            (s("E:\\x\\a \"b\", c.txt"), 5, false),
            (s("E:\\y"), 2, true),
        ];
        assert_eq!(p, want);
    }
}
