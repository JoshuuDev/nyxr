//! Which Fluxer server nyxr belongs to: how its address is written, the session kept for it,
//! and choosing another one. A session is only ever sent to the server that it came from.
use crate::app::*;
use crate::canvas::{Canvas, Rect};
use crate::view::Face;
use std::path::{Path, PathBuf};

pub const OFFICIAL: &str = "https://fluxer.com";

/// The address of another server while it is written, and what is wrong with it.
#[derive(Default)]
pub struct Asked {
    pub q: String,
    error: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Do {
    Ask,
    Use,
    Back,
}

/// Whether a connection to this host stays on the computer.
fn local(host: &str) -> bool {
    let v6 = host.strip_prefix('[').and_then(|h| h.strip_suffix(']'));
    host == "localhost"
        || host.parse::<std::net::Ipv4Addr>().is_ok_and(|a| a.is_loopback())
        || v6.and_then(|h| h.parse::<std::net::Ipv6Addr>().ok()).is_some_and(|a| a.is_loopback())
}

/// Brings an address to the one way of writing it: scheme, host, and the port if it is an
/// unusual one. What follows is left out, so a link into the web app will do too.
pub fn address(typed: &str) -> Result<String, String> {
    const ODD: &str = "That isn't a server address. Write it like chat.example.com.";
    let s = typed.trim().to_lowercase();
    let (scheme, rest) = s.split_once("://").map_or((None, s.as_str()), |(a, b)| (Some(a), b));
    let whole = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // The colons of an IPv6 address are inside brackets.
    let split = match whole.rfind(']') {
        Some(i) => whole.split_at(i + 1),
        None => whole.split_at(whole.find(':').unwrap_or(whole.len())),
    };
    let port = match split.1.strip_prefix(':') {
        Some(p) if p.bytes().all(|b| b.is_ascii_digit()) => Some(p.parse::<u16>().map_err(|_| ODD)?),
        None if split.1.is_empty() => None,
        _ => return Err(ODD.into()),
    };
    let host = match split.0.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        Some(h) => format!("[{}]", h.parse::<std::net::Ipv6Addr>().map_err(|_| ODD)?),
        None => {
            let h = split.0.strip_suffix('.').unwrap_or(split.0);
            let fine = |l: &str| !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
            if port == Some(0) || !h.split('.').all(fine) {
                return Err(ODD.into());
            }
            h.into()
        }
    };
    let scheme = match scheme {
        Some(s @ ("https" | "http")) => s,
        None if local(&host) => "http",
        None => "https",
        _ => return Err(ODD.into()),
    };
    if scheme == "http" && !local(&host) {
        return Err("Without https, others could read your session. Use an https address.".into());
    }
    let usual = if scheme == "https" { 443 } else { 80 };
    let port = port.filter(|p| *p != usual).map_or(String::new(), |p| format!(":{p}"));
    Ok(format!("{scheme}://{host}{port}"))
}

/// The address the way it is shown.
pub fn name(instance: &str) -> &str {
    instance.strip_prefix("https://").unwrap_or(instance)
}

/// A server reached over HTTPS must not send anyone on to an address without it.
pub fn safe(instance: &str, endpoint: &str) -> bool {
    !instance.starts_with("https://") || endpoint.starts_with("https://") || endpoint.starts_with("wss://")
}

/// Every server has a file of its own. No two addresses share one: `+` is in no address.
fn file(instance: &str) -> String {
    let (host, end) = match instance.strip_prefix("http://") {
        Some(h) => (h, "+http"),
        None => (name(instance), ""),
    };
    let (host, port) = match host.rfind(':').filter(|i| !host[*i..].contains(']')) {
        Some(i) => (&host[..i], format!("+{}", &host[i + 1..])),
        None => (host, String::new()),
    };
    // Windows allows no colons in names.
    let host: String = host.chars().map(|c| if c == ':' || c == '/' { '-' } else { c }).collect();
    format!("session-{host}{port}{end}")
}

pub fn token_path(instance: &str) -> PathBuf {
    crate::config_dir().join(file(instance))
}

/// Earlier versions had one session, and didn't note whose it was. The official server
/// keeps it. Any other could be the wrong one, so there it takes signing in once more.
fn adopt(dir: &Path, instance: &str) {
    let old = dir.join("session");
    if !old.exists() {
        return;
    }
    if instance != OFFICIAL || std::fs::rename(&old, dir.join(file(instance))).is_err() {
        let _ = std::fs::remove_file(old);
    }
}

fn token(dir: &Path, instance: &str) -> Option<String> {
    adopt(dir, instance);
    let t = std::fs::read_to_string(dir.join(file(instance))).ok()?;
    Some(t.trim().to_string()).filter(|t| !t.is_empty())
}

pub fn save_token(instance: &str, t: &str) -> std::io::Result<()> {
    use std::io::Write;
    crate::os::own_dir(&crate::config_dir())?;
    let tmp = crate::config_dir().join("session.tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut f = crate::os::private_file(&tmp)?;
    f.write_all(t.as_bytes())?;
    std::fs::rename(tmp, token_path(instance))
}

impl App {
    pub fn sign_in(&mut self) {
        self.offline = None;
        match token(&crate::config_dir(), &self.cfg.instance) {
            Some(t) => {
                self.home = None;
                self.net.connect(t);
            }
            None => self.screen = Screen::Login { code: None, error: None, busy: false },
        }
    }

    pub fn forget_token(&self) {
        let _ = std::fs::remove_file(token_path(&self.cfg.instance));
    }

    /// Whether another server can be chosen: not while a session or a sign-in is going on.
    fn homeless(&self) -> bool {
        match self.screen {
            Screen::Login { busy, .. } => !busy,
            Screen::Connecting => self.net.http.api.is_empty(),
            _ => false,
        }
    }

    /// The address that is being written, while there is a field for it.
    pub fn home_field(&mut self) -> Option<&mut Asked> {
        if self.homeless() {
            self.home.as_mut()
        } else {
            None
        }
    }

    pub fn home_act(&mut self, d: Do) {
        if !self.homeless() {
            return;
        }
        match d {
            Do::Ask => self.home = Some(Asked::default()),
            Do::Back => self.home = None,
            Do::Use => {
                let Some(h) = &mut self.home else { return };
                match address(&h.q) {
                    Err(e) => h.error = Some(e),
                    Ok(to) => {
                        self.home = None;
                        if to != self.cfg.instance {
                            self.move_to(to);
                        }
                    }
                }
            }
        }
        self.all();
    }

    fn move_to(&mut self, to: String) {
        // Channels of one server mean nothing to another.
        self.cfg.last = 0;
        self.cfg.been.clear();
        self.cfg.tabs = None;
        self.cfg.instance.clone_from(&to);
        self.cfg.save();
        self.net.disconnected();
        self.net = crate::net::Net::opening(to, self.net.tx.clone());
        self.offline = None;
        self.screen = Screen::Connecting;
    }

    pub fn home_key(&mut self, e: &KeyIn) -> bool {
        if self.home_field().is_none() {
            return false;
        }
        match e.k {
            K::Esc => self.home_act(Do::Back),
            K::Enter => self.home_act(Do::Use),
            K::Char if e.ctrl && e.text.eq_ignore_ascii_case("v") => self.paste(),
            _ => {
                let h = self.home.as_mut().unwrap();
                if self.line.edit(&mut h.q, e) {
                    h.error = None;
                    self.all();
                }
            }
        }
        true
    }

    pub fn home_paste(&mut self, s: &str) -> bool {
        if self.home_field().is_none() {
            return false;
        }
        let h = self.home.as_mut().unwrap();
        self.line.put(&mut h.q, s.trim());
        h.error = None;
        self.all();
        true
    }

    /// The form, in place of what the screen shows. Says whether there is one.
    pub fn home_view(&mut self, cv: &mut Canvas) -> bool {
        let Some(h) = self.home_field() else { return false };
        let (q, error) = (h.q.clone(), h.error.clone());
        let c = self.theme.colors.clone();
        let (w, h) = self.size;
        let line = self.px(40.0);
        let mut r = Rect::new(0, h / 2 - 3 * line, w, line);
        self.centre(cv, "nyxr", r, Face::Big, c.bright);
        r.y += line + line / 2;
        let s = error.as_deref().unwrap_or("The address of your Fluxer server");
        self.centre(cv, s, r, Face::Ui, if error.is_some() { c.danger } else { c.muted });
        r.y += line + self.px(8.0);
        let bw = self.px(320.0).min(w - self.px(24.0));
        let row = |y: i32| Rect::new((w - bw) / 2, y, bw, line);
        self.field(cv, row(r.y), &q, "chat.example.com");
        r.y += line + self.px(16.0);
        self.button(cv, row(r.y), "Use this server", Act::Home(Do::Use), true);
        r.y += line + self.px(8.0);
        self.button(cv, row(r.y), "Back", Act::Home(Do::Back), false);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_has_one_way_of_writing_it() {
        for (typed, is) in [
            ("fluxer.com", OFFICIAL),
            (" HTTPS://Fluxer.com:443/channels/@me ", OFFICIAL),
            ("https://fluxer.com.", OFFICIAL),
            ("chat.example.com:8443", "https://chat.example.com:8443"),
            ("https://chat.example.com?x=1#y", "https://chat.example.com"),
            ("192.168.1.5", "https://192.168.1.5"),
            ("localhost:8080", "http://localhost:8080"),
            ("http://127.0.0.1:80", "http://127.0.0.1"),
            ("https://localhost", "https://localhost"),
            ("[0:0::1]:3000", "http://[::1]:3000"),
            ("[2001:DB8::1]", "https://[2001:db8::1]"),
        ] {
            assert_eq!(address(typed).as_deref(), Ok(is), "{typed}");
            assert_eq!(address(is).as_deref(), Ok(is), "{is}");
        }
    }

    #[test]
    fn what_is_no_address_or_not_safe_is_refused() {
        for typed in [
            "",
            "https://",
            "my server",
            "ftp://chat.example.com",
            "https://fluxer.com@evil.example",
            "chat.example.com:",
            "chat.example.com:0",
            "chat.example.com:99999",
            "a..b",
            "a\\b",
            "::1",
            "[::1",
            "[::1]x",
            "../session",
        ] {
            assert!(address(typed).is_err(), "{typed}");
        }
        // Names that only look like this computer.
        for typed in
            ["http://chat.example.com", "http://192.168.1.5", "http://localhost.example.com", "http://127.0.0.1.nip.io"]
        {
            assert!(address(typed).unwrap_err().contains("https"), "{typed}");
        }
        assert!(safe(OFFICIAL, "wss://gateway.example") && safe("http://localhost", "ws://localhost/gw"));
        assert!(!safe(OFFICIAL, "http://api.example") && !safe(OFFICIAL, "ws://gateway.example"));
    }

    #[test]
    fn no_two_servers_share_a_session() {
        let all = [
            OFFICIAL,
            "https://fluxer.com:8443",
            "https://localhost",
            "http://localhost",
            "http://localhost:8443",
            "https://localhost:8443",
            "https://[::1]",
            "https://[::1]:8443",
        ];
        let mut names: Vec<String> = all.iter().map(|i| file(i)).collect();
        assert!(names.iter().all(|n| !n.contains([':', '/']) && n != "session"), "{names:?}");
        names.sort();
        names.dedup();
        assert_eq!(names.len(), all.len());
    }

    #[test]
    fn the_session_of_an_earlier_version_only_goes_to_the_official_server() {
        let dir = std::env::temp_dir().join(format!("nyxr-home-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let old = dir.join("session");
        std::fs::write(&old, "one\n").unwrap();
        assert_eq!(token(&dir, OFFICIAL).as_deref(), Some("one"));
        assert!(!old.exists());
        assert_eq!(token(&dir, "https://chat.example.com"), None);
        assert_eq!(token(&dir, OFFICIAL).as_deref(), Some("one"));
        std::fs::write(&old, "two").unwrap();
        assert_eq!(token(&dir, "https://chat.example.com"), None);
        assert!(!old.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
