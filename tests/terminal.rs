//! Runs the real program in a pretend terminal and plays the user: looks, clicks, resizes, quits.

use std::ffi::CString;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

#[derive(PartialEq, Clone, Copy)]
enum Kind {
    /// Shows images, and can take them from shared memory.
    Local,
    /// Shows images, but is on another machine, so shared memory fails.
    Remote,
    /// Text only.
    Plain,
}

struct Term {
    io: std::fs::File,
    child: Child,
    kind: Kind,
    home: PathBuf,
    pending: Vec<u8>,
    all: Vec<u8>,
    /// Width and height of every image received.
    images: Vec<(usize, usize)>,
}

impl Term {
    fn open(name: &str, kind: Kind, cols: u16, rows: u16, args: &[&str]) -> Term {
        let home = std::env::temp_dir().canonicalize().unwrap().join(format!("whydisk-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        for dir in ["bin", "Pictures", "Movies"] {
            std::fs::create_dir_all(home.join(dir)).unwrap();
        }
        // Stands in for the command that shows things in Finder.
        std::fs::write(home.join("bin/open"), "#!/bin/sh\necho \"$@\" >> \"$HOME/opened\"\n").unwrap();
        Command::new("chmod").arg("+x").arg(home.join("bin/open")).status().unwrap();
        let (mut master, mut slave) = (0, 0);
        let mut size = winsize(cols, rows);
        assert_eq!(unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) }, 0);
        unsafe { libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC) };
        let tty = unsafe { std::fs::File::from_raw_fd(slave) };
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_whydisk"));
        cmd.args(args).env("HOME", &home).env("PATH", format!("{}:/usr/bin:/bin", home.join("bin").display())).env_remove("SSH_CONNECTION").env_remove("XDG_CONFIG_HOME");
        if name == "crash" {
            cmd.env("WHYDISK_TEST_CRASH", "1");
        }
        cmd.stdin(Stdio::from(tty.try_clone().unwrap())).stdout(Stdio::from(tty.try_clone().unwrap())).stderr(Stdio::from(tty));
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                libc::ioctl(0, libc::TIOCSCTTY as libc::c_ulong, 0);
                Ok(())
            })
        };
        Term { child: cmd.spawn().unwrap(), io: unsafe { std::fs::File::from_raw_fd(master) }, kind, home, pending: vec![], all: vec![], images: vec![] }
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        unsafe { libc::ioctl(self.io.as_raw_fd(), libc::TIOCSWINSZ, &winsize(cols, rows)) };
    }

    fn send(&mut self, keys: &str) {
        self.io.write_all(keys.as_bytes()).unwrap();
    }

    /// Read what arrives for up to `ms`. False when the program has closed the terminal.
    fn pump(&mut self, ms: i32) -> bool {
        let mut p = libc::pollfd { fd: self.io.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        if unsafe { libc::poll(&mut p, 1, ms) } <= 0 {
            return true;
        }
        let mut buf = vec![0; 1 << 20];
        match self.io.read(&mut buf) {
            Ok(n) if n > 0 => {
                self.all.extend(&buf[..n]);
                self.pending.extend(&buf[..n]);
            }
            _ => return false,
        }
        while let Some(at) = find(&self.pending, b"\x1b_G") {
            let Some(len) = find(&self.pending[at..], b"\x1b\\") else { break };
            let text = String::from_utf8(self.pending[at + 3..at + len].to_vec()).unwrap();
            self.pending.drain(..at + len + 2);
            self.graphics(&text);
        }
        if let Some(at) = find(&self.pending, b"\x1b[c") {
            self.pending.drain(..at + 3);
            self.send("\x1b[?62;22c");
        }
        true
    }

    fn graphics(&mut self, text: &str) {
        let (head, body) = text.split_once(';').unwrap_or((text, ""));
        let key = |k: &str| head.split(',').find_map(|p| p.strip_prefix(k)?.strip_prefix('='));
        let id = key("i").unwrap_or("0").to_string();
        if key("a") == Some("q") && self.kind != Kind::Plain {
            self.send(&format!("\x1b_Gi={id};OK\x1b\\"));
        }
        if key("a") == Some("T") {
            assert!(self.kind != Kind::Plain, "a text-only terminal was sent an image");
            let (w, h): (usize, usize) = (key("s").unwrap().parse().unwrap(), key("v").unwrap().parse().unwrap());
            if key("t") == Some("s") {
                let name = CString::new(unbase64(body)).unwrap();
                if self.kind == Kind::Remote {
                    return self.send(&format!("\x1b_Gi={id};EBADF:no such shared memory\x1b\\"));
                }
                unsafe {
                    let fd = libc::shm_open(name.as_ptr(), libc::O_RDONLY, 0);
                    assert!(fd >= 0, "the shared image is missing");
                    let mut st: libc::stat = std::mem::zeroed();
                    libc::fstat(fd, &mut st);
                    assert!(st.st_size as usize >= w * h * 4, "the shared image is too short");
                    libc::close(fd);
                    libc::shm_unlink(name.as_ptr());
                }
            }
            self.images.push((w, h));
            self.send(&format!("\x1b_Gi={id};OK\x1b\\"));
        }
    }

    fn until(&mut self, what: &str, done: impl Fn(&Term) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done(self) {
            assert!(Instant::now() < end, "waited too long for: {what}");
            assert!(self.pump(50), "the program ended while waiting for: {what}");
        }
    }

    /// Wait until nothing is drawn any more, then forget what was drawn before.
    fn settle(&mut self) {
        let mut seen = usize::MAX;
        let mut quiet = Instant::now();
        // Longer than the slowest machine takes to draw one sharp frame.
        while quiet.elapsed() < Duration::from_millis(1500) {
            assert!(self.pump(50), "the program ended early");
            if self.all.len() != seen {
                (seen, quiet) = (self.all.len(), Instant::now());
            }
        }
        self.all.clear();
        self.images.clear();
    }

    fn shows(&self, text: &str) -> bool {
        find(&self.all, text.as_bytes()).is_some()
    }

    fn finish(mut self) -> ExitStatus {
        let end = Instant::now() + Duration::from_secs(10);
        let status = loop {
            let open = self.pump(20);
            if let Some(s) = self.child.try_wait().unwrap() {
                while open && self.pump(20) && find(&self.pending, b"\x1b[?1049l").is_none() && Instant::now() < end {}
                break s;
            }
            assert!(Instant::now() < end, "the program did not quit");
        };
        for left_on in ["\x1b[?1003l", "\x1b[?25h", "\x1b[?1049l"] {
            assert!(self.shows(left_on), "the terminal was not put back: {left_on:?}");
        }
        std::fs::remove_dir_all(&self.home).unwrap();
        status
    }
}

impl Drop for Term {
    fn drop(&mut self) {
        let _ = self.child.kill();
        // macOS keeps a program that is ending until its last output has been read.
        while matches!(self.child.try_wait(), Ok(None)) {
            let mut p = libc::pollfd { fd: self.io.as_raw_fd(), events: libc::POLLIN, revents: 0 };
            if unsafe { libc::poll(&mut p, 1, 20) } > 0 {
                let _ = self.io.read(&mut vec![0; 1 << 20]);
            }
        }
    }
}

fn winsize(cols: u16, rows: u16) -> libc::winsize {
    libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: cols * 14, ws_ypixel: rows * 28 }
}

fn find(all: &[u8], part: &[u8]) -> Option<usize> {
    all.windows(part.len()).position(|w| w == part)
}

fn unbase64(s: &str) -> Vec<u8> {
    let (mut out, mut bits, mut n) = (vec![], 0u32, 0);
    for c in s.bytes().filter(|&c| c != b'=') {
        let v = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/".iter().position(|&a| a == c).unwrap();
        (bits, n) = (bits << 6 | v as u32, n + 6);
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    out
}

/// The size of a sharp chart in a 104 by 63 pane: 96 columns of 14 pixels.
const SHARP: (usize, usize) = (1344, 1344);

#[test]
fn opens_explores_and_shows_folders_in_finder() {
    let mut t = Term::open("local", Kind::Local, 104, 63, &["view", "--demo"]);
    t.until("the guided tour", |t| t.shows("AI tools") && t.images.len() > 8 && t.images.last() == Some(&SHARP));
    t.send("\x1b[B"); // any key ends the tour
    t.settle();
    for _ in 0..40 {
        t.pump(50);
    }
    assert_eq!(t.images.len(), 0, "nothing should be drawn while nothing happens");

    t.send("\x1b[<35;20;52Mo"); // point at the first group, which is not one folder
    t.until("an explanation", |t| t.shows("isn't one folder"));
    t.settle();
    t.send("\x1b[<35;2"); // half of a message about the mouse...
    t.pump(200);
    t.send("0;57M\x1b[B"); // ...and the rest: the sixth group. One down from there is "Your files".
    t.until("Your files", |t| t.shows("Your files"));
    t.settle();
    t.send("\r");
    t.until("the zoom", |t| t.shows("Everything › Your files") && t.images.len() > 3 && t.images.last() == Some(&SHARP));
    t.settle();
    t.send("\x1b[Bo");
    t.until("Finder", |t| t.shows("Showing in Finder: ~/Pictures"));
    assert_eq!(std::fs::read_to_string(t.home.join("opened")).unwrap(), format!("-R {}/Pictures\n", t.home.display()));
    t.settle();
    t.send("\x1b[<2;20;53M\x1b[<2;20;53m"); // right-click the second row of the list
    t.until("Finder again", |t| t.shows("Showing in Finder: ~/Movies"));
    t.send("\x1b[B\x1b[B\x1b[Bo"); // something that has been deleted since the scan
    t.until("a missing folder", |t| t.shows("No longer there"));
    t.settle();
    t.send("\x1b"); // a lone Escape goes back
    t.until("the way back", |t| t.shows("Containers and VMs"));
    t.send("q");
    assert!(t.finish().success());
}

#[test]
fn stray_keys_and_a_crash_leave_the_terminal_usable() {
    let mut t = Term::open("stray", Kind::Local, 90, 40, &["view", "--demo", "--still"]);
    t.until("the chart", |t| t.shows("Your files"));
    t.settle();
    t.send("\x1b_Gnever finished"); // the start of a reply whose end never comes
    t.pump(1500);
    t.send("\x1b_"); // Option and "_"
    t.send("q");
    assert!(t.finish().success());

    let t = Term::open("crash", Kind::Local, 90, 40, &["view", "--demo", "--still"]);
    assert!(!t.finish().success(), "it crashed, and finish() checked that the terminal was put back");
}

#[test]
fn falls_back_when_the_terminal_is_on_another_machine() {
    let mut t = Term::open("remote", Kind::Remote, 104, 63, &["view", "--demo", "--still"]);
    t.until("an image in the stream", |t| t.images.last() == Some(&SHARP));
    t.send("q");
    assert!(t.finish().success());
}

#[test]
fn works_without_images_at_any_size() {
    let mut t = Term::open("plain", Kind::Plain, 90, 40, &["view", "--demo", "--still"]);
    t.until("blocks", |t| t.shows("▀") && t.shows("Your files"));
    for (cols, rows) in [(30, 8), (1, 1), (200, 14), (45, 90)] {
        t.settle();
        t.resize(cols, rows);
        t.until("the new size", |t| !t.all.is_empty());
    }
    t.settle();
    t.resize(43, 40);
    t.until("the advice", |t| t.shows("Make this pane bigger"));
    t.resize(90, 40);
    t.until("the chart again", |t| t.shows("▀"));
    unsafe { libc::kill(t.child.id() as i32, libc::SIGTERM) };
    let s = t.finish();
    assert!(s.success() && s.signal().is_none(), "it should tidy up before it stops");
}

fn whydisk(home: &std::path::Path, args: &[&str]) -> (bool, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_whydisk")).args(args).env("HOME", home).env_remove("XDG_CONFIG_HOME").stdin(Stdio::null()).output().unwrap();
    (o.status.success(), String::from_utf8(o.stdout).unwrap(), String::from_utf8(o.stderr).unwrap())
}

#[test]
fn commands_answer_or_explain() {
    let home = std::env::temp_dir().join(format!("whydisk-cli-{}", std::process::id()));
    std::fs::create_dir_all(home.join(".config/whydisk")).unwrap();
    for (args, says) in [
        (&["--last"][..], "no saved scan yet"), (&["ls", "/"], "no saved scan yet"), (&["view"], "needs a terminal"),
        (&["ls"], "ls needs a folder"), (&["--lst"], "unknown option"), (&["wat"], "unknown command"), (&["skill"], "skill install"), (&["spare"], "no saved scan yet"), (&["ls", "/", "-n", "x"], "-n needs a number"),
        (&["view", "--demo"], "needs a terminal"), (&["ls", "/usr/bin", "--demo"], "another volume"),
    ] {
        let (ok, out, err) = whydisk(&home, args);
        assert!(!ok && out.is_empty() && err.contains(says), "{args:?}: {err}");
    }
    let (ok, out, _) = whydisk(&home, &["--demo", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let sum: u64 = v["groups"].as_array().unwrap().iter().map(|g| g["size"].as_u64().unwrap()).sum();
    assert!(ok && sum.abs_diff(v["disk"]["used"].as_u64().unwrap()) < 1 << 20, "the groups should add up to the used space");
    std::fs::write(home.join(".config/whydisk/config.toml"), "[[group]]\nname = \"Film club\"\npaths = [\"~/Movies\"]\n").unwrap();
    assert!(whydisk(&home, &["--demo"]).1.contains("Film club"));
    assert!(whydisk(&home, &["spare", "--demo"]).1.contains("~/code/game-engine/target"));
    std::fs::write(home.join(".config/whydisk/config.toml"), "keep = [\"~/code/GAME-*\", \"~/nope\"]\n").unwrap();
    let kept = whydisk(&home, &["spare", "--demo"]).1;
    assert!(!kept.contains("game-engine") && kept.contains("Left out: 28.8 GB") && kept.contains("keep ~/nope, but there is no such"), "{kept}");
    std::fs::write(home.join(".config/whydisk/config.toml"), "[[group]]\nname = 3\n").unwrap();
    assert!(whydisk(&home, &["--demo"]).2.contains("line 2"));
    std::fs::remove_dir_all(&home).unwrap();
}
