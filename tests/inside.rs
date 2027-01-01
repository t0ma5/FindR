//! Starts the real reader process and looks inside files that are made for it.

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
    let job = |text: &str| Job { main: "txt".into(), text: text.into(), files: files.clone() };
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
fn goes_on_when_the_process_dies() {
    let f = Folder::new("dies");
    let text = "some words ".repeat(20_000);
    let files: Vec<String> =
        (0..1500).map(|i| f.file(&format!("{i}.txt"), if i % 3 == 0 { "zebra" } else { &text })).collect();
    let (link, from) = reader();
    link.search(1, Job { main: "txt".into(), text: "zebra".into(), files });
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
        link.search(i as u32 + 1, Job { main: String::new(), text: text.clone(), files: vec![f.clone()] });
        let (hits, last) = wait(&from, i as u32 + 1);
        println!("{name:24} {:3} hits, {:4} ms, problems {:?}", hits.len(), t.elapsed().as_millis(), last.problems);
    }
}
