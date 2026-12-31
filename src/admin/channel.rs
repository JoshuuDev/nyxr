//! The settings of one channel or category: what it is, and who can do what there.

use super::desk::{number, rule_value, Do, Of, Slide};
use super::kit::{Entry, Item, Style, Tone};
use super::overview::{choices, set};
use super::perms::{applies, CONNECT, PERMS, REGION, VIEW};
use super::*;
use crate::icons::{Glyph, Sign};

/// The waits slow mode can have, in seconds.
const WAITS: [i64; 14] = [0, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 21600];
const DAYS: [(i64, &str); 4] = [(60, "1 hour"), (1440, "1 day"), (4320, "3 days"), (10080, "1 week")];
/// How often one person can be in a voice channel at once, unless it says otherwise.
const DEVICES: i64 = 5;

fn wait(n: i64) -> String {
    let some = |n: i64, s: &str| format!("{n} {s}{}", if n == 1 { "" } else { "s" });
    match n {
        0 => "Off".into(),
        n if n < 60 => some(n, "second"),
        n if n < 3600 => some(n / 60, "minute"),
        n => some(n / 3600, "hour"),
    }
}

/// The most bits per second a voice channel can have.
fn best(features: &[String]) -> i64 {
    [384, 256, 128].into_iter().find(|n| features.iter().any(|f| *f == format!("AUDIO_BITRATE_{n}_KBPS"))).unwrap_or(96)
        * 1000
}

fn slider(of: Of, key: &str, text: &str, help: &str, now: String, at: i64, stops: Vec<i64>) -> Item {
    // What lies between two stops shows at the one below.
    let place = stops.iter().rposition(|n| *n <= at).unwrap_or(0);
    let n = stops.len();
    let act = Some(Box::new(Slide { of, key: key.into(), stops }));
    Item::Slider { text: text.into(), help: help.into(), now, at: place, stops: n, act }
}

/// What a channel says about someone, without those it says nothing about.
fn said(c: &Channel) -> Vec<(Id, u64, u64)> {
    let mut v: Vec<_> =
        c.permission_overwrites.iter().filter(|o| o.allow | o.deny != 0).map(|o| (o.id, o.allow, o.deny)).collect();
    v.sort_unstable();
    v
}

impl App {
    pub(super) fn kind_name(c: &Channel) -> &'static str {
        match c.kind {
            4 => "Category",
            2 => "Voice channel",
            5 => "Announcement channel",
            13 => "Stage",
            15 => "Forum",
            16 => "Media channel",
            998 => "Link",
            _ => "Text channel",
        }
    }

    pub(super) fn chan_title(c: &Channel) -> String {
        if matches!(c.kind, 0 | 5) {
            format!("{}{}", c.mark(), c.name)
        } else {
            c.name.clone()
        }
    }

    /// The pages of a channel, on the left.
    pub(super) fn channel_side(&self, a: &Admin, id: Id) -> Vec<Entry> {
        let Some(c) = self.d.channels.get(&id) else { return vec![] };
        let g = c.guild_id;
        let page = |sign, text: &str, page: Page| Entry::Page {
            sign: Some(sign),
            text: text.into(),
            act: Act::Admin(g, page),
            on: std::mem::discriminant(&page) == std::mem::discriminant(&a.page)
                || matches!((page, a.page), (Page::Webhooks(_), Page::HookTo(..))),
            danger: false,
        };
        let mut v = Vec::new();
        if self.d.can(g, CHANNELS) {
            v.push(page(Sign::Menu(Glyph::Left), "All channels", Page::Channels));
            v.push(Entry::Gap);
        }
        v.push(page(Sign::Settings, "Overview", Page::Channel(id)));
        if self.d.edits_access(id) {
            v.push(page(Sign::Menu(Glyph::Padlock), "Permissions", Page::Access(id, 0)));
        }
        if !matches!(c.kind, 4 | 998) {
            v.push(page(Sign::Menu(Glyph::PersonAdd), "Invites", Page::ChanInvites(id)));
        }
        if matches!(c.kind, 0 | 5 | 15 | 16) && self.d.can_in(id, crate::webhooks::WEBHOOKS) {
            v.push(page(Sign::Menu(Glyph::Hook), "Webhooks", Page::Webhooks(id)));
        }
        if self.d.can_in(id, CHANNELS) {
            v.push(Entry::Gap);
            let r = req("DELETE", format!("/channels/{id}"), json!({}), "");
            v.push(Entry::Page {
                sign: Some(Sign::Delete),
                text: if c.kind == 4 { "Delete category" } else { "Delete channel" }.into(),
                act: sure(format!("Delete {} for everyone", c.name), r),
                on: false,
                danger: true,
            });
        }
        v
    }

    pub(super) fn channel_page(&self, a: &Admin, g: &Guild, id: Id) -> Vec<Item> {
        let Some(c) = self.d.channels.get(&id) else { return vec![Item::Text("This channel is gone.".into())] };
        match &a.rows {
            Some(Ok(Rows::Channel(_))) => {}
            Some(Err(e)) => {
                return vec![Item::Text(e.clone()), Item::button("Try again", Act::Admin(g.id, a.page), Style::Plain)]
            }
            _ => return vec![Item::Text("Loading".into())],
        }
        let of = Of::Channel(id);
        let kind = self.number_value(a, of, "type") as u16;
        let mut v = vec![Item::Gap(8.0)];
        let help = match kind {
            0 | 5 if !g.features.iter().any(|f| f == "TEXT_CHANNEL_FLEXIBLE_NAMES") => {
                "In lowercase, with dashes for spaces."
            }
            _ => "",
        };
        v.push(self.field_item(a, of, "name", "Name", help, "channel-name", true));
        if kind == 998 {
            v.push(self.field_item(
                a,
                of,
                "url",
                "Address",
                "Opens in the browser when someone clicks the channel.",
                "https://",
                true,
            ));
        }
        if matches!(kind, 0 | 5 | 15 | 16) {
            let (label, help) = if matches!(kind, 15 | 16) {
                ("Guidelines", "Shown to everyone who starts a post.")
            } else {
                ("Topic", "Shown at the top of the channel.")
            };
            v.push(self.field_item(a, of, "topic", label, help, "What this channel is for", true));
        }
        if matches!(kind, 0 | 2 | 13 | 15 | 16) {
            let n = self.number_value(a, of, "rate_limit_per_user");
            let help = "How long everyone waits between two messages. Those who may ignore it don't.";
            v.push(slider(of, "rate_limit_per_user", "Slow mode", help, wait(n), n, WAITS.into()));
        }
        if matches!(kind, 0 | 5) && !g.announcements_off {
            let on = kind == 5;
            v.push(Item::Switch {
                text: "Announcement channel".into(),
                help: "Other servers can follow it, and get the messages you publish.".into(),
                on,
                act: Some(set(of, "type", json!(if on { 0 } else { 5 }))),
                why: if c.kind == 5 && !on {
                    "Servers that follow it get nothing from it any more.".into()
                } else {
                    String::new()
                },
            });
        }
        if g.threads && matches!(kind, 0 | 5 | 15 | 16) {
            let post = matches!(kind, 15 | 16);
            v.push(Item::head(if post { "Posts" } else { "Threads" }));
            let now = self.value(a, of, "default_auto_archive_duration");
            let n = if now.is_null() { 4320 } else { number(&now) };
            v.push(Item::Choose {
                text: if post { "Close quiet posts after" } else { "Close quiet threads after" }.into(),
                help: "For new ones. They open again when someone writes.".into(),
                now: DAYS.iter().find(|d| d.0 == n).map_or_else(|| format!("{n} minutes"), |d| d.1.into()),
                act: Some(choices(
                    DAYS.map(|(n, s)| (s.to_string(), json!(n))).into(),
                    of,
                    "default_auto_archive_duration",
                    &json!(n),
                )),
            });
            let n = self.number_value(a, of, "default_thread_rate_limit_per_user");
            let text = if post { "Slow mode in new posts" } else { "Slow mode in new threads" };
            v.push(slider(of, "default_thread_rate_limit_per_user", text, "", wait(n), n, WAITS.into()));
            if post {
                v.push(Item::button("Edit tags", Act::Threads(id, crate::threads::Tab::Forum), Style::Plain));
            }
        }
        if matches!(kind, 2 | 13) {
            self.voice_part(a, g, id, kind, &mut v);
        }
        if kind != 998 {
            self.age_part(a, c, of, &mut v);
        }
        v.push(Item::Gap(16.0));
        v
    }

    fn voice_part(&self, a: &Admin, g: &Guild, id: Id, kind: u16, v: &mut Vec<Item>) {
        let of = Of::Channel(id);
        v.push(Item::head("Voice"));
        let most = if kind == 13 { 64_000 } else { best(&g.features) };
        let now = self.number_value(a, of, "bitrate");
        let n = if now == 0 { 64_000.min(most) } else { now };
        let stops = (1..=most / 8000).map(|n| n * 8000).collect();
        v.push(slider(
            of,
            "bitrate",
            "Sound quality",
            "More sounds better, and needs a faster connection from everyone.",
            format!("{} kbps", n / 1000),
            n,
            stops,
        ));
        let n = self.number_value(a, of, "user_limit");
        let stops: Vec<i64> =
            if kind == 13 { [0, 50, 100, 250, 500, 1000, 2500, 5000, 10_000].into() } else { (0..=99).collect() };
        let now = if n == 0 { "No limit".into() } else { n.to_string() };
        v.push(slider(of, "user_limit", "Room for", "How many people can be in at once.", now, n, stops));
        if kind != 2 {
            return;
        }
        if self.d.can_in(id, REGION) {
            let now = self.value(a, of, "rtc_region");
            let all = a.desk.regions.as_ref().filter(|r| r.0 == id).map(|r| r.1.as_slice()).unwrap_or_default();
            let mut menu = vec![("Automatic".to_string(), Value::Null)];
            menu.extend(
                all.iter().map(|r| (if r.name.is_empty() { r.id.clone() } else { r.name.clone() }, json!(r.id))),
            );
            let name = menu.iter().find(|m| m.1 == now).map(|m| m.0.clone());
            v.push(Item::Choose {
                text: "Region".into(),
                help: "Where the call is hosted. Closer is faster.".into(),
                now: name.unwrap_or_else(|| now.as_str().unwrap_or("Automatic").into()),
                act: (!all.is_empty()).then(|| choices(menu, of, "rtc_region", &now)),
            });
        }
        let now = self.value(a, of, "voice_connection_limit");
        let n = if now.is_null() { DEVICES } else { number(&now) };
        v.push(slider(
            of,
            "voice_connection_limit",
            "Devices for each person",
            "How often someone can be in here at once.",
            n.to_string(),
            n,
            (1..=20).chain([25, 50, 100]).collect(),
        ));
    }

    /// The age restriction and the warning, which a channel can take over from what it is in.
    fn age_part(&self, a: &Admin, c: &Channel, of: Of, v: &mut Vec<Item>) {
        v.push(Item::head("Content"));
        let now = self.value(a, of, "nsfw_override");
        let above = self.d.home(c) != 0;
        let from = if above { "Same as its category" } else { "Same as the server" };
        let all = [(from, Value::Null), ("18+", json!(true)), ("Not 18+", json!(false))];
        v.push(Item::Choose {
            text: "Age restriction".into(),
            help: "Members under 18 can't open an 18+ channel.".into(),
            now: all.iter().find(|x| x.1 == now).map_or(from, |x| x.0).into(),
            act: Some(choices(all.map(|(s, v)| (s.to_string(), v)).into(), of, "nsfw_override", &now)),
        });
        let warn = self.number_value(a, of, "content_warning_level") == 1;
        v.push(Item::Switch {
            text: "Show a warning first".into(),
            help: "Members see a notice once before they open it. Anyone can go on.".into(),
            on: warn,
            act: Some(set(of, "content_warning_level", json!(i64::from(!warn)))),
            why: String::new(),
        });
        if warn {
            v.push(Item::Gap(8.0));
            v.push(self.field_item(
                a,
                of,
                "content_warning_text",
                "What the warning says",
                "",
                "Empty for the usual words",
                true,
            ));
        }
    }

    pub(super) fn channel_invites(&self, a: &Admin, id: Id) -> Listing {
        let mut top = Vec::new();
        if self.d.can_in(id, INVITE) {
            top.push(("New invite", Act::Invite(id)));
        }
        let rows: Vec<Line> = match &a.rows {
            None => return ("Loading".into(), top, vec![]),
            Some(Err(e)) => return (e.clone(), top, vec![]),
            Some(Ok(Rows::Invites(v))) => v.iter().map(|i| self.invite_line(i)).collect(),
            Some(Ok(_)) => vec![],
        };
        (if rows.is_empty() { "No invites lead here.".into() } else { String::new() }, top, rows)
    }

    // ---- permissions ----

    /// Everyone a channel says something about, on the left of what it says.
    pub(super) fn rule_side(&self, a: &Admin, g: &Guild, chan: Id, open: Id) -> Vec<Entry> {
        let Some(c) = self.drafted_channel(a, chan) else { return vec![] };
        let id = g.id;
        let mut v = vec![
            Entry::Page {
                sign: Some(Sign::Menu(Glyph::Left)),
                text: "Channel settings".into(),
                act: Act::Admin(id, Page::Channel(chan)),
                on: false,
                danger: false,
            },
            Entry::Button("Add role or member".into(), Act::Admin(id, Page::AddRule(chan))),
        ];
        let row = |who: Id, text: String, dot: Option<Color>, face: Option<Box<User>>| {
            let (allow, deny) = c
                .permission_overwrites
                .iter()
                .find(|o| o.id == who)
                .map_or((0, 0), |o| (o.allow.count_ones(), o.deny.count_ones()));
            Entry::Who {
                dot,
                face,
                text,
                sub: match (allow, deny) {
                    (0, 0) => "Nothing set".into(),
                    (n, 0) => format!("{n} allowed"),
                    (0, n) => format!("{n} denied"),
                    (y, n) => format!("{y} allowed, {n} denied"),
                },
                end: String::new(),
                act: Act::Admin(id, Page::Access(chan, who)),
                alt: None,
                on: who == open,
                changed: a.desk.has(Of::Channel(chan), &format!("rule:{who}")),
            }
        };
        let listed = |who: Id| who == open || c.permission_overwrites.iter().any(|o| o.id == who);
        v.push(row(id, "@everyone".into(), None, None));
        let roles: Vec<&Role> = Self::ranked(g).into_iter().filter(|r| r.id != id && listed(r.id)).collect();
        if !roles.is_empty() {
            v.push(Entry::Head("Roles".into()));
        }
        for r in roles {
            v.push(row(r.id, r.name.clone(), (r.color != 0).then_some(0xff00_0000 | r.color), None));
        }
        let mut people: Vec<Id> =
            c.permission_overwrites.iter().map(|o| o.id).filter(|p| !g.roles.contains_key(p)).collect();
        if open != 0 && !g.roles.contains_key(&open) && !people.contains(&open) {
            people.push(open);
        }
        if !people.is_empty() {
            v.push(Entry::Head("Members".into()));
        }
        for p in people {
            let known = self
                .d
                .users
                .get(&p)
                .or_else(|| a.desk.known(p))
                .cloned()
                .unwrap_or(User { id: p, ..Default::default() });
            v.push(row(p, self.name_in(Some(a), id, p), None, Some(Box::new(known))));
        }
        v
    }

    /// The category of a channel that has one, and whether both say the same.
    fn synced(&self, a: &Admin, c: &Channel) -> Option<(Channel, bool)> {
        let home = self.drafted_channel(a, self.d.home(c))?;
        let same = said(c) == said(&home);
        Some((home, same))
    }

    /// Sets what a channel says about someone. Nothing is sent yet.
    pub(super) fn set_rule(&mut self, chan: Id, who: Id, to: Option<(u64, u64)>) {
        let Some(a) = self.window_ref() else { return };
        let Some(c) = self.drafted_channel(a, chan).filter(|_| self.d.edits_access(chan)) else { return };
        let (allow, deny) = to.unwrap_or((0, 0));
        if !self.d.may_replace(&c, &Overwrite { id: who, allow, deny }) {
            return self.say("That would lock you out, or give away what you don't have yourself.");
        }
        let role = self.d.guild(c.guild_id).is_some_and(|g| g.roles.contains_key(&who));
        let base = self.base(a, Of::Channel(chan), &format!("rule:{who}"));
        // Someone the channel never mentioned needs no empty entry.
        let v = match to {
            Some((0, 0)) if base.is_null() => Value::Null,
            Some((allow, deny)) => rule_value(role, allow, deny),
            None => Value::Null,
        };
        self.desk_set(Of::Channel(chan), &format!("rule:{who}"), v);
    }

    /// Hides a channel from everyone who isn't chosen, or shows it to all again.
    pub(super) fn make_private(&mut self, chan: Id, on: bool) {
        let Some(c) = self.window_ref().and_then(|a| self.drafted_channel(a, chan)) else { return };
        let g = c.guild_id;
        let rule = |who: Id| c.permission_overwrites.iter().find(|o| o.id == who).map_or((0, 0), |o| (o.allow, o.deny));
        let bits = entry(c.kind);
        if on {
            // First whoever does this, or they would lock themselves out.
            if let Some(me) = self.keeper(&c) {
                let (allow, deny) = rule(me);
                self.set_rule(chan, me, Some((allow | bits, deny & !bits)));
            }
            let (allow, deny) = rule(g);
            self.set_rule(chan, g, Some((allow & !(1 << VIEW), deny | 1 << VIEW)));
        } else {
            let (allow, deny) = rule(g);
            self.set_rule(chan, g, Some((allow, deny & !(1 << VIEW))));
        }
    }

    pub(super) fn admit(&mut self, chan: Id, who: Id) {
        let Some((guild, kind)) = self.d.channels.get(&chan).map(|c| (c.guild_id, c.kind)) else { return };
        self.set_rule(chan, who, Some((entry(kind), 0)));
        self.admin(guild, Page::Access(chan, who));
    }

    /// Who has to be let in so that this account can still see a private channel: its
    /// highest role, or itself. Nobody, where it can see everything.
    pub(super) fn keeper(&self, c: &Channel) -> Option<Id> {
        let g = self.d.guild(c.guild_id)?;
        let mine = &g.members.get(&self.d.me.id)?.roles;
        if g.owner == self.d.me.id || g.role_powers(mine) == u64::MAX {
            return None;
        }
        let bits = entry(c.kind);
        let let_in = |who: &Id| c.permission_overwrites.iter().any(|o| o.id == *who && o.allow & bits == bits);
        if mine.iter().chain([&self.d.me.id]).any(let_in) {
            return None;
        }
        let top = mine.iter().filter_map(|r| g.roles.get(r)).max_by_key(|r| r.rank());
        Some(top.map_or(self.d.me.id, |r| r.id))
    }

    /// Takes over what the category says.
    pub(super) fn sync_rules(&mut self, chan: Id) {
        let Some(a) = self.window_ref() else { return };
        let Some(c) = self.drafted_channel(a, chan) else { return };
        let Some((home, _)) = self.synced(a, &c) else { return };
        let Some(g) = self.d.guild(c.guild_id) else { return };
        let mine = g.members.get(&self.d.me.id).map(|m| m.roles.clone()).unwrap_or_default();
        let base = if g.owner == self.d.me.id { u64::MAX } else { g.role_powers(&mine) };
        let after = g.resolve(base, &mine, Some(self.d.me.id), home.permission_overwrites.iter());
        let need = 1 << VIEW | 1 << CHANNELS | 1 << ROLES;
        if after & need != need {
            return self.say("That would lock you out of the channel.");
        }
        let mut all: Vec<Id> =
            c.permission_overwrites.iter().chain(&home.permission_overwrites).map(|o| o.id).collect();
        all.sort_unstable();
        all.dedup();
        let new: Vec<(Id, Value)> = all
            .into_iter()
            .map(|who| {
                let rule = home.permission_overwrites.iter().find(|o| o.id == who);
                (who, rule.map_or(Value::Null, |o| rule_value(g.roles.contains_key(&who), o.allow, o.deny)))
            })
            .collect();
        for (who, v) in new {
            self.desk_set(Of::Channel(chan), &format!("rule:{who}"), v);
        }
    }

    /// What a channel says about one role or person.
    pub(super) fn rule_items(&self, a: &Admin, g: &Guild, chan: Id, who: Id) -> Vec<Item> {
        let who = if who == 0 { g.id } else { who };
        let Some(c) = self.drafted_channel(a, chan).filter(|c| c.guild_id == g.id) else {
            return vec![Item::Text("This channel is gone.".into())];
        };
        if !self.d.edits_access(chan) {
            return vec![Item::Text("You can't manage permissions here.".into())];
        }
        let place = if c.kind == 4 { "category" } else { "channel" };
        let role = g.roles.get(&who);
        let everyone = who == g.id;
        let now = c.permission_overwrites.iter().find(|o| o.id == who);
        let (allow, deny) = now.map_or((0, 0), |o| (o.allow, o.deny));
        let mut v = Vec::new();
        if everyone {
            if let Some((home, same)) = self.synced(a, &c) {
                v.push(if same {
                    Item::Notice(Tone::Good, format!("The permissions are the same as those of {}.", home.name), vec![])
                } else {
                    let acts = vec![("Use those of the category".to_string(), Act::Desk(Do::Sync(chan)))];
                    Item::Notice(Tone::Quiet, format!("The permissions differ from those of {}.", home.name), acts)
                });
            }
            let hides = deny & 1 << VIEW != 0;
            v.push(Item::Switch {
                text: format!("Private {place}"),
                help: "Only the roles and members you add on the left can see it, and administrators.".into(),
                on: hides,
                act: Some(Act::Desk(Do::Private(chan, !hides))),
                why: String::new(),
            });
            v.push(Item::Gap(8.0));
        }
        let mut acts: Vec<(String, Act, Style)> = Vec::new();
        if role.is_some() {
            acts.push((
                "Copy from another channel".into(),
                Act::Admin(g.id, Page::CopyAccess(chan, who)),
                Style::Plain,
            ));
        }
        if now.is_some() {
            let s = if everyone { "Clear all" } else { "Remove from channel" };
            acts.push((s.into(), Act::Desk(Do::Unrule(chan, who)), Style::Danger));
        }
        v.push(self.field_item(a, Of::Look, "perms", "", "", "Find a permission", true));
        let q = a.desk.look("perms").trim().to_lowercase();
        let only = !a.desk.look("on").is_empty();
        let filter = |s: &str, to: &str, on: bool| {
            (s.to_string(), set(Of::Look, "on", json!(to)), if on { Style::Strong } else { Style::Plain })
        };
        let mut row = vec![filter("All", "", !only), filter("Set here", "1", only)];
        row.append(&mut acts);
        v.push(Item::Buttons(row));
        let outcome = g.outcome(&c, who);
        let before = v.len();
        for (title, all) in PERMS {
            let rows: Vec<Item> = all
                .iter()
                .filter(|p| applies(c.kind, p.0) && (!only || (allow | deny) & 1 << p.0 != 0))
                .filter(|p| [p.1, p.2].iter().any(|s| s.to_lowercase().contains(&q)))
                .map(|&(bit, name, about)| {
                    let b = 1u64 << bit;
                    let is = if allow & b != 0 { Some(true) } else { (deny & b != 0).then_some(false) };
                    // Nobody can hand out what they don't have themselves.
                    let may = self.d.can_in(chan, bit);
                    let acts = [Some(false), None, Some(true)]
                        .map(|to| (may && to != is).then_some(Act::Desk(Do::Rule(chan, who, bit, to))));
                    let note = match (is, outcome) {
                        _ if !may => ("You don't have this permission yourself.".into(), None),
                        (_, Some(u64::MAX)) => ("An administrator may do it in any case.".into(), Some(true)),
                        (_, Some(p)) if bit != VIEW && p & 1 << VIEW == 0 => {
                            (format!("Makes no difference while they can't see the {place}."), None)
                        }
                        (Some(on), _) => (if on { "Allowed here" } else { "Denied here" }.into(), Some(on)),
                        (None, Some(p)) => {
                            let on = p & b != 0;
                            (if on { "Left open: they may" } else { "Left open: they may not" }.to_string(), None)
                        }
                        (None, None) => ("Left open: their roles decide".into(), None),
                    };
                    Item::Rule { text: name.into(), help: about.into(), now: is, acts, note }
                })
                .collect();
            if !rows.is_empty() {
                v.push(Item::head(title));
                v.extend(rows);
            }
        }
        if v.len() == before {
            v.push(Item::Text(if q.is_empty() { "Nothing is set here." } else { "No permission matches." }.into()));
        }
        v.push(Item::Gap(16.0));
        v
    }

    /// Roles and people a channel says nothing about yet.
    pub(super) fn add_rule_items(&self, a: &Admin, g: &Guild, chan: Id) -> Vec<Item> {
        let Some(c) = self.drafted_channel(a, chan) else { return vec![] };
        let id = g.id;
        let has = |who: Id| c.permission_overwrites.iter().any(|o| o.id == who);
        let q = a.desk.look("people").trim().to_lowercase();
        let mut v =
            vec![Item::Gap(6.0), self.field_item(a, Of::Look, "people", "", "", "Find a role or a member", true)];
        // In a private channel, being added is what lets someone in.
        let private = c.permission_overwrites.iter().any(|o| o.id == id && o.deny & 1 << VIEW != 0);
        let add = |who: Id| match private {
            true => Act::Desk(Do::Admit(chan, who)),
            false => Act::Admin(id, Page::Access(chan, who)),
        };
        let roles: Vec<&Role> = Self::ranked(g)
            .into_iter()
            .filter(|r| r.id != id && !has(r.id) && r.name.to_lowercase().contains(&q))
            .collect();
        if !roles.is_empty() {
            v.push(Item::head("Roles"));
        }
        for r in roles {
            v.push(Item::Row(Box::new(Line {
                text: r.name.clone(),
                dot: Some(if r.color == 0 { self.theme.colors.faint } else { 0xff00_0000 | r.color }),
                main: Some(add(r.id)),
                ..Default::default()
            })));
        }
        v.push(Item::head("Members"));
        v.extend(self.people_items(a, |u| (!has(u.id)).then(|| ("Add", add(u.id)))));
        v
    }
}

/// What someone needs to get into a private channel.
pub(super) fn entry(kind: u16) -> u64 {
    match kind {
        2 | 13 => 1 << VIEW | 1 << CONNECT,
        _ => 1 << VIEW,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_and_qualities_have_names() {
        assert_eq!(
            [0, 1, 5, 60, 900, 3600, 21600].map(wait),
            ["Off", "1 second", "5 seconds", "1 minute", "15 minutes", "1 hour", "6 hours"]
        );
        assert_eq!(best(&[]), 96_000);
        assert_eq!(best(&["AUDIO_BITRATE_128_KBPS".into(), "AUDIO_BITRATE_256_KBPS".into()]), 256_000);
    }

    #[test]
    fn empty_entries_make_no_difference() {
        let rule = |id, allow, deny| Overwrite { id, allow, deny };
        let mut a = Channel { permission_overwrites: vec![rule(2, 1, 0), rule(1, 0, 4)], ..Default::default() };
        let b =
            Channel { permission_overwrites: vec![rule(1, 0, 4), rule(3, 0, 0), rule(2, 1, 0)], ..Default::default() };
        assert_eq!(said(&a), said(&b));
        a.permission_overwrites[0].allow = 3;
        assert_ne!(said(&a), said(&b));
    }
}
