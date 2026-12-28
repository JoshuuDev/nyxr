//! The accounts that are signed in here, and changing from one to another. An account is a
//! server and a user ID together: IDs mean nothing outside their server. Each has a folder
//! of its own for its session, drafts, searches and what it had open. Only the one in use is
//! connected.
use crate::app::*;
use crate::canvas::{Canvas, Rect};
use crate::home::{name, OFFICIAL};
use crate::model::{Id, User};
use crate::net::Net;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, PartialEq, Debug)]
pub struct Key {
    pub instance: String,
    pub user: Id,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Known {
    pub key: Key,
    pub name: String,
    pub handle: String,
    /// The session ended, so this one has to sign in again.
    pub ended: bool,
}

#[derive(Default)]
pub struct Accounts {
    root: PathBuf,
    pub list: Vec<Known>,
    /// The one in use. None until a new one has signed in.
    pub active: Option<Key>,
    /// Where someone is about to sign in, when that isn't what the settings say.
    pub at: Option<String>,
    /// Whose session is in the one file that versions before this one know.
    old: Option<Key>,
}

/// What is used next.
#[derive(Clone, PartialEq, Debug)]
pub enum Next {
    Known(usize),
    /// Asks for the server of another account.
    Add,
    /// A sign-in at this server.
    At(String),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Do {
    List,
    Use(usize),
    Add,
    /// The same, after the question whether to drop what is going on.
    SureUse(usize),
    SureAdd,
}

/// Tells accounts apart in notifications, where there is room for one number.
pub fn mark(instance: &str, user: Id) -> u64 {
    use std::hash::{Hash, Hasher};
    if instance == OFFICIAL {
        return user;
    }
    let mut h = std::hash::DefaultHasher::new();
    (instance, user).hash(&mut h);
    h.finish()
}

/// Writes a file that only this person can read, whole or not at all.
pub fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        crate::os::own_dir(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    crate::os::private_file(&tmp)?.write_all(bytes)?;
    std::fs::rename(tmp, path)
}

fn session(path: &Path) -> Option<String> {
    let t = std::fs::read_to_string(path).ok()?;
    Some(t.trim().to_string()).filter(|t| !t.is_empty())
}

impl Accounts {
    pub fn load(root: PathBuf) -> Accounts {
        let read = std::fs::read_to_string(root.join("accounts.toml"));
        let t: toml::Table = read.ok().and_then(|s| s.parse().ok()).unwrap_or_default();
        let key = |v: &toml::Value| {
            // The file can be edited by hand.
            let instance = crate::home::address(v.get("instance")?.as_str()?).ok()?;
            Some(Key { instance, user: v.get("user")?.as_str()?.parse().ok()? })
        };
        let text = |v: &toml::Value, k: &str| v.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string();
        let mut list: Vec<Known> = Vec::new();
        for v in t.get("account").and_then(|v| v.as_array()).into_iter().flatten() {
            let Some(key) = key(v).filter(|k| list.iter().all(|a| a.key != *k)) else { continue };
            let ended = v.get("ended").and_then(|v| v.as_bool()).unwrap_or(false);
            list.push(Known { key, name: text(v, "name"), handle: text(v, "handle"), ended });
        }
        let one = |k: &str| t.get(k).and_then(key).filter(|k| list.iter().any(|a| a.key == *k));
        let (active, old) = (one("active"), one("old"));
        // After signing out it goes on with one that needs no sign-in.
        let active = active.or_else(|| list.iter().find(|a| !a.ended).map(|a| a.key.clone()));
        let at = t.get("at").and_then(|v| crate::home::address(v.as_str()?).ok()).filter(|_| active.is_none());
        Accounts { root, active, at, old, list }
    }

    pub fn save(&self) {
        let key = |k: &Key| {
            let mut t = toml::Table::new();
            t.insert("instance".into(), k.instance.clone().into());
            t.insert("user".into(), k.user.to_string().into());
            t
        };
        let mut t = toml::Table::new();
        if let Some(at) = &self.at {
            t.insert("at".into(), at.clone().into());
        }
        for (name, k) in [("active", &self.active), ("old", &self.old)] {
            if let Some(k) = k {
                t.insert(name.into(), key(k).into());
            }
        }
        let rows = self.list.iter().map(|a| {
            let mut t = key(&a.key);
            t.insert("name".into(), a.name.clone().into());
            t.insert("handle".into(), a.handle.clone().into());
            t.insert("ended".into(), a.ended.into());
            toml::Value::from(t)
        });
        t.insert("account".into(), rows.collect::<Vec<_>>().into());
        let _ = write(&self.root.join("accounts.toml"), t.to_string().as_bytes());
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn dir(&self, k: &Key) -> PathBuf {
        let file = crate::home::file(&k.instance);
        let host = file.strip_prefix("session-").unwrap_or(&file);
        self.root.join("accounts").join(host).join(k.user.to_string())
    }

    /// Where the account in use keeps what is its own.
    pub fn home(&self) -> PathBuf {
        self.active.as_ref().map_or_else(|| self.root.clone(), |k| self.dir(k))
    }

    /// A session whose account isn't known yet: that only comes with the first answer.
    fn fresh(&self, instance: &str) -> PathBuf {
        self.root.join(crate::home::file(instance))
    }

    /// The one session of earlier versions. They didn't note whose it was.
    fn before(&self) -> PathBuf {
        self.root.join("session")
    }

    /// Whether the settings must go on saying what that session belongs to. An earlier
    /// version would send it to whichever server they name.
    pub fn keeps_before(&self) -> bool {
        let first = self.list.is_empty() && self.at.is_none();
        !first && (self.active.is_none() || self.active != self.old) && self.before().exists()
    }

    /// The server to begin with, if the settings don't decide that.
    pub fn instance(&self) -> Option<String> {
        let at = || self.at.clone().filter(|_| self.before().exists());
        self.active.as_ref().map(|k| k.instance.clone()).or_else(at)
    }

    /// The session to connect to `instance` with.
    pub fn token(&self, instance: &str) -> Option<String> {
        let own = self.active.as_ref().filter(|k| k.instance == instance);
        own.and_then(|k| session(&self.dir(k).join("session"))).or_else(|| session(&self.fresh(instance))).or_else(
            || {
                // Any other server could be the wrong one, so there it takes signing in once more.
                let first = self.list.is_empty() && instance == OFFICIAL;
                first.then(|| session(&self.before())).flatten()
            },
        )
    }

    /// Keeps a new session until it is known whose it is.
    pub fn signed_in(&self, instance: &str, token: &str) -> std::io::Result<()> {
        write(&self.fresh(instance), token.as_bytes())
    }

    /// The account behind a session is known. Says whether another one was in use before.
    pub fn arrived(&mut self, instance: &str, user: &User, token: &str) -> std::io::Result<bool> {
        let key = Key { instance: instance.into(), user: user.id };
        let dir = self.dir(&key);
        let was = (self.active.clone(), self.at.clone(), self.list.clone(), self.old.clone());
        if self.list.is_empty() && instance == OFFICIAL && session(&self.before()).as_deref() == Some(token) {
            self.old = Some(key.clone());
            // Copies, so that going back to the version before finds everything.
            let _ = crate::os::own_dir(&dir);
            for f in ["drafts", "searches"] {
                if let Ok(b) = std::fs::read(self.root.join(f)) {
                    let _ = write(&dir.join(f), &b);
                }
            }
        }
        let now = Known { key: key.clone(), name: user.display().into(), handle: user.handle(), ended: false };
        match self.list.iter_mut().find(|a| a.key == key) {
            Some(a) => *a = now,
            None => self.list.push(now),
        }
        let other = was.0.as_ref() != Some(&key);
        self.active = Some(key);
        self.at = None;
        let mut kept = Ok(());
        if !token.is_empty() {
            if session(&dir.join("session")).as_deref() != Some(token) {
                kept = write(&dir.join("session"), token.as_bytes());
                let same = session(&self.before()).as_deref() == Some(token);
                if kept.is_ok() && !same && self.old == self.active {
                    let _ = write(&self.before(), token.as_bytes());
                }
            }
            if kept.is_ok() && session(&self.fresh(instance)).as_deref() == Some(token) {
                let _ = std::fs::remove_file(self.fresh(instance));
            }
        }
        if was != (self.active.clone(), self.at.clone(), self.list.clone(), self.old.clone()) {
            self.save();
        }
        kept.map(|()| other)
    }

    /// Deletes the session in use and nothing else.
    fn drop_session(&mut self, instance: &str) {
        let _ = std::fs::remove_file(self.fresh(instance));
        let own = self.active.as_ref().map(|k| self.dir(k).join("session"));
        let token = own.as_ref().and_then(|p| session(p));
        // An earlier version may have signed in to another account since.
        let same = token.is_some() && token == session(&self.before());
        if same && self.old == self.active || self.list.is_empty() && instance == OFFICIAL {
            let _ = std::fs::remove_file(self.before());
        }
        if let Some(p) = own {
            let _ = std::fs::remove_file(p);
        }
    }

    /// The session ended. Its account stays in the list.
    pub fn ended(&mut self, instance: &str) {
        self.drop_session(instance);
        if let Some(a) = self.list.iter_mut().find(|a| Some(&a.key) == self.active.as_ref()) {
            a.ended = true;
            self.save();
        }
    }

    /// Signing out takes everything along that the account had here.
    pub fn forget(&mut self, instance: &str) {
        self.drop_session(instance);
        if self.old == self.active {
            // They were copied from there, or belong to a session without an account.
            for f in ["drafts", "searches"] {
                let _ = std::fs::remove_file(self.root.join(f));
            }
            self.old = None;
        }
        if let Some(k) = self.active.take() {
            let _ = std::fs::remove_dir_all(self.dir(&k));
            self.list.retain(|a| a.key != k);
        }
        self.at = Some(instance.into());
        self.save();
    }

    /// How an account is called in lists.
    pub fn label(&self, i: usize) -> String {
        let a = &self.list[i];
        let twin = self.list.iter().any(|b| b.key != a.key && b.name == a.name && b.key.instance == a.key.instance);
        let mut s = crate::text::line(if twin || a.name.is_empty() { &a.handle } else { &a.name }).into_owned();
        if a.key.instance != OFFICIAL {
            let host = name(&a.key.instance);
            s += &format!(" on {}", host.strip_prefix("http://").unwrap_or(host));
        }
        if a.ended {
            s += " (sign in again)";
        }
        s
    }

    fn is_active(&self, i: usize) -> bool {
        self.list.get(i).is_some_and(|a| Some(&a.key) == self.active.as_ref())
    }

    /// Whose notification it is, by its mark.
    pub fn marked(&self, m: u64) -> Option<String> {
        let i = self.list.iter().position(|a| mark(&a.key.instance, a.key.user) == m)?;
        Some(self.label(i))
    }
}

impl App {
    /// This account in notifications.
    pub fn mark(&self) -> u64 {
        mark(&self.cfg.instance, self.d.me.id)
    }

    /// READY says whose session it is.
    pub fn account_came(&mut self, user: &User) {
        let (first, token) = (self.cfg.accounts.active.is_none(), self.net.http.token());
        let instance = self.cfg.instance.clone();
        match self.cfg.accounts.arrived(&instance, user, &token) {
            Ok(false) => {}
            Ok(true) => {
                self.cfg.come(first);
                self.cfg.save();
            }
            Err(e) => self.say(format!("Couldn't save the session: {e}")),
        }
    }

    pub fn accounts_act(&mut self, d: Do) {
        let (next, sure) = match d {
            Do::List => return self.accounts_menu(),
            Do::Use(i) => (Next::Known(i), false),
            Do::SureUse(i) => (Next::Known(i), true),
            Do::Add => (Next::Add, false),
            Do::SureAdd => (Next::Add, true),
        };
        let gone = matches!(next, Next::Known(i) if i >= self.cfg.accounts.list.len());
        if gone || matches!(next, Next::Known(i) if self.cfg.accounts.is_active(i)) {
            return;
        }
        if let Some(what) = self.unfinished().filter(|_| !sure) {
            let act = if let Next::Known(i) = next { Do::SureUse(i) } else { Do::SureAdd };
            let items = vec![(format!("{what} and switch"), Act::Accounts(act)), ("Stay".into(), Act::Close)];
            self.over(Popup::Menu { x: self.mouse.0, y: self.mouse.1, items });
        } else {
            self.next = Some(next);
        }
    }

    fn accounts_menu(&mut self) {
        let a = &self.cfg.accounts;
        let row = |i: usize| match a.is_active(i) {
            true => (format!("{} (in use)", a.label(i)), Act::Close),
            false => (a.label(i), Act::Accounts(Do::Use(i))),
        };
        let mut items: Vec<_> = (0..a.list.len()).map(row).collect();
        items.push(("Add account".into(), Act::Accounts(Do::Add)));
        self.over(Popup::Menu { x: self.mouse.0, y: self.mouse.1, items });
    }

    /// What would be lost by changing accounts now. Texts are kept as drafts.
    fn unfinished(&self) -> Option<String> {
        let files = !self.files.is_empty() || self.drafts.values().any(|d| !d.files.is_empty());
        let edit = self.editing.is_some() || self.drafts.values().any(|d| d.editing.is_some());
        let parts = [
            (self.voice.call.is_some(), "leave the call"),
            (self.pending.iter().any(|p| p.error.is_none()) || !self.posting.is_empty(), "stop sending"),
            (self.pending.iter().any(|p| p.error.is_some()), "drop what wasn't sent"),
            (self.recorder.is_some(), "drop the recording"),
            (files, "drop the waiting files"),
            (edit, "drop the edit"),
        ];
        let s = parts.iter().filter(|p| p.0).map(|p| p.1).collect::<Vec<_>>().join(", ");
        let mut c = s.chars();
        c.next().map(|f| f.to_uppercase().chain(c).collect())
    }

    /// After signing out: the next account that needs no sign-in, or the sign-in.
    pub fn after_sign_out(&mut self) {
        let next = self.cfg.accounts.list.iter().position(|a| !a.ended);
        self.next = Some(next.map_or_else(|| Next::At(self.cfg.instance.clone()), Next::Known));
    }

    /// Puts a fresh app in place of this one if another account was chosen. The window
    /// stays. Must not run while something else still works on the old one.
    pub fn change_over(&mut self) -> bool {
        let Some(next) = self.next.take() else { return false };
        if let Next::Known(i) = next {
            if i >= self.cfg.accounts.list.len() {
                return false;
            }
        }
        // As long as it is clear whose they are.
        if self.cfg.accounts.active.is_some() {
            self.save_drafts();
            self.cfg.save();
        }
        self.leave();
        self.stop_audio();
        self.stop_camera();
        self.stop_sharing();
        self.give_up();
        self.net.disconnected();
        let a = &mut self.cfg.accounts;
        let from = a.list.iter().position(|k| Some(&k.key) == a.active.as_ref());
        let to = match &next {
            Next::Known(i) => {
                a.active = Some(a.list[*i].key.clone());
                a.at = None;
                a.save();
                a.list[*i].key.instance.clone()
            }
            Next::Add | Next::At(_) => {
                let to = if let Next::At(to) = &next { to.clone() } else { OFFICIAL.into() };
                a.active = None;
                a.at = Some(to.clone());
                // Until someone has signed in, a restart goes back to the account before.
                if a.list.is_empty() {
                    a.save();
                }
                to
            }
        };
        self.cfg.instance.clone_from(&to);
        self.cfg.come(false);
        if self.cfg.accounts.list.is_empty() {
            self.cfg.save();
        }
        let cfg = std::mem::take(&mut self.cfg);
        let root = self.net.root.clone();
        if next == Next::Add {
            // Nothing is asked of any server before one is chosen.
            self.succeed(Net::idle(root), cfg);
            self.home = Some(crate::home::Asked { q: name(OFFICIAL).into(), from, ..Default::default() });
        } else {
            self.succeed(Net::opening(to, root), cfg);
        }
        crate::give_back_memory();
        true
    }

    /// Ways to the other accounts, for screens without a profile bar.
    pub fn others_view(&mut self, cv: &mut Canvas, mut r: Rect) {
        for i in 0..self.cfg.accounts.list.len() {
            if self.cfg.accounts.is_active(i) {
                continue;
            }
            if r.bottom() > self.size.1 {
                return;
            }
            let s = format!("Switch to {}", self.cfg.accounts.label(i));
            self.button(cv, r, &s, Act::Accounts(Do::Use(i)), false);
            r.y += r.h + self.px(8.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::Ev;
    use serde_json::json;
    use std::sync::{mpsc, Arc, Mutex};

    const OTHER: &str = "https://chat.example.com";

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn dir(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("nyxr-accounts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn who(id: Id, name: &str) -> User {
        User { id, username: name.into(), ..Default::default() }
    }
    fn read(d: &Dir, f: &str) -> Option<String> {
        std::fs::read_to_string(d.0.join(f)).ok()
    }

    #[test]
    fn the_login_of_an_earlier_version_moves_and_stays_where_that_finds_it() {
        let d = dir("move");
        std::fs::write(d.0.join("session"), "one\n").unwrap();
        std::fs::write(d.0.join("drafts"), "text").unwrap();
        std::fs::write(d.0.join("config.toml"), "instance = \"https://fluxer.com\"\nlast_channel = \"7\"\n").unwrap();
        let mut cfg = Config::load_from(d.0.clone());
        assert_eq!((cfg.instance.as_str(), cfg.last), (OFFICIAL, 7));
        // Whose it is wasn't noted, so no other server gets it.
        assert_eq!(cfg.accounts.token(OTHER), None);
        assert_eq!(cfg.accounts.token(OFFICIAL).as_deref(), Some("one"));
        assert!(cfg.accounts.arrived(OFFICIAL, &who(5, "me"), "one").unwrap());
        cfg.come(true);
        cfg.save();
        assert_eq!(cfg.last, 7);
        assert_eq!(read(&d, "accounts/fluxer.com/5/session").as_deref(), Some("one"));
        assert_eq!(read(&d, "accounts/fluxer.com/5/drafts").as_deref(), Some("text"));

        // The second account is on another server and has the same ID.
        cfg.accounts.active = None;
        cfg.accounts.at = Some(OTHER.into());
        cfg.instance = OTHER.into();
        cfg.come(false);
        assert_eq!((cfg.last, cfg.accounts.token(OTHER)), (0, None));
        cfg.accounts.signed_in(OTHER, "two").unwrap();
        assert_eq!(cfg.accounts.token(OTHER).as_deref(), Some("two"));
        assert!(cfg.accounts.arrived(OTHER, &who(5, "me"), "two").unwrap());
        cfg.come(false);
        cfg.last = 9;
        cfg.save();
        assert!(!d.0.join("session-chat.example.com").exists());

        // An earlier version finds its session, and still sends it to the right server.
        assert_eq!(read(&d, "session").as_deref(), Some("one\n"));
        let old: toml::Table = read(&d, "config.toml").unwrap().parse().unwrap();
        assert_eq!((old["instance"].as_str(), old["last_channel"].as_str()), (Some(OFFICIAL), Some("7")));

        let mut cfg = Config::load_from(d.0.clone());
        assert_eq!((cfg.instance.as_str(), cfg.last, cfg.accounts.list.len()), (OTHER, 9, 2));
        assert_eq!(cfg.accounts.token(OTHER).as_deref(), Some("two"));
        assert_eq!(cfg.accounts.token(OFFICIAL), None);
        // Signing out of one leaves the other alone.
        cfg.accounts.forget(OTHER);
        assert!(!d.0.join("accounts/chat.example.com/5").exists());
        assert_eq!(read(&d, "accounts/fluxer.com/5/session").as_deref(), Some("one"));
        assert_eq!(read(&d, "session").as_deref(), Some("one\n"));
        // Starting again goes on with it.
        cfg.accounts = Accounts::load(d.0.clone());
        assert_eq!(cfg.accounts.instance().as_deref(), Some(OFFICIAL));
        cfg.accounts.forget(OFFICIAL);
        assert!(read(&d, "session").is_none() && read(&d, "drafts").is_none() && cfg.accounts.list.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn nobody_else_can_read_a_session() {
        use std::os::unix::fs::PermissionsExt;
        let d = dir("private");
        let mut a = Accounts::load(d.0.clone());
        a.signed_in(OTHER, "secret").unwrap();
        let mode = |p: PathBuf| std::fs::metadata(p).unwrap().permissions().mode() & 0o77;
        assert_eq!(mode(a.fresh(OTHER)), 0);
        a.arrived(OTHER, &who(5, "me"), "secret").unwrap();
        for f in ["accounts.toml", "accounts", "accounts/chat.example.com/5", "accounts/chat.example.com/5/session"] {
            assert_eq!(mode(d.0.join(f)), 0, "{f}");
        }
        assert!(!read(&d, "accounts.toml").unwrap().contains("secret"));
    }

    #[test]
    fn accounts_are_told_apart_by_server_and_id() {
        let mut a = Accounts { root: PathBuf::from("/dev/null/nyxr"), ..Default::default() };
        for (instance, id, name) in [(OFFICIAL, 5, "me"), (OTHER, 5, "me"), (OFFICIAL, 6, "dice")] {
            a.list.push(Known {
                key: Key { instance: instance.into(), user: id },
                name: name.into(),
                handle: name.into(),
                ended: id == 6,
            });
        }
        assert_eq!([a.label(0), a.label(1)], ["me", "me on chat.example.com"]);
        assert_eq!(a.label(2), "dice (sign in again)");
        assert_ne!(mark(OFFICIAL, 5), mark(OTHER, 5));
        assert_eq!(a.marked(mark(OTHER, 5)).as_deref(), Some("me on chat.example.com"));
        assert_ne!(a.dir(&a.list[0].key), a.dir(&a.list[1].key));
    }

    /// An app with two accounts, the first of them in use. Nothing answers at their servers.
    fn two(d: &Dir) -> (App, mpsc::Receiver<Ev>) {
        const FIRST: &str = "http://127.0.0.1:1";
        let mut a = Accounts::load(d.0.clone());
        a.arrived("http://127.0.0.1:2", &who(1, "dice"), "two").unwrap();
        a.active = None;
        a.arrived(FIRST, &who(1, "me"), "one").unwrap();
        let cfg = Config::load_from(d.0.clone());
        assert_eq!(cfg.instance, FIRST);
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let net = Net::idle(Arc::new(move |e| drop(tx.lock().unwrap().send(e))));
        net.http.set_token("one");
        let mut a = App::new(net, cfg, 1.0);
        a.headless = true;
        a.on_ev(ready("me"));
        assert!(a.screen == Screen::Main);
        (a, rx)
    }

    fn ready(name: &str) -> Ev {
        let r = json!({"session_id": "s", "user": {"id": "1", "username": name},
            "guilds": [{"id": "10", "properties": {"name": "Tea"}, "channels": [{"id": "100", "name": "general"}]}]});
        Ev::Ready(Box::new(serde_json::from_value(r).unwrap()))
    }

    #[test]
    fn late_answers_after_a_change_reach_nobody() {
        let d = dir("late");
        let (mut a, rx) = two(&d);
        a.open(100);
        a.set_editor("a secret plan");
        let (old, was) = (a.net.tx.clone(), a.net.http.clone());
        a.accounts_act(Do::Use(0));
        assert!(a.change_over());
        assert_eq!((a.cfg.instance.as_str(), a.d.me.id, a.chan), ("http://127.0.0.1:2", 0, 0));
        assert!(a.ed_string().is_empty() && a.drafts.is_empty() && a.logs.is_empty());
        assert!(was.token().is_empty());

        // The IDs are the same on both servers, so only the connection tells them apart.
        old(ready("me"));
        old(Ev::LoggedOut);
        old(Ev::LoggedIn { instance: "http://127.0.0.1:2".into(), token: "one".into() });
        for e in rx.try_iter() {
            a.on_ev(e);
        }
        assert!(a.screen == Screen::Connecting && a.d.guilds.is_empty());
        assert!(a.cfg.accounts.list.iter().all(|k| !k.ended));
        assert_eq!(a.cfg.accounts.token("http://127.0.0.1:2").as_deref(), Some("two"));
        assert!(!read(&d, "accounts/127.0.0.1+2+http/1/drafts").unwrap_or_default().contains("secret"));
        assert!(read(&d, "accounts/127.0.0.1+1+http/1/drafts").unwrap().contains("secret"));
    }

    #[test]
    fn an_ended_session_is_a_matter_of_its_own_account() {
        let d = dir("ended");
        let (mut a, _rx) = two(&d);
        // Being offline changes nothing.
        a.on_ev(Ev::Offline(Some("connection lost".into())));
        assert_eq!(a.cfg.accounts.token("http://127.0.0.1:1").as_deref(), Some("one"));
        a.on_ev(Ev::LoggedOut);
        let ended: Vec<bool> = a.cfg.accounts.list.iter().map(|k| k.ended).collect();
        assert_eq!(ended, [false, true]);
        assert_eq!(a.cfg.accounts.token("http://127.0.0.1:1"), None);
        assert!(a.cfg.accounts.label(1).ends_with("(sign in again)"));

        a.accounts_act(Do::Use(0));
        assert!(a.change_over());
        assert_eq!(a.cfg.accounts.token("http://127.0.0.1:2").as_deref(), Some("two"));
        a.accounts_act(Do::Use(1));
        assert!(a.change_over());
        assert_eq!(a.cfg.instance, "http://127.0.0.1:1");
        a.sign_in();
        assert!(matches!(&a.screen, Screen::Login { error: Some(e), .. } if e.contains("me")));
        // Signing in again takes the mark away.
        a.cfg.accounts.arrived("http://127.0.0.1:1", &who(1, "me"), "three").unwrap();
        assert!(!Accounts::load(d.0.clone()).list[1].ended);
    }

    #[test]
    fn what_would_be_lost_is_asked_about_first() {
        let d = dir("asks");
        let (mut a, _rx) = two(&d);
        a.open(100);
        a.post(json!({"content": "hi"}), vec![], "hi".into());
        a.accounts_act(Do::Use(0));
        assert!(a.next.is_none());
        let Some(Popup::Menu { items, .. }) = &a.popup else { panic!("no question") };
        assert_eq!(items[0].0, "Stop sending and switch");
        a.act(Act::Accounts(Do::SureUse(0)));
        assert!(a.change_over() && a.pending.is_empty());
    }
}
