//! The inbox: what mentioned you lately, and the channels with something new.

use crate::app::*;
use crate::model::*;
use crate::net::Ev;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const PAGE: usize = 25;
// The kinds of mention left out, as bits of `Config::inbox_off`.
const EVERYONE: u8 = 1;
const ROLES: u8 = 2;
const SERVERS: u8 = 4;
pub const FILTERS: [(&str, u8); 3] = [("@everyone", EVERYONE), ("Roles", ROLES), ("All servers", SERVERS)];

/// The tabs, as the settings name them.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub enum Tab {
    Unread,
    Bookmarks,
    #[default]
    Mentions,
}

impl Tab {
    const ALL: [(Tab, &str); 3] = [(Tab::Unread, "unread"), (Tab::Bookmarks, "bookmarks"), (Tab::Mentions, "mentions")];

    pub fn named(s: &str) -> Tab {
        Self::ALL.iter().find(|t| t.1 == s).map(|t| t.0).unwrap_or_default()
    }

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|t| t.0 == self).map_or("", |t| t.1)
    }
}

/// How many channels with something new are listed at first, and with each "Show more".
const CHANNELS: usize = 10;
/// How many of their messages are shown.
pub const PREVIEW: usize = 5;

#[derive(Clone, Copy, Debug)]
pub enum Do {
    /// Opens it at the right, or closes it.
    Open,
    /// The same at the left, beside the button there.
    OpenLeft,
    /// Shows the mentions, or the unread channels.
    Tab(bool),
    Filter(u8),
    More,
    /// Hides or shows the messages of an unread channel.
    Fold(Id),
    Remove(Id),
    ReadMentions,
    /// Goes to a channel, and to one message of it if not 0.
    Visit(Id, Id),
    AskReadAll,
    ReadAll,
}
impl Do {
    /// What the keyboard finds a button by when the list moves.
    pub fn mark(&self) -> Option<Id> {
        match self {
            Do::Visit(chan, 0) => Some(*chan),
            Do::Visit(_, msg) => Some(*msg),
            Do::Remove(i) => Some(i ^ 1),
            Do::Fold(i) => Some(i ^ 2),
            _ => None,
        }
    }
}

/// Held only while the inbox is open.
#[derive(Default)]
pub struct Inbox {
    pub mentions: bool,
    pub bookmarks: Option<Box<crate::bookmarks::Bookmarks>>,
    pub scroll: f32,
    /// Which side of the window it is at.
    pub left: bool,
    /// What came last in the unread channels, and which of them are only a name.
    pub previews: HashMap<Id, Vec<Message>>,
    pub shut: HashSet<Id>,
    asked: HashSet<Id>,
    /// Whether some of them couldn't be loaded.
    pub lost: bool,
    pub length: usize,
    pub hits: Vec<Message>,
    /// The question whose answer is awaited.
    want: Option<String>,
    pub more: bool,
    pub error: Option<String>,
}

impl Inbox {
    pub fn waits(&self) -> bool {
        self.want.is_some()
    }

    /// Every message in it that is on show.
    pub fn messages(&self) -> impl Iterator<Item = &Message> {
        let saved = self.bookmarks.iter().flat_map(|b| &b.items).flat_map(|i| &i.copy);
        self.hits.iter().chain(self.previews.values().flatten()).chain(saved)
    }

    pub fn messages_mut(&mut self) -> impl Iterator<Item = &mut Message> {
        self.hits.iter_mut().chain(self.previews.values_mut().flatten())
    }
}

/// What Fluxer answers when asked for the messages of several channels.
#[derive(Deserialize)]
pub struct Bulk {
    channels: Vec<Several>,
}

#[derive(Deserialize)]
struct Several {
    #[serde(deserialize_with = "id")]
    channel_id: Id,
    messages: Vec<Message>,
}

impl Data {
    /// The channels with something to read, the latest first.
    pub fn inbox_unread(&self) -> Vec<Id> {
        let mut v: Vec<(Id, Id)> = (self.channels.values())
            .filter(|c| c.has_text() && self.in_inbox(c))
            .map(|c| (c.last_message_id, c.id))
            .collect();
        v.sort_unstable_by(|a, b| b.cmp(a));
        v.into_iter().map(|c| c.1).collect()
    }

    pub fn any_unread(&self) -> bool {
        self.channels.values().any(|c| c.has_text() && self.in_inbox(c))
    }

    /// Mentions pass through a mute, but never through a disabled badge.
    fn in_inbox(&self, c: &Channel) -> bool {
        let n = self.mentions(c.id);
        if n == 0 && !self.unread(c.id) {
            return false;
        }
        self.badge_allows(c.id, n) && (n > 0 || !self.muted(c.id))
    }

    pub fn badge_mentions(&self, id: Id) -> u32 {
        let n = self.mentions(id);
        if n > 0 && self.badge_allows(id, n) {
            n
        } else {
            0
        }
    }

    /// A DM may arrive without a mention count. Its unread icon still counts once.
    pub fn attention(&self, c: &Channel) -> u32 {
        let n = self.mentions(c.id);
        if (n == 0 && !(c.is_dm() && self.unread(c.id))) || !self.badge_allows(c.id, n) || self.muted(c.id) {
            return 0;
        }
        n.max(1)
    }

    pub fn badge_allows(&self, id: Id, mentions: u32) -> bool {
        let Some(c) = self.channels.get(&id) else { return false };
        let set = |v: Option<i32>| v.filter(|l| (0..=2).contains(l));
        let guild = self.gset.get(&c.guild_id);
        let over = |id: Id| guild?.channel_overrides.get(&id.to_string())?.unread_badges;
        let level = set(over(c.id))
            .or_else(|| set(over(c.parent_id)))
            .or_else(|| set(guild.and_then(|g| g.unread_badges)))
            .unwrap_or(0);
        level != 2 && (mentions > 0 || level == 0)
    }
}

impl App {
    /// The open inbox, also while a menu lies over it.
    pub fn inbox(&mut self) -> Option<&mut Inbox> {
        match (&mut self.popup, &mut self.under) {
            (Some(Popup::Inbox(i)), _) => Some(i),
            (_, Some(u)) => match &mut **u {
                Popup::Inbox(i) => Some(i),
                _ => None,
            },
            _ => None,
        }
    }

    /// Remembers the tab for the next time.
    pub fn inbox_tab(&mut self, tab: Tab) {
        if self.cfg.inbox_tab != tab {
            self.cfg.inbox_tab = tab;
            self.cfg.save();
        }
    }

    pub fn inbox_act(&mut self, d: Do) {
        match d {
            Do::Open | Do::OpenLeft => {
                let left = matches!(d, Do::OpenLeft);
                if matches!(&self.popup, Some(Popup::Inbox(i)) if i.left == left) {
                    self.popup = None;
                    return self.all();
                }
                self.under = None;
                let tab = self.cfg.inbox_tab;
                let mentions = tab == Tab::Mentions;
                self.popup = Some(Popup::Inbox(Inbox { mentions, left, length: CHANNELS, ..Default::default() }));
                match tab {
                    Tab::Mentions => self.fetch_mentions(false),
                    Tab::Unread => self.fetch_previews(),
                    Tab::Bookmarks => self.bookmark_act(crate::bookmarks::Action::Open),
                }
                self.all();
            }
            Do::Tab(mentions) => {
                let Some(i) = self.inbox() else { return };
                if i.bookmarks.take().is_some() || i.mentions != mentions {
                    (i.mentions, i.scroll) = (mentions, 0.0);
                    self.inbox_tab(if mentions { Tab::Mentions } else { Tab::Unread });
                    if mentions {
                        self.fetch_mentions(false);
                    } else {
                        self.fetch_previews();
                    }
                }
            }
            Do::Filter(bit) => {
                self.cfg.inbox_off ^= bit;
                self.cfg.save();
                self.fetch_mentions(false);
            }
            Do::More => {
                let Some(i) = self.inbox() else { return };
                if i.mentions {
                    return self.fetch_mentions(true);
                }
                if !i.lost {
                    i.length += CHANNELS;
                }
                self.fetch_previews();
            }
            Do::Fold(id) => {
                let Some(i) = self.inbox() else { return };
                if !i.shut.remove(&id) {
                    i.shut.insert(id);
                }
                self.all();
            }
            Do::Remove(id) => {
                self.unmention(id);
                self.net.fire("DELETE", format!("/users/@me/mentions/{id}"), None);
            }
            Do::ReadMentions => self.read_mentions(),
            Do::Visit(chan, msg) => {
                (self.popup, self.under) = (None, None);
                if msg != 0 {
                    self.act(Act::Goto(chan, msg));
                } else {
                    self.open(chan);
                }
            }
            Do::AskReadAll => {
                let (x, y) = self.mouse;
                let items =
                    vec![("Mark every channel as read".into(), Act::Inbox(Do::ReadAll)), ("Cancel".into(), Act::Close)];
                self.over(Popup::Menu { x, y, items });
            }
            Do::ReadAll => {
                let all = self.d.inbox_unread();
                let all = all.into_iter().filter_map(|c| Some((c, self.d.channels.get(&c)?.last_message_id)));
                let all = all.collect();
                self.ack_many(all);
            }
        }
    }

    fn fetch_mentions(&mut self, more: bool) {
        let off = self.cfg.inbox_off;
        let here = self.guild_of(self.chan);
        let Some(i) = self.inbox() else { return };
        if more && (i.want.is_some() || !i.more) {
            return;
        }
        let on = |bit| off & bit == 0;
        let mut path = format!(
            "/users/@me/mentions?limit={PAGE}&everyone={}&roles={}&guilds={}",
            on(EVERYONE),
            on(ROLES),
            on(SERVERS)
        );
        if !on(SERVERS) && here != 0 {
            path += &format!("&guild_id={here}");
        }
        match i.hits.last().filter(|_| more) {
            Some(m) => path += &format!("&before={}", m.id),
            None => {
                i.hits.clear();
                (i.scroll, i.more) = (0.0, false);
            }
        }
        i.want = Some(path.clone());
        i.error = None;
        self.net.side(move |h| Some(Ev::Mentions { res: h.get(&path), path }));
        self.all();
    }

    pub fn mentions_came(&mut self, path: String, res: Result<Vec<Message>, String>) {
        if self.inbox().is_none_or(|i| i.want.as_ref() != Some(&path)) {
            return;
        }
        let (mut hits, mut full, mut error) = (Vec::new(), None, None);
        match res {
            Ok(v) => {
                full = Some(v.len() >= PAGE);
                for mut m in v {
                    if !self.d.blocked(m.author.id) && self.d.gate(m.channel_id).is_none() {
                        self.meet_mention(&mut m);
                        hits.push(m);
                    }
                }
            }
            Err(e) => error = Some(e),
        }
        if let Some(i) = self.inbox() {
            i.want = None;
            i.more = full.unwrap_or(i.more);
            i.error = error;
            i.hits.extend(hits);
        }
        self.all();
    }

    /// Asks for the first unread messages of the channels that are listed. Reads nothing.
    fn fetch_previews(&mut self) {
        let all = self.d.inbox_unread();
        let Some(i) = self.inbox() else { return };
        let mut wanted: Vec<Id> = all.into_iter().take(i.length).filter(|id| !i.asked.contains(id)).collect();
        i.asked.extend(&wanted);
        i.lost = false;
        wanted.retain(|id| self.d.gate(*id).is_none());
        for part in wanted.chunks(CHANNELS) {
            let asks: Vec<Value> = (part.iter())
                .map(|id| {
                    let mut v = json!({"channel_id": id.to_string(), "limit": PREVIEW + 1});
                    let read = self.d.read_to(*id);
                    if read != 0 && read != Id::MAX {
                        v["after"] = json!(read.to_string());
                    }
                    v
                })
                .collect();
            let part = part.to_vec();
            self.net.side(move |h| {
                let answer = h.call("POST", "/channels/messages/bulk", Some(json!({"requests": asks})));
                Some(Ev::Previews(answer.ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or(part)))
            });
        }
    }

    /// The messages came, or nothing for these channels.
    pub fn previews_came(&mut self, res: Result<Bulk, Vec<Id>>) {
        let b = match res {
            Ok(b) => b,
            Err(ids) => {
                if let Some(i) = self.inbox() {
                    i.asked.retain(|id| !ids.contains(id));
                    i.lost = true;
                }
                return self.all();
            }
        };
        for mut c in b.channels {
            c.messages.sort_unstable_by_key(|m| m.id);
            for m in &mut c.messages {
                m.channel_id = c.channel_id;
                self.meet_mention(m);
            }
            if let Some(i) = self.inbox() {
                i.previews.insert(c.channel_id, c.messages);
            }
        }
        self.all();
    }

    /// Something was written while the unread channels are listed.
    pub fn unread_came(&mut self, m: &Message) {
        if self.d.gate(m.channel_id).is_some() || self.inbox().is_none_or(|i| i.mentions) {
            return;
        }
        let mut m = m.clone();
        self.meet_mention(&mut m);
        let (read, new) = (self.d.read_to(m.channel_id), self.d.unread(m.channel_id));
        if let Some(i) = self.inbox() {
            // A channel that was read before begins with this one. Others are asked for
            // once they are listed.
            if !i.asked.contains(&m.channel_id) {
                if new {
                    return;
                }
                i.asked.insert(m.channel_id);
            }
            let v = i.previews.entry(m.channel_id).or_default();
            v.retain(|x| x.id > read);
            if v.len() <= PREVIEW && v.iter().all(|x| x.id != m.id) {
                v.push(m);
            }
        }
    }

    fn meet_mention(&mut self, m: &mut Message) {
        if m.guild_id == 0 {
            m.guild_id = self.guild_of(m.channel_id);
        }
        m.thread = None;
        self.learn(m);
        if m.webhook_id == 0 {
            self.want_member(m.guild_id, m.author.id);
        }
    }

    /// A message that names you came in while the inbox is open.
    pub fn mention_came(&mut self, m: &Message) {
        let off = self.cfg.inbox_off;
        let here = self.guild_of(self.chan);
        let elsewhere = off & SERVERS != 0 && m.guild_id != here;
        // The server has the last word on what counts, at the next fetch.
        let named = m.mentions.iter().any(|u| u.id == self.d.me.id)
            || off & EVERYONE == 0 && (m.mention_everyone || m.mention_here)
            || off & ROLES == 0 && !m.mention_roles.is_empty();
        if elsewhere
            || !named
            || self.d.blocked(m.author.id)
            || self.d.gate(m.channel_id).is_some()
            || self.inbox().is_none()
        {
            return;
        }
        let mut m = m.clone();
        self.meet_mention(&mut m);
        if let Some(i) = self.inbox() {
            i.hits.retain(|x| x.id != m.id);
            i.hits.insert(0, m);
        }
    }

    /// Takes one mention off the list, here or elsewhere. Its channel may still be unread.
    pub fn unmention(&mut self, id: Id) {
        if let Some(i) = self.inbox() {
            i.hits.retain(|m| m.id != id);
            self.all();
        }
    }

    /// Messages were deleted.
    pub fn inbox_deleted(&mut self, ids: &[Id]) {
        if let Some(i) = self.inbox() {
            i.hits.retain(|m| !ids.contains(&m.id));
            i.previews.values_mut().for_each(|v| v.retain(|m| !ids.contains(&m.id)));
            self.all();
        }
    }

    fn read_mentions(&mut self) {
        let Some(i) = self.inbox() else { return };
        let hits = std::mem::take(&mut i.hits);
        let more = i.more;
        let mut last: HashMap<Id, Id> = HashMap::new();
        for m in &hits {
            let e = last.entry(m.channel_id).or_default();
            *e = (*e).max(m.id);
        }
        // Never back: a channel may have been read further than its mention.
        last.retain(|c, m| *m > self.d.read_to(*c));
        self.ack_many(last.into_iter().collect());
        let ids: Vec<String> = hits.iter().map(|m| m.id.to_string()).collect();
        for part in ids.chunks(100) {
            self.net.fire("POST", "/users/@me/mentions/read".into(), Some(json!({"message_ids": part})));
        }
        if more {
            self.fetch_mentions(false);
        }
        self.all();
    }

    /// Marks several channels read, each up to a message.
    pub(crate) fn ack_many(&mut self, all: Vec<(Id, Id)>) {
        for part in all.chunks(100) {
            let v: Vec<Value> = part
                .iter()
                .map(|(c, m)| json!({"channel_id": c.to_string(), "message_id": m.to_string(), "mention_count": 0}))
                .collect();
            self.net.fire("POST", "/read-states/ack".into(), Some(json!({"read_states": v})));
        }
        self.d.reads.extend(all.into_iter().map(|(c, m)| (c, (m, 0))));
        self.all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unread_channels_follow_mutes_and_badges() {
        let mut d = Data::default();
        for id in 1..=4 {
            let c = Channel { id, guild_id: 9, last_message_id: 100 + id, ..Default::default() };
            d.channels.insert(id, c);
            d.reads.insert(id, (50, 0));
        }
        assert_eq!(d.inbox_unread(), [4, 3, 2, 1]);
        let mut s = GuildSettings { guild_id: 9, ..Default::default() };
        let over = |muted, unread_badges| Override { muted, unread_badges, ..Default::default() };
        s.channel_overrides.insert("2".into(), over(true, None));
        s.channel_overrides.insert("3".into(), over(false, Some(1)));
        s.channel_overrides.insert("4".into(), over(false, Some(2)));
        d.gset.insert(9, s);
        assert_eq!(d.inbox_unread(), [1]);
        assert!(d.lit(1) && !d.lit(3) && !d.lit(4));
        // A mention gets through a mute and "only mentions", not through "nothing".
        for id in 2..=4 {
            d.reads.insert(id, (50, 1));
        }
        assert_eq!(d.inbox_unread(), [3, 2, 1]);
        assert!(d.lit(3) && !d.lit(4));
        assert_eq!((d.badge_mentions(3), d.badge_mentions(4)), (1, 0));
        d.gset.get_mut(&9).unwrap().unread_badges = Some(2);
        assert_eq!(d.inbox_unread(), [3]);
        assert!(!d.lit(1) && d.lit(3));
        d.channels.get_mut(&1).unwrap().parent_id = 3;
        assert!(!d.lit(1) && !d.inbox_unread().contains(&1));
        d.reads.insert(1, (50, 1));
        assert!(d.lit(1) && d.inbox_unread().contains(&1));
    }
}
