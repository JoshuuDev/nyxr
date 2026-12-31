//! Making a channel or a category: what kind, what it is called and who gets in.

use super::channel::entry;
use super::desk::{rule_value, search, News};
use super::kit::{Item, Style};
use super::perms::VIEW;
use super::*;
use crate::icons::Sign;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
pub enum Do {
    /// In a server, in a category or 0, and whether it is a category itself.
    Open(Id, Id, bool),
    Kind(u16),
    /// The name (0) or the address (1) of it.
    Field(u8),
    Private,
    /// On to who gets in, and back.
    Next,
    Back,
    /// Lets a role or a person in, or not.
    Who(Id),
    Create,
}

/// The kinds there are, with a word about each. The last two need threads.
const KINDS: [(u16, &str, &str, Sign); 7] = [
    (0, "Text", "Write messages, and send pictures and files", Sign::TextChannel),
    (2, "Voice", "Talk, and share a camera or a screen", Sign::Sound),
    (13, "Stage", "A few people speak, everyone else listens", Sign::RaiseHand),
    (5, "Announcement", "News that other servers can follow", Sign::Announcement),
    (998, "Link", "Opens a website", Sign::LinkChannel),
    (15, "Forum", "Posts with a title, each a thread of its own", Sign::Messages),
    (16, "Media", "Posts that are all about pictures and films", Sign::Camera),
];

#[derive(Default)]
pub struct Make {
    pub guild: Id,
    parent: Id,
    kind: u16,
    name: String,
    url: String,
    private: bool,
    /// Whether it is about who gets in now.
    pub(crate) choosing: bool,
    pub(crate) on_url: bool,
    /// Who gets in, roles and people alike.
    who: Vec<Id>,
    /// People who were found, and those who were chosen.
    known: Vec<User>,
    found: Option<Vec<User>>,
    /// What was typed when they were found.
    found_for: String,
    q: String,
    busy: bool,
    problem: String,
    pub scroll: f32,
}

impl Make {
    fn field(&mut self) -> &mut String {
        if self.choosing {
            &mut self.q
        } else if self.on_url {
            &mut self.url
        } else {
            &mut self.name
        }
    }
}

fn act(d: Do) -> Act {
    Act::NewChan(d)
}

/// Who may do what in a new private channel.
fn doors(guild: Id, kind: u16, who: &[(Id, bool)]) -> Vec<Value> {
    let rule = |id: Id, role: bool, allow: u64, deny: u64| {
        let mut v = rule_value(role, allow, deny);
        v["id"] = json!(id.to_string());
        v
    };
    let mut v = vec![rule(guild, true, 0, 1 << VIEW)];
    v.extend(who.iter().map(|&(id, role)| rule(id, role, entry(kind), 0)));
    v
}

impl App {
    /// "Create channel" and the like, for menus.
    pub(crate) fn make_items(&self, g: Id, parent: Id) -> Vec<(String, Act)> {
        if !self.d.can(g, CHANNELS) {
            return vec![];
        }
        let mut v = vec![("Create channel".to_string(), act(Do::Open(g, parent, false)))];
        if parent == 0 {
            v.push(("Create category".into(), act(Do::Open(g, 0, true))));
        }
        v
    }

    pub fn make_act(&mut self, d: Do) {
        if let Do::Open(guild, parent, category) = d {
            if !self.d.can(guild, CHANNELS) {
                return;
            }
            let kind = if category { 4 } else { 0 };
            self.over(Popup::Make(Box::new(Make { guild, parent, kind, ..Default::default() })));
            return self.all();
        }
        let Some(Popup::Make(m)) = &mut self.popup else { return };
        if m.busy {
            return;
        }
        m.problem.clear();
        match d {
            Do::Open(..) => {}
            Do::Kind(k) => {
                m.kind = k;
                m.on_url &= k == 998;
            }
            Do::Field(n) => m.on_url = n == 1,
            Do::Private => m.private = !m.private,
            Do::Back => (m.choosing, m.scroll) = (false, 0.0),
            Do::Next => {
                if m.name.trim().is_empty() {
                    m.problem = "Write a name first.".into();
                } else {
                    (m.choosing, m.scroll) = (true, 0.0);
                    self.find_guests();
                }
            }
            Do::Who(id) => {
                if let Some(i) = m.who.iter().position(|w| *w == id) {
                    m.who.remove(i);
                } else {
                    m.who.push(id);
                    if let Some(u) = m.found.iter().flatten().find(|u| u.id == id) {
                        m.known.push(u.clone());
                    }
                }
            }
            Do::Create => self.make_it(),
        }
        self.all();
    }

    fn make_it(&mut self) {
        let Some(Popup::Make(m)) = &self.popup else { return };
        let (name, url) = (m.name.trim().to_string(), m.url.trim().to_string());
        let problem = if name.is_empty() {
            "Write a name first."
        } else if m.kind == 998 && !url.starts_with("http://") && !url.starts_with("https://") {
            "Write the whole address, with https:// in front."
        } else {
            ""
        };
        let guild = m.guild;
        let mut body = json!({"name": name, "type": m.kind});
        if m.parent != 0 {
            body["parent_id"] = json!(m.parent.to_string());
        }
        if m.kind == 998 {
            body["url"] = json!(url);
        }
        if m.private {
            let Some(g) = self.d.guild(guild) else { return };
            let mut who: Vec<(Id, bool)> = m.who.iter().map(|id| (*id, g.roles.contains_key(id))).collect();
            // Whoever makes it gets in as well.
            let probe = Channel {
                kind: m.kind,
                guild_id: guild,
                permission_overwrites: who
                    .iter()
                    .map(|w| Overwrite { id: w.0, allow: entry(m.kind), deny: 0 })
                    .collect(),
                ..Default::default()
            };
            if self.keeper(&probe).is_some() {
                who.push((self.d.me.id, false));
            }
            body["permission_overwrites"] = json!(doors(guild, m.kind, &who));
        }
        let Some(Popup::Make(m)) = &mut self.popup else { return };
        if !problem.is_empty() {
            m.problem = problem.into();
            return;
        }
        m.busy = true;
        self.net.job(move |h| Some(Ev::Desk(guild, Box::new(News::Channel(create(h, guild, body))))));
    }

    /// Fluxer made a channel, or it didn't.
    pub(super) fn made(&mut self, problem: Option<&str>) {
        let Some(Popup::Make(m)) = &mut self.popup else { return };
        match problem {
            Some(e) => {
                m.busy = false;
                m.problem = e.into();
            }
            None => self.popup = self.under.take().map(|p| *p),
        }
    }

    /// A channel like another one, with the same permissions.
    pub(crate) fn copy_channel(&mut self, id: Id) {
        let Some(guild) = self.d.channels.get(&id).map(|c| c.guild_id).filter(|g| self.d.can(*g, CHANNELS)) else {
            return;
        };
        self.net.job(move |h| {
            let made = h.get::<Value>(&format!("/channels/{id}")).and_then(|c| {
                let mut body = json!({"name": c["name"], "type": c["type"]});
                let keys =
                    ["parent_id", "url", "bitrate", "user_limit", "voice_connection_limit", "permission_overwrites"];
                for k in keys.into_iter().chain(["topic", "rate_limit_per_user", "nsfw_override"]) {
                    if !c[k].is_null() {
                        body[k] = c[k].clone();
                    }
                }
                create(h, guild, body)
            });
            Some(Ev::Desk(guild, Box::new(News::Channel(made))))
        });
    }

    pub(crate) fn find_guests(&mut self) {
        let Some(Popup::Make(m)) = &self.popup else { return };
        let (guild, q) = (m.guild, m.q.trim().to_string());
        self.net.side(move |h| {
            let r = search(h, guild, crate::judge::wanted(&q, 0));
            Some(Ev::Guests(guild, q, r))
        });
    }

    pub(crate) fn guests(&mut self, guild: Id, q: &str, r: Result<Vec<User>, String>) {
        let Some(Popup::Make(m)) = &mut self.popup else { return };
        if m.guild != guild || m.q.trim() != q {
            return;
        }
        match r {
            Ok(v) => (m.found, m.found_for) = (Some(v), q.into()),
            Err(e) => m.problem = e,
        }
        self.all();
    }

    pub fn make_key(&mut self, e: &KeyIn) {
        let Some(Popup::Make(m)) = &mut self.popup else { return };
        if e.k == K::Enter && m.choosing && !m.q.trim().is_empty() {
            return self.pick_guest();
        }
        if e.k == K::Enter {
            let on = m.private && m.kind != 4 && !m.choosing;
            return self.make_act(if on { Do::Next } else { Do::Create });
        }
        if self.line.edit(m.field(), e) {
            self.make_typed();
        }
    }

    /// Lets in the first who fits what is typed, and is ready for the next.
    fn pick_guest(&mut self) {
        let Some(Popup::Make(m)) = &self.popup else { return };
        let Some(g) = self.d.guild(m.guild) else { return };
        let q = m.q.trim().to_lowercase();
        let free = |id: Id| !m.who.contains(&id);
        let role = Self::ranked(g)
            .into_iter()
            .find(|r| r.id != g.id && free(r.id) && r.name.to_lowercase().contains(&q))
            .map(|r| r.id);
        // Fluxer also finds nicknames that aren't known here, so what it found for this fits. What
        // is still there from before may not.
        let current = m.found_for == m.q.trim();
        let fits = |u: &&User| {
            let nick = g.members.get(&u.id).map_or("", |m| m.nick.as_ref());
            current || [nick, u.display(), &u.username].iter().any(|n| n.to_lowercase().contains(&q))
        };
        let mut people = m.found.iter().flatten().filter(|u| u.id != self.d.me.id && free(u.id));
        let Some(id) = role.or_else(|| people.find(fits).map(|u| u.id)) else { return };
        self.make_act(Do::Who(id));
        if let Some(Popup::Make(m)) = &mut self.popup {
            m.q.clear();
        }
        self.make_typed();
    }

    pub fn make_paste(&mut self, s: &str) {
        if let Some(Popup::Make(m)) = &mut self.popup {
            self.line.put(m.field(), s);
            self.make_typed();
        }
    }

    fn make_typed(&mut self) {
        let Some(Popup::Make(m)) = &mut self.popup else { return };
        m.problem.clear();
        if m.choosing {
            m.scroll = 0.0;
            self.search_at = Some(Instant::now() + Duration::from_millis(250));
        }
        self.all();
    }

    pub fn make_view(&mut self, cv: &mut Canvas, m: &mut Make) {
        let c = self.theme.colors.clone();
        let p = self.px(20.0);
        let place = self.d.channels.get(&m.parent).map(|c| c.name.clone());
        let category = m.kind == 4;
        let items = if m.choosing { self.guest_items(m) } else { self.kind_items(m) };
        let want = if category { 280.0 } else { 720.0 };
        let (w, h) = (self.px(560.0).min(self.size.0 - p), self.px(want).min(self.size.1 - p));
        let r = Rect::new((self.size.0 - w) / 2, (self.size.1 - h) / 2, w, h);
        self.panel(cv, r);
        let title = match (m.choosing, category) {
            (true, _) => "Who gets in?",
            (_, true) => "Create category",
            _ => "Create channel",
        };
        let sub = if m.choosing {
            "Only they can see the channel, and administrators.".to_string()
        } else if category {
            "Channels in it can share its permissions.".into()
        } else {
            place.map_or_else(
                || self.d.guild(m.guild).map(|g| g.name.clone()).unwrap_or_default(),
                |s| format!("In {s}"),
            )
        };
        let room = w - 2 * p - self.px(36.0);
        self.txt(cv, title, r.x + p, r.y + self.px(24.0), room, Face::Name, c.bright);
        self.txt(cv, &sub, r.x + p, r.y + self.px(44.0), room, Face::Small, c.muted);
        let s = self.px(28.0);
        self.cross(cv, Rect::new(r.right() - self.px(12.0) - s, r.y + self.px(12.0), s, s), Act::Close);
        let (top, foot) = (self.px(62.0), self.px(56.0));
        let area = Rect::new(r.x + p, r.y + top, w - 2 * p, h - top - foot);
        m.scroll = self.items_view(cv, area, items, m.scroll, None);
        let y = r.bottom() - foot;
        self.rule(cv, r.x + p, y, w - 2 * p);
        let (bh, mut x) = (self.px(34.0), r.right() - p);
        let by = y + (foot - bh) / 2;
        let next = m.private && !m.choosing && !category;
        let go = if m.busy {
            ("Creating", Act::Block)
        } else if next {
            ("Next", act(Do::Next))
        } else {
            (if category { "Create category" } else { "Create channel" }, act(Do::Create))
        };
        let back = if m.choosing { ("Back", act(Do::Back)) } else { ("Cancel", Act::Close) };
        for ((s, a), strong) in [(go, true), (back, false)] {
            let bw = self.tw(s, Face::Ui) + self.px(32.0);
            x -= bw;
            self.button(cv, Rect::new(x, by, bw, bh), s, a, strong);
            x -= self.px(6.0);
        }
        self.txt(cv, &m.problem, r.x + p, by + bh / 2, x - r.x - p, Face::Small, c.danger);
    }

    fn kind_items(&self, m: &Make) -> Vec<Item> {
        let mut v = vec![Item::Gap(8.0)];
        let g = self.d.guild(m.guild);
        let field = |label: &str, q: &str, hint: &'static str, n: u8| Item::Field {
            label: label.into(),
            help: String::new(),
            q: q.into(),
            hint,
            lead: String::new(),
            focus: m.on_url == (n == 1),
            act: Some(act(Do::Field(n))),
            most: 100,
            bad: String::new(),
        };
        v.push(field("Name", &m.name, if m.kind == 4 { "New category" } else { "new-channel" }, 0));
        if m.kind == 998 {
            v.push(field("Address", &m.url, "https://", 1));
        }
        if m.kind != 4 {
            let (threads, news) = g.map_or((false, true), |g| (g.threads, !g.announcements_off));
            for (kind, name, about, sign) in KINDS {
                if matches!(kind, 15 | 16) && !threads || kind == 5 && !news {
                    continue;
                }
                let on = m.kind == kind;
                v.push(Item::Card {
                    sign: Some(sign),
                    text: name.into(),
                    help: about.into(),
                    on,
                    act: (!on).then(|| act(Do::Kind(kind))),
                    dot: None,
                });
            }
        }
        let what = if m.kind == 4 { "Private category" } else { "Private channel" };
        v.push(Item::Switch {
            text: what.into(),
            help: if m.kind == 4 {
                "Only you and administrators see it, until you let others in."
            } else {
                "Only the roles and members you choose can see it."
            }
            .into(),
            on: m.private,
            act: Some(act(Do::Private)),
            why: String::new(),
        });
        v
    }

    fn guest_items(&self, m: &Make) -> Vec<Item> {
        let Some(g) = self.d.guild(m.guild) else { return vec![] };
        let mut v = vec![
            Item::Gap(8.0),
            Item::Field {
                label: String::new(),
                help: String::new(),
                q: m.q.clone(),
                hint: "Find a role or a member",
                lead: String::new(),
                focus: true,
                act: Some(Act::Block),
                most: 0,
                bad: String::new(),
            },
        ];
        let row = |text: String, id: Id| Line {
            text,
            on: Some(m.who.contains(&id)),
            mark: Mark::Many,
            main: Some(act(Do::Who(id))),
            ..Default::default()
        };
        let q = m.q.trim().to_lowercase();
        let roles: Vec<Item> = Self::ranked(g)
            .into_iter()
            .filter(|r| r.id != g.id && r.name.to_lowercase().contains(&q))
            .map(|r| {
                let col = (r.color != 0).then(|| self.theme.readable(r.color));
                Item::Row(Box::new(Line { col, ..row(r.name.clone(), r.id) }))
            })
            .collect();
        if !roles.is_empty() {
            v.push(Item::head("Roles"));
            v.extend(roles);
        }
        v.push(Item::head("Members"));
        // Those who were chosen stay in sight, whatever is searched for.
        let chosen = m.known.iter().filter(|u| m.who.contains(&u.id));
        let more = m.found.iter().flatten().filter(|u| u.id != self.d.me.id && !m.who.contains(&u.id));
        for u in chosen.chain(more) {
            let l = self.found_line(g.id, u, vec![]);
            v.push(Item::Row(Box::new(Line { text: l.text, sub: l.sub, face: l.face, ..row(String::new(), u.id) })));
        }
        if m.found.is_none() {
            v.push(Item::Text("Looking".into()));
        }
        v
    }

    /// The channels of a server in their order, with what can be done with each.
    pub(super) fn channels_items(&self, a: &Admin, g: &Guild) -> Vec<Item> {
        let id = g.id;
        let q = a.desk.look("channels").trim().to_lowercase();
        let mut v = vec![
            Item::Gap(6.0),
            Item::Buttons(vec![
                ("Create channel".into(), act(Do::Open(id, 0, false)), Style::Strong),
                ("Create category".into(), act(Do::Open(id, 0, true)), Style::Plain),
            ]),
            self.field_item(a, super::desk::Of::Look, "channels", "", "", "Find a channel", true),
        ];
        let all = crate::view::guild_rows(&self.d, id, &Default::default(), 0);
        let before = v.len();
        for c in all.into_iter().map(|id| &self.d.channels[&id]).filter(|c| !c.is_thread()) {
            if !c.name.to_lowercase().contains(&q) {
                continue;
            }
            let menu = Act::Order(crate::order::Do::Channel(c.id));
            let may = self.d.can_in(c.id, CHANNELS);
            let mut acts = Vec::new();
            if c.kind == 4 {
                acts.push(("Create channel", act(Do::Open(id, c.id, false))));
            }
            if may {
                acts.push(("More", menu.clone()));
            }
            let indent = if c.kind == 4 || self.d.home(c) == 0 { "" } else { "   " };
            let mark = if c.kind == 4 { String::new() } else { format!("{} ", c.mark()) };
            v.push(Item::Row(Box::new(Line {
                text: format!("{indent}{mark}{}", c.name),
                sub: crate::text::plain(&self.cfg.display, &self.veil(&c.topic), &|s| self.d.mention(s, id).0),
                col: (c.kind == 4).then_some(self.theme.colors.bright),
                acts,
                main: may.then_some(Act::Admin(id, Page::Channel(c.id))),
                alt: may.then_some(menu),
                load: q.is_empty().then_some(Load::Channel(c.id)),
                ..Default::default()
            })));
        }
        if v.len() == before {
            v.push(Item::Text("No channel matches.".into()));
        }
        v.push(Item::Gap(12.0));
        v
    }
}

fn create(h: &crate::net::Http, guild: Id, body: Value) -> Result<Box<Channel>, String> {
    let b = h.call("POST", &format!("/guilds/{guild}/channels"), Some(body))?;
    serde_json::from_slice::<Channel>(&b).map(Box::new).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_private_channel_is_shut_for_everyone_but_those_chosen() {
        let v = doors(9, 2, &[(20, true), (3, false)]);
        assert_eq!(v[0], json!({"id": "9", "type": 0, "allow": "0", "deny": "1024"}));
        // Seeing a voice channel is of no use without getting in.
        assert_eq!(v[1], json!({"id": "20", "type": 0, "allow": (1024 | 1 << 20).to_string(), "deny": "0"}));
        assert_eq!(v[2]["type"], json!(1));
        assert_eq!(doors(9, 0, &[(20, true)])[1]["allow"], json!("1024"));
    }

    #[test]
    fn enter_lets_in_who_was_searched_for_before_it_creates() {
        let (net, _, _) = crate::net::fake("http://127.0.0.1:1".into());
        let mut a = App::new(net, crate::app::Config::from_table(Default::default()), 1.);
        a.headless = true;
        let mut g = Guild { id: 9, ..Default::default() };
        g.roles.insert(20, Role { id: 20, name: "Guides".into(), ..Default::default() });
        a.d.guilds.push(g);
        let mira = User { id: 5, username: "mira".into(), ..Default::default() };
        a.popup = Some(Popup::Make(Box::new(Make {
            guild: 9,
            name: "den".into(),
            private: true,
            choosing: true,
            found: Some(vec![mira]),
            ..Default::default()
        })));
        let enter = || KeyIn { k: K::Enter, text: String::new(), ctrl: false, shift: false, alt: false };
        let set = |a: &mut App, q: &str| {
            if let Some(Popup::Make(m)) = &mut a.popup {
                m.q = q.into();
            }
        };
        let state = |a: &App| match &a.popup {
            Some(Popup::Make(m)) => (m.who.clone(), m.q.clone(), m.busy),
            _ => panic!("it closed"),
        };
        set(&mut a, "nobody");
        a.make_key(&enter());
        assert_eq!(state(&a), (vec![], "nobody".into(), false));
        set(&mut a, "Mir");
        a.make_key(&enter());
        assert_eq!(state(&a), (vec![5], String::new(), false));
        set(&mut a, "gui");
        a.make_key(&enter());
        assert_eq!(state(&a), (vec![5, 20], String::new(), false));
        // Someone who isn't known here has no name to go by, unless Fluxer found them for this.
        let far = User { id: 6, username: "xk99".into(), ..Default::default() };
        if let Some(Popup::Make(m)) = &mut a.popup {
            m.found = Some(vec![far.clone()]);
        }
        set(&mut a, "user");
        a.make_key(&enter());
        assert_eq!(state(&a).0, [5, 20]);
        set(&mut a, "nickname");
        a.guests(9, "nickname", Ok(vec![far]));
        a.make_key(&enter());
        assert_eq!(state(&a), (vec![5, 20, 6], String::new(), false));
        a.make_key(&enter());
        assert!(state(&a).2, "with nothing typed it creates");
    }
}
