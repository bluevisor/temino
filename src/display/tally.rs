//! How many tests of a run are done, or steps of a build that counts them, from
//! what it writes. That works when it
//! writes to a file, as Claude Code's own commands do; what goes into a pipe is
//! seen by nobody else. Only numbers are kept.

use std::ffi::{c_int, c_void};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

/// As much as is read at a time, and of a line that does not end.
const PIECE: u64 = 4 << 20;
const LINE: usize = 64 << 10;

#[derive(Default, Debug)]
pub struct Tally {
    tool: &'static str,
    file: Option<File>,
    rest: Vec<u8>,
    done: usize,
    failed: usize,
    /// As announced by the tool so far.
    total: usize,
    /// Done before the part of the run that is going on: cargo runs a program for
    /// each crate and says at the end of each how it went.
    before: (usize, usize),
}

impl Tally {
    /// Of a process whose output can be read; `started` in ms.
    pub fn of(pid: i32, tool: &'static str, started: i64) -> Option<Tally> {
        let (path, adds) = output(pid)?;
        let mut file = File::open(path).ok()?;
        let meta = file.metadata().ok().filter(std::fs::Metadata::is_file)?;
        // Several commands may write to one file: what was there before is not this
        // run's. A file it does not add to was emptied for it.
        let made = meta.created().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64;
        if adds && made + 1_000 < started {
            file.seek(SeekFrom::Start(meta.size())).ok()?;
        }
        Some(Tally { tool, file: Some(file), ..Default::default() })
    }

    /// One that heard this.
    #[cfg(test)]
    pub fn heard(tool: &'static str, text: &str) -> Tally {
        let mut t = Tally { tool, ..Default::default() };
        t.hear(text.as_bytes());
        t
    }

    /// Reads what is new; with `all`, to the end.
    pub fn read(&mut self, all: bool) {
        loop {
            let Some(file) = &mut self.file else { return };
            let mut new = Vec::new();
            if file.take(PIECE).read_to_end(&mut new).is_err() {
                self.file = None;
                return;
            }
            self.hear(&new);
            if !all || (new.len() as u64) < PIECE {
                return;
            }
        }
    }

    fn hear(&mut self, new: &[u8]) {
        self.rest.extend_from_slice(new);
        let Some(end) = self.rest.iter().rposition(|b| *b == b'\n' || *b == b'\r') else {
            if self.rest.len() > LINE {
                self.rest.clear();
            }
            return;
        };
        let rest = self.rest.split_off(end + 1);
        let whole = std::mem::replace(&mut self.rest, rest);
        for line in String::from_utf8_lossy(&whole).split(['\n', '\r']) {
            self.line(&plain(line));
        }
    }

    /// Finished ones, with those of a row of dots that is still growing.
    pub fn done(&self) -> usize {
        let dots = match self.tool {
            "cargo test" => dots(&String::from_utf8_lossy(&self.rest), ".iF").map_or(0, |d| d.0),
            _ => 0,
        };
        self.done + dots
    }

    pub fn failed(&self) -> usize {
        self.failed
    }

    /// 0 when the tool has not said.
    pub fn total(&self) -> usize {
        self.total
    }

    fn add(&mut self, done: usize, failed: usize) {
        self.done += done;
        self.failed += failed;
    }

    fn line(&mut self, line: &str) {
        let t = line.trim();
        match self.tool {
            "cargo test" | "deno test" => {
                if let Some(n) = between(t, "running ", " test") {
                    self.total += n;
                } else if let Some(sums) = t.strip_prefix("test result: ") {
                    let of = |what: &str| before(sums, what).unwrap_or(0);
                    let failed = of(" failed");
                    self.done = self.before.0 + of(" passed") + failed + of(" ignored") + of(" measured");
                    self.failed = self.before.1 + failed;
                    self.before = (self.done, self.failed);
                } else if let Some((_, how)) = t.rsplit_once(" ... ") {
                    let failed = how.starts_with("FAILED");
                    if failed || how.starts_with("ok") || how.starts_with("ignored") {
                        self.add(1, failed.into());
                    }
                } else if t.ends_with(" --- FAILED") {
                    self.add(1, 1);
                } else if let Some((done, failed)) = dots(t, ".iF") {
                    self.add(done, failed);
                }
            }
            // [12/340] and what it is at
            "swift build" | "ninja" | "cmake" => {
                let Some((step, _)) = t.strip_prefix('[').and_then(|s| s.split_once(']')) else { return };
                let Some((done, all)) = step.split_once('/') else { return };
                if let (Ok(done), Ok(all)) = (done.trim().parse(), all.trim().parse()) {
                    (self.done, self.total) = (done, all);
                }
            }
            "cargo nextest" => {
                if let Some(n) = between(t, "Starting ", " test") {
                    self.total = n;
                } else if t.starts_with("PASS [") {
                    self.add(1, 0);
                } else if t.starts_with("FAIL [") {
                    self.add(1, 1);
                }
            }
            "xcodebuild test" | "swift test" => {
                let old = t.starts_with("Test Case '") || t.starts_with("Test case '");
                let new = ["✔ Test ", "✘ Test "].iter().any(|s| t.starts_with(s)) && !t.contains(" Test run with ");
                let how = |word: &str| {
                    (old && t.contains(&format!("' {word}"))) || (new && t.contains(&format!(" {word} after ")))
                };
                if how("passed") || how("skipped") {
                    self.add(1, 0);
                } else if how("failed") {
                    self.add(1, 1);
                }
            }
            "vitest" | "jest" => {
                if let Some(sums) = t.strip_prefix("Tests").filter(|s| s.starts_with([':', ' '])) {
                    let all =
                        before(sums, " total").or_else(|| between(&sums[sums.rfind('(').unwrap_or(0)..], "(", ")"));
                    if let Some(all) = all {
                        (self.done, self.total) = (all, all);
                        self.failed = before(sums, " failed").unwrap_or(0);
                    }
                } else if t.starts_with(['✓', '❯', '×', '✕', '√']) {
                    let count = t.rfind('(').and_then(|at| between(&t[at..], "(", " test"));
                    let bad = t.starts_with(['×', '✕']);
                    match count {
                        Some(n) => self.add(n, before(t, " failed").unwrap_or(0)),
                        None if self.tool == "jest" || t.contains(" > ") => self.add(1, bad.into()),
                        None => {}
                    }
                }
            }
            "playwright" => {
                let mark = |marks: &[&str]| {
                    let next = marks.iter().find_map(|m| t.strip_prefix(m));
                    next.is_some_and(|s| s.starts_with(' ') && s.trim_start().starts_with(|c: char| c.is_ascii_digit()))
                };
                if let Some(n) = between(t, "Running ", " test") {
                    self.total = n;
                } else if let Some(n) = between(t, "[", "/") {
                    self.done = self.done.max(n);
                } else if mark(&["✓", "ok", "-"]) {
                    self.add(1, 0);
                } else if mark(&["✘", "x"]) {
                    self.add(1, 1);
                } else if let Some((done, failed)) = dots(t, "·°±×FT") {
                    self.add(done, failed);
                }
            }
            "pytest" => {
                if let Some(n) = between(t, "collected ", " item") {
                    self.total = before(t, " selected").unwrap_or(n);
                } else if let Some((part, _)) = t.rsplit_once('[').filter(|p| p.1.ends_with("%]")) {
                    let last = part.split_whitespace().last().unwrap_or("");
                    if let Some((done, failed)) = dots(last, ".sxXFE") {
                        self.add(done, failed);
                    } else if matches!(last, "PASSED" | "SKIPPED" | "XFAIL" | "XPASS") {
                        self.add(1, 0);
                    } else if matches!(last, "FAILED" | "ERROR") {
                        self.add(1, 1);
                    }
                }
            }
            "flutter test" | "dart test" => {
                // 00:03 +14 ~1 -2: what it is at
                let Some((time, sums)) = t.split_once(" +") else { return };
                if time.len() < 5 || !time.chars().all(|c| c.is_ascii_digit() || c == ':') {
                    return;
                }
                let sums = sums.split(':').next().unwrap_or("");
                let mut parts = sums.split(' ');
                let passed: usize = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
                let (mut skipped, mut failed) = (0, 0);
                for part in parts {
                    let number = part.get(1..).and_then(|n| n.parse().ok()).unwrap_or(0);
                    match part.chars().next() {
                        Some('~') => skipped = number,
                        Some('-') => failed = number,
                        _ => {}
                    }
                }
                (self.done, self.failed) = (passed + skipped + failed, failed);
            }
            "go test" | "bun test" => {
                let starts = |any: &[&str]| any.iter().any(|s| t.starts_with(s));
                if starts(&["--- PASS: ", "--- SKIP: ", "(pass) ", "(skip) "]) {
                    self.add(1, 0);
                } else if starts(&["--- FAIL: ", "(fail) "]) {
                    self.add(1, 1);
                }
            }
            "node --test" => {
                if line.starts_with("ok ") || line.starts_with("✔ ") {
                    self.add(1, 0);
                } else if line.starts_with("not ok ") || line.starts_with("✖ ") {
                    self.add(1, 1);
                }
            }
            _ => {}
        }
    }
}

/// Without the codes that color it.
fn plain(line: &str) -> String {
    let mut parts = line.split("\x1b[");
    let first = parts.next().unwrap_or("").to_owned();
    parts.fold(first, |all, part| {
        let end = part.find(|c: char| c.is_ascii_alphabetic()).map_or(part.len(), |at| at + 1);
        all + &part[end..]
    })
}

/// The number between the two, at the start of a line.
fn between(line: &str, start: &str, end: &str) -> Option<usize> {
    let rest = line.strip_prefix(start)?;
    rest[..rest.find(end)?].parse().ok()
}

/// The number right before a word.
fn before(line: &str, word: &str) -> Option<usize> {
    let part = &line[..line.find(word)?];
    let digits = part.len() - part.bytes().rev().take_while(u8::is_ascii_digit).count();
    part[digits..].parse().ok()
}

/// A row of marks, one for each test, and how many of them are failures (the
/// capital F, E and T, and ×). It may end in a count, `88/540`.
fn dots(line: &str, marks: &str) -> Option<(usize, usize)> {
    let mut words = line.split_whitespace();
    let row = words.next()?;
    let count = words.next().is_none_or(|w| w.contains('/') && w.chars().all(|c| c.is_ascii_digit() || c == '/'));
    if !count || words.next().is_some() || !row.chars().all(|c| marks.contains(c)) {
        return None;
    }
    Some((row.chars().count(), row.chars().filter(|c| "FET×".contains(*c)).count()))
}

/// The file a process writes its output to, and whether it adds to what is there.
/// None for a pipe or a terminal.
fn output(pid: i32) -> Option<(PathBuf, bool)> {
    let (path, flags) = file(pid, 1)?;
    (!path.starts_with("/dev")).then_some((path, flags & libc::O_APPEND as u32 != 0))
}

/// The files a process has open.
pub fn files(pid: i32) -> Vec<PathBuf> {
    // Far more than a program has open; what is past it is left out.
    let mut all: Vec<libc::proc_fdinfo> = Vec::with_capacity(4096);
    let room = (all.capacity() * size_of::<libc::proc_fdinfo>()) as c_int;
    // SAFETY: told how much room there is, and says how much of it was filled.
    unsafe {
        let got = libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, all.as_mut_ptr().cast(), room);
        all.set_len(usize::try_from(got).unwrap_or(0) / size_of::<libc::proc_fdinfo>());
    }
    let kind = libc::PROX_FDTYPE_VNODE as u32;
    all.iter().filter(|f| f.proc_fdtype == kind).filter_map(|f| Some(file(pid, f.proc_fd)?.0)).collect()
}

/// What an open file is called, and how it was opened. None if it is no file.
fn file(pid: i32, number: c_int) -> Option<(PathBuf, u32)> {
    #[repr(C)]
    struct Info {
        flags: u32,
        status: u32,
        offset: i64,
        kind: i32,
        guard: u32,
        file: libc::vnode_info_path,
    }
    const PATH: c_int = 2; // PROC_PIDFDVNODEPATHINFO
    let size = size_of::<Info>() as c_int;
    // SAFETY: plain numbers and text, valid as zeros; used only when all was filled.
    let info = unsafe {
        let mut info: Info = std::mem::zeroed();
        let got = libc::proc_pidfdinfo(pid, number, PATH, (&raw mut info).cast::<c_void>(), size);
        (got == size).then_some(info)?
    };
    let path: Vec<u8> = info.file.vip_path.iter().flatten().take_while(|c| **c != 0).map(|c| *c as u8).collect();
    let path = PathBuf::from(String::from_utf8(path).ok()?);
    path.is_absolute().then_some((path, info.flags))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Done, failed and announced, however the text arrives.
    fn count(tool: &'static str, text: &str) -> (usize, usize, usize) {
        let whole = Tally::heard(tool, text);
        let mut bytes = Tally { tool, ..Default::default() };
        text.as_bytes().iter().for_each(|b| bytes.hear(&[*b]));
        let of = |t: &Tally| (t.done(), t.failed(), t.total());
        assert_eq!(of(&whole), of(&bytes));
        of(&whole)
    }

    #[test]
    fn cargo_with_names_and_with_dots() {
        let names = "running 3 tests\ntest a::b ... ok\ntest c ... FAILED\n";
        assert_eq!(count("cargo test", names), (2, 1, 3));
        let ended = format!("{names}test d ... ignored\n\nfailures:\n\ntest result: FAILED. 1 passed; 1 failed; 1 ignored; 0 measured; 9 filtered out; finished in 1s\n");
        assert_eq!(count("cargo test", &ended), (3, 1, 3));
        assert_eq!(count("cargo test", &format!("{ended}\nrunning 2 tests\ntest x ... ok\n")), (4, 1, 5));
        assert_eq!(count("cargo test", "\nrunning 8 tests\n..i. 4/8\n.."), (6, 0, 8));
        assert_eq!(count("cargo test", "\nrunning 8 tests\n..\na::b --- FAILED\n."), (4, 1, 8));
        assert_eq!(
            count(
                "cargo nextest",
                "    Starting 5 tests across 2 binaries\n        PASS [ 0.01s] a b\n        FAIL [ 0.01s] a c\n"
            ),
            (2, 1, 5)
        );
    }

    #[test]
    fn apples_tools() {
        let old = "Test Suite 'All tests' started\nTest Case '-[A b]' started.\nTest Case '-[A b]' passed (0.1 seconds).\nTest case 'A.c()' failed on 'iPhone' (0.2 seconds)\nTest Suite 'All tests' passed at x\n";
        assert_eq!(count("xcodebuild test", old), (2, 1, 0));
        let new = "◇ Test a() started.\n✔ Test a() passed after 0.001 seconds.\n✘ Test b() failed after 0.1 seconds with 1 issue.\n✔ Suite S passed after 0.1 seconds.\n✔ Test run with 2 tests passed after 0.1 seconds.\n";
        assert_eq!(count("swift test", new), (2, 1, 0));
    }

    #[test]
    fn tools_of_the_web() {
        let files = " \x1b[32m✓\x1b[39m src/a.test.ts (12 tests) 5ms\n ❯ src/b.test.ts (3 tests | 1 failed) 8ms\n   × b > does it 3ms\n";
        assert_eq!(count("vitest", " ✓ src/a.test.ts (12 tests) 5ms\n"), (12, 0, 0));
        assert_eq!(
            count(
                "vitest",
                &format!("{files}\n Test Files  1 failed | 1 passed (2)\n      Tests  1 failed | 14 passed (15)\n")
            ),
            (15, 1, 15)
        );
        assert_eq!(
            count("jest", "  ✓ adds (2 ms)\n  ✕ takes away\nTests:       1 failed, 1 passed, 2 total\n"),
            (2, 1, 2)
        );
        assert_eq!(count("playwright", "Running 23 tests using 4 workers\n\n  ✓  1 [chromium] › a.spec.ts:3:1 › a (1s)\n  ✘  2 [chromium] › b\n"), (2, 1, 23));
        assert_eq!(count("playwright", "Running 23 tests using 4 workers\n[1/23] a\n[7/23] b\n"), (7, 0, 23));
        assert_eq!(count("node --test", "✔ a (1ms)\n  ✔ part (1ms)\n✖ b (1ms)\n"), (2, 1, 0));
    }

    #[test]
    fn the_others() {
        assert_eq!(count("swift build", "[0/1] Planning build\n[12/40] Compiling A b.swift\n[x] c\n"), (12, 0, 40));
        assert_eq!(count("pytest", "collected 9 items / 1 deselected / 8 selected\n\ntests/a.py ..F. [ 50%]\ntests/b.py::x PASSED [ 62%]\n"), (5, 1, 8));
        assert_eq!(count("flutter test", "00:00 +0: loading a\r00:03 +14 ~1 -2: b\n"), (17, 2, 0));
        assert_eq!(
            count("go test", "=== RUN   TestA\n--- PASS: TestA (0.00s)\n    --- FAIL: TestB/x (0.00s)\n"),
            (2, 1, 0)
        );
    }

    /// Not a test by itself: the one below runs it as another process.
    #[test]
    fn a_process_that_writes() {
        if std::env::var_os("TEMINO_TEST_TALLY").is_some() {
            std::thread::sleep(std::time::Duration::from_secs(20));
        }
    }

    #[test]
    fn only_what_this_run_wrote_counts() {
        let path = std::env::temp_dir().join(format!("display-tally-{}", std::process::id()));
        std::fs::write(&path, "running 5 tests\ntest old ... ok\n").unwrap();
        let start = |out: std::process::Stdio| {
            let mut c = std::process::Command::new(std::env::current_exe().unwrap());
            let name = "a_process_that_writes";
            c.args(["--nocapture", name]).env("TEMINO_TEST_TALLY", "1").stdout(out).spawn().unwrap()
        };
        let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
        let adding = File::options().append(true).open(&path).unwrap();
        let (mut adds, mut pipes) = (start(adding.into()), start(std::process::Stdio::piped()));
        // As if the file had been made well before.
        let tally = Tally::of(adds.id() as i32, "cargo test", now() + 60_000);
        let none = Tally::of(pipes.id() as i32, "cargo test", now());
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .and_then(|mut f| std::io::Write::write_all(&mut f, b"\ntest new ... ok\n"))
            .unwrap();
        let mut tally = tally.expect("a file can be read");
        tally.read(true);
        for child in [&mut adds, &mut pipes] {
            child.kill().unwrap();
            child.wait().unwrap();
        }
        std::fs::remove_file(&path).unwrap();
        assert!(none.is_none());
        assert_eq!(tally.done(), 1);
    }
}
