//! The box beside a server in the list, with how many people it has and who is in voice.

use super::*;

/// Pictures of people on a line, before the rest is only counted.
const FACES: usize = 3;
const REST: Duration = Duration::from_millis(250);
/// How long a number of people is good for.
const FRESH: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Spot {
    Server(Id),
    Folder(i64),
}

/// What the pointer rests on in the list of servers.
pub struct Peek {
    spot: Spot,
    /// When to show it. None once shown.
    pub at: Option<Instant>,
}

impl App {
    /// Follows the pointer: starts, keeps or drops the box.
    pub fn peek_follow(&mut self) {
        let over = match self.hit(self.mouse.0, self.mouse.1).map(|h| &h.act) {
            _ if self.popup.is_some() || !self.area_rail.contains(self.mouse.0, self.mouse.1) => None,
            Some(Act::View(Place::Guild(g))) => Some(Spot::Server(*g)),
            Some(Act::Folders(crate::folders::Do::Toggle(k))) => Some(Spot::Folder(*k)),
            _ => None,
        };
        if over == self.peek.as_ref().map(|p| p.spot) {
            return;
        }
        let shown = self.peek.take().is_some_and(|p| p.at.is_none());
        if shown {
            self.all();
        }
        let wait = if shown { Duration::ZERO } else { REST };
        self.peek = over.map(|spot| Peek { spot, at: Some(Instant::now() + wait) });
    }

    pub fn peek_show(&mut self, now: Instant) {
        let Some(p) = self.peek.as_mut().filter(|p| p.at.is_some_and(|t| t <= now)) else { return };
        p.at = None;
        if let Spot::Server(g) = p.spot {
            // The gateway only counts when asked.
            if self.offline.is_none() && self.peeked.get(&g).is_none_or(|t| now - *t >= FRESH) {
                self.peeked.insert(g, now);
                self.net.gateway(15, serde_json::json!({"guild_ids": [g.to_string()]}));
            }
        }
        self.all();
    }

    /// The box as words, for the tests.
    pub fn peek_words(&self) -> String {
        let Some(p) = self.peek.as_ref().filter(|p| p.at.is_none()) else { return "nothing".into() };
        let (name, _, counts, rows) = self.peek_facts(p.spot);
        let mut s = name;
        if let Some((on, all)) = counts {
            s += &format!(" / {on} online, {all} members");
        }
        for (sign, who) in rows {
            let names: Vec<String> = who.iter().map(|u| self.d.user_name(*u, 0)).collect();
            s += &format!(" / {sign:?}: {}", names.join(", "));
        }
        s
    }

    /// The name, whether it is muted, who is online and in all, and who does what there.
    #[allow(clippy::type_complexity)]
    fn peek_facts(&self, spot: Spot) -> (String, bool, Option<(u32, u32)>, Vec<(Sign, Vec<Id>)>) {
        let g = match spot {
            Spot::Server(g) => g,
            Spot::Folder(k) => {
                let name = self.arranged().into_iter().find_map(|i| match i {
                    crate::folders::Item::Folder { key, name, .. } if key == k => Some(name),
                    _ => None,
                });
                return (name.unwrap_or_default(), false, None, vec![]);
            }
        };
        let Some(guild) = self.d.guild(g) else { return Default::default() };
        let muted = self.d.gset.get(&g).is_some_and(|s| s.muted && !s.mute_config.over());
        let mut there: Vec<_> =
            self.d.voices.values().filter(|v| v.guild_id == g && self.d.sees(v.channel_id)).collect();
        there.sort_by_key(|v| (v.channel_id, v.user_id));
        there.dedup_by_key(|v| v.user_id);
        let stage = |c: Id| self.d.channels.get(&c).is_some_and(|c| c.kind == 13);
        let of = |f: &dyn Fn(&crate::model::VoiceState) -> bool| -> Vec<Id> {
            there.iter().filter(|v| f(v)).map(|v| v.user_id).collect()
        };
        let rows = vec![
            (Sign::Speak, of(&|v| stage(v.channel_id))),
            (Sign::Sound, of(&|v| !stage(v.channel_id))),
            (Sign::ShareScreen, of(&|v| v.self_stream)),
        ];
        (guild.name.clone(), muted, guild.count, rows.into_iter().filter(|r| !r.1.is_empty()).collect())
    }

    pub fn peek_view(&mut self, cv: &mut Canvas) {
        let Some(spot) = self.peek.as_ref().filter(|p| p.at.is_none()).map(|p| p.spot) else { return };
        // The server may have moved away from under the pointer.
        let r = match self.hit(self.mouse.0, self.mouse.1) {
            Some(Hit { r, act: Act::View(Place::Guild(g)), .. }) if Spot::Server(*g) == spot => *r,
            Some(Hit { r, act: Act::Folders(crate::folders::Do::Toggle(k)), .. }) if Spot::Folder(*k) == spot => *r,
            _ => return,
        };
        let (name, muted, counts, rows) = self.peek_facts(spot);
        if name.is_empty() {
            return;
        }
        let guild = if let Spot::Server(g) = spot { g } else { 0 };
        let t = self.theme.clone();
        let c = &t.colors;
        let (p, line, face, gap) = (self.px(12.), self.px(20.), self.px(26.), self.px(6.));
        let dot = self.px(8.);
        let n = |n: u32, s: &str| format!("{} {s}", grouped(n));
        let counts = counts.map(|(on, all)| [n(on, "online"), n(all, if all == 1 { "member" } else { "members" })]);
        let mut w = self.tw(&name, Face::Name).min(self.px(240.));
        let mut h = line;
        if muted {
            w = w.max(self.tw("Muted", Face::Small));
            h += line;
        }
        if let Some([a, b]) = &counts {
            w = w.max(self.tw(a, Face::Small) + self.tw(b, Face::Small) + 2 * (dot + gap) + p);
            h += line;
        }
        for (_, who) in &rows {
            let more = if who.len() > FACES { self.px(34.) } else { 0 };
            w = w.max(face + who.len().min(FACES) as i32 * (face + gap) + more);
            h += face + gap;
        }
        let edge = self.px(4.);
        let b = Rect::new(self.area_rail.right() + edge, r.y + (r.h - h) / 2 - p, w + 2 * p, h + 2 * p);
        let b = Rect { y: b.y.min(self.size.1 - b.h - edge).max(edge), ..b };
        cv.boxed(b, self.px(t.shape.radius as f32), self.px(1.), c.border, c.raised);
        let (x, mut y) = (b.x + p, b.y + p);
        self.txt(cv, &name, x, y + line / 2, w, Face::Name, c.bright);
        y += line;
        if muted {
            self.txt(cv, "Muted", x, y + line / 2, w, Face::Small, c.muted);
            y += line;
        }
        if let Some(counts) = &counts {
            let mut x = x;
            for (s, col) in counts.iter().zip([c.online, c.faint]) {
                cv.rrect(Rect::new(x, y + (line - dot) / 2, dot, dot), dot / 2, col);
                x += dot + gap;
                x += self.txt(cv, s, x, y + line / 2, b.right() - x, Face::Small, c.muted) + p;
            }
            y += line;
        }
        for (sign, who) in rows {
            y += gap;
            let mark = Rect::new(x, y, face, face);
            if self.cfg.icons {
                self.drawing(cv, sign, mark, self.px(18.), c.muted);
            } else {
                self.centre(cv, if sign == Sign::ShareScreen { ">" } else { "~" }, mark, Face::Ui, c.muted);
            }
            let mut x = x + face + gap;
            for u in who.iter().take(FACES) {
                let u = self.d.users.get(u).cloned().unwrap_or(User { id: *u, ..Default::default() });
                self.avatar(cv, Rect::new(x, y, face, face), &u, guild);
                x += face + gap;
            }
            if who.len() > FACES {
                let s = format!("+{}", who.len() - FACES);
                self.txt(cv, &s, x, y + face / 2, b.right() - x, Face::Small, c.muted);
            }
            y += face;
        }
    }
}

/// "12,345".
fn grouped(n: u32) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_easy_to_read() {
        assert_eq!([7, 804, 1000, 1234567].map(grouped), ["7", "804", "1,000", "1,234,567"]);
    }
}
