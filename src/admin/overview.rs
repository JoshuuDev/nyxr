//! The pages about a server itself: what it is called and looks like, who may write, its
//! own invite link, and who owns it.

use super::desk::{Do, Of};
use super::kit::{Item, Style};
use super::*;
use crate::server::Overview;

/// How long someone has to be quiet before they are moved, in seconds.
const IDLE: [(i64, &str); 5] =
    [(60, "1 minute"), (300, "5 minutes"), (900, "15 minutes"), (1800, "30 minutes"), (3600, "1 hour")];

const LEVELS: [(&str, &str); 4] = [
    ("None", "Anyone can write as soon as they are in."),
    ("Low", "They need an account with a verified email address."),
    ("Medium", "The account also has to be at least 5 minutes old."),
    ("High", "They also have to have been here for at least 10 minutes."),
];

const FILTERS: [(&str, &str); 3] = [
    ("Scan nothing", "Pictures and films are shown as they are."),
    ("Scan what members without a role send", "For servers that give a role to those they trust."),
    ("Scan what everyone sends", "Fluxer looks at every picture and film."),
];

pub(super) fn set(of: Of, key: &str, v: Value) -> Act {
    Act::Desk(Do::Set(of, key.into(), v))
}

/// The entries of a menu, with a word behind the one it is now.
pub(super) fn choices(all: Vec<(String, Value)>, of: Of, key: &str, now: &Value) -> Act {
    let entry = |(s, v): (String, Value)| {
        let s = if v == *now { format!("{s} (current)") } else { s };
        (s, set(of, key, v))
    };
    Act::More(all.into_iter().map(entry).collect())
}

impl App {
    /// A field of a page, with what is in it now.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn field_item(
        &self,
        a: &Admin,
        of: Of,
        key: &str,
        label: &str,
        help: &str,
        hint: &'static str,
        live: bool,
    ) -> Item {
        let q = self.written(a, of, key);
        let (label, help, focus) = (label.into(), help.into(), a.types_in(of, key));
        let act = live.then(|| Act::Desk(Do::Focus(of, key.into())));
        let most = desk::most(key);
        if matches!(key, "topic" | "content_warning_text") {
            return Item::Area { label, help, q, hint, focus, act, most };
        }
        Item::Field { label, help, q, hint, lead: String::new(), focus, act, most, bad: String::new() }
    }

    /// Something that is on or off.
    pub(super) fn switch_item(&self, a: &Admin, of: Of, key: &str, text: &str, help: &str, live: bool) -> Item {
        let on = self.flag_value(a, of, key);
        let act = live.then(|| set(of, key, json!(!on)));
        Item::Switch { text: text.into(), help: help.into(), on, act, why: String::new() }
    }

    /// A picture with the buttons that change it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn picture_item(
        &self,
        a: &Admin,
        of: Of,
        key: &'static str,
        base: String,
        label: &str,
        help: &str,
        size: (f32, f32),
        name: (String, Id),
    ) -> Item {
        let now = self.text_value(a, of, key);
        let mut acts =
            vec![(if now.is_empty() { "Upload" } else { "Change" }.to_string(), Act::Desk(Do::Picture(of, key)))];
        if !now.is_empty() {
            acts.push(("Remove".into(), set(of, key, Value::Null)));
        }
        let show = if now.is_empty() {
            kit::Show::None(name.0, name.1)
        } else if now.starts_with("data:") {
            kit::Show::New(of, key.into())
        } else {
            let wide = if size.0 > 100.0 { 1024 } else { 256 };
            kit::Show::Url(format!("{}/{base}/{now}.webp?size={wide}&animated=false", self.net.http.media))
        };
        Item::Picture { label: label.into(), help: help.into(), show, size, round: size.0 == size.1, acts }
    }

    fn opened<'a>(&self, a: &'a Admin) -> Result<&'a Overview, Vec<Item>> {
        match &a.rows {
            Some(Ok(Rows::Overview(o))) => Ok(o),
            Some(Err(e)) => {
                Err(vec![Item::Text(e.clone()), Item::button("Try again", Act::Admin(a.guild, a.page), Style::Plain)])
            }
            _ => Err(vec![Item::Text("Loading".into())]),
        }
    }

    /// Channels of some kinds to choose from, and what is chosen now.
    fn channel_choice(&self, a: &Admin, key: &str, kinds: &[u16], text: &str, help: &str) -> Item {
        let now = self.value(a, Of::Server, key);
        let all = crate::view::guild_rows(&self.d, a.guild, &Default::default(), 0);
        let name = |c: &Channel| format!("{}{}", c.mark(), c.name);
        let mut v = vec![("No channel".to_string(), Value::Null)];
        for c in all.iter().filter_map(|id| self.d.channels.get(id)).filter(|c| kinds.contains(&c.kind)) {
            v.push((name(c), json!(c.id.to_string())));
        }
        let chan = now.as_str().and_then(|s| self.d.channels.get(&s.parse().ok()?));
        let shown = match (chan, now.is_null()) {
            (Some(c), _) => name(c),
            (_, true) => "No channel".into(),
            _ => "A channel you can't see".into(),
        };
        let act = Some(choices(v, Of::Server, key, &now));
        Item::Choose { text: text.into(), help: help.into(), now: shown, act }
    }

    pub(super) fn server_items(&self, a: &Admin, g: &Guild) -> Vec<Item> {
        let o = match self.opened(a) {
            Ok(o) => o,
            Err(v) => return v,
        };
        let has = |f: &str| g.features.iter().any(|x| x == f);
        let of = Of::Server;
        let id = g.id;
        let name = self.text_value(a, of, "name");
        let mut v = vec![
            Item::Gap(8.0),
            self.picture_item(
                a,
                of,
                "icon",
                format!("icons/{id}"),
                "Server picture",
                "Square, and at least 256 pixels wide.",
                (80.0, 80.0),
                (name, id),
            ),
            self.field_item(a, of, "name", "Server name", "", "What people know it as", true),
        ];
        if has("BANNER") {
            v.push(self.picture_item(
                a,
                of,
                "banner",
                format!("banners/{id}"),
                "Banner",
                "Shown above the channels. 960 by 540 pixels is a good size.",
                (256.0, 144.0),
                Default::default(),
            ));
            v.push(self.switch_item(
                a,
                of,
                "feature:DETACHED_BANNER",
                "Show the banner apart from the name",
                "Otherwise the name stands on the banner.",
                true,
            ));
        }
        if has("INVITE_SPLASH") {
            v.push(self.picture_item(
                a,
                of,
                "splash",
                format!("splashes/{id}"),
                "Invite background",
                "Fills the page of an invite. 1920 by 1080 pixels is a good size.",
                (256.0, 144.0),
                Default::default(),
            ));
            let now = self.number_value(a, of, "splash_card_alignment");
            let all = [("In the middle", 0), ("On the left", 1), ("On the right", 2)];
            v.push(Item::Choose {
                text: "Place of the invite on its background".into(),
                help: String::new(),
                now: all.iter().find(|x| x.1 == now).map_or("In the middle", |x| x.0).into(),
                act: Some(choices(
                    all.map(|(s, n)| (s.to_string(), json!(n))).into(),
                    of,
                    "splash_card_alignment",
                    &json!(now),
                )),
            });
            v.push(self.picture_item(
                a,
                of,
                "embed_splash",
                format!("embed-splashes/{id}"),
                "Invite preview",
                "Shown where someone posts an invite link.",
                (256.0, 144.0),
                Default::default(),
            ));
        }
        v.push(Item::head("New members"));
        v.push(self.channel_choice(
            a,
            "system_channel_id",
            &[0, 5],
            "Announced in",
            "Where Fluxer writes that someone has joined.",
        ));
        // The bit says to keep quiet about them.
        let quiet = self.flag_value(a, of, "flag:0");
        v.push(Item::Switch {
            text: "Say when someone joins".into(),
            help: String::new(),
            on: !quiet,
            act: Some(set(of, "flag:0", json!(!quiet))),
            why: String::new(),
        });
        // Fluxer brings this to servers bit by bit.
        if has("VISITS_ENABLED") {
            v.push(self.switch_item(
                a,
                of,
                "feature:VISITS_ENABLED",
                "Let people look around before they join",
                "With an invite they can read the channels @everyone sees. They can't write, react or see who is here.",
                true,
            ));
        }
        if o.sections_allowed(&self.d, id) {
            v.push(Item::Choose {
                text: "Roles to choose from".into(),
                help: "Lets members give themselves roles.".into(),
                now: "Edit role sections".into(),
                act: Some(Act::Admin(id, Page::Sections)),
            });
        }
        v.push(Item::Head("Default notifications".into(), "For members who haven't chosen for themselves.".into()));
        let now = self.number_value(a, of, "default_message_notifications");
        for (n, text, help) in
            [(0, "All messages", "Every new message notifies them."), (1, "Only mentions", "Better for a busy server.")]
        {
            let act = (now != n).then(|| set(of, "default_message_notifications", json!(n)));
            v.push(Item::Card { sign: None, text: text.into(), help: help.into(), on: now == n, act, dot: None });
        }
        v.push(Item::head("Quiet people in voice"));
        v.push(self.channel_choice(a, "afk_channel_id", &[2], "Move them to", "Nobody can speak there."));
        let now = self.number_value(a, of, "afk_timeout");
        v.push(Item::Choose {
            text: "After being quiet for".into(),
            help: String::new(),
            now: IDLE.iter().find(|x| x.0 == now).map_or_else(|| format!("{now} seconds"), |x| x.1.into()),
            act: (!self.value(a, of, "afk_channel_id").is_null())
                .then(|| choices(IDLE.map(|(n, s)| (s.to_string(), json!(n))).into(), of, "afk_timeout", &json!(now))),
        });
        v.push(Item::Head(
            "Older messages".into(),
            "Members without the permission to read older messages can still read those from a day of your choice on."
                .into(),
        ));
        let mut field = self.field_item(
            a,
            of,
            "message_history_cutoff",
            "From this day on",
            "",
            "YYYY-MM-DD, today or yesterday. Empty for none",
            true,
        );
        if let Item::Field { q, bad, focus: true, .. } = &mut field {
            if !q.trim().is_empty() {
                *bad = crate::server::cutoff(id, q.trim(), crate::now()).err().unwrap_or_default().into();
            }
        }
        v.push(field);
        v.push(Item::head("More"));
        v.push(self.switch_item(
            a,
            of,
            "feature:TEXT_CHANNEL_FLEXIBLE_NAMES",
            "Spaces and capitals in channel names",
            "Otherwise the names of text channels are in lowercase, with dashes.",
            true,
        ));
        v.push(self.switch_item(
            a,
            of,
            "feature:HIDE_OWNER_CROWN",
            "Hide the owner's crown",
            "The member list no longer shows who owns the server.",
            true,
        ));
        if g.owner == self.d.me.id {
            v.push(Item::Head(
                "Ownership".into(),
                "Give the server to someone else. You stay in it with the roles you have.".into(),
            ));
            v.push(Item::button("Transfer ownership", Act::Admin(id, Page::Owner), Style::Danger));
        }
        v.push(Item::Gap(16.0));
        v
    }

    pub(super) fn moderation_items(&self, a: &Admin, g: &Guild) -> Vec<Item> {
        let o = match self.opened(a) {
            Ok(o) => o,
            Err(v) => return v,
        };
        let of = Of::Server;
        let c = &self.theme.colors;
        let mut v = vec![Item::Head(
            "Who may write".into(),
            "Members may always write once they have a role they didn't choose themselves.".into(),
        )];
        // A server people can find has to ask for something.
        let found = g.features.iter().any(|f| f == "DISCOVERABLE");
        let now = self.number_value(a, of, "verification_level");
        for (n, (text, help)) in LEVELS.iter().enumerate() {
            let on = now == n as i64;
            let shut = found && n == 0;
            let help = if shut { "Not for a server that is in the public list." } else { help };
            let act = (!on && !shut).then(|| set(of, "verification_level", json!(n)));
            let dot = [c.faint, c.online, c.idle, c.danger][n];
            v.push(Item::Card { sign: None, text: (*text).into(), help: help.into(), on, act, dot: Some(dot) });
        }
        v.push(Item::Head(
            "Explicit media".into(),
            if found { "A server that is in the public list has everything scanned." } else { "" }.into(),
        ));
        let now = if found { 2 } else { self.number_value(a, of, "explicit_content_filter") };
        for (n, (text, help)) in FILTERS.iter().enumerate() {
            let on = now == n as i64;
            let act = (!on && !found).then(|| set(of, "explicit_content_filter", json!(n)));
            v.push(Item::Card { sign: None, text: (*text).into(), help: (*help).into(), on, act, dot: None });
        }
        v.push(Item::head("Content"));
        v.push(self.switch_item(
            a,
            of,
            "nsfw",
            "18+ server",
            "Members under 18 can't open any of its channels, and it leaves the public list.",
            true,
        ));
        let warn = self.number_value(a, of, "content_warning_level") == 1;
        v.push(Item::Switch {
            text: "Show a warning first".into(),
            help: "Members see a notice once before they open a channel. Anyone can go on.".into(),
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
        v.push(Item::head("Safety"));
        v.push(self.switch_item(
            a,
            of,
            "feature:MEMBER_DMS_DISABLED",
            "Block new direct messages through this server",
            "Friends, and members who share another server, can still write to each other.",
            true,
        ));
        if g.owner == self.d.me.id {
            let on = o.mfa_level == 1;
            v.push(Item::Switch {
                text: "Moderators need two-factor authentication".into(),
                help: "Without it, their moderation permissions do nothing. Your own account needs it as well.".into(),
                on,
                act: Some(Act::Guard(g.id, !on)),
                why: String::new(),
            });
        }
        v.push(Item::Gap(16.0));
        v
    }

    pub(super) fn vanity_items(&self, a: &Admin) -> Vec<Item> {
        let o = match self.opened(a) {
            Ok(o) => o,
            Err(v) => return v,
        };
        if self.cfg.streamer {
            return vec![Item::Text("Hidden while streamer mode is on.".into())];
        }
        let mut field = self.field_item(
            a,
            Of::Server,
            "vanity",
            "Link",
            "2 to 32 letters, digits and dashes. Empty for none.",
            "my-server",
            true,
        );
        if let Item::Field { lead, .. } = &mut field {
            *lead = format!("{}/", self.net.http.invite);
        }
        let mut v = vec![Item::Gap(8.0), field];
        if !o.vanity.is_empty() {
            let link = format!("{}/{}", self.net.http.invite, o.vanity);
            v.push(Item::Buttons(vec![
                ("Copy link".into(), Act::CopyText(link), Style::Plain),
                ("Remove".into(), set(Of::Server, "vanity", json!("")), Style::Danger),
            ]));
            v.push(Item::Text("Once the link is changed or removed, someone else can take the old one.".into()));
        }
        v
    }

    /// Whom to give the server to.
    pub(super) fn owner_items(&self, a: &Admin, g: &Guild) -> Vec<Item> {
        let mut v = vec![
            Item::Gap(6.0),
            Item::Notice(
                kit::Tone::Warn,
                "The new owner can do everything here, and can also delete the server or take your roles away. Only they can give it back.".into(),
                vec![("Back".into(), Act::Admin(g.id, Page::Overview))],
            ),
            self.field_item(a, Of::Look, "people", "", "", "Find the new owner", true),
        ];
        v.extend(
            self.people_items(a, |u| {
                (u.id != g.owner && !u.bot).then_some(("Make owner", Act::GiveServer(g.id, u.id)))
            }),
        );
        v
    }

    /// People who were found, each with what can be done.
    pub(super) fn people_items(&self, a: &Admin, act: impl Fn(&User) -> Option<(&'static str, Act)>) -> Vec<Item> {
        let Some((_, found)) = &a.desk.found else { return vec![Item::Text("Looking".into())] };
        let mut v: Vec<Item> = Vec::new();
        for u in found {
            let Some(act) = act(u) else { continue };
            v.push(Item::Row(Box::new(self.found_line(a.guild, u, vec![act]))));
        }
        if v.is_empty() {
            v.push(Item::Text("Nobody else matches.".into()));
        }
        v
    }

    pub(super) fn found_line(&self, g: Id, u: &User, acts: Vec<(&'static str, Act)>) -> Line {
        // What is known about them has their picture.
        let known = self.d.users.get(&u.id).unwrap_or(u);
        let mut l = Line {
            text: match self.d.guild(g).and_then(|g| g.members.get(&u.id)) {
                Some(m) if !m.nick.is_empty() => m.nick.clone(),
                _ => known.display().to_string(),
            },
            face: Some(known.clone()),
            acts,
            ..Default::default()
        };
        if l.text != known.username {
            l.sub.clone_from(&known.username);
        }
        l
    }
}
