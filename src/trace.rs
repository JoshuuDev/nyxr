//! What went on in the last minutes, for a report about a problem: requests, errors,
//! lost connections and who came to or left voice channels. It is only in memory, and only while the button for such reports is
//! there. It never holds the session, what people wrote or what was looked for.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;

/// How far back a report goes, in seconds, and how many lines that may be.
const BACK: i64 = 300;
const LINES: usize = 2000;

/// Whether anyone wants to know. Asked first, so that nothing is done otherwise.
static ON: AtomicBool = AtomicBool::new(false);
static TRACE: Mutex<Trace> = Mutex::new(Trace(VecDeque::new()));

struct Trace(VecDeque<(i64, String)>);

impl Trace {
    fn add(&mut self, now: i64, text: &str) {
        while self.0.len() >= LINES || self.0.front().is_some_and(|l| l.0 < now - BACK) {
            self.0.pop_front();
        }
        // One line each, whatever is in it.
        self.0.push_back((now, format!("{} {}\n", stamp(now), text.replace(char::is_control, " "))));
    }

    fn recent(&self, now: i64) -> String {
        self.0.iter().filter(|l| l.0 >= now - BACK).map(|l| l.1.as_str()).collect()
    }
}

/// Such as `2026-12-28 09:43:07`.
pub fn stamp(secs: i64) -> String {
    let (_, h, m, day, month, year) = crate::local(secs);
    format!("{year}-{:02}-{day:02} {h:02}:{m:02}:{:02}", month + 1, secs.rem_euclid(60))
}

/// Begins to remember, or stops and forgets.
pub fn set(on: bool) {
    ON.store(on, Relaxed);
    if !on {
        TRACE.lock().unwrap_or_else(|e| e.into_inner()).0 = VecDeque::new();
    }
}

/// Notes something. What it says is only worked out when it is wanted.
pub fn note(text: impl FnOnce() -> String) {
    if ON.load(Relaxed) {
        let text = text();
        TRACE.lock().unwrap_or_else(|e| e.into_inner()).add(crate::now(), &text);
    }
}

/// The last minutes, unless nobody asked to remember them.
pub fn recent() -> Option<String> {
    ON.load(Relaxed).then(|| TRACE.lock().unwrap_or_else(|e| e.into_inner()).recent(crate::now()))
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
        let mut t = Trace(VecDeque::new());
        t.add(1000, "old");
        t.add(1000 + BACK, "two\nlines");
        assert_eq!(t.recent(1000 + BACK).lines().count(), 2);
        let later = t.recent(1001 + BACK);
        assert!(later.ends_with(" two lines\n") && !later.contains("old"), "{later}");
        for _ in 0..LINES + 5 {
            t.add(2000, "many");
        }
        assert_eq!(t.recent(2000).lines().count(), LINES);
    }
}
