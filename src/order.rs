//! Where channels and roles stand, and who may use a channel.

use crate::admin::{desk, gap, req, sure, Page};
use crate::app::*;
use crate::haul::Old;
use crate::model::*;
use crate::net::Ev;
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug)]
pub enum Do {
    /// Menus for a channel or a role in the settings.
    Channel(Id),
    Role(Id, Id),
    /// One place up or down.
    Step(Id, bool),
    RoleStep(Id, Id, bool),
}

/// The groups a category keeps apart: writing, talking, and categories themselves.
pub fn rank(c: &Channel) -> u8 {
    match c.kind {
        2 | 13 => 1,
        4 => 2,
        _ => 0,
    }
}

impl Data {
    /// The channels in a category, or outside of any, the way Fluxer orders them.
    fn siblings(&self, guild: Id, parent: Id) -> Vec<&Channel> {
        let cat = |id: Id| self.channels.get(&id).is_some_and(|c| c.kind == 4);
        let home = |c: &Channel| if cat(c.parent_id) { c.parent_id } else { 0 };
        let mut v: Vec<&Channel> =
            self.channels.values().filter(|c| c.guild_id == guild && !c.is_thread() && home(c) == parent).collect();
        v.sort_by_key(|c| (if parent == 0 { 0 } else { rank(c) }, c.position, c.id));
        v
    }

    /// The category a channel is in, or 0.
    pub fn home(&self, c: &Channel) -> Id {
        if self.channels.get(&c.parent_id).is_some_and(|p| p.kind == 4) {
            c.parent_id
        } else {
            0
        }
    }

    /// The channels of a category that `c` can stand between, without itself.
    pub fn peers(&self, c: &Channel, home: Id) -> Vec<Id> {
        let all = self.siblings(c.guild_id, home);
        all.iter().filter(|x| rank(x) == rank(c) && x.id != c.id).map(|x| x.id).collect()
    }

    /// Which channel stands before `c` once it is number `n` of its peers in a category.
    pub fn before(&self, c: &Channel, home: Id, n: usize) -> Id {
        let peers = self.peers(c, home);
        if let Some(above) = n.min(peers.len()).checked_sub(1) {
            return peers[above];
        }
        let all: Vec<&Channel> = self.siblings(c.guild_id, home).into_iter().filter(|x| x.id != c.id).collect();
        let first = all.iter().position(|x| peers.first() == Some(&x.id));
        let above = &all[..first.unwrap_or(all.len())];
        above.iter().rfind(|x| rank(x) < rank(c) || first.is_some()).map_or(0, |x| x.id)
    }

    /// Which of its peers a channel is now.
    pub fn number(&self, c: &Channel) -> usize {
        let all = self.siblings(c.guild_id, self.home(c));
        all.iter().filter(|x| rank(x) == rank(c)).position(|x| x.id == c.id).unwrap_or(0)
    }

    /// Where a channel goes when it is moved by one place: its category, and the
    /// channel before it there. None if it is already at the end.
    fn moved(&self, id: Id, up: bool) -> Option<(Id, Id)> {
        let c = self.channels.get(&id)?;
        let (home, n) = (self.home(c), self.number(c));
        if !up && n < self.peers(c, home).len() {
            return Some((home, self.before(c, home, n + 1)));
        }
        if up && n > 0 {
            return Some((home, self.before(c, home, n - 1)));
        }
        if c.kind == 4 {
            return None;
        }
        // On to the next category.
        let mut homes = vec![0];
        homes.extend(self.siblings(c.guild_id, 0).iter().filter(|x| x.kind == 4).map(|x| x.id));
        let h = homes.iter().position(|x| *x == home)?;
        let to = *homes.get(if up { h.checked_sub(1)? } else { h + 1 })?;
        Some((to, self.before(c, to, if up { usize::MAX } else { 0 })))
    }

    /// Puts a channel where Fluxer will put it, and gives what stood where before.
    fn settle(&mut self, id: Id, home: Id, before: Id) -> Vec<(Id, Id, i32)> {
        let Some(c) = self.channels.get(&id) else { return vec![] };
        let mut all: Vec<Id> = self.siblings(c.guild_id, home).iter().map(|x| x.id).filter(|x| *x != id).collect();
        let at = all.iter().position(|x| *x == before).map_or(0, |i| i + 1);
        all.insert(at, id);
        let mut old = Vec::new();
        for (i, x) in all.into_iter().enumerate() {
            let Some(c) = self.channels.get_mut(&x) else { continue };
            old.push((x, c.parent_id, c.position));
            c.position = i as i32;
            if x == id {
                c.parent_id = home;
            }
        }
        old
    }
}

impl App {
    /// "Move up" and "Move down" for a channel, where there is somewhere to go.
    fn step_items(&self, id: Id) -> Vec<(String, Act)> {
        [("Move up", true), ("Move down", false)]
            .into_iter()
            .filter(|(_, up)| self.d.moved(id, *up).is_some())
            .map(|(s, up)| (s.to_string(), Act::Order(Do::Step(id, up))))
            .collect()
    }

    /// Puts a channel into a category, behind another channel there.
    pub fn move_channel(&mut self, id: Id, home: Id, before: Id) {
        let g = self.guild_of(id);
        if !self.d.can(g, crate::admin::CHANNELS) {
            return;
        }
        let word = |id: Id| if id == 0 { Value::Null } else { json!(id.to_string()) };
        // Permissions stay as they are, so a move never opens a channel up.
        let b = json!([{"id": id.to_string(), "parent_id": word(home), "preceding_sibling_id": word(before),
                        "lock_permissions": false}]);
        let old = Old::Channels(self.d.settle(id, home, before));
        self.reorder(format!("/guilds/{g}/channels"), b, old);
    }

    /// The roles this account may move, highest first.
    pub fn my_roles(&self, g: Id) -> Vec<Id> {
        if !self.d.can(g, crate::admin::ROLES) {
            return vec![];
        }
        let (Some(guild), rank) = (self.d.guild(g), self.d.rank(g, self.d.me.id)) else { return vec![] };
        let mut v: Vec<&Role> = guild.roles.values().filter(|r| r.id != g && r.rank() < rank).collect();
        v.sort_by_key(|r| (-r.position, r.id));
        v.iter().map(|r| r.id).collect()
    }

    /// Makes a role number `n` of those this account may move.
    pub fn move_role(&mut self, g: Id, id: Id, n: usize) {
        let mut all = self.my_roles(g);
        if !all.contains(&id) {
            return;
        }
        all.retain(|r| *r != id);
        all.insert(n.min(all.len()), id);
        let len = all.len();
        let b: Vec<Value> =
            all.iter().enumerate().map(|(i, r)| json!({"id": r.to_string(), "position": len - i})).collect();
        let Some(guild) = self.d.guilds.iter_mut().find(|x| x.id == g) else { return };
        let old: Vec<(Id, i32)> = all.iter().filter_map(|r| Some((*r, guild.roles.get(r)?.position))).collect();
        let mut places: Vec<i32> = old.iter().map(|o| o.1).collect();
        places.sort_by_key(|p| std::cmp::Reverse(*p));
        for (r, p) in all.iter().zip(places) {
            guild.roles.entry(*r).and_modify(|x| x.position = p);
        }
        self.reorder(format!("/guilds/{g}/roles"), json!(b), Old::Roles(g, old));
    }

    /// Asks for an order that is shown already.
    fn reorder(&mut self, path: String, body: Value, old: Old) {
        self.net.side(move |h| h.call("PATCH", &path, Some(body)).err().map(|e| Ev::Misplaced(old, e)));
        self.all();
    }

    /// Fluxer didn't take a new order: back to the old one.
    pub fn misplaced(&mut self, old: Old, e: String) {
        match old {
            Old::Channels(v) => {
                for (id, home, at) in v {
                    self.d.channels.entry(id).and_modify(|c| (c.parent_id, c.position) = (home, at));
                }
            }
            Old::Roles(g, v) => {
                if let Some(guild) = self.d.guilds.iter_mut().find(|x| x.id == g) {
                    for (id, at) in v {
                        guild.roles.entry(id).and_modify(|r| r.position = at);
                    }
                }
            }
            Old::Servers(v) => {
                self.d.set.guild_folders = v;
                self.order_guilds();
            }
        }
        self.say(e);
        self.all();
    }

    pub fn order_act(&mut self, d: Do) {
        let items = match d {
            Do::Step(id, up) => {
                self.back_to_page();
                if let Some((home, before)) = self.d.moved(id, up) {
                    self.move_channel(id, home, before);
                }
                return;
            }
            Do::RoleStep(g, id, up) => {
                self.back_to_page();
                let at = self.my_roles(g).iter().position(|r| *r == id).unwrap_or(0);
                return self.move_role(g, id, if up { at.saturating_sub(1) } else { at + 1 });
            }
            Do::Channel(id) => {
                let mut v = self.channel_items(id);
                let last = v.pop();
                v.extend(self.hook_items(id));
                v.push(gap());
                v.extend(self.step_items(id));
                v.push(gap());
                v.extend(last);
                v
            }
            Do::Role(g, id) => {
                let mut v = vec![("Edit role".into(), Act::Admin(g, Page::Role(id)))];
                let all = self.my_roles(g);
                if let (Some(i), Some(r)) =
                    (all.iter().position(|r| *r == id), self.d.guild(g).and_then(|x| x.roles.get(&id)))
                {
                    v.push(("Duplicate role".into(), Act::Desk(desk::Do::CopyRole(id))));
                    v.push(gap());
                    if i > 0 {
                        v.push(("Move up".into(), Act::Order(Do::RoleStep(g, id, true))));
                    }
                    if i + 1 < all.len() {
                        v.push(("Move down".into(), Act::Order(Do::RoleStep(g, id, false))));
                    }
                    if !r.managed {
                        v.push(gap());
                        let del = req("DELETE", format!("/guilds/{g}/roles/{id}"), Value::Null, "");
                        v.push(("Delete role".into(), sure(format!("Delete the role {}", r.name), del)));
                    }
                }
                v.push(("Copy role ID".into(), Act::CopyText(id.to_string())));
                v
            }
        };
        self.over(Popup::Menu { x: self.mouse.0, y: self.mouse.1, items });
    }

    /// From a menu to the page below it.
    fn back_to_page(&mut self) {
        if matches!(self.popup, Some(Popup::Menu { .. })) {
            self.popup = self.under.take().map(|p| *p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Loose text 1 and 2, category 10 with text 11, 12 and voice 13, empty
    /// category 20, category 30 with voice 31.
    fn data() -> Data {
        let mut d = Data::default();
        for (id, kind, position, parent_id) in [
            (1, 0, 0, 0),
            (2, 0, 1, 0),
            (10, 4, 2, 0),
            (11, 0, 3, 10),
            (12, 15, 4, 10),
            (13, 2, 5, 10),
            (20, 4, 6, 0),
            (30, 4, 7, 0),
            (31, 2, 8, 30),
        ] {
            d.channels.insert(id, Channel { id, kind, position, parent_id, guild_id: 9, ..Default::default() });
        }
        d
    }

    #[test]
    fn channels_move_within_and_between_categories() {
        let d = data();
        for (id, up, to) in [
            (2, true, Some((0, 0))),
            (1, true, None),
            (1, false, Some((0, 2))),
            // Out of the list above, to the top of the first category.
            (2, false, Some((10, 0))),
            (11, true, Some((0, 2))),
            (12, true, Some((10, 0))),
            (12, false, Some((20, 0))),
            // Voice stays below writing.
            (13, true, Some((0, 2))),
            (31, true, Some((20, 0))),
            (13, false, Some((20, 0))),
            (31, false, None),
            // Categories move past each other, not into each other.
            (20, true, Some((0, 2))),
            (10, true, None),
            (10, false, Some((0, 20))),
            (30, false, None),
        ] {
            assert_eq!(d.moved(id, up), to, "channel {id}, up {up}");
        }
    }
}
