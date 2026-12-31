//! The overview of a call: a box for each person and one beside it for what they share.
//! Which of them are shown and in what order can be chosen. Streams nobody asked for are
//! only offered, see shots.rs, and need no decoder.

use super::*;
use crate::admin::gap;
use crate::app::Popup;
use crate::model::VoiceState;
use crate::stage::Part;
use std::cmp::Reverse;

/// How many streams can be watched at once.
pub const STREAMS: usize = 10;
/// Someone who paused for longer than this moves up again with their next word. In between
/// they keep their place, so that two people who talk to each other don't swap all the time.
const PAUSE: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Show {
    Everyone,
    /// Those with a camera, and streams.
    Video,
    Streams,
}

/// What the overview shows, as chosen by the user.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Overview {
    pub show: Show,
    /// Who talked last comes first. Otherwise it goes by name.
    pub talkers: bool,
    /// Whether streams show a picture before they are watched.
    pub shots: bool,
    /// Whether others get one of our own screen.
    pub mine: bool,
    /// Whether voices are drawn behind the pictures of people.
    pub graph: bool,
}

/// One change to that.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Choice {
    Show(Show),
    Talkers,
    Shots,
    Mine,
    Graph,
}

const SHOWS: [(Show, &str, &str); 3] = [
    (Show::Everyone, "everyone", "Show everyone"),
    (Show::Video, "video", "Only cameras and streams"),
    (Show::Streams, "streams", "Only streams"),
];

impl Default for Overview {
    fn default() -> Overview {
        Overview::load(&toml::Table::new())
    }
}

impl Overview {
    pub fn load(t: &toml::Table) -> Overview {
        let on = |k: &str, or| t.get(k).and_then(|v| v.as_bool()).unwrap_or(or);
        let show = t.get("overview_show").and_then(|v| v.as_str()).unwrap_or_default();
        Overview {
            show: SHOWS.iter().find(|s| s.1 == show).map_or(Show::Everyone, |s| s.0),
            talkers: on("overview_talkers_first", false),
            shots: on("stream_previews", true),
            mine: on("own_stream_preview", false),
            graph: on("voice_graph", true),
        }
    }

    pub fn save(&self, t: &mut toml::Table) {
        let show = SHOWS.iter().find(|s| s.0 == self.show).map_or("", |s| s.1);
        t.insert("overview_show".into(), show.into());
        t.insert("overview_talkers_first".into(), self.talkers.into());
        t.insert("stream_previews".into(), self.shots.into());
        t.insert("own_stream_preview".into(), self.mine.into());
        t.insert("voice_graph".into(), self.graph.into());
    }

    pub fn has(&self, c: Choice) -> bool {
        match c {
            Choice::Show(s) => self.show == s,
            Choice::Talkers => self.talkers,
            Choice::Shots => self.shots,
            Choice::Mine => self.mine,
            Choice::Graph => self.graph,
        }
    }
}

/// How many columns make `n` boxes of 16 by 9 largest in a room, and how large they are.
fn pack(n: i32, w: i32, h: i32, gap: i32) -> (i32, i32, i32) {
    let size = |cols: i32| {
        let rows = (n + cols - 1) / cols;
        let (w, h) = ((w - gap * (cols - 1)) / cols, (h - gap * (rows - 1)) / rows);
        (cols, w.min(h * 16 / 9).max(1), h.min(w * 9 / 16).max(1))
    };
    (1..=n.max(1)).map(size).max_by_key(|s| (s.1, Reverse(s.0))).unwrap()
}

impl App {
    /// What can be chosen about the overview, to tick.
    pub fn overview_items(&self) -> Vec<(String, Act)> {
        let mut v: Vec<_> = SHOWS.iter().map(|s| (s.2.to_string(), Act::Overview(Choice::Show(s.0)))).collect();
        v.push(gap());
        for (s, c) in [
            ("Recent talkers first", Choice::Talkers),
            ("Previews of streams", Choice::Shots),
            ("Sound graph behind pictures", Choice::Graph),
        ] {
            v.push((s.into(), Act::Overview(c)));
        }
        v
    }

    pub fn overview_menu(&mut self) {
        let items = self.overview_items();
        self.popup = Some(Popup::Menu { x: self.mouse.0, y: self.mouse.1, items });
        self.all();
    }

    pub fn overview_set(&mut self, c: Choice) {
        let o = &mut self.cfg.overview;
        match c {
            Choice::Show(s) => o.show = s,
            Choice::Talkers => o.talkers = !o.talkers,
            Choice::Shots => o.shots = !o.shots,
            Choice::Mine => o.mine = !o.mine,
            Choice::Graph => o.graph = !o.graph,
        }
        self.cfg.save();
        self.arrange();
        self.pop_redraw();
        self.all();
    }

    /// Whether a row of a menu has a box to tick, and whether that is ticked.
    pub fn ticked(&self, a: &Act, w: Option<&Watch>) -> Option<bool> {
        match a {
            Act::PickStream(conn) => Some(w.is_some_and(|w| w.place(conn).is_some())),
            Act::Overview(c) => Some(self.cfg.overview.has(*c)),
            _ => None,
        }
    }

    /// Notes who begins to talk, before `talking` says so.
    pub fn heard(&mut self, who: &[Id]) {
        let now = Instant::now();
        for u in &self.voice.talking {
            if let Some(s) = self.voice.spoke.get_mut(u) {
                s.1 = now;
            }
        }
        for u in who.iter().filter(|u| !self.voice.talking.contains(u)) {
            let s = self.voice.spoke.entry(*u).or_insert((now, now));
            if now.duration_since(s.1) > PAUSE {
                s.0 = now;
            }
            s.1 = now;
        }
    }

    /// Everyone in our call and what they share, as chosen. Boxes that were there stay the
    /// same ones, so that nothing starts anew.
    pub(super) fn overview_tiles(&self) -> Vec<Arc<Screen>> {
        let Some(c) = &self.voice.call else { return vec![] };
        let old = self.watch.as_ref().map_or(&[][..], |w| w.tiles.as_slice());
        let kept = |new: Arc<Screen>| {
            let same = |t: &&Arc<Screen>| {
                (t.camera, t.portrait, t.offer, t.user) == (new.camera, new.portrait, new.offer, new.user)
                    && t.conn == new.conn
            };
            old.iter().find(same).cloned().unwrap_or(new)
        };
        let (me, show) = (self.d.me.id, self.cfg.overview.show);
        let stage = self.my_part().is_some();
        let mut people: Vec<(Id, Vec<&VoiceState>)> = Vec::new();
        if self.my_part().is_none_or(|p| p == Part::Speaks) {
            people.push((me, vec![]));
        }
        for v in self.d.in_voice(c.chan).into_iter().filter(|v| !stage || v.part() == Part::Speaks) {
            match people.iter_mut().find(|p| p.0 == v.user_id) {
                Some(p) => p.1.push(v),
                None => people.push((v.user_id, vec![v])),
            }
        }
        if self.cfg.overview.talkers {
            people.sort_by_key(|p| Reverse(self.voice.spoke.get(&p.0).map(|s| s.0)));
        }
        let mut tiles = Vec::new();
        for (user, devices) in people {
            let mine = user == me;
            let theirs = || devices.iter().filter(|v| v.connection_id != c.conn);
            let camera = c.preview.clone().filter(|_| mine);
            let camera = camera
                .or_else(|| theirs().find(|v| v.self_video).map(|v| kept(Screen::camera(&v.connection_id, user))));
            match camera {
                Some(t) if show != Show::Streams => tiles.push(t),
                None if show == Show::Everyone => {
                    let conn = if mine { &c.conn } else { devices.first().map_or(&c.conn, |v| &v.connection_id) };
                    tiles.push(kept(Screen::portrait(conn, user)));
                }
                _ => {}
            }
            if mine {
                if c.sharing() {
                    tiles.push(kept(Screen::offer(&c.conn, me)));
                }
                continue;
            }
            for v in theirs().filter(|v| v.self_stream) {
                let watched = old.iter().find(|t| !t.camera && t.conn == v.connection_id);
                tiles.push(watched.cloned().unwrap_or_else(|| kept(Screen::offer(&v.connection_id, user))));
            }
        }
        if tiles.is_empty() {
            // Says that there is nothing.
            tiles.push(kept(Screen::portrait("", 0)));
        }
        tiles
    }

    /// Puts the boxes in order again, without starting anything anew.
    pub(super) fn arrange(&mut self) {
        if self.watch.as_ref().is_none_or(|w| !w.everyone) {
            return;
        }
        let tiles = self.overview_tiles();
        let before = self.watch_keys();
        let Some(w) = &mut self.watch else { return };
        if tiles.len() == w.tiles.len() && tiles.iter().zip(&w.tiles).all(|(a, b)| Arc::ptr_eq(a, b)) {
            return;
        }
        w.tiles = tiles;
        if w.grid || !w.tiles.iter().any(|t| Arc::ptr_eq(t, &w.screen)) {
            w.grid = true;
            w.page = w.page.min((w.tiles.len() - 1) / w.per);
            w.screen = w.tiles[w.page * w.per].clone();
        }
        if self.watch_keys() != before {
            self.tell_voice();
        }
        self.pop_redraw();
        self.all();
    }

    /// Makes room for as many boxes as stay large enough to see something.
    pub(super) fn watch_fit_tiles(&self, w: &mut Watch, room: (i32, i32)) {
        let (least, gap) = (self.px(200.), self.px(GAP));
        let across = (room.0 + gap) / (least + gap);
        let down = (room.1 + gap) / (least * 9 / 16 + gap);
        let most = if w.streams { STREAMS } else { voice::PICTURES };
        let per = ((across.max(1) * down.max(1)) as usize).clamp(4, most);
        if per == w.per {
            return;
        }
        let before = (w.page, w.shown().len());
        w.page = w.page * w.per / per;
        w.per = per;
        w.page = w.page.min((w.tiles.len() - 1) / per);
        if w.grid {
            w.screen = w.tiles[w.page * per].clone();
            w.turned |= before != (w.page, w.shown().len());
        }
    }

    pub(super) fn draw_tiles(&mut self, cv: &mut Canvas, w: &mut Watch, room: Rect) {
        let gap = self.px(GAP);
        let count = w.shown().len() as i32;
        let inner = if w.everyone && room.w > 8 * gap && room.h > 8 * gap { room.inset(gap) } else { room };
        let (cols, width, height) = match count {
            1 if !w.everyone => (1, inner.w, inner.h),
            _ => pack(count, inner.w, inner.h, gap),
        };
        let rows = (count + cols - 1) / cols;
        let top = inner.y + (inner.h - rows * height - (rows - 1) * gap) / 2;
        self.graph_start(w);
        if w.everyone {
            self.tones_ready(w.pop.is_some());
        }
        w.cells.clear();
        for (i, s) in w.shown().to_vec().iter().enumerate() {
            let i = i as i32;
            let here = if i / cols == rows - 1 { count - (rows - 1) * cols } else { cols };
            let left = inner.x + (inner.w - here * width - (here - 1) * gap) / 2;
            let r = Rect::new(left + i % cols * (width + gap), top + i / cols * (height + gap), width, height);
            w.cells.push(r);
            self.tile(cv, w, s, w.page * w.per + i as usize, r);
        }
        self.tile_fade(cv, w);
    }

    fn tile(&mut self, cv: &mut Canvas, w: &Watch, s: &Arc<Screen>, i: usize, r: Rect) {
        let guild = self.voice.call.as_ref().map_or(0, |c| c.guild);
        // Several streams each have their own sound.
        let sound = (!s.camera && w.heard().is_none()).then_some(s.user | SCREEN);
        let act = if s.offer && s.user != self.d.me.id { Act::WatchToo(s.conn.clone()) } else { Act::Tile(i) };
        let alt = match sound {
            _ if s.user == 0 => Act::OverviewMenu,
            _ if s.camera => Act::PersonMenu(s.user, guild),
            Some(_) => Act::StreamMenu(s.conn.clone()),
            None => Act::WatchMenu,
        };
        self.hits.push(Hit { r, act, alt: Some(alt) });
        let hot = self.hot(&r);
        if s.portrait {
            if cv.visible(&r) {
                self.person_tile(cv, r, s, w.pop.is_some());
            }
            return;
        }
        let t = self.theme.clone();
        let c = &t.colors;
        let rad = self.px(t.shape.radius as f32);
        // The buttons on a stream are needed also when only something else is drawn.
        if cv.visible(&r) {
            let state = s.state();
            let p = s.frame();
            let high = tall(r.w, (p.w, p.h)).min(r.h);
            let wide = broad(high, (p.w, p.h)).min(r.w);
            let dst = Rect::new(r.x + (r.w - wide) / 2, r.y + (r.h - high) / 2, wide, high);
            if state == State::Playing {
                fill_around(cv, r, dst, c.bg);
                cv.video(dst, &p);
            } else {
                cv.fill(r, c.bg);
                let text = match state {
                    State::Foreign => "Unsupported video format",
                    State::Broken => "Can't show video",
                    _ => "Waiting for video",
                };
                self.centre(cv, text, r, Face::Small, c.muted);
            }
            drop(p);
            cv.corners(r, rad, if w.pop.is_some() { NIGHT } else { c.sidebar });
            if state == State::Playing && s.drawn() {
                if let Some(call) = self.sound() {
                    call.seen();
                }
            }
        }
        if s.camera && w.everyone {
            return self.person_tile(cv, r, s, w.pop.is_some());
        }
        let name = self.d.user_name(s.user, guild);
        let name = if s.camera { name } else { format!("{name}'s screen") };
        let volume = sound.map(|u| {
            let silent = self.volume(u) == 0;
            (if silent { Sign::UnmuteStream } else { Sign::MuteStream }, Act::LocalMute(u), silent)
        });
        let name = match s.quality().map(|q| format!("{name}  {q}")) {
            // Only where there is room for both.
            Some(both) if self.tw(&both, Face::Small) + self.px(60.) < r.w => both,
            _ => name,
        };
        self.tile_label(cv, r, &name, volume, hot);
        if s.camera {
            return;
        }
        if w.everyone {
            self.live_mark(cv, r, &s.conn);
        }
        // Back to a preview, or away from those side by side.
        if hot && (w.everyone || w.screens() > 1) {
            let side = self.px(26.);
            let b = Rect::new(r.right() - side - self.px(8.), r.y + self.px(8.), side, side);
            cv.rrect(b, rad, if self.hot(&b) { c.raised } else { c.sidebar });
            let col = if self.hot(&b) { c.bright } else { c.muted };
            self.sign(cv, Sign::Unwatch, b, Face::Small, col);
            self.on(b, Act::Unwatch(s.conn.clone()));
        }
    }

    /// The name at the foot of a box, with a button behind it.
    pub(super) fn tile_label(&mut self, cv: &mut Canvas, r: Rect, name: &str, b: Option<(Sign, Act, bool)>, hot: bool) {
        let t = self.theme.clone();
        let c = &t.colors;
        let (pad, h, off) = (self.px(8.), self.px(24.), self.px(6.));
        let sw = b.as_ref().map_or(0, |b| self.sign_w(b.0));
        let width = (self.tw(name, Face::Small) + 2 * pad + sw).min(r.w - 2 * off);
        let label = Rect::new(r.x + off, r.bottom() - h - off, width, h);
        cv.rrect(label, self.px(t.shape.radius as f32), if hot { c.raised } else { c.sidebar });
        self.txt(cv, name, label.x + pad, label.y + h / 2, label.w - 2 * pad - sw, Face::Small, c.bright);
        let Some((sign, act, on)) = b else { return };
        let b = Rect::new(label.right() - sw, label.y, sw, h);
        let col = match (self.hot(&b), on) {
            (true, _) => c.bright,
            (_, true) => c.accent,
            _ => c.muted,
        };
        self.sign(cv, sign, b, Face::Small, col);
        self.on(b, act);
    }

    /// That something is shared, and how many watch it.
    pub(crate) fn live_mark(&mut self, cv: &mut Canvas, r: Rect, conn: &str) {
        let Some(v) = self.d.voices.get(conn) else { return };
        let key = key(v.guild_id, v.channel_id, conn);
        let mut who: Vec<Id> =
            self.d.voices.values().filter(|o| o.viewer_stream_keys.contains(&key)).map(|o| o.user_id).collect();
        who.sort_unstable();
        who.dedup();
        let t = self.theme.clone();
        let c = &t.colors;
        let rad = self.px(t.shape.radius as f32);
        let (h, off, pad) = (self.px(20.), self.px(8.), self.px(6.));
        let mut at = Rect::new(r.x + off, r.y + off, self.tw("LIVE", Face::Small) + 2 * pad, h);
        cv.rrect(at, rad.min(h / 2), c.accent);
        self.centre(cv, "LIVE", at, Face::Small, c.on_accent);
        if !who.is_empty() && r.w > self.px(170.) {
            let s = format!("{} watching", who.len());
            at.x = at.right() + self.px(4.);
            at.w = self.tw(&s, Face::Small) + 2 * pad;
            cv.rrect(at, rad.min(h / 2), c.sidebar);
            self.centre(cv, &s, at, Face::Small, c.text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boxes_are_as_large_as_the_room_allows() {
        assert_eq!(pack(1, 1600, 900, 0), (1, 1600, 900));
        assert_eq!(pack(4, 1600, 900, 0), (2, 800, 450));
        assert_eq!(pack(2, 1600, 450, 0).0, 2);
        assert_eq!(pack(3, 300, 1800, 0).0, 1);
        for n in 1..=25 {
            for (w, h) in [(900, 420), (360, 700), (1900, 1000), (60, 40)] {
                let (cols, bw, bh) = pack(n, w, h, 6);
                let rows = (n + cols - 1) / cols;
                assert!(cols * bw + (cols - 1) * 6 <= w.max(cols * 7), "{n} in {w}x{h}");
                assert!(rows * bh + (rows - 1) * 6 <= h.max(rows * 7), "{n} in {w}x{h}");
            }
        }
    }

    #[test]
    fn choices_outlive_the_program() {
        let mut t = toml::Table::new();
        let first = Overview::load(&t);
        assert_eq!(first, Overview { show: Show::Everyone, talkers: false, shots: true, mine: false, graph: true });
        let other = Overview { show: Show::Streams, talkers: true, shots: false, mine: true, graph: false };
        other.save(&mut t);
        assert_eq!(Overview::load(&t), other);
    }
}
