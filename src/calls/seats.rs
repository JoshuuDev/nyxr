//! Someone can be in a voice channel with several devices. They get one row together,
//! which opens into a row for each device.

use super::{Act, App, Canvas, Data, Face, Hit, Id, Rect, Sign, VoiceState};
use crate::icons::Caption;
use crate::model::{Channel, User};

/// What a row of the channel list stands for.
#[derive(Clone, PartialEq, Debug)]
pub enum Row {
    Channel,
    /// Those who listen to a stage.
    Audience,
    /// Someone, with the connections they are there with.
    Person(Vec<String>),
    /// One of several connections of the person above.
    Device(String),
    /// Below a category that is folded: who is in its voice channels, and in which.
    Faces(Vec<(Id, Id)>),
}

/// How many faces a folded category shows.
const FACES: usize = 5;

/// What is true of someone who is there with several devices. They only count as muted or
/// deafened by themselves when every device is. Everything else counts when one of them does it.
/// A shared screen decides whose connection stands for all, so that it can be watched.
pub fn together<'a>(all: impl IntoIterator<Item = &'a VoiceState>) -> Option<VoiceState> {
    let mut all = all.into_iter();
    let mut v = all.next()?.clone();
    for o in all {
        if o.self_stream && !v.self_stream {
            v.connection_id.clone_from(&o.connection_id);
        }
        v.self_stream |= o.self_stream;
        v.self_video |= o.self_video;
        v.mute |= o.mute;
        v.deaf |= o.deaf;
        v.self_mute &= o.self_mute;
        v.self_deaf &= o.self_deaf;
    }
    Some(v)
}

impl Data {
    /// The people below a voice channel, each with their connections. The one that this
    /// client uses, `own`, stays apart from our other devices.
    fn seats(&self, chan: Id, own: &str) -> Vec<(Id, Vec<String>)> {
        let stage = self.channels.get(&chan).is_some_and(|c| c.kind == 13);
        let there = if stage { self.on_stage(chan) } else { self.in_voice(chan) };
        let mut seats: Vec<(Id, Vec<String>)> = Vec::new();
        for v in there {
            let apart = |conn: &String| !own.is_empty() && conn == own;
            let same = |s: &&mut (Id, Vec<String>)| s.0 == v.user_id && !s.1.iter().any(apart);
            match seats.iter_mut().find(same).filter(|_| !apart(&v.connection_id)) {
                Some(s) => s.1.push(v.connection_id.clone()),
                None => seats.push((v.user_id, vec![v.connection_id.clone()])),
            }
        }
        seats
    }
}

impl App {
    fn own_conn(&self) -> &str {
        self.voice.call.as_ref().map_or("", |c| &c.conn)
    }

    /// The rows below a voice channel.
    pub fn seat_rows(&self, chan: Id) -> Vec<Row> {
        let mut rows = Vec::new();
        for (user, conns) in self.d.seats(chan, self.own_conn()) {
            let open = conns.len() > 1 && self.voice.opened.contains(&(chan, user));
            let devices: Vec<Row> = conns.iter().filter(|_| open).cloned().map(Row::Device).collect();
            rows.push(Row::Person(conns));
            rows.extend(devices);
        }
        if self.d.stages.get(&chan).is_some_and(|s| s.listeners > 0) {
            rows.push(Row::Audience);
        }
        rows
    }

    /// Who is in the voice channels of a folded category. Channels that are still listed
    /// have their own rows.
    pub fn faces_in(&self, category: Id, listed: &[Id]) -> Option<Row> {
        if !self.cfg.collapsed.contains(&category) {
            return None;
        }
        let hidden = |c: &&Channel| {
            c.parent_id == category && c.is_voice() && !listed.contains(&c.id) && self.d.can_in(c.id, 10)
        };
        let mut chans: Vec<&Channel> = self.d.channels.values().filter(hidden).collect();
        chans.sort_unstable_by_key(|c| (c.position, c.id));
        let mut who: Vec<(Id, Id)> = Vec::new();
        for c in chans {
            for (user, _) in self.d.seats(c.id, "") {
                if !who.iter().any(|w| w.0 == user) {
                    who.push((user, c.id));
                }
            }
        }
        (!who.is_empty()).then_some(Row::Faces(who))
    }

    /// Their pictures, one half behind the other. The row itself unfolds the category.
    pub fn faces_row(&mut self, cv: &mut Canvas, r: Rect, list: Rect, category: Id, who: &[(Id, Id)]) {
        let t = self.theme.clone();
        let c = &t.colors;
        let m = self.metrics();
        let hot = self.hot(&r);
        let bg = if hot { crate::tint::over(c.sidebar, c.hover) } else { c.sidebar };
        if hot {
            cv.rrect(r, self.px(t.shape.radius as f32), c.hover);
        }
        self.hits.push(Hit { r: r.intersect(&list), act: Act::Collapse(category), alt: Some(Act::ChanMenu(category)) });
        let (x, w) = (r.x + self.px(8.0), self.px(m.icon));
        if let Some(ch) = self.d.channels.get(&who[0].1).cloned() {
            self.chan_mark(cv, &ch, Rect::new(x, r.y, w, r.h), if hot { c.text } else { c.faint });
        }
        let s = self.px(24.0).min(r.h - self.px(2.0));
        let (ring, step) = (self.px(2.0), s * 3 / 4);
        let mut at = Rect::new(r.x + self.px(8.0) + self.px(m.step), r.y + (r.h - s) / 2, s, s);
        let more = who.len().saturating_sub(FACES);
        let count = format!("+{more}");
        let end = r.right() - self.px(8.0) - if more > 0 { self.tw(&count, Face::Small) + self.px(8.0) } else { 0 };
        for &(user, chan) in who.iter().take(FACES).filter(|_| s > 0) {
            if at.right() > end {
                break;
            }
            let guild = self.d.channels.get(&chan).map_or(0, |c| c.guild_id);
            let u = self.d.users.get(&user).cloned().unwrap_or(User { id: user, ..Default::default() });
            let edge = at.inset(-ring);
            cv.rrect(edge, edge.w * self.round() / 100, bg);
            self.avatar_in(cv, &at, at, &u, guild);
            self.signs.push((at.intersect(&list), Caption::Seat(user, chan)));
            let (act, alt) = (Act::Profile(user), Some(Act::PersonMenu(user, guild)));
            self.hits.push(Hit { r: at.intersect(&list), act, alt });
            at.x += step;
        }
        if more > 0 {
            let x = at.x + s - step + self.px(8.0);
            self.txt(cv, &count, x, r.y + r.h / 2, r.right() - x, Face::Small, c.muted);
        }
    }

    /// Shows or hides the devices of someone.
    pub fn open_devices(&mut self, chan: Id, user: Id) {
        if !self.voice.opened.remove(&(chan, user)) {
            self.voice.opened.insert((chan, user));
        }
    }

    /// Whether this row belongs to who is heard. Only we know which of our devices we talk with.
    fn row_talks(&self, v: &VoiceState, conns: &[String]) -> bool {
        self.voice.call.as_ref().is_some_and(|c| c.chan == v.channel_id)
            && self.voice.talking.contains(&v.user_id)
            && (v.user_id != self.d.me.id || conns.iter().any(|c| c == self.own_conn()))
    }

    /// One person below their voice channel.
    pub fn voice_row(&mut self, cv: &mut Canvas, r: Rect, list: Rect, conns: &[String]) {
        let Some(v) = together(conns.iter().filter_map(|c| self.d.voices.get(c))) else { return };
        let t = self.theme.clone();
        let c = &t.colors;
        let user = self.d.users.get(&v.user_id).cloned().unwrap_or(User { id: v.user_id, ..Default::default() });
        let talks = self.row_talks(&v, conns);
        let hot = self.hot(&r);
        if hot {
            cv.rrect(r, self.px(t.shape.radius as f32), c.hover);
        }
        let cy = r.y + r.h / 2;
        let s = self.px(20.0);
        let av = Rect::new(r.x + self.px(self.metrics().indent), cy - s / 2, s, s);
        if talks {
            let ring = av.inset(-self.px(2.0));
            cv.rrect(ring, (ring.w * self.round() / 100).max(self.px(2.0)), c.accent);
        }
        self.avatar_in(cv, &r, av, &user, v.guild_id);
        let (right, watch, camera) = self.voice_marks(cv, r, &v, true);
        let name = self.d.user_name(v.user_id, v.guild_id);
        let flux = self.fluxer();
        let x = av.right() + self.px(if flux { 6.0 } else { 8.0 });
        let col = if flux {
            if talks || hot {
                c.bright
            } else {
                c.muted
            }
        } else {
            let own = self.d.guild(v.guild_id).and_then(|g| g.color_of(v.user_id)).map(|r| t.readable(r));
            own.unwrap_or(if talks { c.bright } else { c.muted })
        };
        let count = if conns.len() > 1 { format!("({})", conns.len()) } else { String::new() };
        let gap = self.px(6.0);
        let cw = if count.is_empty() { 0 } else { self.tw(&count, Face::Small) + gap };
        let used = self.txt(cv, &name, x, cy, (right - x - cw).max(0), if flux { Face::Small } else { Face::Ui }, col);
        let (act, alt) = (Act::Profile(v.user_id), Some(Act::PersonMenu(v.user_id, v.guild_id)));
        self.hits.push(Hit { r: r.intersect(&list), act, alt: alt.clone() });
        if cw > 0 {
            // Easier to hit than the number alone.
            let at = Rect::new(x + used, r.y, cw + gap, r.h);
            let col = if self.hot(&at) { c.bright } else { c.accent };
            self.txt(cv, &count, at.x + gap, cy, cw, Face::Small, col);
            self.hits.push(Hit { r: at.intersect(&list), act: Act::Devices(v.channel_id, v.user_id), alt });
        }
        if let Some(at) = camera {
            self.on(at.intersect(&list), Act::Cameras);
        }
        if let Some(at) = watch {
            self.on(at.intersect(&list), Act::Watch(v.connection_id));
        }
    }

    /// One device, below the person it belongs to.
    pub fn device_row(&mut self, cv: &mut Canvas, r: Rect, list: Rect, conn: &str) {
        let Some(v) = self.d.voices.get(conn).cloned() else { return };
        let t = self.theme.clone();
        let c = &t.colors;
        if self.hot(&r) {
            cv.rrect(r, self.px(t.shape.radius as f32), c.hover);
        }
        // It starts where the name above does.
        let s = if v.is_mobile { Sign::Mobile } else { Sign::Computer };
        let (flux, indent) = (self.fluxer(), self.metrics().indent);
        let icon = Rect::new(r.x + self.px(indent + if flux { 24.0 } else { 26.0 }), r.y, self.mark_w(s), r.h);
        self.sign(cv, s, icon, Face::Small, c.faint);
        let (right, watch, camera) = self.voice_marks(cv, r, &v, false);
        let x = icon.right() + self.px(8.0);
        self.txt(cv, conn, x, r.y + r.h / 2, (right - x).max(0), if flux { Face::Small } else { Face::Ui }, c.muted);
        let (act, alt) = (Act::Profile(v.user_id), Some(Act::PersonMenu(v.user_id, v.guild_id)));
        self.hits.push(Hit { r: r.intersect(&list), act, alt });
        if let Some(at) = camera {
            self.on(at.intersect(&list), Act::Cameras);
        }
        if let Some(at) = watch {
            self.on(at.intersect(&list), Act::Watch(v.connection_id));
        }
    }

    /// A button has room at its sides, which isn't needed in a row.
    fn mark_w(&mut self, s: Sign) -> i32 {
        self.sign_w(s) - self.px(if self.cfg.icons { 14.0 } else { 16.0 })
    }

    /// What someone does, at the end of their row. Says where that begins, and where a click
    /// watches their screen or the cameras. `person` also shows what goes for all of their devices.
    fn voice_marks(
        &mut self,
        cv: &mut Canvas,
        r: Rect,
        v: &VoiceState,
        person: bool,
    ) -> (i32, Option<Rect>, Option<Rect>) {
        let t = self.theme.clone();
        let c = &t.colors;
        let ours = self.voice.call.as_ref().is_some_and(|c| c.chan == v.channel_id);
        let mut right = r.right() - self.px(8.0);
        let stage = self.d.channels.get(&v.channel_id).is_some_and(|c| c.kind == 13);
        let part = crate::stage::word(v.part());
        let listens = stage && !part.is_empty();
        for (s, on) in [(Sign::Deaf, v.deaf || v.self_deaf), (Sign::Muted, v.mute || v.self_mute)] {
            if on && !listens {
                let w = self.mark_w(s);
                self.sign(cv, s, Rect::new(right - w, r.y, w, r.h), Face::Small, c.faint);
                right -= w + self.px(6.0);
            }
        }
        if person && ours && v.user_id != self.d.me.id && self.volume(v.user_id) == 0 {
            let w = self.sign_w(Sign::MutedHere) - self.px(12.);
            self.sign(cv, Sign::MutedHere, Rect::new(right - w, r.y, w, r.h), Face::Small, c.accent);
            right -= w + self.px(8.);
        }
        let mut camera = None;
        if v.self_video {
            let w = self.sign_w(Sign::VideoOn) - self.px(12.);
            let at = Rect::new(right - w, r.y, w, r.h);
            let hot = ours && self.hot(&at);
            self.sign(cv, Sign::VideoOn, at, Face::Small, if hot { c.bright } else { c.accent });
            camera = ours.then_some(at);
            right -= w + self.px(8.);
        }
        let mut watch = None;
        for (s, _) in [(part, listens), ("live", v.self_stream)].into_iter().filter(|w| w.1).rev() {
            let w = self.tw(s, Face::Small);
            let live = s == "live";
            let at = Rect::new(right - w - self.px(6.0), r.y, w + self.px(10.0), r.h);
            let col = match (live, live && self.hot(&at)) {
                (_, true) => c.bright,
                (true, _) => c.accent,
                _ => c.faint,
            };
            self.txt(cv, s, right - w, r.y + r.h / 2, w, Face::Small, col);
            watch = watch.or((live && v.user_id != self.d.me.id).then_some(at));
            right -= w + self.px(8.0);
        }
        (right, watch, camera)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Channel;

    fn at(conn: &str, user: Id) -> VoiceState {
        VoiceState { connection_id: conn.into(), user_id: user, channel_id: 1, ..Default::default() }
    }

    fn person(conns: &[&str]) -> Row {
        Row::Person(conns.iter().map(|c| c.to_string()).collect())
    }

    #[test]
    fn several_devices_share_a_row_that_opens() {
        let (mut a, _) = super::super::tests::sharing();
        a.d.me.id = 5;
        for v in [at("desk", 6), at("phone", 6), at("other", 7)] {
            a.voice_state(v);
        }
        let rows = a.seat_rows(1);
        assert_eq!(rows.len(), 3);
        assert!(rows.contains(&person(&["desk", "phone"])) && rows.contains(&person(&["other"])));
        a.act(Act::Devices(1, 6));
        let rows = a.seat_rows(1);
        let first = rows.iter().position(|r| *r == person(&["desk", "phone"])).unwrap();
        assert_eq!(rows[first + 1..first + 3], [Row::Device("desk".into()), Row::Device("phone".into())]);
        assert_eq!(rows.len(), 5);
        // With one device left there is nothing to open.
        a.voice_state(VoiceState { channel_id: 0, ..at("phone", 6) });
        assert_eq!(a.seat_rows(1).len(), 3);
        a.voice_state(at("phone", 6));
        a.act(Act::Devices(1, 6));
        assert_eq!(a.seat_rows(1).len(), 3);
    }

    #[test]
    fn the_device_in_use_stays_apart_from_our_others() {
        let (mut a, _) = super::super::tests::sharing();
        a.d.me.id = 5;
        // One sorts before the one in use, "here", and the others after it.
        for conn in ["a", "tv", "x"] {
            a.voice_state(at(conn, 5));
        }
        let rows = a.seat_rows(1);
        assert_eq!(rows.len(), 2);
        assert!(rows.contains(&person(&["here"])) && rows.contains(&person(&["a", "tv", "x"])));
        a.voice.talking = vec![5];
        let v = a.d.voices["here"].clone();
        assert!(a.row_talks(&v, &["here".into()]));
        assert!(!a.row_talks(&v, &["a".into(), "tv".into()]));
    }

    #[test]
    fn stage_speakers_come_first_with_their_best_part() {
        let (mut a, _) = super::super::tests::sharing();
        a.d.channels.insert(1, Channel { id: 1, kind: 13, ..Default::default() });
        a.voice_state(VoiceState {
            suppress: true,
            request_to_speak_timestamp: "2026-01-01T00:00:00Z".into(),
            ..at("asks", 6)
        });
        a.voice_state(at("speaks", 6));
        assert!(a.seat_rows(1).contains(&person(&["speaks", "asks"])));
    }

    #[test]
    fn marks_of_several_devices_add_up() {
        let quiet = VoiceState { self_mute: true, self_deaf: true, ..at("a", 6) };
        let open = at("b", 6);
        let v = together([&quiet, &open]).unwrap();
        assert!(!v.self_mute && !v.self_deaf);
        let muted = VoiceState { self_mute: true, ..at("b", 6) };
        let v = together([&quiet, &muted]).unwrap();
        assert!(v.self_mute && !v.self_deaf);
        let held = VoiceState { mute: true, deaf: true, ..at("b", 6) };
        let live = VoiceState { self_stream: true, self_video: true, ..at("c", 6) };
        let v = together([&open, &held, &live]).unwrap();
        assert!(v.mute && v.deaf && v.self_stream && v.self_video);
        assert_eq!(v.connection_id, "c");
        assert!(together([]).is_none());
    }
}
