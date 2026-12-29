//! Whether someone is here, as a mark on the corner of their picture. Each kind has
//! a shape of its own, so that nobody has to tell the colours apart.

use crate::app::{App, Data, Popup, Sheet};
use crate::canvas::{Canvas, Color, Rect};
use crate::model::{Id, Presence};
use serde_json::json;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Fluxer answers in a fraction of a second, but not at all about someone who isn't here.
const ANSWER: Duration = Duration::from_secs(3);
/// The most people of one server it tells about.
const MOST: usize = 1000;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Mark {
    /// Not here, or not known. This has no mark.
    #[default]
    Away,
    Online,
    Idle,
    Busy,
}

impl Mark {
    pub fn of(status: &str) -> Mark {
        match status {
            "" | "offline" | "invisible" => Mark::Away,
            "idle" => Mark::Idle,
            "dnd" => Mark::Busy,
            _ => Mark::Online,
        }
    }
}

/// What a profile says about whether someone is here.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Standing {
    Is(Mark),
    /// Only the own account knows this of itself.
    Hidden,
    /// Asked, and the answer isn't there yet. If none comes until then, they are away.
    Asked(Option<Instant>),
    /// Fluxer doesn't tell.
    Unknown,
}

impl Standing {
    pub fn words(self) -> &'static str {
        match self {
            Standing::Is(Mark::Online) => "Online",
            Standing::Is(Mark::Idle) => "Away",
            Standing::Is(Mark::Busy) => "Do not disturb",
            Standing::Is(Mark::Away) => "Offline",
            Standing::Hidden => "Invisible",
            Standing::Asked(_) => "Checking status\u{2026}",
            Standing::Unknown => "Status unknown",
        }
    }
}

/// Who was asked about for their profile. They stay asked for, as Fluxer doesn't repeat
/// what it has told before, so what is known of them must not get old.
#[derive(Default)]
pub struct Told {
    /// What it said of anyone, friend or not.
    pub marks: HashMap<Id, Mark>,
    asked: HashMap<Id, Vec<(Id, Instant)>>,
}

#[cfg(test)]
impl Told {
    pub fn wait_over(&mut self) {
        self.asked.values_mut().flatten().for_each(|a| a.1 -= ANSWER);
    }
}

impl From<&Presence> for Mark {
    fn from(p: &Presence) -> Mark {
        Mark::of(&p.status)
    }
}

impl Data {
    /// Fluxer only tells this about friends, and about the people of an open list.
    pub fn mark(&self, u: Id) -> Mark {
        if u == self.me.id {
            return Mark::of(&self.set.status);
        }
        self.here.get(&u).map_or(Mark::Away, Mark::from)
    }
}

impl App {
    /// The same, with what the list at the side says.
    pub fn mark_of(&self, u: Id) -> Mark {
        let known = self.d.mark(u);
        let listed = || self.people.as_ref().and_then(|p| p.mark(u)).unwrap_or_default();
        if known == Mark::Away {
            listed()
        } else {
            known
        }
    }

    pub fn sheet(&self) -> Option<&Sheet> {
        let is = |p: &&Popup| matches!(p, Popup::Profile(_));
        match self.popup.as_ref().filter(is).or(self.under.as_deref())? {
            Popup::Profile(s) => Some(s),
            _ => None,
        }
    }

    /// The server through which Fluxer tells about the person of a profile: the open one
    /// if they are in it, or else one in common.
    fn told_in(&self, s: &Sheet) -> Option<Id> {
        let open = self.d.guild(self.guild_of(self.chan)).filter(|g| match &s.data {
            Some(Ok(p)) => p.guild_member.is_some() || p.profile_limited && g.members.contains_key(&s.user),
            _ => true,
        });
        let common = || {
            let p = s.data.as_ref()?.as_ref().ok()?;
            p.mutual_guilds.iter().map(|g| g.id).find(|g| self.d.guild(*g).is_some())
        };
        open.map(|g| g.id).or_else(common)
    }

    /// Asks whether the person of the open profile is here, once.
    pub fn ask_standing(&mut self) {
        let Some(s) = self.sheet() else { return };
        let user = s.user;
        if user == self.d.me.id || self.d.is_friend(user) {
            return;
        }
        let Some(guild) = self.told_in(s) else { return };
        let asked = self.told.asked.entry(guild).or_default();
        if asked.iter().any(|a| a.0 == user) {
            return;
        }
        let gone = (asked.len() >= MOST).then(|| asked.remove(0).0);
        asked.push((user, Instant::now()));
        if let Some(u) = gone {
            self.told.marks.remove(&u);
        }
        self.send_standing(guild);
    }

    fn send_standing(&self, guild: Id) {
        let Some(asked) = self.told.asked.get(&guild) else { return };
        let ids: Vec<String> = asked.iter().map(|a| a.0.to_string()).collect();
        self.net.gateway(14, json!({"subscriptions": {guild.to_string(): {"members": ids}}}));
    }

    /// What was asked while the line was dead was never heard.
    pub fn ask_standing_again(&mut self) {
        let now = Instant::now();
        self.told.asked.values_mut().flatten().for_each(|a| a.1 = now);
        let guilds: Vec<Id> = self.told.asked.keys().copied().collect();
        guilds.into_iter().for_each(|g| self.send_standing(g));
        self.ask_standing();
    }

    /// What to say about the person of a profile. Being away and not being known differ.
    pub fn standing(&self, s: &Sheet) -> Standing {
        if s.user == self.d.me.id {
            return match self.d.set.status.as_str() {
                "" => Standing::Unknown,
                "invisible" | "offline" => Standing::Hidden,
                other => Standing::Is(Mark::of(other)),
            };
        }
        if self.offline.is_some() {
            return Standing::Unknown;
        }
        if self.d.is_friend(s.user) {
            return Standing::Is(self.d.mark(s.user));
        }
        let listed = || self.people.as_ref().and_then(|p| p.mark(s.user));
        if let Some(m) = self.told.marks.get(&s.user).copied().or_else(listed) {
            return Standing::Is(m);
        }
        let Some(guild) = self.told_in(s) else {
            // Servers in common come with the profile.
            return if s.data.is_none() { Standing::Asked(None) } else { Standing::Unknown };
        };
        let at = self.told.asked.get(&guild).and_then(|v| v.iter().find(|a| a.0 == s.user)).map(|a| a.1 + ANSWER);
        match (at, &s.data) {
            (Some(at), _) if at > Instant::now() => Standing::Asked(Some(at)),
            // Fluxer is just as silent about someone who isn't in the server.
            (_, None) => Standing::Asked(None),
            (Some(_), Some(Ok(_))) => Standing::Is(Mark::Away),
            _ => Standing::Unknown,
        }
    }

    /// The mark of a profile. There, being away has one as well: a ring.
    pub fn standing_view(&self, cv: &mut Canvas, r: Rect, s: Standing, under: Color) {
        match s {
            Standing::Is(Mark::Away) | Standing::Hidden => {
                let (at, gap, round) = self.mark_spot(r);
                cv.rrect(at.inset(-gap), round(at.w + 2 * gap), under);
                cv.rrect(at, round(at.w), self.theme.colors.muted);
                let line = (at.w / 5).max(2);
                cv.rrect(at.inset(line), round(at.w - 2 * line), under);
            }
            Standing::Is(m) => self.mark_view(cv, r, m, under),
            _ => {}
        }
    }

    /// Where a mark goes on a picture, the gap around it, and its corners by size.
    fn mark_spot(&self, r: Rect) -> (Rect, i32, impl Fn(i32) -> i32) {
        let s = (r.w * if r.w > self.px(60.0) { 20 } else { 32 } / 100).max(self.px(9.0));
        let gap = (s / 6).max(1);
        // Square pictures get square marks.
        let square = self.round() < 20;
        let round = move |s: i32| if square { 0 } else { s / 2 };
        (Rect::new(r.right() - s + gap, r.bottom() - s + gap, s, s), gap, round)
    }

    /// Draws it on the corner of the picture in `r`, which lies on `under`.
    pub fn mark_view(&self, cv: &mut Canvas, r: Rect, m: Mark, under: Color) {
        let c = &self.theme.colors;
        let col = match m {
            Mark::Away => return,
            Mark::Online => c.online,
            Mark::Idle => c.idle,
            Mark::Busy => c.danger,
        };
        let (at, gap, round) = self.mark_spot(r);
        let s = at.w;
        cv.rrect(at.inset(-gap), round(s + 2 * gap), under);
        cv.rrect(at, round(s), col);
        match m {
            Mark::Idle => {
                let (cut, off) = if round(s) == 0 { (s / 2, 0) } else { (s * 2 / 3, gap / 2) };
                cv.rrect(Rect::new(at.x - off, at.y - off, cut, cut), round(cut), under);
            }
            Mark::Busy => {
                let (w, h) = (s * 6 / 10, (s / 5).max(2));
                cv.fill(Rect::new(at.x + (s - w) / 2, at.y + (s - h) / 2, w, h), under);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_fluxer_calls_them() {
        let all = ["", "offline", "invisible", "online", "idle", "dnd", "streaming"].map(Mark::of);
        use Mark::*;
        assert_eq!(all, [Away, Away, Away, Online, Idle, Busy, Online]);
    }
}
