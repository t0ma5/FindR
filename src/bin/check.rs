//! Tests against the real service, on real drives.
//!
//!   check read           reads all drives and measures searching
//!   check live FOLDER    makes, renames, moves and deletes 10,000 files in FOLDER, and compares the index that
//!                        followed along with one that is read fresh afterwards
//!   check copies WORDS   reads files to find copies among what the words find, for a minute at most
//!   check text FILE...   text of documents, also of those in an archive
//!   check names FILE...  names in archives
//!   check meta FILE...   fields of music, photos and documents

use findr_core::client::{follow, Event};
use findr_core::copies::Copies;
use findr_core::index::Index;
use findr_core::read;
use findr_core::reader::{self, Job};
use findr_core::search::Query;
use findr_core::store::{Sort, Store};
use findr_core::sys;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

fn start(drive: &str) -> Receiver<Event> {
    let (tx, rx) = channel();
    let drive = drive.to_string();
    std::thread::spawn(move || {
        if let Err(e) = follow(&drive, &[], &mut |e| tx.send(e).is_ok()) {
            let _ = tx.send(Event::Failed(drive.clone(), e.to_string()));
        }
    });
    rx
}

fn whole(rx: &Receiver<Event>) -> Index {
    match rx.recv().expect("the service closed the pipe") {
        Event::Put(_, mut x) => x.remove(0),
        Event::Failed(d, e) => panic!("{d} {e}"),
        _ => panic!("changes before the drive"),
    }
}

fn read() {
    let begin = Instant::now();
    let drives = sys::ntfs_drives();
    let rx: Vec<_> = drives.iter().map(|d| start(d)).collect();
    let mut s = Store::new();
    for r in &rx {
        let x = whole(r);
        println!("{} {} names after {:.0} ms", x.drive, x.len(), begin.elapsed().as_secs_f64() * 1e3);
        let d = x.drive.clone();
        s.put(&d, vec![x]);
    }
    let t = Instant::now();
    s.find(&Query::parse("a"), Sort::Date);
    println!("first search {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    for d in &mut s.drives {
        let t = Instant::now();
        d.add_up(&mut Vec::new());
        println!("{} sizes of folders {:.1} ms", d.drive, t.elapsed().as_secs_f64() * 1e3);
    }
    let (private, peak) = sys::memory();
    println!(
        "{} items, index {:.1} MB, process {:.1} MB, highest {:.1} MB",
        s.len(),
        s.bytes() as f64 / 1e6,
        private as f64 / 1e6,
        peak as f64 / 1e6
    );
    for sort in [Sort::Date, Sort::Name, Sort::Size, Sort::Path] {
        let t = Instant::now();
        s.find(&Query::parse("zzzz"), sort);
        println!("first time in order of {sort:?}: {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    }
    s.find(&Query::parse("a"), Sort::Date);
    for text in ["a", "e", "re", "report", "c:", "config json", "cafe", "\"read me\"", "*.pdf", "*e*", "ext:jpg;png", "kind:picture",
        "empty:", "windows system", "!e txt", "users\\d", "zzzqqqxxx", "a b c d e", "read me", "read near:3 me", "config near:3 json", "e near:3 a"]
    {
        let q = Query::parse(text);
        let mut n = 0;
        let mut time = |sort: Sort| {
            s.find(&q, sort);
            let mut times: Vec<f64> = (0..30)
                .map(|_| {
                    let t = Instant::now();
                    n = s.find(&q, sort).len();
                    t.elapsed().as_secs_f64() * 1e3
                })
                .collect();
            times.sort_by(f64::total_cmp);
            (times[times.len() / 2], times[times.len() - 1])
        };
        let (name, date) = (time(Sort::Name), time(Sort::Date));
        println!(
            "{text:20} {n:>8} results  by name {:6.2} ms, worst {:6.2}  by date {:6.2} ms, worst {:6.2}",
            name.0, name.1, date.0, date.1
        );
    }
    for text in ["recipt", "sertificate", "holyday fotograf", "zzzqqqxxx"] {
        let t = Instant::now();
        let n = s.suggest(text, Sort::Date).len();
        println!("{text:20} {n:>8} words that are like it {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    }
    for text in ["copies:", "copies: kind:picture"] {
        let rows = s.find(&Query::parse(text), Sort::Date);
        let t = Instant::now();
        let c = Copies::new(&s, &rows);
        println!("{text:20} {:>8} of {} files have a size that is there twice, {:.1} ms", c.total, rows.len(), t.elapsed().as_secs_f64() * 1e3);
    }
    println!("process after searching {:.1} MB", sys::memory().0 as f64 / 1e6);
}

/// Goes through `copies:` on the real drives the way the window does. Tells only numbers, no names.
fn copies(words: &str) {
    let rx: Vec<_> = sys::ntfs_drives().iter().map(|d| start(d)).collect();
    let mut s = Store::new();
    for r in &rx {
        let x = whole(r);
        let d = x.drive.clone();
        s.put(&d, vec![x]);
    }
    let rows = s.find(&Query::parse(&format!("copies: {words}")), Sort::Date);
    let (to, from) = channel();
    let exe = std::env::current_exe().unwrap().with_file_name("findr.exe");
    let link = reader::start(exe, move |p| drop(to.send(p)));
    let mut c = Copies::new(&s, &rows);
    println!("{} files, {} could be copies", rows.len(), c.total);
    let begin = Instant::now();
    let (mut job, mut problems) = (0, 0);
    while let Some((depth, ids)) = c.round() {
        let t = Instant::now();
        job += 1;
        let files: Vec<String> = ids.iter().map(|id| String::from_utf8_lossy(&s.path(*id)).into_owned()).collect();
        let (n, bytes) = (files.len(), ids.iter().map(|id| s.drives[id.drive()].size(id.slot())).sum::<u64>());
        link.search(job, Job { prints: Some(depth), files, ..Default::default() });
        loop {
            let p = from.recv().unwrap();
            for (k, print) in p.hits.iter().filter_map(|h| Some((h.file as usize, h.print.as_ref()?))) {
                c.take(&s, k, print);
            }
            if p.over {
                problems += p.problems.iter().sum::<u32>();
                break;
            }
        }
        println!("{depth:?} of {n} files, {:.0} MB in size, {:.1} s", bytes as f64 / 1e6, t.elapsed().as_secs_f64());
        if begin.elapsed().as_secs() > 60 {
            println!("that is enough, {} of {} files done", c.before + n, c.total);
            c.stop();
        }
    }
    let t = Instant::now();
    let rows = c.rows(&s, Sort::Size, true);
    let extra: u64 = rows.iter().filter(|r| r.1 > 1).map(|r| s.drives[r.0.drive()].size(r.0.slot())).sum();
    println!(
        "{} rows, {:.0} MB in copies, {problems} files not opened, {:.1} s, rows made in {:.1} ms",
        rows.len(),
        extra as f64 / 1e6,
        begin.elapsed().as_secs_f64(),
        t.elapsed().as_secs_f64() * 1e3
    );
}

type List = BTreeMap<Vec<u8>, (u64, u32, bool)>;

fn list(x: &mut Index) -> List {
    x.refresh();
    // not always: whoever followed the changes has to have the right sums by itself
    if x.sums_are_old() {
        x.add_up(&mut Vec::new());
    }
    (0..x.len())
        .filter(|&i| x.visible.has(i))
        .map(|i| {
            // Windows corrects the date of open files late, so dates are compared for the test folder only
            (x.path(i), (x.size(i), x.mtime[i], x.is_dir(i)))
        })
        .collect()
}

fn live(folder: &str) {
    let base = Path::new(folder).join("findr-live-test");
    assert!(!base.exists(), "{} is already there", base.display());
    let drive = folder[..2].to_uppercase();
    let rx = start(&drive);
    let mut x = whole(&rx);
    println!("{drive} {} names", x.len());

    let t = Instant::now();
    let dir = |k: usize| base.join(format!("folder {}", k % 50));
    for k in 0..50 {
        std::fs::create_dir_all(dir(k).join("inner")).unwrap();
    }
    const N: usize = 10_000;
    for k in 0..N {
        std::fs::write(dir(k).join(format!("file {k} ä.txt")), vec![b'x'; k % 3000]).unwrap();
    }
    for k in (0..N).step_by(2) {
        let old = dir(k).join(format!("file {k} ä.txt"));
        std::fs::rename(&old, dir(k + 1).join(format!("moved {k}.txt"))).unwrap();
    }
    for k in (0..N).step_by(5) {
        let odd = dir(k).join(format!("file {k} ä.txt"));
        let p = if k % 2 == 0 { dir(k + 1).join(format!("moved {k}.txt")) } else { odd };
        std::fs::remove_file(p).unwrap();
    }
    for k in (1..N).step_by(10) {
        let p = dir(k).join(format!("file {k} ä.txt"));
        // many names for one file, until they no longer fit into one record
        for h in 0..if k % 1000 == 1 { 40 } else { 1 } {
            std::fs::hard_link(&p, base.join(format!("link {k} {h} with a long name to fill the record.txt"))).unwrap();
        }
        std::fs::write(&p, b"other contents").unwrap();
    }
    // a whole folder with all it holds moves, one goes away
    std::fs::rename(dir(3), dir(4).join("inner").join("was three")).unwrap();
    std::fs::remove_dir_all(dir(7)).unwrap();
    println!("changes made in {:.1} s", t.elapsed().as_secs_f64());

    let t = Instant::now();
    let batches = std::cell::Cell::new(0);
    let full = std::cell::Cell::new(0);
    let mut touched = Vec::new();
    let mut settle = |x: &mut Index, seconds: u64| {
        let end = Instant::now() + Duration::from_secs(seconds);
        while let Ok(e) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
            match e {
                Event::Changes(_, s) => {
                    batches.set(batches.get() + 1);
                    s.iter().for_each(|s| x.apply(s, &mut touched));
                    // as the window does it: only what is not known already is added up
                    x.refresh();
                    if x.sums_are_old() {
                        full.set(full.get() + 1);
                        x.add_up(&mut touched);
                    }
                }
                Event::Failed(_, e) => panic!("{e}"),
                _ => {}
            }
        }
    };
    settle(&mut x, 3);
    let mut fresh = whole(&start(&drive));
    settle(&mut x, 1);
    let (a, b) = (list(&mut x), list(&mut fresh));
    println!("folders added up in full {} times", full.get());
    // the sums that followed each change, against the same files added up anew
    x.add_up(&mut Vec::new());
    let wrong_sums = (0..x.len()).filter(|&i| x.visible.has(i) && a.get(&x.path(i)).is_some_and(|v| v.0 != x.size(i))).count();
    println!("{wrong_sums} sizes of folders are not the sum of their files");
    println!("compared after {:.1} s, {} batches, {} and {} names", t.elapsed().as_secs_f64(), batches.get(), a.len(), b.len());

    let inside = base.to_str().unwrap().to_lowercase();
    let (mut here, mut wrong, mut elsewhere) = (0, 0, 0);
    let (mut folders, mut other_sizes) = (0, 0);
    for k in a.keys().chain(b.keys().filter(|k| !a.contains_key(*k))) {
        let name = String::from_utf8_lossy(k);
        let ours = name.to_lowercase().starts_with(&inside);
        here += ours as usize;
        let (p, q) = (a.get(k), b.get(k));
        if let (Some(p), Some(q)) = (p, q) {
            folders += p.2 as usize;
            other_sizes += (p.2 && p.0 != q.0) as usize;
            if p.0 != q.0 {
                let what = if p.2 { "folder" } else { "file" };
                println!("  another size: {what} {name} followed {} fresh {}", p.0, q.0);
            }
        }
        let same = if ours { p == q } else { p.map(|v| v.2) == q.map(|v| v.2) };
        if !same {
            if ours {
                wrong += 1;
                if wrong < 10 {
                    println!("  WRONG {name} followed {p:?} fresh {q:?}");
                }
            } else {
                elsewhere += 1;
            }
        }
    }
    // and against the folder itself
    let mut real = 0;
    let mut todo = vec![base.clone()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            let m = std::fs::metadata(&p).unwrap();
            real += 1;
            let have = a.get(p.to_str().unwrap().as_bytes());
            let size = if m.is_dir() { 0 } else { m.len() };
            if have.is_none_or(|h| h.0 != size && !m.is_dir() || h.2 != m.is_dir()) {
                wrong += 1;
                if wrong < 20 {
                    println!("  WRONG {} is {size}, index has {have:?}", p.display());
                }
            }
            if m.is_dir() {
                todo.push(p);
            }
        }
    }
    println!("test folder: {here} names in the index, {} on the disk, {wrong} wrong", real + 1);
    println!("{folders} folders on the drive, {other_sizes} with another size than in a fresh index");
    println!("rest of the drive: {elsewhere} differences (other programs kept working)");
    std::fs::remove_dir_all(&base).unwrap();
    settle(&mut x, 2);
    let left = list(&mut x).keys().filter(|k| String::from_utf8_lossy(k).to_lowercase().starts_with(&inside)).count();
    println!("after deleting the test folder {left} names are left of it");
    if wrong > 0 || wrong_sums > 0 || left > 0 || here != real + 1 {
        std::process::exit(1);
    }
}

/// What is in the files goes to the output, how it went to the error output.
fn inside(what: &str, files: &[String]) {
    use std::io::Write;
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for (i, f) in files.iter().enumerate() {
        let f = &std::path::absolute(f).unwrap().to_string_lossy().into_owned();
        let t = Instant::now();
        let (mut n, mut letters) = (0, 0);
        let r = match what {
            "names" => read::names(f, &mut |e| {
                n += 1;
                let kind = if e.dir { "folder" } else { "file" };
                writeln!(out, "{}\t{}\t{kind}\t{}", e.size, e.mtime, e.name).is_ok()
            }),
            "meta" => read::meta(f).map(|m| {
                n = 1;
                let _ = writeln!(out, "{m:#?}");
            }),
            _ if read::is_archive(f) => read::texts_in(f, &|_| true, &mut |e, r| {
                n += 1;
                letters += r.as_ref().map_or(0, |s| s.len());
                match r {
                    Ok(s) => writeln!(out, "--- {}\n{s}", e.name).is_ok(),
                    Err(why) => writeln!(out, "--- {}: {why:?}", e.name).is_ok(),
                }
            }),
            _ => read::text(f, &mut |s| {
                n += 1;
                letters += s.len();
                write!(out, "{s}").is_ok()
            }),
        };
        let _ = out.flush();
        let ms = t.elapsed().as_secs_f64() * 1e3;
        eprintln!("{}: {r:?}, {n} parts, {letters} bytes, {ms:.1} ms", files[i]);
    }
    let (private, peak) = sys::memory();
    eprintln!("process {:.1} MB, highest {:.1} MB", private as f64 / 1e6, peak as f64 / 1e6);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match (args.get(1).map(String::as_str), args.get(2)) {
        (Some("read"), _) => read(),
        (Some("copies"), words) => copies(words.map_or("", String::as_str)),
        (Some("live"), Some(folder)) => live(folder),
        (Some(what @ ("text" | "names" | "meta")), Some(_)) => inside(what, &args[2..]),
        _ => eprintln!("check read | check live FOLDER | check copies WORDS | check text, names or meta FILE..."),
    }
}
