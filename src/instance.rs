//! An instance is the origin the person chose, never a name from discovery.

use crate::app::{Act, App, Config, KeyIn, Screen, K};
use crate::net::{Http, Net, Tx};
use ring::digest::{digest, SHA256};
use std::io;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

pub const HOME: &str = "https://fluxer.com";
const BAD: &str = "Enter a server name and optional port.";
const PRIVATE: &str = "Use HTTPS outside a private network.";

/// Accept only unambiguous addresses that the browser, REST and socket clients
/// will all read the same way. In particular, no userinfo or short IPv4.
pub fn origin(input: &str) -> Result<String, &'static str> {
    let input = input.trim().trim_end_matches('/').to_ascii_lowercase();
    let (scheme, addr) = input.split_once("://").unwrap_or(("https", &input));
    if !matches!(scheme, "http" | "https") || addr.is_empty() || addr.len() > 260 {
        return Err(BAD);
    }
    let (name, suffix) = if addr.starts_with('[') {
        addr.split_at(addr.find(']').ok_or(BAD)? + 1)
    } else {
        addr.split_at(addr.find(':').unwrap_or(addr.len()))
    };
    let (host, private) = match name.trim_matches(['[', ']']).parse::<IpAddr>() {
        Ok(IpAddr::V6(ip))
            if name.starts_with('[') && name.ends_with(']') && !name[1..name.len() - 1].contains(['[', ']']) =>
        {
            (format!("[{ip}]"), ip.is_loopback() || ip.is_unique_local())
        }
        Ok(IpAddr::V4(ip)) if !name.contains(['[', ']']) => (ip.to_string(), ip.is_loopback() || ip.is_private()),
        _ => {
            let last = name.rsplit('.').next().unwrap_or_default();
            if name.len() > 253
                || last.bytes().all(|b| b.is_ascii_digit())
                || last.strip_prefix("0x").is_some_and(|s| s.bytes().all(|b| b.is_ascii_hexdigit()))
                || name.split('.').any(|p| {
                    p.is_empty()
                        || p.len() > 63
                        || p.starts_with('-')
                        || p.ends_with('-')
                        || !p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
            {
                return Err(BAD);
            }
            (name.to_owned(), name == "localhost")
        }
    };
    if scheme == "http" && !private {
        return Err(PRIVATE);
    }
    let mut url = format!("{scheme}://{host}");
    if !suffix.is_empty() {
        let port = suffix
            .strip_prefix(':')
            .filter(|p| p.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|p| p.parse::<u16>().ok())
            .filter(|p| *p != 0)
            .ok_or(BAD)?;
        if port != if scheme == "https" { 443 } else { 80 } {
            url.push_str(&format!(":{port}"));
        }
    }
    Ok(url)
}

pub fn base(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    if host.is_empty() || host.trim() != host || !matches!(scheme, "https" | "http") || url.contains('\\') {
        return None;
    }
    origin(&format!("{scheme}://{host}")).ok()
}

/// Unsigned media and presigned uploads can live on a separate HTTPS host.
/// The warning for HTTP covers just the origin it named.
pub fn transfer(api: &str, url: &str) -> bool {
    base(url).is_some_and(|to| to.starts_with("https://") || base(api).as_ref() == Some(&to))
}

pub fn official(url: &str) -> bool {
    crate::links::host(url).is_some_and(|host| {
        ["fluxer.com", "fluxer.app", "fluxer.gg", "fluxer.gift"]
            .iter()
            .any(|&name| host == name || host.strip_suffix(name).is_some_and(|s| s.ends_with('.')))
    })
}

fn key(origin: &str) -> String {
    use std::fmt::Write;
    let mut name = String::with_capacity(64);
    for byte in digest(&SHA256, origin.as_bytes()).as_ref() {
        let _ = write!(name, "{byte:02x}");
    }
    name
}

/// Leave the original instance's drafts and pictures where they are.
pub fn dir(root: PathBuf, origin: &str) -> PathBuf {
    if origin == HOME {
        root
    } else {
        root.join("servers").join(key(origin))
    }
}

pub fn config(origin: &str) -> PathBuf {
    dir(crate::config_dir(), origin)
}

pub fn pictures(origin: &str) -> PathBuf {
    dir(crate::cache_dir(), origin).join("img")
}

pub fn write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    crate::os::own_dir(path.parent().unwrap())?;
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let mut file = crate::os::private_file(&tmp)?;
    let saved = (|| {
        file.write_all(data)?;
        if path.file_name().is_some_and(|s| s == "session" || s == "places.toml") {
            file.sync_all()?;
        }
        drop(file);
        std::fs::rename(&tmp, path)
    })();
    if saved.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    saved
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Session<'a> {
    origin: &'a str,
    token: &'a str,
}

impl Http {
    pub fn session_path(&self) -> PathBuf {
        config(&self.origin).join("session")
    }

    pub fn save_session(&self, path: &Path, token: &str) -> std::io::Result<()> {
        let session = Session { origin: &self.origin, token };
        // A multiline file can't be used as an Authorization header by an older client.
        write(path, &serde_json::to_vec_pretty(&session)?)
    }

    pub fn saved(&self, path: &Path) -> Option<String> {
        let raw = std::fs::read_to_string(path).ok()?;
        let text = raw.trim();
        if text.is_empty() {
            return None;
        }
        if text.starts_with('{') {
            let session: Session<'_> = serde_json::from_str(text).ok()?;
            return (session.origin == self.origin && !session.token.is_empty()).then(|| session.token.to_owned());
        }
        // The old file had no server field. Never infer one from config.toml.
        // Atomic replacement leaves the original intact if saving fails.
        if self.origin != HOME || !text.bytes().all(|b| b.is_ascii_graphic()) {
            return None;
        }
        let _ = self.save_session(path, text);
        Some(text.into())
    }
}

/// A hand-edited installation may once have put a different server's token
/// in the old file. Keep that file, but don't try it against either server.
fn set_aside(root: &Path) -> std::io::Result<()> {
    use std::fs;
    let path = root.join("session");
    let text = match fs::read_to_string(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    if !text.trim_start().starts_with('{') {
        // Move the marker last so an interrupted run can finish the job.
        for name in ["drafts", "searches", "session"] {
            let from = root.join(name);
            if from.try_exists()? {
                let old = from.with_extension("unbound");
                if old.try_exists()? {
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
                fs::rename(from, old)?;
            }
        }
    }
    Ok(())
}

/// These settings refer to IDs or moderation history on one instance.
fn take_places(t: &mut toml::Table) -> toml::Table {
    [
        "follow_zone",
        "last_channel",
        "been",
        "collapsed",
        "mod_hidden",
        "volumes",
        "local_mutes",
        "reasons",
        "folders",
        "tab_account",
        "channel_tabs",
    ]
    .into_iter()
    .filter_map(|k| Some((k.to_owned(), t.remove(k)?)))
    .collect()
}

fn settings(path: &Path) -> io::Result<Option<toml::Table>> {
    match std::fs::read_to_string(path) {
        Ok(text) => text.parse().map(Some).map_err(|_| io::ErrorKind::InvalidData.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn places(root: &Path, server: &str) -> PathBuf {
    dir(root.to_owned(), server).join("places.toml")
}

fn read_places(root: &Path, server: &str) -> io::Result<Option<toml::Table>> {
    let Some(mut t) = settings(&places(root, server))? else { return Ok(None) };
    if t.get("state_for").and_then(|v| v.as_str()) != Some(server) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // A server's preferences can never change the selected instance or HTTP consent.
    Ok(Some(take_places(&mut t)))
}

fn save_places(root: &Path, server: &str, mut t: toml::Table) -> io::Result<()> {
    t.insert("state_for".into(), server.into());
    write(&places(root, server), t.to_string().as_bytes())
}

impl Config {
    pub fn load() -> Self {
        Self::load_in(&crate::config_dir())
    }

    fn load_in(root: &Path) -> Self {
        let file = settings(&root.join("config.toml"));
        let mut failed = file.is_err();
        let mut t = file.ok().flatten().unwrap_or_default();
        let legacy = take_places(&mut t);
        let owner = t.get("state_for").and_then(|v| v.as_str()).unwrap_or(HOME);
        let raw = t.get("instance").and_then(|v| v.as_str()).unwrap_or(HOME);
        let server = origin(raw).unwrap_or_else(|_| raw.into());
        // A hand-edited instance may differ from the owner of the old settings.
        // Preserve those before any future save replaces the shared file.
        if owner != server && !legacy.is_empty() {
            failed |= match read_places(root, owner) {
                Ok(None) => save_places(root, owner, legacy.clone()).is_err(),
                Ok(Some(_)) => false,
                Err(_) => true,
            };
        }
        let local = match read_places(root, &server) {
            Ok(Some(saved)) => saved,
            Ok(None) if owner == server => legacy,
            Ok(None) => toml::Table::new(),
            Err(_) => {
                failed = true;
                toml::Table::new()
            }
        };
        t.extend(local);
        let mut cfg = Self::from_table(t);
        cfg.settings_unreadable = failed;
        cfg
    }

    /// Keep the previous config intact until its local settings are safe.
    fn split_settings(&self, root: &Path) -> io::Result<toml::Table> {
        if self.settings_unreadable {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut t = self.table();
        save_places(root, &self.instance, take_places(&mut t))?;
        Ok(t)
    }

    fn save_in(&self, root: &Path) -> io::Result<()> {
        let t = self.split_settings(root)?;
        write(&root.join("config.toml"), t.to_string().as_bytes())
    }

    pub fn save(&self) {
        let _ = self.save_in(&crate::config_dir());
    }

    fn select(&mut self, root: &Path, server: &str) -> io::Result<()> {
        let plain = server.starts_with("http://");
        if self.instance == server && self.allow_http == plain {
            return Ok(());
        }
        let mut t = self.split_settings(root)?;
        let local = read_places(root, server)?.unwrap_or_default();
        t.insert("instance".into(), server.into());
        if plain {
            t.insert("allow_http".into(), server.into());
        } else {
            t.remove("allow_http");
        }
        write(&root.join("config.toml"), t.to_string().as_bytes())?;
        t.extend(local);
        *self = Self::from_table(t);
        Ok(())
    }
}

fn first_install(root: &Path) -> bool {
    ["config.toml", "session", "servers", "themes", "places.toml"]
        .iter()
        .all(|p| matches!(root.join(p).try_exists(), Ok(false)))
}

impl App {
    pub fn startup(cfg: Config, tx: Tx) -> App {
        let fresh = first_install(&crate::config_dir());
        let mut a = App::new(Net::opening(tx), cfg, 1.0);
        if fresh {
            a.first_look = a.familiar();
        }
        a.try_server(a.cfg.instance.clone(), a.cfg.allow_http);
        a
    }

    /// Start with the same window and preferences but no account state. In
    /// particular a user ID, channel ID or notification can exist on both.
    pub fn change_server(&mut self) {
        if !self.save_drafts() {
            return self.say("Couldn't save drafts. Check the settings folder.");
        }
        self.give_up();
        self.stop_camera();
        self.stop_sharing();
        self.leave();
        self.stop_audio();
        self.net.disconnected();
        if !self.headless {
            crate::os::clear_notifications();
        }
        let net = Net::opening(self.net.desktop.clone());
        let mut next = Self::new(net, std::mem::take(&mut self.cfg), self.base);
        next.headless = self.headless;
        next.focused = self.focused;
        next.voice.hidden = self.voice.hidden;
        next.mouse = self.mouse;
        next.size = self.size;
        next.system_dark = self.system_dark;
        next.first_look = self.first_look.take();
        next.updates = std::mem::take(&mut self.updates);
        next.motion.paced = self.motion.paced;
        next.motion.step = self.motion.step;
        next.motion.test = self.motion.test;
        next.ask_motion();
        next.screen = Screen::Server { address: String::new(), error: None, warn: false, busy: false };
        *self = next;
        self.all();
    }

    pub fn server_key(&mut self, e: KeyIn) {
        match e.k {
            K::Esc => self.act(Act::BackServer),
            K::Enter => self.check_server(false),
            K::Char if e.ctrl && e.text.eq_ignore_ascii_case("v") => self.paste(),
            _ => {
                if let Screen::Server { address, error, warn, busy: false } = &mut self.screen {
                    if self.line.edit(address, &e) {
                        *error = None;
                        *warn = false;
                        self.all();
                    }
                }
            }
        }
    }

    pub fn check_server(&mut self, allow: bool) {
        if let Screen::Server { address, busy: false, warn, .. } = &self.screen {
            if !*warn || allow {
                self.try_server(address.clone(), *warn);
            }
        }
    }

    pub fn try_server(&mut self, address: String, confirmed: bool) {
        self.keyboard_end();
        self.line = Default::default();
        self.hits.clear();
        // Cancel a previous lookup, including its answer already in the queue.
        if !matches!(self.screen, Screen::Connecting) || !self.net.http.api.is_empty() {
            self.net = Net::opening(self.net.desktop.clone());
        }
        self.screen = match origin(&address) {
            Err(e) => Screen::Server { address, error: Some(e.into()), warn: false, busy: false },
            Ok(address) if address.starts_with("http://") && !confirmed => {
                Screen::Server { address, error: None, warn: true, busy: false }
            }
            Ok(server) => {
                self.net.probe(server.clone(), matches!(self.screen, Screen::Connecting));
                if matches!(self.screen, Screen::Server { .. }) {
                    Screen::Server { address: server, error: None, warn: false, busy: true }
                } else {
                    Screen::Connecting
                }
            }
        };
        self.all();
    }

    pub fn discovered(&mut self, address: String, result: Result<Box<Http>, String>) {
        match result {
            Err(e) => self.screen = Screen::Server { address, error: Some(e), warn: false, busy: false },
            Ok(http) => {
                if address == HOME && self.cfg.instance != HOME && set_aside(&crate::config_dir()).is_err() {
                    let error = Some("Couldn't keep the old session safe.".into());
                    self.screen = Screen::Server { address, error, warn: false, busy: false };
                    return self.all();
                }
                if self.cfg.select(&crate::config_dir(), &address).is_err() {
                    let error = Some("Couldn't save or load server settings.".into());
                    self.screen = Screen::Server { address, error, warn: false, busy: false };
                    return self.all();
                }
                self.net.discovered(*http);
                self.net.want_live(self.cfg.mod_view);
                self.sign_in();
            }
        }
        self.all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_existing_config_session_or_theme_skips_the_first_choice() {
        let root = std::env::temp_dir().join(format!("nyxr-first-look-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        assert!(first_install(&root));
        for file in ["config.toml", "session", "servers", "themes", "places.toml"] {
            let path = root.join(file);
            std::fs::write(&path, "").unwrap();
            assert!(!first_install(&root));
            std::fs::remove_file(path).unwrap();
        }
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn addresses_have_one_spelling_per_origin() {
        for (input, expected) in [
            (" Chat.EXAMPLE.org/ ", "https://chat.example.org"),
            ("HTTPS://CHAT.example.org:443/", "https://chat.example.org"),
            ("chat.example.org:8080", "https://chat.example.org:8080"),
            ("http://127.0.0.1:80/", "http://127.0.0.1"),
            ("http://localhost:3000", "http://localhost:3000"),
            ("http://[0:0:0:0:0:0:0:1]:80", "http://[::1]"),
            ("http://[fd00::1]", "http://[fd00::1]"),
            ("http://172.31.0.5", "http://172.31.0.5"),
        ] {
            assert_eq!(origin(input).as_deref(), Ok(expected));
        }
        for bad in [
            "",
            "http://fluxer.com",
            "http://172.32.0.1",
            "http://10.example.com",
            "http://127.1",
            "http://2130706433",
            "http://127.0.0.1.evil",
            "https://127.0.0.01",
            "https://0x7f000001",
            "ftp://example.org",
            "user@example.org",
            "https://example.org/path",
            "example.org?x",
            "example.org#x",
            "https://a\\@b",
            "example.org:",
            "example.org:0",
            "example.org:65536",
            "https://[::1]x",
            ".example",
            "a..b",
            "a%2fb",
            "https://a\nb",
            "wss://chat.example.org",
        ] {
            assert!(origin(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn matching_ids_have_separate_storage() {
        let root = PathBuf::from("nyxr");
        let a = "https://chat.example.org";
        let b = "https://chat.example.org:8443";
        assert_eq!(dir(root.clone(), HOME), root);
        for name in ["drafts", "searches", "session", "img/42"] {
            let at = |s| dir(root.clone(), s).join(name);
            assert_ne!(at(a), at(b));
            assert_ne!(at(a), at(HOME));
            assert_eq!(at(a), at(&origin("Chat.example.org:443/").unwrap()));
        }
        assert_ne!(pictures(a), pictures(b));
    }

    #[test]
    fn places_survive_an_upgrade_a_restart_elsewhere_and_failed_writes() {
        use std::fs;
        let root = std::env::temp_dir().join(format!("nyxr-places-{}", std::process::id()));
        crate::os::own_dir(&root).unwrap();
        let global = root.join("config.toml");
        let other = "https://other.example";
        let legacy = br#"
            instance = "https://fluxer.com"
            last_channel = "20"
            been = {"1" = "20"}
            collapsed = ["3"]
            volumes = {"5" = 85}
            local_mutes = ["6"]
            mod_hidden = {"1" = ["7"]}
            folders = [-1]
            reasons = ["my reason"]
            tab_account = "8"
            channel_tabs = ["20", "21"]
            follow_zone = "home zone"
        "#;
        write(&global, legacy).unwrap();
        let mut cfg = Config::load_in(&root);
        let expected = take_places(&mut cfg.table());
        assert_eq!(cfg.last, 20);
        assert_eq!(cfg.volumes.get(&5), Some(&85));
        assert_eq!(expected.len(), 11);
        // Block the temporary file first for the private copy and then for
        // the shared settings. Neither failure should commit the switch.
        for path in [places(&root, HOME), global.clone()] {
            let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
            fs::create_dir(&tmp).unwrap();
            assert!(cfg.select(&root, other).is_err());
            assert_eq!(cfg.instance, HOME);
            assert_eq!(fs::read(&global).unwrap(), legacy);
            assert_eq!(take_places(&mut Config::load_in(&root).table()), expected);
            fs::remove_dir(tmp).unwrap();
        }
        cfg.select(&root, other).unwrap();
        assert_eq!(cfg.last, 0);
        assert!(cfg.volumes.is_empty() && cfg.tabs.is_none() && cfg.reasons.is_empty());
        cfg.last = 42;
        cfg.volumes.insert(5, 120);
        cfg.save_in(&root).unwrap();
        assert!(take_places(&mut settings(&global).unwrap().unwrap()).is_empty());
        let mut restored = Config::load_in(&root);
        assert_eq!(restored.instance, other);
        assert_eq!(restored.last, 42);
        restored.select(&root, HOME).unwrap();
        assert_eq!(take_places(&mut restored.table()), expected);
        assert_eq!(take_places(&mut Config::load_in(&root).table()), expected);
        restored.select(&root, other).unwrap();
        assert_eq!(restored.volumes.get(&5), Some(&120));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unbound_files_are_preserved_on_a_custom_installation() {
        let root = std::env::temp_dir().join(format!("nyxr-unbound-{}", std::process::id()));
        crate::os::own_dir(&root).unwrap();
        let path = root.join("session");
        write(&path, b"old").unwrap();
        write(&root.join("drafts"), b"private").unwrap();
        set_aside(&root).unwrap();
        assert!(!path.exists());
        assert_eq!(std::fs::read(root.join("drafts.unbound")).unwrap(), b"private");
        write(&path, b"another").unwrap();
        assert!(set_aside(&root).is_err());
        assert_eq!(std::fs::read(root.join("session.unbound")).unwrap(), b"old");
        assert_eq!(std::fs::read(path).unwrap(), b"another");
        std::fs::remove_dir_all(root).unwrap();
    }
}
