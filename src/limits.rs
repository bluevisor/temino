//! Size limits on everything read from outside: what a peer, a program in
//! a pane, a server or a file a program controls sends this app. Each was
//! once found unbounded on its own (a message that never ended, an image
//! sent in chunks forever, a request line with no newline); the limits
//! live here, named, and the types below make a read without one awkward
//! to write: a `Bounded` buffer refuses what would take it past its limit,
//! and the readers stop at theirs instead of reading to the end.
//!
//! Trusted local files the user writes (settings, themes, key bindings)
//! are read as they are.

use std::io::{BufRead, Read};
use std::ops::Deref;
use std::path::Path;
use std::process::{Child, ExitStatus};

// ---- The limits ----------------------------------------------------------

/// One end-to-end (Noise) message put back together from its pieces: a
/// phone's paste, a screen's state. relay/public/noise.js keeps the same.
pub const NOISE_MESSAGE: usize = 16 << 20;
/// One WebSocket message from a client on this network before it has
/// proven the token: a hello is a few hundred bytes.
pub const REMOTE_HELLO: usize = 64 << 10;
/// One WebSocket message from a client that has: the same as an
/// end-to-end message, which is what a phone sends through the relay.
pub const REMOTE_MESSAGE: usize = NOISE_MESSAGE;
/// One WebSocket message from the relay: Cloudflare delivers no more than
/// 1 MiB a message (and the relay forwards at most 200 KiB).
pub const RELAY_MESSAGE: usize = 1 << 20;
/// One escape sequence's payload (OSC or APC) the app reads itself: a
/// directory, a notification, a prompt mark.
pub const ESCAPE: usize = 4096;
/// One the terminal reads instead (a title, a hyperlink, a color); longer
/// ones are dropped whole, since its parser gathers them without a limit
/// of its own (and keeps a stack of up to 4,096 titles).
pub const ESCAPE_PASSED: usize = 16 << 10;
/// A clipboard write (OSC 52, base64) a program sends.
pub const CLIPBOARD: usize = 4 << 20;
/// One inline image sequence, base64, and a chunked Kitty image across
/// its chunks.
pub const IMAGE_SEQUENCE: usize = 64 << 20;
/// A decoded image's widest side, in pixels…
pub const IMAGE_SIDE: u32 = 16384;
/// …and the most memory its decoder may take (a small PNG can claim to be
/// huge: the decoder refuses rather than allocating it).
pub const IMAGE_DECODE: u64 = 256 << 20;
/// Kitty images kept by id for later placement, all together, in RGBA
/// bytes; past it the oldest go. Kitty's own quota.
pub const STORED_IMAGES: usize = 320 << 20;
/// The images one block keeps on its lines, all together, in RGBA bytes;
/// past it the oldest placements go.
pub const BLOCK_PICTURES: usize = 256 << 20;
/// One request line on the local API socket: JSON naming a method and its
/// params; nothing real comes near this.
pub const API_LINE: usize = 1 << 20;
/// One answer read back from the running app by `temino` commands: a
/// pane's whole scrollback fits.
pub const API_ANSWER: usize = 64 << 20;
/// One MCP message on `temino mcp`'s stdin.
pub const MCP_LINE: usize = 16 << 20;
/// An agent hook's event on stdin.
pub const HOOK_INPUT: usize = 1 << 20;
/// How deep JSON arrays and objects may nest before the parser refuses
/// rather than overflowing the stack.
pub const JSON_DEPTH: usize = 512;
/// A reply from an AI provider (an answer, or its list of models).
pub const AI_REPLY: usize = 16 << 20;
/// GitHub's answer about the latest release (tens of KiB in practice).
pub const RELEASE_INFO: usize = 4 << 20;
/// An update's download: the app's build for this system.
pub const DOWNLOAD: u64 = 512 << 20;
/// `git status` in a pane's directory, by the git on the shell's PATH
/// (hundreds of thousands of changed files fit).
pub const GIT_STATUS: usize = 16 << 20;
/// A server's error text (curl's stderr), as much as is shown.
pub const ERROR_TEXT: usize = 64 << 10;
/// What a helper program run for the wall display prints: an hour of an
/// agent's work is about 100 KB.
#[cfg(target_os = "macos")]
pub const HELPER_OUTPUT: usize = 4 << 20;
/// A small file another program writes and this app reads for a fact or
/// two: a git HEAD, an agent's session record.
pub const SMALL_FILE: usize = 1 << 20;
/// How much of an agent's transcript is read at a time; a line longer than
/// this (none is) is skipped.
pub const TRANSCRIPT_READ: usize = 16 << 20;
/// Claude Code's own settings file, which grows with every project.
#[cfg(target_os = "macos")]
pub const CLAUDE_CONFIG: usize = 32 << 20;
/// One line of a transcript, for the wall display: a longer one is passed over.
#[cfg(target_os = "macos")]
pub const TRANSCRIPT_LINE: usize = 64 << 20;
/// Text files bigger than this open in the system's app, not the viewer.
pub const VIEWER_TEXT: u64 = 16 << 20;

// ---- A buffer with a limit -----------------------------------------------

/// What reading past a limit returns (as an io::Error, FileTooLarge).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooBig {
    pub limit: usize,
}

impl std::fmt::Display for TooBig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "more than {} bytes", self.limit)
    }
}

impl From<TooBig> for String {
    fn from(error: TooBig) -> String {
        error.to_string()
    }
}

impl From<TooBig> for std::io::Error {
    fn from(error: TooBig) -> std::io::Error {
        std::io::Error::new(std::io::ErrorKind::FileTooLarge, error.to_string())
    }
}

/// Bytes gathered from outside, never more than `limit` of them.
#[derive(Clone, Debug, Default)]
pub struct Bounded {
    data: Vec<u8>,
    limit: usize,
}

impl Bounded {
    pub const fn new(limit: usize) -> Bounded {
        Bounded { data: Vec::new(), limit }
    }

    /// Adds `bytes`, or, when they'd take it past the limit, refuses them
    /// and adds none: what was gathered stays for the caller to drop or
    /// hand on.
    pub fn push(&mut self, bytes: &[u8]) -> Result<(), TooBig> {
        if bytes.len() > self.limit - self.data.len() {
            return Err(TooBig { limit: self.limit });
        }
        self.data.extend_from_slice(bytes);
        Ok(())
    }

    /// For a stream whose kind shows only in its first bytes (an escape
    /// sequence that turns out to carry an image).
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit.max(self.data.len());
    }

    /// What was gathered, leaving it empty (the limit stays).
    pub fn take(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.data)
    }

    pub fn clear(&mut self) {
        self.data.clear();
    }
}

impl Deref for Bounded {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.data
    }
}

// ---- Readers that stop -----------------------------------------------------

/// Everything `reader` has, up to `limit` bytes; more is an error, read no
/// further than one byte past the limit.
pub fn read(reader: impl Read, limit: usize) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    reader.take(limit as u64 + 1).read_to_end(&mut out)?;
    if out.len() > limit {
        return Err(TooBig { limit }.into());
    }
    Ok(out)
}

/// A file someone else writes, up to `limit` bytes: only a regular file,
/// so a path that leads to a device (`/dev/zero`, endless) or a FIFO
/// (which never answers) is refused, not read.
pub fn read_file(path: impl AsRef<Path>, limit: usize) -> std::io::Result<Vec<u8>> {
    let path = path.as_ref();
    if !std::fs::metadata(path)?.is_file() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a regular file"));
    }
    read(std::fs::File::open(path)?, limit)
}

/// `read_file`, as text (invalid UTF-8 replaced).
pub fn read_file_text(path: impl AsRef<Path>, limit: usize) -> std::io::Result<String> {
    read_file(path, limit).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// One line from `reader`, without its ending (`\n` or `\r\n`); Ok(None)
/// at the end. A line of `limit` bytes or more (its newline counted) is an
/// error, its rest left unread: the caller either gives up on the stream
/// or calls `skip_line` to go on after it.
pub fn read_line(reader: &mut impl BufRead, limit: usize) -> std::io::Result<Option<String>> {
    let mut line = String::new();
    let read = reader.by_ref().take(limit as u64).read_line(&mut line)?;
    if read == 0 {
        return Ok(None);
    }
    if read >= limit && !line.ends_with('\n') {
        return Err(TooBig { limit }.into());
    }
    if line.ends_with('\n') {
        line.pop();
        if line.ends_with('\r') {
            line.pop();
        }
    }
    Ok(Some(line))
}

/// One line of a file that's still being written, its newline included, into
/// `line`; the bytes it took up, or 0 where no whole line is left. One over
/// `limit` counts, but leaves `line` empty.
#[cfg(target_os = "macos")]
pub fn read_whole_line(reader: &mut impl BufRead, line: &mut Vec<u8>, limit: usize) -> std::io::Result<usize> {
    line.clear();
    let mut read = reader.by_ref().take(limit as u64).read_until(b'\n', line)?;
    if line.ends_with(b"\n") {
        return Ok(read);
    }
    if read < limit {
        return Ok(0);
    }
    line.clear();
    loop {
        let part = reader.fill_buf()?;
        if part.is_empty() {
            return Ok(0);
        }
        let end = part.iter().position(|&b| b == b'\n');
        let used = end.map_or(part.len(), |at| at + 1);
        reader.consume(used);
        read += used;
        if end.is_some() {
            return Ok(read);
        }
    }
}

/// Reads past the rest of a line `read_line` refused, keeping none of it.
pub fn skip_line(reader: &mut impl BufRead) -> std::io::Result<()> {
    reader.skip_until(b'\n').map(drop)
}

/// A child's exit and output, stdout up to `limit` bytes: past that the
/// child is killed and the read is an error. Its stderr is kept up to
/// ERROR_TEXT, read alongside so neither pipe can fill and stall it.
pub fn output(mut child: Child, limit: usize) -> Result<(ExitStatus, Vec<u8>, Vec<u8>), String> {
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (out, err) = std::thread::scope(|scope| {
        let err = scope.spawn(|| match stderr {
            // Past ERROR_TEXT, the rest is drained and dropped.
            Some(stderr) => {
                let mut kept = Vec::new();
                let mut stderr = stderr;
                let _ = stderr.by_ref().take(ERROR_TEXT as u64).read_to_end(&mut kept);
                let _ = std::io::copy(&mut stderr, &mut std::io::sink());
                kept
            }
            None => Vec::new(),
        });
        let out = stdout.map(|stdout| read(stdout, limit)).transpose();
        if out.is_err() {
            // Stop it writing (and its stderr ending) before waiting on it.
            let _ = child.kill();
        }
        (out, err.join().unwrap_or_default())
    });
    let status = child.wait().map_err(|e| e.to_string())?;
    let out = out.map_err(|e| e.to_string())?.unwrap_or_default();
    Ok((status, out, err))
}

/// A WebSocket that takes no message, and no frame, over `max` bytes
/// (tungstenite's own defaults are 64 MiB and 16 MiB).
pub fn websocket(max: usize) -> tungstenite::protocol::WebSocketConfig {
    tungstenite::protocol::WebSocketConfig::default().max_message_size(Some(max)).max_frame_size(Some(max))
}

/// Raises (or lowers) an open WebSocket's limit: a client gets more room
/// once it has proven who it is.
pub fn set_websocket<S: std::io::Read + std::io::Write>(socket: &mut tungstenite::WebSocket<S>, max: usize) {
    socket.set_config(|config| {
        config.max_message_size = Some(max);
        config.max_frame_size = Some(max);
    });
}

// ---- Sizes from untrusted numbers --------------------------------------------

/// `a * b * …` in bytes, or None when it overflows: dimensions a program
/// gives (an image's width and height) can be anything.
pub fn product(factors: &[usize]) -> Option<usize> {
    factors.iter().try_fold(1usize, |total, &n| total.checked_mul(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn whole_lines_only_and_long_ones_passed_over() {
        let (mut from, mut line) = (&b"ab\nabcdefgh\ncd\nhalf"[..], Vec::new());
        let mut next = || read_whole_line(&mut from, &mut line, 5).map(|n| (n, line.clone())).unwrap();
        assert_eq!(next(), (3, b"ab\n".to_vec()));
        assert_eq!(next(), (9, Vec::new()));
        assert_eq!(next(), (3, b"cd\n".to_vec()));
        assert_eq!(next().0, 0);
    }

    #[test]
    fn a_bounded_buffer_refuses_what_would_take_it_past_its_limit() {
        let mut buffer = Bounded::new(4);
        assert_eq!(buffer.push(b"abc"), Ok(()));
        assert_eq!(buffer.push(b"de"), Err(TooBig { limit: 4 }));
        assert_eq!(&buffer[..], b"abc", "a refused push adds nothing");
        assert_eq!(buffer.push(b"d"), Ok(()));
        assert_eq!(buffer.take(), b"abcd");
        assert!(buffer.is_empty());
        assert_eq!(buffer.push(b"wxyz"), Ok(()), "the limit stays after a take");
    }

    #[test]
    fn a_limit_raised_midway_counts_what_is_there() {
        let mut buffer = Bounded::new(2);
        buffer.push(b"ab").unwrap();
        buffer.set_limit(1);
        assert_eq!(buffer.push(b"c"), Err(TooBig { limit: 2 }), "never below what it holds");
        buffer.set_limit(10);
        assert_eq!(buffer.push(b"cdefghij"), Ok(()));
    }

    #[test]
    fn a_read_stops_one_byte_past_its_limit() {
        assert_eq!(read(&b"hello"[..], 5).unwrap(), b"hello");
        assert!(read(&b"hello!"[..], 5).is_err());
        // An endless source ends in an error, not in all of memory.
        assert!(read(std::io::repeat(b'x'), 1 << 16).is_err());
    }

    #[test]
    fn lines_past_the_limit_are_refused_and_can_be_skipped() {
        let mut lines = std::io::BufReader::new(&b"one\r\ntwo\nthree"[..]);
        assert_eq!(read_line(&mut lines, 100).unwrap().as_deref(), Some("one"));
        assert_eq!(read_line(&mut lines, 100).unwrap().as_deref(), Some("two"));
        assert_eq!(read_line(&mut lines, 100).unwrap().as_deref(), Some("three"));
        assert_eq!(read_line(&mut lines, 100).unwrap(), None);

        let mut text = vec![b'x'; 300];
        text.extend_from_slice(b"\nafter\n");
        let mut lines = std::io::BufReader::new(&text[..]);
        assert!(read_line(&mut lines, 100).is_err());
        skip_line(&mut lines).unwrap();
        assert_eq!(read_line(&mut lines, 100).unwrap().as_deref(), Some("after"));
    }

    #[cfg(unix)]
    #[test]
    fn only_regular_files_are_read() {
        assert!(read_file("/dev/zero", 1 << 20).is_err(), "endless");
        let dir = std::env::temp_dir().join(format!("temino-limits-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("small");
        std::fs::write(&path, "ref: refs/heads/main\n").unwrap();
        assert_eq!(read_file_text(&path, 100).unwrap(), "ref: refs/heads/main\n");
        assert!(read_file(&path, 4).is_err(), "too big");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_child_that_says_too_much_is_stopped() {
        use std::process::{Command, Stdio};
        let spawn = |script: &str| {
            Command::new("sh").args(["-c", script]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap()
        };
        let (status, out, err) = output(spawn("printf hi; printf oops >&2"), 10).unwrap();
        assert!(status.success());
        assert_eq!((&out[..], &err[..]), (&b"hi"[..], &b"oops"[..]));
        // Endless output: killed at the limit, not read to the end.
        assert!(output(spawn("yes"), 1 << 16).is_err());
    }

    #[test]
    fn sizes_from_absurd_dimensions_are_none() {
        assert_eq!(product(&[3, 4, 4]), Some(48));
        assert_eq!(product(&[usize::MAX / 2, 4]), None);
    }
}
