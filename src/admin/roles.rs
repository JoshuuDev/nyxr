//! Roles: the list of them, and what one is called, looks like, may do and who has it.

use super::desk::{Do, Of};
use super::kit::{Entry, Item, Style, Tone};
use super::overview::set;
use super::perms::PERMS;
use super::*;

/// Colours to choose from for a role, besides any other. The first is none.
const COLOURS: [u32; 12] =
    [0, 0x6366f1, 0x3b82f6, 0x06b6d4, 0x10b981, 0x84cc16, 0xeab308, 0xf97316, 0xef4444, 0xec4899, 0xa855f7, 0x64748b];

fn members(n: u32) -> String {
    if n == 1 {
        "1 member".into()
    } else {
        format!("{n} members")
    }
}

impl App {
    /// The roles of a server, highest first, and @everyone at the end.
    pub(super) fn ranked(g: &Guild) -> Vec<&Role> {
        let mut v: Vec<&Role> = g.roles.values().collect();
        v.sort_by_key(|r| (r.id == g.id, -r.position, r.id));
        v
    }

    fn role_col(&self, r: &Role) -> Option<Color> {
        (r.color != 0).then_some(0xff00_0000 | r.color)
    }

    /// Whether this account may change a role: only those below its own highest one.
    pub(super) fn rules(&self, g: &Guild, r: &Role) -> bool {
        self.d.can(g.id, ROLES) && r.rank() < self.d.rank(g.id, self.d.me.id)
    }

    /// Why a permission of a role can't be changed, if that is so.
    pub(super) fn held_back(&self, a: &Admin, role: Id, bit: u8) -> Option<&'static str> {
        let g = self.d.guild(a.guild)?;
        if g.owner == self.d.me.id {
            return None;
        }
        if !self.d.can(g.id, bit) {
            return Some("You don't have this permission yourself.");
        }
        let r = g.roles.get(&role)?;
        let mine = &g.members.get(&self.d.me.id)?.roles;
        // Only roles this account keeps in any case count.
        let others: Vec<Id> = mine.iter().copied().filter(|id| *id != role).collect();
        let kept = if role == g.id {
            let bits = others.iter().filter_map(|r| g.roles.get(r)).fold(0, |a, r| a | r.permissions);
            if bits & 1 << ADMIN != 0 {
                u64::MAX
            } else {
                bits
            }
        } else {
            g.role_powers(&others)
        };
        let held = role == g.id || mine.contains(&role);
        // An administrator has everything else in any case.
        let gives = r.permissions & 1 << bit != 0 && (bit == ADMIN || r.permissions & 1 << ADMIN == 0);
        (held && gives && kept & 1 << bit == 0).then_some("Turning it off would take it away from you.")
    }

    pub(super) fn roles_items(&self, a: &Admin, g: &Guild) -> Vec<Item> {
        let id = g.id;
        let q = a.desk.look("roles").trim().to_lowercase();
        let mine = self.my_roles(id);
        let mut v = vec![
            Item::Gap(6.0),
            Item::Buttons(vec![
                ("Create role".into(), Act::Desk(Do::NewRole), Style::Strong),
                ("Default permissions".into(), Act::Admin(id, Page::Role(id)), Style::Plain),
            ]),
            self.field_item(a, Of::Look, "roles", "", "", "Find a role", true),
        ];
        let count = g.roles.len().saturating_sub(1);
        let note = match (count, mine.len()) {
            (0, _) => "There are no roles yet. Create one to give people a colour or permissions of their own.".into(),
            (n, m) if m > 1 && q.is_empty() => {
                format!(
                    "{n} roles, highest first. Drag them to change the order. A role can only manage those below it."
                )
            }
            (n, _) => format!("{n} role{}, highest first.", if n == 1 { "" } else { "s" }),
        };
        v.push(Item::Text(note));
        for r in Self::ranked(g).into_iter().filter(|r| r.id != id && r.name.to_lowercase().contains(&q)) {
            let n = a.desk.counts.get(&r.id).copied();
            let locked = !self.rules(g, r);
            let sub = match (locked, r.managed) {
                (true, _) => "Above your own",
                (_, true) => "Belongs to a bot",
                _ => "",
            };
            v.push(Item::Row(Box::new(Line {
                text: r.name.clone(),
                sub: sub.into(),
                dot: Some(self.role_col(r).unwrap_or(self.theme.colors.faint)),
                col: (r.color != 0).then(|| self.theme.readable(r.color)),
                now: n.map(members).unwrap_or_default(),
                main: Some(Act::Admin(id, Page::Role(r.id))),
                acts: vec![("Edit", Act::Order(crate::order::Do::Role(id, r.id)))],
                alt: Some(Act::Order(crate::order::Do::Role(id, r.id))),
                load: (mine.contains(&r.id) && q.is_empty()).then_some(Load::Role(r.id)),
                ..Default::default()
            })));
        }
        v.push(Item::Gap(12.0));
        v
    }

    /// The roles beside the one that is open.
    pub(super) fn role_side(&self, a: &Admin, g: &Guild, open: Id) -> Vec<Entry> {
        let id = g.id;
        let mut v = vec![
            Entry::Page {
                sign: Some(crate::icons::Sign::Menu(crate::icons::Glyph::Left)),
                text: "All roles".into(),
                act: Act::Admin(id, Page::Roles),
                on: false,
                danger: false,
            },
            Entry::Button("Create role".into(), Act::Desk(Do::NewRole)),
        ];
        let q = a.desk.look("side").trim().to_lowercase();
        if g.roles.len() > 8 {
            let focus = a.desk.on(Of::Look, "side");
            let act = Act::Desk(Do::Focus(Of::Look, "side".into()));
            v.push(Entry::Find { q: a.desk.look("side").into(), hint: "Find a role", focus, act });
        }
        let row = |r: &Role| {
            let r = self.drafted_role(a, r.id).unwrap_or_else(|| r.clone());
            Entry::Who {
                dot: self.role_col(&r),
                face: None,
                text: if r.id == id { "Default permissions".into() } else { r.name.clone() },
                sub: if r.id == id { "@everyone".into() } else { String::new() },
                end: a.desk.counts.get(&r.id).map(|n| n.to_string()).unwrap_or_default(),
                act: Act::Admin(id, Page::Role(r.id)),
                alt: Some(Act::Order(crate::order::Do::Role(id, r.id))),
                on: r.id == open,
                changed: a.desk.changed(Of::Role(r.id)),
            }
        };
        let all = Self::ranked(g);
        v.extend(all.iter().filter(|r| r.id == id).map(|r| row(r)));
        v.push(Entry::Gap);
        v.extend(all.iter().filter(|r| r.id != id && r.name.to_lowercase().contains(&q)).map(|r| row(r)));
        v
    }

    pub(super) fn role_items(&self, a: &Admin, g: &Guild, id: Id) -> Vec<Item> {
        let Some(r) = self.drafted_role(a, id) else { return vec![Item::Text("This role is gone.".into())] };
        let live = self.rules(g, &g.roles[&id]);
        let everyone = id == g.id;
        let mut v = Vec::new();
        if !everyone {
            let tab = |s: &str, n: u8| {
                let s = match (n, a.desk.counts.get(&id)) {
                    (2, Some(c)) => format!("{s} ({c})"),
                    _ => s.to_string(),
                };
                (s, Act::Desk(Do::Tab(n)), a.desk.tab == n)
            };
            v.push(Item::Tabs(vec![tab("Display", 0), tab("Permissions", 1), tab("Members", 2)]));
        }
        if !live {
            let s = "This role is above your own highest role, so you can only look at it.";
            v.push(Item::Notice(Tone::Quiet, s.into(), vec![]));
        } else if r.managed {
            v.push(Item::Notice(
                Tone::Quiet,
                "A bot brought this role along. It goes when the bot does.".into(),
                vec![],
            ));
        }
        match a.desk.tab {
            _ if everyone => self.power_items(a, g, &r, live, &mut v),
            1 => self.power_items(a, g, &r, live, &mut v),
            2 => self.holder_items(a, g, &r, live, &mut v),
            _ => self.look_items(a, &r, live, &mut v),
        }
        v.push(Item::Gap(16.0));
        v
    }

    fn look_items(&self, a: &Admin, r: &Role, live: bool, v: &mut Vec<Item>) {
        let of = Of::Role(r.id);
        v.push(self.field_item(a, of, "name", "Role name", "", "New role", live));
        let mut hex = self.field_item(
            a,
            of,
            "color",
            "Colour",
            "The name of someone has the colour of their highest role that has one.",
            "#rrggbb, or empty for none",
            live,
        );
        if let Item::Field { q, bad, .. } = &mut hex {
            if colour(q).is_none() {
                *bad = "Six digits from 0 to f, like #9cbfae".into();
            }
        }
        v.push(hex);
        if live {
            let none = self.theme.colors.bg;
            let dot = |c: u32| (if c == 0 { none } else { 0xff00_0000 | c }, set(of, "color", json!(c)), r.color == c);
            v.push(Item::Colours(COLOURS.map(dot).into()));
        }
        v.push(Item::Sample(r.color, r.unicode_emoji.clone()));
        v.push(Item::head("Beside the name"));
        if live {
            v.push(self.picture_item(
                a,
                of,
                "icon",
                format!("role-icons/{}", r.id),
                "Picture",
                "Shown behind the name in messages. At least 32 by 32 pixels, up to 256 KB.",
                (56.0, 56.0),
                Default::default(),
            ));
        }
        v.push(self.field_item(a, of, "unicode_emoji", "Or an emoji", "", "One emoji", live));
        v.push(Item::head("In the server"));
        v.push(self.switch_item(
            a,
            of,
            "hoist",
            "Show members with this role apart from others",
            "They get a group of their own in the member list.",
            live,
        ));
        v.push(self.switch_item(
            a,
            of,
            "mentionable",
            "Let anyone mention this role",
            "Otherwise that takes the permission to mention everyone.",
            live,
        ));
        v.push(Item::head("Other"));
        let id = a.guild;
        let mut acts = vec![("View as role".to_string(), Act::Admin(id, Page::AsRole(r.id)), Style::Plain)];
        if self.d.can(id, ROLES) {
            acts.push(("Duplicate".into(), Act::Desk(Do::CopyRole(r.id)), Style::Plain));
        }
        acts.push(("Copy role ID".into(), Act::CopyText(r.id.to_string()), Style::Plain));
        if live && !r.managed {
            let del = req("DELETE", format!("/guilds/{id}/roles/{}", r.id), Value::Null, "");
            acts.push(("Delete role".into(), sure(format!("Delete the role {}", r.name), del), Style::Danger));
        }
        v.push(Item::Buttons(acts));
    }

    /// Everything a role can allow, each on or off.
    fn power_items(&self, a: &Admin, g: &Guild, r: &Role, live: bool, v: &mut Vec<Item>) {
        let of = Of::Role(r.id);
        let q = a.desk.look("perms").trim().to_lowercase();
        let only = !a.desk.look("on").is_empty();
        if r.id == g.id {
            v.push(Item::Notice(
                Tone::Quiet,
                "Everyone in the server has these permissions, whatever their roles.".into(),
                vec![],
            ));
        }
        let admin = r.permissions & 1 << ADMIN != 0;
        if admin {
            v.push(Item::Notice(
                Tone::Warn,
                "This role is an administrator, so it may do everything below in any case.".into(),
                vec![],
            ));
        }
        v.push(self.field_item(a, Of::Look, "perms", "", "", "Find a permission", true));
        let filter = |s: &str, to: &str, on: bool| {
            (s.to_string(), set(Of::Look, "on", json!(to)), if on { Style::Strong } else { Style::Plain })
        };
        let mut acts = vec![filter("All", "", !only), filter("Turned on", "1", only)];
        if live && r.permissions != 0 {
            acts.push(("Turn all off".into(), Act::Desk(Do::Clear(r.id)), Style::Danger));
        }
        v.push(Item::Buttons(acts));
        let before = v.len();
        for (title, all) in PERMS {
            let on = all.iter().filter(|p| r.permissions & 1 << p.0 != 0).count();
            let rows: Vec<Item> = all
                .iter()
                .filter(|(bit, name, about)| {
                    (!only || r.permissions & 1 << bit != 0)
                        && [name, about].iter().any(|s| s.to_lowercase().contains(&q))
                })
                .map(|&(bit, name, about)| {
                    let on = r.permissions & 1 << bit != 0;
                    let back = self.held_back(a, r.id, bit).filter(|_| live);
                    let act = (live && back.is_none()).then(|| set(of, &format!("perm:{bit}"), json!(!on)));
                    let why = match back {
                        Some(s) => s,
                        None if bit == ADMIN && live => "Give this only to people you trust.",
                        _ => "",
                    };
                    Item::Switch { text: name.into(), help: about.into(), on, act, why: why.into() }
                })
                .collect();
            if !rows.is_empty() {
                v.push(Item::Head(title.into(), format!("{on} of {} turned on", all.len())));
                v.extend(rows);
            }
        }
        if v.len() == before {
            v.push(Item::Text(if q.is_empty() { "Nothing is turned on." } else { "No permission matches." }.into()));
        }
    }

    /// Who has a role, and who else could.
    fn holder_items(&self, a: &Admin, g: &Guild, r: &Role, live: bool, v: &mut Vec<Item>) {
        let id = g.id;
        let live = live && !r.managed;
        let path = |u: Id| format!("/guilds/{id}/members/{u}/roles/{}", r.id);
        if live {
            v.push(self.field_item(a, Of::Look, "people", "Add someone", "", "Find someone to give this role", true));
            if !a.desk.look("people").trim().is_empty() {
                let held = |u: &User| match &a.desk.holders {
                    Some((role, Ok(all))) if *role == r.id => all.iter().any(|x| x.id == u.id),
                    _ => false,
                };
                v.extend(self.people_items(a, |u| {
                    let act = Act::Do(Box::new(req("PUT", path(u.id), Value::Null, "Role added.")));
                    (!held(u)).then_some(("Add", act))
                }));
            }
        }
        v.push(Item::head("Members with this role"));
        match &a.desk.holders {
            Some((role, Ok(all))) if *role == r.id => {
                for u in all {
                    let mut acts = Vec::new();
                    if live {
                        let what = format!("Remove {} from {}?", r.name, self.name_in(Some(a), id, u.id));
                        acts.push(("Remove", sure(what, req("DELETE", path(u.id), Value::Null, ""))));
                    }
                    let mut l = self.found_line(id, u, acts);
                    l.main = Some(Act::FullProfile(u.id));
                    v.push(Item::Row(Box::new(l)));
                }
                if all.is_empty() {
                    v.push(Item::Text("Nobody has it yet.".into()));
                } else if all.len() >= 100 {
                    v.push(Item::Text("Only the first 100 are shown.".into()));
                }
            }
            Some((role, Err(e))) if *role == r.id => v.push(Item::Text(e.clone())),
            _ => v.push(Item::Text("Loading".into())),
        }
    }
}
