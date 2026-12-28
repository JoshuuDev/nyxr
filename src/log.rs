//! The audit log: who changed what in a server.

use crate::admin::{Line, Page, Rows};
use crate::app::*;
use crate::model::*;
use crate::net::Ev;
use crate::view::display::Display;
use serde::Deserialize;
use serde_json::Value;

const PAGE: usize = 50;

const KINDS: &[(u32, &str)] = &[
    (0, "All actions"),
    (24, "Timeouts and nicknames"),
    (20, "Kicks"),
    (22, "Bans"),
    (23, "Unbans"),
    (72, "Deleted messages"),
    (73, "Messages deleted at once"),
    (25, "Member role changes"),
    (11, "Channel changes"),
    (31, "Role changes"),
    (1, "Server changes"),
    (10, "New channels"),
    (12, "Deleted channels"),
    (13, "New channel permissions"),
    (14, "Changed channel permissions"),
    (15, "Reset channel permissions"),
    (21, "Inactive members removed"),
    (26, "Voice moves"),
    (27, "Voice disconnections"),
    (28, "Bots added"),
    (30, "New roles"),
    (32, "Deleted roles"),
    (40, "New invites"),
    (41, "Changed invites"),
    (42, "Revoked invites"),
    (50, "New webhooks"),
    (51, "Changed webhooks"),
    (52, "Deleted webhooks"),
    (60, "New emoji"),
    (61, "Changed emoji"),
    (62, "Deleted emoji"),
    (74, "Pinned messages"),
    (75, "Unpinned messages"),
    (83, "Stages started"),
    (84, "Changed stages"),
    (85, "Stages ended"),
    (90, "New stickers"),
    (91, "Changed stickers"),
    (92, "Deleted stickers"),
    (110, "New threads"),
    (111, "Changed threads"),
    (112, "Deleted threads"),
    (130, "New soundboard sounds"),
    (131, "Changed soundboard sounds"),
    (132, "Deleted soundboard sounds"),
];

pub fn kinds(g: Id, by: Id) -> Vec<(String, Act)> {
    KINDS.iter().map(|&(kind, label)| (label.into(), Act::Admin(g, Page::Log(kind, by)))).collect()
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Log {
    audit_log_entries: Vec<Entry>,
    #[serde(deserialize_with = "nul")]
    users: Vec<User>,
    #[serde(deserialize_with = "nul")]
    threads: Vec<Channel>,
    #[serde(skip)]
    more: bool,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Entry {
    #[serde(deserialize_with = "id")]
    pub id: Id,
    #[serde(rename = "action_type")]
    pub kind: u32,
    #[serde(deserialize_with = "oid")]
    pub user_id: Id,
    #[serde(deserialize_with = "nul")]
    target_id: String,
    #[serde(deserialize_with = "nul")]
    reason: String,
    #[serde(deserialize_with = "nul")]
    options: Value,
    #[serde(deserialize_with = "nul")]
    changes: Vec<Change>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Change {
    #[serde(deserialize_with = "nul")]
    key: String,
    old_value: Value,
    new_value: Value,
}

/// Something that was done to someone before.
#[derive(Clone, PartialEq, Debug)]
pub struct Past {
    pub id: Id,
    pub at: i64,
    pub what: &'static str,
    pub why: String,
    pub by: Id,
}

/// The most entries Fluxer gives at once.
const FULL: usize = 100;

/// How far back the log has been read. Fluxer can't look for what was done to one
/// person, only for one kind of entry, so each kind has a place of its own.
#[derive(Clone, PartialEq, Debug)]
pub struct Trail(Vec<(u32, Option<Id>)>);

impl Trail {
    pub fn new(kinds: &[u32]) -> Trail {
        Trail(kinds.iter().map(|k| (*k, Some(Id::MAX))).collect())
    }

    /// Whether there is something older that hasn't been read.
    pub fn more(&self) -> bool {
        self.0.iter().any(|k| k.1.is_some())
    }

    /// Since when nothing is missing, unless everything has been read.
    pub fn since(&self) -> Option<i64> {
        self.0.iter().filter_map(|k| k.1).filter(|i| *i != Id::MAX).max().map(unix_secs)
    }

    /// Notes what a page of one kind held.
    fn read(&mut self, kind: u32, page: &[Entry]) {
        let last = page.last().map(|e| e.id).filter(|_| page.len() >= FULL);
        self.0.iter_mut().filter(|k| k.0 == kind).for_each(|k| k.1 = last);
    }
}

/// What moderators did to someone, as far as the log has been read.
#[derive(Clone)]
pub struct Record {
    /// The newest first.
    pub past: Vec<Past>,
    /// Who did it.
    pub users: Vec<User>,
    trail: Trail,
}

impl Record {
    pub fn new() -> Record {
        Record { past: vec![], users: vec![], trail: Trail::new(&[20, 22, 23, 24]) }
    }

    /// Whether there is something older that hasn't been read.
    pub fn more(&self) -> bool {
        self.trail.more()
    }

    /// Since when nothing is missing, unless everything has been read.
    pub fn since(&self) -> Option<i64> {
        self.trail.since()
    }

    /// Reads the next page of each kind. None if that can't be done.
    pub fn read(mut self, h: &crate::net::Http, guild: Id, user: Id) -> Option<Record> {
        for (kind, before) in self.trail.0.clone().into_iter().filter_map(|k| Some((k.0, k.1?))) {
            let mut path = format!("/guilds/{guild}/audit-logs?limit={FULL}&action_type={kind}");
            if before != Id::MAX {
                path += &format!("&before={before}");
            }
            let l = h.get::<Log>(&path).ok()?;
            self.trail.read(kind, &l.audit_log_entries);
            let found: Vec<Past> = l.audit_log_entries.iter().filter_map(|e| e.past(user)).collect();
            self.users.extend(l.users.into_iter().filter(|u| found.iter().any(|p| p.by == u.id)));
            found.into_iter().for_each(|p| self.add(p));
        }
        Some(self)
    }

    pub fn add(&mut self, p: Past) {
        let at = self.past.partition_point(|o| o.id > p.id);
        if self.past.get(at).is_none_or(|o| o.id != p.id) {
            self.past.insert(at, p);
        }
    }
}

impl Entry {
    /// The message it says was deleted. Nothing in it says whose that was.
    pub fn message(&self) -> Option<Id> {
        self.target_id.parse().ok().filter(|_| self.kind == 72)
    }

    /// Whom it is about, if that is a person.
    pub fn about(&self) -> Option<Id> {
        let person = matches!(self.kind, 20 | 22..=25 | 28);
        self.target_id.parse().ok().filter(|u| person && *u != 0)
    }

    /// Why, as far as whoever did it said so.
    pub fn why(&self) -> &str {
        self.reason.trim()
    }

    /// Whether it says that someone was made to leave.
    pub fn out(&self) -> bool {
        matches!(self.kind, 20 | 22)
    }

    /// Whether it is about someone who isn't in the server because of it.
    pub fn gone(&self) -> bool {
        self.out() || self.kind == 23
    }

    /// The change of a timeout, if there was one, and when it ends now.
    fn quiet(&self) -> Option<Option<&str>> {
        let c = self.changes.iter().find(|c| self.kind == 24 && c.key == QUIET)?;
        Some(c.new_value.as_str())
    }

    pub fn past(&self, user: Id) -> Option<Past> {
        if self.target_id.parse() != Ok(user) {
            return None;
        }
        let what = match self.kind {
            20 => "kicked",
            22 => "banned",
            23 => "unbanned",
            24 => {
                self.quiet()??;
                "timed out"
            }
            _ => return None,
        };
        Some(Past { id: self.id, at: unix_secs(self.id), what, why: self.reason.clone(), by: self.user_id })
    }
}

const QUIET: &str = "communication_disabled_until";

impl Log {
    /// Asks for the entries before one, or for the newest, of everyone or of one person.
    pub fn page(h: &crate::net::Http, guild: Id, before: Option<Id>, by: Option<Id>) -> Result<Log, String> {
        let before = before.map_or(String::new(), |i| format!("&before={i}"));
        let by = by.map_or(String::new(), |u| format!("&user_id={u}"));
        let mut l = h.get::<Log>(&format!("/guilds/{guild}/audit-logs?limit={PAGE}{by}{before}"))?;
        l.more = l.audit_log_entries.len() >= PAGE;
        l.order();
        Ok(l)
    }

    /// Fluxer sums up deleted messages while it answers. That gets a new ID, but stays where
    /// they were, and asking for what is before it would start over.
    fn order(&mut self) {
        self.audit_log_entries.sort_by_key(|e| std::cmp::Reverse(e.id));
    }

    pub fn entries(&self) -> &[Entry] {
        &self.audit_log_entries
    }

    pub fn users(&self) -> &[User] {
        &self.users
    }

    /// Learns the name of someone it is about.
    pub fn meet(&mut self, u: User) {
        if !self.users.iter().any(|x| x.id == u.id) {
            self.users.push(u);
        }
    }

    pub fn more(&self) -> bool {
        self.more
    }

    /// Adds what has just happened. Says whether that is news.
    pub fn happened(&mut self, e: Entry) -> bool {
        let at = self.audit_log_entries.partition_point(|o| o.id > e.id);
        let new = self.audit_log_entries.get(at).is_none_or(|o| o.id != e.id);
        if new {
            self.audit_log_entries.insert(at, e);
        }
        new
    }

    /// Forgets the oldest entries beyond `most`. Says whether there were any.
    pub fn cut(&mut self, most: usize) -> bool {
        let long = self.audit_log_entries.len() > most;
        self.audit_log_entries.truncate(most);
        long
    }

    /// Takes in a new first page. What came while that was on its way stays.
    pub fn renew(&mut self, new: Log) {
        let first = new.audit_log_entries.first().map_or(0, |e| e.id);
        let old = std::mem::replace(self, new);
        self.users.extend(old.users);
        for e in old.audit_log_entries.into_iter().take_while(|e| e.id > first) {
            self.happened(e);
        }
    }

    /// Adds an older page, or replaces everything with a new first one.
    pub fn join(mut self, new: Log) -> Log {
        let last = self.audit_log_entries.last().map_or(0, |e| e.id);
        if new.audit_log_entries.first().is_some_and(|e| e.id >= last) {
            return new;
        }
        self.audit_log_entries.extend(new.audit_log_entries);
        self.users.extend(new.users);
        self.threads.extend(new.threads);
        self.more = new.more;
        self
    }
}

/// What happened, in words that go between a person and its target.
fn verb(kind: u32) -> &'static str {
    match kind {
        1 => "changed the server",
        10 => "made the channel",
        11 => "changed the channel",
        12 => "deleted the channel",
        13..=15 => "changed who can use",
        20 => "kicked",
        21 => "removed inactive members",
        22 => "banned",
        23 => "unbanned",
        24 => "changed",
        25 => "changed the roles of",
        26 => "moved someone in voice",
        27 => "disconnected someone from voice",
        28 => "added the bot",
        30 => "made the role",
        31 => "changed the role",
        32 => "deleted the role",
        40 => "made the invite",
        41 => "changed the invite",
        42 => "revoked the invite",
        50 => "made the webhook",
        51 => "changed the webhook",
        52 => "deleted the webhook",
        60 => "added the emoji",
        61 => "changed the emoji",
        62 => "deleted the emoji",
        72 => "deleted a message in",
        73 => "deleted many messages in",
        74 => "pinned a message in",
        75 => "unpinned a message in",
        83 => "started a stage",
        84 => "changed a stage",
        85 => "ended a stage",
        90 => "added the sticker",
        91 => "changed the sticker",
        92 => "deleted the sticker",
        110 => "started the thread",
        111 => "changed the thread",
        112 => "deleted the thread",
        130 => "added the sound",
        131 => "changed the sound",
        132 => "deleted the sound",
        _ => "did something this version doesn't know",
    }
}

/// A changed value, if it can be said in a few words.
fn short(v: &Value) -> Option<String> {
    let s = match v {
        Value::Null => "nothing".into(),
        Value::Bool(b) => if *b { "yes" } else { "no" }.into(),
        Value::Number(n) => n.to_string(),
        Value::String(s) if s.is_empty() => "nothing".into(),
        Value::String(s) => s.split_whitespace().collect::<Vec<_>>().join(" "),
        _ => return None,
    };
    let cut: String = s.chars().take(40).collect();
    Some(if cut.len() < s.len() { cut + "…" } else { cut })
}

/// Names of permissions, as Fluxer lists them, in a few words.
fn listed(v: &Value) -> Vec<String> {
    let all = v.as_array().into_iter().flatten().filter_map(|s| s.as_str());
    all.map(|s| s.to_lowercase().replace('_', " ")).collect()
}

/// What one entry holds, for a page of its own.
#[derive(Default)]
pub struct Whole {
    /// What it was about and what that was, such as "Channel" and "#general".
    pub facts: Vec<(&'static str, String)>,
    /// What changed, from what, and to what.
    pub changes: Vec<(String, Option<String>, Option<String>)>,
    /// Where it can still be looked at: a channel, and a message in it.
    pub place: Option<(Id, Option<Id>)>,
}

/// A value in full, or that there is one, where it says nothing to a person.
fn full(key: &str, v: &Value) -> Option<String> {
    let s = match v {
        Value::Null => return None,
        Value::Bool(b) => if *b { "yes" } else { "no" }.into(),
        Value::Number(n) => n.to_string(),
        Value::String(s) if s.is_empty() => return None,
        Value::String(_) if key.contains("hash") => "a picture".into(),
        Value::String(s) => s.chars().take(500).collect(),
        Value::Array(a) => format!("{} of them", a.len()),
        Value::Object(_) => return None,
    };
    Some(s)
}

fn told(c: &Change, display: &Display) -> Option<String> {
    if c.key == QUIET {
        // That it is over has been said.
        return c.new_value.as_str().and_then(iso_secs).map(|t| format!("until {}", display.full_time(t)));
    }
    let key = c.key.trim_end_matches("_diff").replace('_', " ");
    for v in [&c.new_value, &c.old_value] {
        if v.is_object() {
            let mut parts = Vec::new();
            for (k, sign) in [("added", "+"), ("removed", "-")] {
                parts.extend(listed(&v[k]).into_iter().map(|s| format!("{sign}{s}")));
            }
            return (!parts.is_empty()).then(|| format!("{key}: {}", parts.join(", ")));
        }
    }
    // Hashes, IDs and bits say nothing to a person.
    let dull = key.ends_with("id")
        || key.ends_with("ids")
        || key.contains("hash")
        || key.contains("permission")
        || key == "code";
    if dull || matches!(c.key.as_str(), "type" | "flags" | "position") {
        return None;
    }
    let new = short(&c.new_value)?;
    Some(match short(&c.old_value) {
        Some(old) if !c.old_value.is_null() => format!("{key}: {old} to {new}"),
        _ => format!("{key}: {new}"),
    })
}

impl App {
    /// Fetches the log, or what is older than what is shown.
    pub fn fetch_log(&mut self, guild: Id, older: bool) {
        let Some(Popup::Admin(a)) = &self.popup else { return };
        let page = a.page;
        let Page::Log(kind, by) = page else { return };
        let mut path = format!("/guilds/{guild}/audit-logs?limit={PAGE}");
        if kind != 0 {
            path += &format!("&action_type={kind}");
        }
        if by != 0 {
            path += &format!("&user_id={by}");
        }
        if older {
            let Some(Ok(Rows::Log(l))) = &a.rows else { return };
            let Some(e) = l.audit_log_entries.last() else { return };
            path += &format!("&before={}", e.id);
        }
        self.net.side(move |h| {
            let rows = h.get::<Log>(&path).map(|mut l| {
                l.more = l.audit_log_entries.len() >= PAGE;
                Rows::Log(l)
            });
            Some(Ev::AdminRows { guild, page, rows })
        });
    }

    pub fn log_name(&self, g: Id, l: &Log, id: Id) -> Option<String> {
        if self.d.users.contains_key(&id) {
            return Some(self.d.user_name(id, g));
        }
        l.users.iter().find(|u| u.id == id).map(|u| u.display().to_string())
    }

    /// What an entry is about, if it still has a name.
    fn log_target(&self, g: Id, l: &Log, e: &Entry) -> String {
        let id: Id = e.target_id.parse().unwrap_or(0);
        let opt = |k: &str| e.options[k].as_str().unwrap_or_default().to_string();
        // What is gone is only named in the changes.
        let was = |k: &str| {
            let c = e.changes.iter().find(|c| c.key == k);
            c.and_then(|c| [&c.new_value, &c.old_value].into_iter().find_map(|v| v.as_str())).map(str::to_string)
        };
        let chan = |id: Id| {
            let known = self.d.channels.get(&id).or_else(|| l.threads.iter().find(|t| t.id == id));
            known.map(|c| format!("{}{}", c.mark(), c.name))
        };
        let name = match e.kind {
            10..=15 | 110..=112 => chan(id).or_else(|| was("name")),
            20 | 22..=25 | 28 => self.log_name(g, l, id),
            30..=32 => {
                let known = self.d.guild(g).and_then(|g| g.roles.get(&id)).map(|r| r.name.clone());
                known.or_else(|| was("name")).or_else(|| Some(opt("role_name")))
            }
            40..=42 if self.cfg.streamer => Some("(hidden)".into()),
            40..=42 => was("code").or_else(|| Some(e.target_id.clone())),
            50..=52 | 60..=62 | 90..=92 | 130..=132 => was("name"),
            72..=75 => chan(opt("channel_id").parse().unwrap_or(id)),
            _ => return String::new(),
        };
        name.filter(|n| !n.is_empty()).unwrap_or_else(|| "something that is gone".into())
    }

    pub fn log_page(&self, a: &crate::admin::Admin, kind: u32, by: Id) -> crate::admin::Listing {
        let g = a.guild;
        let mut top = vec![("Filter", Act::Judge(crate::judge::Do::Kinds(g, by)))];
        if by != 0 {
            top.push(("Everyone", Act::Admin(g, Page::Log(kind, 0))));
        }
        if kind != 0 {
            top.push(("Show all", Act::Admin(g, Page::Log(0, 0))));
        }
        let mut note = KINDS.iter().find(|k| k.0 == kind).map_or(String::new(), |k| k.1.into());
        if by != 0 {
            note += &format!(" by {}", self.d.user_name(by, g));
        }
        match &a.rows {
            None => ("Loading".into(), top, vec![]),
            Some(Err(e)) => (e.clone(), top, vec![]),
            Some(Ok(Rows::Log(l))) => {
                let rows = self.log_lines(g, l, kind, by);
                if rows.is_empty() {
                    note += " (none)";
                }
                (note, top, rows)
            }
            _ => (note, top, vec![]),
        }
    }

    /// What an entry says, and the details: when, why and what changed.
    pub fn log_words(&self, g: Id, l: &Log, e: &Entry) -> (String, String) {
        let who = self.log_name(g, l, e.user_id).unwrap_or_else(|| "Someone".into());
        let verb = match e.quiet() {
            Some(Some(_)) => "timed out",
            Some(None) => "ended the timeout of",
            None => verb(e.kind),
        };
        let text = format!("{who} {verb} {}", self.log_target(g, l, e));
        let mut sub = vec![self.cfg.display.clock(unix_secs(e.id))];
        if let Some(n) = e.options["count"].as_u64().filter(|n| *n > 1) {
            sub.push(format!("{n} times"));
        }
        if !e.reason.is_empty() {
            sub.push(format!("because: {}", e.reason));
        }
        // The name of what was made or deleted is already there.
        let named = |c: &&Change| c.key == "name" && (c.old_value.is_null() || c.new_value.is_null());
        sub.extend(e.changes.iter().filter(|c| !named(c)).filter_map(|c| told(c, &self.cfg.display)));
        (text.trim_end().into(), sub.join(", "))
    }

    /// Everything an entry says, where `log_words` has to be brief.
    pub fn log_whole(&self, g: Id, l: &Log, e: &Entry) -> Whole {
        let mut w = Whole::default();
        let id: Id = e.target_id.parse().unwrap_or(0);
        let opt = |k: &str| match &e.options[k] {
            Value::String(s) if !s.is_empty() => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            Value::Bool(b) => Some(if *b { "yes" } else { "no" }.into()),
            _ => None,
        };
        let what = match e.kind {
            10..=15 | 72..=75 => "Channel",
            110..=112 => "Thread",
            30..=32 => "Role",
            40..=42 => "Invite",
            50..=52 => "Webhook",
            60..=62 => "Emoji",
            90..=92 => "Sticker",
            130..=132 => "Sound",
            _ => "",
        };
        if !what.is_empty() {
            w.facts.push((what, self.log_target(g, l, e)));
        }
        let chan = opt("channel_id").and_then(|s| s.parse::<Id>().ok());
        for (k, label) in [
            ("count", "How many"),
            ("members_removed", "Members removed"),
            ("delete_member_days", "Days of messages deleted"),
            ("max_uses", "Uses allowed"),
            ("max_age", "Seconds it lasts"),
            ("temporary", "Only for a visit"),
        ] {
            w.facts.extend(opt(k).map(|s| (label, s)));
        }
        if let (13..=15, Some(id)) = (e.kind, opt("id").and_then(|s| s.parse::<Id>().ok())) {
            let role = self.d.guild(g).and_then(|g| g.roles.get(&id)).map(|r| r.name.clone());
            let whose = role.or_else(|| opt("role_name")).or_else(|| self.log_name(g, l, id));
            w.facts.extend(whose.map(|s| ("For", s)));
        }
        let there = match e.kind {
            10 | 11 | 13..=15 | 110 | 111 => Some((id, None)),
            74 | 75 => chan.map(|c| (c, opt("message_id").and_then(|m| m.parse().ok()).or(Some(id)))),
            _ => chan.map(|c| (c, None)),
        };
        w.place = there.filter(|p| self.d.sees(p.0));
        for c in &e.changes {
            let mut key = c.key.trim_end_matches("_diff").replace('_', " ");
            if let Some(first) = key.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            if c.key == QUIET {
                let at = |v: &Value| v.as_str().and_then(iso_secs).map(|t| self.cfg.display.full_time(t));
                w.changes.push(("Timed out until".into(), at(&c.old_value), at(&c.new_value)));
                continue;
            }
            if c.key == "roles" {
                // Only which came and which went.
                let ids = |v: &Value| -> Vec<Id> {
                    v.as_array().into_iter().flatten().filter_map(|r| r.as_str()?.parse().ok()).collect()
                };
                let (old, new) = (ids(&c.old_value), ids(&c.new_value));
                let names = |of: &[Id], not: &[Id]| {
                    let all = of.iter().filter(|r| !not.contains(r)).map(|r| {
                        let role = self.d.guild(g).and_then(|g| g.roles.get(r));
                        role.map_or_else(|| "a role that is gone".into(), |r| r.name.clone())
                    });
                    Some(all.collect::<Vec<_>>().join(", ")).filter(|s| !s.is_empty())
                };
                w.facts.extend(names(&new, &old).map(|s| ("Roles given", s)));
                w.facts.extend(names(&old, &new).map(|s| ("Roles taken", s)));
                continue;
            }
            let diff = [&c.new_value, &c.old_value].into_iter().find(|v| v.is_object());
            if let Some(v) = diff {
                let part = |k: &str| Some(listed(&v[k]).join(", ")).filter(|s| !s.is_empty());
                for (k, s) in [("added", "added"), ("removed", "removed")] {
                    if let Some(all) = part(k) {
                        w.changes.push((format!("{key}, {s}"), None, Some(all)));
                    }
                }
                continue;
            }
            // Bits and the IDs of other things can't be read.
            if key.ends_with(" id") || key.ends_with(" ids") || key.contains("ermission") || c.key == "code" {
                continue;
            }
            let (old, new) = (full(&c.key, &c.old_value), full(&c.key, &c.new_value));
            if old.is_some() || new.is_some() {
                w.changes.push((key, old, new));
            }
        }
        w
    }

    fn log_lines(&self, g: Id, l: &Log, kind: u32, by: Id) -> Vec<Line> {
        let mut day = String::new();
        let mut rows = Vec::new();
        for e in &l.audit_log_entries {
            let t = unix_secs(e.id);
            let d = crate::day_name(t);
            if d != day {
                rows.push(Line { text: d.clone(), head: true, ..Default::default() });
                day = d;
            }
            let (text, sub) = self.log_words(g, l, e);
            let mut acts = Vec::new();
            if by == 0 && e.user_id != 0 {
                acts.push(("Only theirs", Act::Admin(g, Page::Log(kind, e.user_id))));
            }
            rows.push(Line { text, sub, acts, ..Default::default() });
        }
        if l.more {
            rows.push(Line { text: "Show older".into(), main: Some(Act::OlderLog(g)), ..Default::default() });
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn log(ids: &[u64]) -> Log {
        let v: Vec<Value> = ids.iter().map(|i| json!({"id": i.to_string(), "action_type": 1})).collect();
        serde_json::from_value(json!({"audit_log_entries": v, "users": null})).unwrap()
    }

    #[test]
    fn a_page_goes_on_after_its_oldest_entry() {
        // Three deleted messages were summed up just now, in the middle of the page.
        let v: Vec<Value> = [90, 80, 99, 40].iter().map(|i| json!({"id": i.to_string(), "action_type": 73})).collect();
        let mut l: Log = serde_json::from_value(json!({"audit_log_entries": v})).unwrap();
        l.order();
        assert_eq!(l.entries().iter().map(|e| e.id).collect::<Vec<_>>(), [99, 90, 80, 40]);
        let mut l: Log = serde_json::from_value(json!({"audit_log_entries": &v[..3]})).unwrap();
        l.order();
        assert_eq!(l.entries().last().unwrap().id, 80);
    }

    #[test]
    fn older_pages_are_added_and_new_ones_replace() {
        let ids = |l: &Log| l.audit_log_entries.iter().map(|e| e.id).collect::<Vec<_>>();
        assert_eq!(ids(&log(&[9, 8]).join(log(&[7, 6]))), [9, 8, 7, 6]);
        assert_eq!(ids(&log(&[9, 8]).join(log(&[10, 9]))), [10, 9]);
        assert_eq!(ids(&log(&[9]).join(log(&[]))), [9]);
    }

    #[test]
    fn what_happens_goes_in_once_and_in_order() {
        let ids = |l: &Log| l.entries().iter().map(|e| e.id).collect::<Vec<_>>();
        let mut l = log(&[9, 7]);
        let new = [10, 8, 10].map(|i| l.happened(Entry { id: i, ..Default::default() }));
        assert_eq!((ids(&l), new), (vec![10, 9, 8, 7], [true, true, false]));
        // Asked for anew, while one more came.
        l.renew(log(&[9, 8]));
        assert_eq!(ids(&l), [10, 9, 8]);
        assert!(l.cut(2) && !l.cut(2));
        assert_eq!(ids(&l), [10, 9]);
    }

    #[test]
    fn each_kind_is_read_to_its_own_end() {
        let page = |last: Id, n: usize| -> Vec<Entry> {
            (0..n as Id).rev().map(|i| Entry { id: last + i, ..Default::default() }).collect()
        };
        let mut t = Trail::new(&[20, 22]);
        assert!(t.more() && t.since().is_none());
        // A full page may go on, a short one is the last.
        t.read(20, &page(900 << 32, FULL));
        t.read(22, &page(5 << 32, 3));
        assert_eq!(t, Trail(vec![(20, Some(900 << 32)), (22, None)]));
        assert_eq!(t.since(), Some(unix_secs(900 << 32)));
        t.read(20, &[]);
        assert!(!t.more() && t.since().is_none());
    }

    #[test]
    fn what_was_done_to_someone() {
        let e = |v: Value| serde_json::from_value::<Entry>(v).unwrap();
        let quiet = |to: Value| {
            e(json!({"id": "5", "action_type": 24, "user_id": "1", "target_id": "7", "reason": "Loud",
                "changes": [{"key": "communication_disabled_until", "new_value": to}]}))
        };
        let p = quiet(json!("2026-01-01T00:00:00Z")).past(7).unwrap();
        assert_eq!((p.id, p.what, p.why.as_str(), p.by), (5, "timed out", "Loud", 1));
        // Someone else, and the end of a timeout.
        assert!(quiet(json!("2026-01-01T00:00:00Z")).past(8).is_none());
        assert!(quiet(Value::Null).past(7).is_none());
        assert_eq!(quiet(Value::Null).about(), Some(7));
        // A channel's ID isn't a person's. Neither is nothing.
        assert_eq!(e(json!({"id": "5", "action_type": 11, "target_id": "7"})).about(), None);
        assert_eq!(e(json!({"id": "5", "action_type": 22, "target_id": null, "changes": null})).about(), None);
    }

    #[test]
    fn changes_in_words() {
        let say = |v: Value| told(&serde_json::from_value::<Change>(v).unwrap(), &Display::default());
        assert_eq!(say(json!({"key": "name", "old_value": "a", "new_value": "b"})).unwrap(), "name: a to b");
        assert_eq!(say(json!({"key": "nsfw", "new_value": true})).unwrap(), "nsfw: yes");
        assert_eq!(say(json!({"key": "icon_hash", "new_value": "ab12"})), None);
        let diff = json!({"key": "permissions_diff", "new_value": {"added": ["KICK_MEMBERS"], "removed": []}});
        assert_eq!(say(diff).unwrap(), "permissions: +kick members");
    }
}
