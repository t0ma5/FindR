//! Starts the real reader process and looks inside files that are made for it.

use findr_core::copies::Depth;
use findr_core::reader::{start, Job, Link, Progress};
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let p = std::env::temp_dir().join(format!("findr-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        Folder(p)
    }
    fn file(&self, name: &str, text: &str) -> String {
        let p = self.0.join(name);
        std::fs::write(&p, text).unwrap();
        p.to_str().unwrap().to_string()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn reader() -> (Link, Receiver<Progress>) {
    let (to, from) = channel();
    (start(env!("CARGO_BIN_EXE_findr").into(), move |p| drop(to.send(p))), from)
}

/// All hits of one job, and the last message.
fn wait(from: &Receiver<Progress>, job: u32) -> (Vec<u32>, Progress) {
    let mut hits = Vec::new();
    loop {
        let p = from.recv_timeout(Duration::from_secs(60)).expect("no answer");
        if p.job == job {
            hits.extend(p.hits.iter().map(|h| h.file));
            if p.over {
                hits.sort_unstable();
                return (hits, p);
            }
        }
    }
}

#[test]
fn finds_text_and_takes_new_jobs() {
    let f = Folder::new("text");
    let files = vec![
        f.file("a.txt", "a quiet zebra\r\ncrossing"),
        f.file("b.txt", "nothing here"),
        f.0.join("gone.txt").to_str().unwrap().to_string(),
        f.file("ä.txt", "Quiet  ZEBRA Crossing"),
    ];
    let (link, from) = reader();
    let job = |text: &str| Job { main: "txt".into(), text: text.into(), files: files.clone(), ..Default::default() };
    link.search(1, job("nothing"));
    link.search(2, job("\"quiet zebra crossing\""));
    let (hits, last) = wait(&from, 2);
    assert_eq!(hits, [0, 3]);
    assert_eq!((last.done, last.total, last.problems.iter().sum::<u32>()), (4, 4, 1));
    link.search(3, job("here"));
    assert_eq!(wait(&from, 3).0, [1]);
    link.cancel();
    link.search(4, job("quiet near:3 crossing"));
    assert_eq!(wait(&from, 4).0, [0, 3]);
    link.search(5, Job::default());
    assert!(wait(&from, 5).0.is_empty());
}

#[test]
fn tells_the_text_around_it() {
    let f = Folder::new("around");
    let files = vec![f.file("a.txt", "first line\r\nA quiet zebra\r\ncrossing"), f.file("b.txt", "zebras")];
    let (link, from) = reader();
    link.search(1, Job { text: "zebra".into(), files, ..Default::default() });
    let mut all: Vec<(u32, String)> = Vec::new();
    loop {
        let p = from.recv_timeout(Duration::from_secs(60)).expect("no answer");
        all.extend(p.hits.into_iter().map(|h| (h.file, h.around)));
        if p.over {
            break;
        }
    }
    all.sort();
    assert_eq!(all, [(0, "first line A quiet zebra crossing".to_string()), (1, "zebras".to_string())]);
}

#[test]
fn makes_fingerprints() {
    let f = Folder::new("prints");
    // the same up to the last letter, and longer than what counts as the beginning
    let long = "x".repeat(3_000_000);
    let files = vec![
        f.file("a.bin", &format!("{long}a")),
        f.file("b.bin", &format!("{long}b")),
        f.file("c.bin", &format!("{long}a")),
        f.file("d.bin", "abc"),
        f.0.join("e.bin").to_str().unwrap().to_string(),
        f.0.join("gone.bin").to_str().unwrap().to_string(),
    ];
    std::fs::hard_link(&files[0], &files[4]).unwrap();
    let (link, from) = reader();
    let ask = |job: u32, depth: Depth| {
        link.search(job, Job { prints: Some(depth), files: files.clone(), ..Default::default() });
        let mut all: Vec<_> = (0..files.len()).map(|_| None).collect();
        loop {
            let p = from.recv_timeout(Duration::from_secs(60)).expect("no answer");
            p.hits.into_iter().for_each(|h| all[h.file as usize] = h.print);
            if p.over {
                assert_eq!((p.done, p.problems.iter().sum::<u32>()), (files.len(), 1));
                return all;
            }
        }
    };
    let start = ask(1, Depth::Start);
    let digest = |p: &Option<findr_core::read::Print>| p.as_ref().unwrap().digest;
    assert!(digest(&start[0]) == digest(&start[1]) && digest(&start[0]) != digest(&start[3]) && start[5].is_none());
    // the second time from what was kept
    for job in [2, 3] {
        let all = ask(job, Depth::Whole);
        assert!(digest(&all[0]) != digest(&all[1]) && digest(&all[0]) == digest(&all[2]));
        let file = |k: usize| all[k].as_ref().unwrap().file;
        assert!(file(0) == file(4) && file(0) != file(2) && file(0).1 != 0);
        assert_eq!(all[0].as_ref().unwrap().size, 3_000_001);
        // SHA-256 of "abc", from the standard
        assert_eq!(digest(&all[3])[..4], [0xBA, 0x78, 0x16, 0xBF]);
    }
}

#[test]
fn goes_on_when_the_process_dies() {
    let f = Folder::new("dies");
    let text = "some words ".repeat(20_000);
    let files: Vec<String> =
        (0..1500).map(|i| f.file(&format!("{i}.txt"), if i % 3 == 0 { "zebra" } else { &text })).collect();
    let (link, from) = reader();
    link.search(1, Job { main: "txt".into(), text: "zebra".into(), files, ..Default::default() });
    let first = from.recv_timeout(Duration::from_secs(30)).unwrap();
    assert!(!first.over, "too fast to test this");
    let me = std::process::id();
    let kill = format!("Get-CimInstance Win32_Process -Filter 'ParentProcessId={me}' | Where-Object Name -eq findr.exe | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force; 'killed' }}");
    let out = Command::new("powershell").args(["-NoProfile", "-Command", &kill]).output().unwrap();
    let killed = String::from_utf8_lossy(&out.stdout).contains("killed");
    let (mut hits, last) = wait(&from, 1);
    hits.extend(first.hits.iter().map(|h| h.file));
    hits.sort_unstable();
    hits.dedup();
    println!("killed in time: {killed}, {} files, problems {:?}", last.done, last.problems);
    assert_eq!(hits, (0..1500).filter(|i| i % 3 == 0).collect::<Vec<u32>>());
}

/// What is found in real files, each in a job of its own, with the rights the reader has in the app:
/// `FINDR_TEST_FILES=folder FINDR_TEST_TEXT="some words" cargo test files_of_a_folder -- --ignored --nocapture`.
#[test]
#[ignore = "needs a folder with files"]
fn files_of_a_folder() {
    let dir = std::env::var("FINDR_TEST_FILES").expect("FINDR_TEST_FILES is not set");
    let text = std::env::var("FINDR_TEST_TEXT").unwrap_or_default();
    let mut files: Vec<String> =
        std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path().to_str().unwrap().to_string()).collect();
    files.sort();
    let (link, from) = reader();
    for (i, f) in files.iter().enumerate() {
        let name = f.rsplit('\\').next().unwrap();
        let t = std::time::Instant::now();
        link.search(i as u32 + 1, Job { text: text.clone(), files: vec![f.clone()], ..Default::default() });
        let (hits, last) = wait(&from, i as u32 + 1);
        println!("{name:24} {:3} hits, {:4} ms, problems {:?}", hits.len(), t.elapsed().as_millis(), last.problems);
    }
}
