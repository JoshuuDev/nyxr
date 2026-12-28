//! What went on lately, for finding out what is wrong: requests, errors and lost
//! connections. It is kept only when a switch in Settings, About asks for it, and
//! never holds the session, what people wrote or what was looked for.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;

/// How far back a report goes, in seconds, and how many lines that may be.
const BACK: i64 = 300;
const LINES: usize = 2000;
/// How large the file gets before it makes way for a new one. One old one is kept.
const FULL: u64 = 1 << 20;

/// Whether anyone wants to know. Asked first, so that nothing is done otherwise.
static ON: AtomicBool = AtomicBool::new(false);
static TRACE: Mutex<Trace> = Mutex::new(Trace::new());

struct Trace {
    /// For the next report.
    recent: Option<VecDeque<(i64, String)>>,
    file: Option<(File, u64)>,
    path: PathBuf,
}

impl Trace {
    const fn new() -> Trace {
        Trace { recent: None, file: None, path: PathBuf::new() }
    }

    fn keep(&mut self, on: bool) {
        if on {
            self.recent.get_or_insert_default();
        } else {
            self.recent = None;
        }
    }

    fn write_to(&mut self, path: Option<PathBuf>) -> std::io::Result<()> {
        let Some(path) = path else {
            self.file = None;
            return Ok(());
        };
        if self.file.is_none() || self.path != path {
            self.file = Some(open(&path)?);
            self.path = path;
        }
        Ok(())
    }

    fn add(&mut self, now: i64, text: &str) {
        // One line each, whatever is in it.
        let line = format!("{} {}\n", stamp(now), text.replace(char::is_control, " "));
        if self.file.as_ref().is_some_and(|f| f.1 + line.len() as u64 > FULL) {
            self.file = None;
            if std::fs::rename(&self.path, older(&self.path)).is_ok() {
                self.file = open(&self.path).ok();
            }
        }
        if let Some((f, size)) = &mut self.file {
            // Written at once, so that a crash doesn't take it along.
            if f.write_all(line.as_bytes()).is_ok() {
                *size += line.len() as u64;
            }
        }
        if let Some(recent) = &mut self.recent {
            while recent.len() >= LINES || recent.front().is_some_and(|l| l.0 < now - BACK) {
                recent.pop_front();
            }
            recent.push_back((now, line));
        }
    }

    fn recent(&self, now: i64) -> String {
        let lines = self.recent.iter().flatten().filter(|l| l.0 >= now - BACK);
        lines.map(|l| l.1.as_str()).collect()
    }
}

fn older(path: &Path) -> PathBuf {
    path.with_extension("old.log")
}

/// Opens the file to add to it, and says how long it is.
fn open(path: &Path) -> std::io::Result<(File, u64)> {
    if let Some(dir) = path.parent() {
        crate::os::own_dir(dir)?;
    }
    if !path.exists() {
        crate::os::private_file(path)?;
    }
    let f = std::fs::OpenOptions::new().append(true).open(path)?;
    let size = f.metadata()?.len();
    Ok((f, size))
}

/// Such as `2026-12-28 09:43:07`.
pub fn stamp(secs: i64) -> String {
    let (_, h, m, day, month, year) = crate::local(secs);
    format!("{year}-{:02}-{day:02} {h:02}:{m:02}:{:02}", month + 1, secs.rem_euclid(60))
}

fn file() -> PathBuf {
    crate::cache_dir().join("debug.log")
}

/// Follows the two switches: the file, and the last minutes for a report.
pub fn set(log: bool, recent: bool) -> std::io::Result<()> {
    let mut t = TRACE.lock().unwrap_or_else(|e| e.into_inner());
    let fresh = log && t.file.is_none();
    t.keep(recent);
    let done = t.write_to(log.then(file));
    ON.store(t.file.is_some() || recent, Relaxed);
    if fresh && done.is_ok() {
        t.add(crate::now(), &format!("nyxr {} on {}", crate::updates::VERSION, crate::os::NAME));
    }
    done
}

/// Notes something. What it says is only worked out when it is wanted.
pub fn note(text: impl FnOnce() -> String) {
    if ON.load(Relaxed) {
        let text = text();
        TRACE.lock().unwrap_or_else(|e| e.into_inner()).add(crate::now(), &text);
    }
}

pub fn recent() -> String {
    TRACE.lock().unwrap_or_else(|e| e.into_inner()).recent(crate::now())
}

/// Has a crash say where it was. What it says itself may quote something private.
pub fn crashes() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        // The crash may have been in here.
        if let (true, Ok(mut t)) = (ON.load(Relaxed), TRACE.try_lock()) {
            let at = p.location().map_or(String::new(), |l| format!(" at {}:{}", l.file(), l.line()));
            t.add(crate::now(), &format!("crashed{at}"));
        }
        usual(p);
    }));
}

/// A request without what was looked for in it, or any code that lets someone in.
pub fn path(p: &str) -> String {
    let (p, query) = p.split_once('?').map_or((p, false), |p| (p.0, true));
    let mut out = String::new();
    for s in p.split('/').skip(1) {
        out.push('/');
        let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        if !s.strip_prefix('@').unwrap_or(s).chars().all(plain) {
            out.push('…');
            continue;
        }
        out += s;
        // What comes after these is a code or a name.
        if matches!(s, "invites" | "gifts" | "handoff" | "reactions" | "connections") && !p.ends_with(s) {
            out += "/…";
            break;
        }
    }
    out + if query { "?…" } else { "" }
}

/// Fluxer's name for an event or an error, or nothing if it is something else.
pub fn name(s: &str) -> &str {
    let plain = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_';
    if s.len() <= 64 && s.chars().all(plain) {
        s
    } else {
        "…"
    }
}

/// Why something failed, unless that quotes an address.
pub fn why(e: &str) -> Cow<'_, str> {
    if e.contains('/') {
        "a problem with an address".into()
    } else {
        e.chars().take(200).collect::<String>().into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_leave_out_what_is_private() {
        for (p, says) in [
            ("/channels/12/messages?limit=50&before=9", "/channels/12/messages?…"),
            ("/users/@me/settings", "/users/@me/settings"),
            ("/gifs/search?q=secret", "/gifs/search?…"),
            ("/invites/letmein", "/invites/…"),
            ("/guilds/3/invites", "/guilds/3/invites"),
            ("/gifts/abc", "/gifts/…"),
            ("/auth/handoff/abcd-1234/status", "/auth/handoff/…"),
            ("/channels/1/messages/2/reactions/%F0%9F%98%80/@me", "/channels/1/messages/2/reactions/…"),
            ("/users/@me/connections/domain/mine.example", "/users/@me/connections/…"),
            ("/webhooks/5/aB_c", "/webhooks/5/…"),
        ] {
            assert_eq!(path(p), says);
        }
        assert_eq!(name("SOUNDBOARD_SOUNDS"), "SOUNDBOARD_SOUNDS");
        assert_eq!(name("hello there"), "…");
        assert_eq!(why("Connection refused (os error 111)"), "Connection refused (os error 111)");
        assert!(!why("bad uri: https://x.example/secret").contains("secret"));
    }

    #[test]
    fn only_the_last_minutes_are_kept() {
        let mut t = Trace::new();
        t.add(1000, "nobody asked");
        assert_eq!(t.recent(1000), "");
        t.keep(true);
        t.add(1000, "old");
        t.add(1000 + BACK, "two\nlines");
        assert_eq!(t.recent(1000 + BACK).lines().count(), 2);
        let later = t.recent(1001 + BACK);
        assert!(later.ends_with(" two lines\n") && !later.contains("old"), "{later}");
        for _ in 0..LINES + 5 {
            t.add(2000, "many");
        }
        assert_eq!(t.recent(2000).lines().count(), LINES);
        t.keep(false);
        assert_eq!(t.recent(2000), "");
    }

    #[test]
    fn the_file_goes_on_and_makes_way() {
        let dir = std::env::temp_dir().join(format!("nyxr-trace-{}", std::process::id()));
        let path = dir.join("debug.log");
        for text in ["first", "second"] {
            let mut t = Trace::new();
            t.write_to(Some(path.clone())).unwrap();
            t.add(1000, text);
        }
        let now = std::fs::read_to_string(&path).unwrap();
        assert!(now.contains("first") && now.contains("second"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let mut t = Trace::new();
        t.write_to(Some(path.clone())).unwrap();
        t.file.as_mut().unwrap().1 = FULL;
        t.add(1000, "third");
        assert!(std::fs::read_to_string(older(&path)).unwrap().contains("second"));
        let now = std::fs::read_to_string(&path).unwrap();
        assert!(now.contains("third") && !now.contains("second"));
        t.write_to(None).unwrap();
        t.add(1000, "fourth");
        assert!(!std::fs::read_to_string(&path).unwrap().contains("fourth"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
