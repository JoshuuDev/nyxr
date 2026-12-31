//! What a stream shows before it is watched. The one who shares uploads a small picture
//! now and then, and Fluxer hands it out to those who may join. It is asked for only while
//! its box is on show, or while the pointer rests on "live".

use super::*;
use crate::canvas::Img;
use crate::net::{enc, Ev};

/// How long a picture stays good, and how soon to look again for one that isn't there yet.
const FRESH: Duration = Duration::from_secs(60);
const SOON: Duration = Duration::from_secs(15);
/// How large it is kept.
const SIZE: (u32, u32) = (640, 360);
/// How encrypted pictures begin. Only the official app can open them.
const SEALED: &[u8] = b"FXSP";

pub struct Shot {
    img: Option<Arc<Img>>,
    sealed: bool,
    busy: bool,
    misses: u8,
    next: Instant,
    /// It was drawn since the last time it was due.
    seen: bool,
}

/// The picture that shows while the pointer rests on "live".
pub struct Glimpse {
    conn: String,
    at: Option<Instant>,
    r: Rect,
}

impl App {
    /// The picture of a stream, or why there is none. Asks for it when it is time.
    fn shot(&mut self, conn: &str) -> (Option<Arc<Img>>, &'static str) {
        let Some(v) = self.d.voices.get(conn) else { return (None, "") };
        let key = key(v.guild_id, v.channel_id, conn);
        let now = Instant::now();
        let new = || Shot { img: None, sealed: false, busy: false, misses: 0, next: now, seen: true };
        let s = self.voice.shots.entry(conn.into()).or_insert_with(new);
        s.seen = true;
        if !s.busy && s.next <= now {
            s.busy = true;
            let (path, conn) = (format!("/streams/{}/preview", enc(&key)), conn.to_string());
            self.net.side(move |h| {
                let got = h.call("GET", &path, None).unwrap_or_default();
                let img = crate::attach::shrink(&got, SIZE.0, SIZE.1).map(|s| s.0);
                Some(Ev::Shot { conn, img, sealed: got.starts_with(SEALED) })
            });
        }
        let words = match s {
            Shot { img: Some(_), .. } => "",
            Shot { sealed: true, .. } => "The preview is encrypted",
            Shot { misses: 0, .. } => "Loading the preview",
            _ => "No preview yet",
        };
        (s.img.clone(), words)
    }

    /// Whether a stream has a picture, or may have one in a moment. Asks for it as well.
    pub(crate) fn shot_there(&mut self, conn: &str) -> bool {
        self.cfg.overview.shots && {
            let (img, _) = self.shot(conn);
            img.is_some() || self.voice.shots.get(conn).is_some_and(|s| !s.sealed && s.misses == 0)
        }
    }

    pub fn shot_came(&mut self, conn: String, img: Option<Img>, sealed: bool) {
        let voices = &self.d.voices;
        self.voice.shots.retain(|conn, _| voices.get(conn).is_some_and(|v| v.self_stream));
        let Some(s) = self.voice.shots.get_mut(&conn) else { return };
        (s.busy, s.sealed) = (false, sealed);
        s.misses = if img.is_some() { 0 } else { s.misses.saturating_add(1) };
        // Without a new one the old one is better than nothing.
        s.img = img.map(Arc::new).or(s.img.take());
        s.next = Instant::now() + if (1..4).contains(&s.misses) { SOON } else { FRESH };
        self.pop_redraw();
        self.all();
    }

    pub fn shots_wake(&self) -> Option<Instant> {
        let due = self.voice.shots.values().filter(|s| s.seen && !s.busy).map(|s| s.next).min();
        due.into_iter().chain(self.glimpse.as_ref().and_then(|g| g.at)).min()
    }

    pub fn shots_tick(&mut self, now: Instant) {
        let mut due = false;
        for s in self.voice.shots.values_mut().filter(|s| s.seen && !s.busy && s.next <= now) {
            // Drawing asks for the next one, if it is still on show.
            (s.seen, due) = (false, true);
        }
        if due {
            self.pop_redraw();
            self.all();
        }
        if let Some(g) = self.glimpse.as_mut().filter(|g| g.at.is_some_and(|t| t <= now)) {
            g.at = None;
            self.dirty = self.dirty.union(&g.r);
        }
    }

    /// The picture of a stream in `r`. Without one it says why.
    pub(crate) fn shot_view(&mut self, cv: &mut Canvas, r: Rect, conn: &str) -> Option<&'static str> {
        let c = self.theme.colors.clone();
        // On its own colour, so that it stands out from what is around it.
        cv.fill(r, crate::tint::mix(c.bg, c.text, 0.07) | 0xff00_0000);
        let (img, words) = if self.cfg.overview.shots { self.shot(conn) } else { (None, "") };
        let Some(img) = img else { return Some(words) };
        let of = (img.w as usize, img.h as usize);
        let high = tall(r.w, of).min(r.h);
        let wide = broad(high, of).min(r.w);
        cv.image(Rect::new(r.x + (r.w - wide) / 2, r.y + (r.h - high) / 2, wide, high), &img, 0);
        None
    }

    /// The box of a stream that isn't watched, or of our own.
    pub(super) fn offer_tile(&mut self, cv: &mut Canvas, r: Rect, s: &Screen, separate: bool) {
        let t = self.theme.clone();
        let c = &t.colors;
        let rad = self.px(t.shape.radius as f32);
        let hot = self.hot(&r);
        let old = cv.push_clip(r);
        let own = self.voice.call.as_ref().and_then(|c| c.own_screen()).filter(|_| s.user == self.d.me.id);
        if let Some(own) = &own {
            cv.fill(r, c.bg);
            let p = own.frame();
            let high = tall(r.w, (p.w, p.h)).min(r.h);
            let wide = broad(high, (p.w, p.h)).min(r.w);
            cv.video(Rect::new(r.x + (r.w - wide) / 2, r.y + (r.h - high) / 2, wide, high), &p);
            drop(p);
            if separate || self.focused && !self.voice.hidden {
                own.drawn();
            }
        } else {
            let why = self.shot_view(cv, r, &s.conn);
            if why.is_none() {
                cv.fill(r, with_alpha(0, if hot { 70 } else { 110 }));
            }
            let words = if r.w > self.px(150.) { "Watch stream" } else { "Watch" };
            let (w, h) = (self.tw(words, Face::Ui) + self.px(28.), self.px(32.));
            // The words about it go between the button and the name, where there is room.
            let line = self.px(24.);
            let why = why.filter(|s| !s.is_empty() && r.h > h + 2 * line + self.px(36.));
            let y = if why.is_some() { r.y + (r.h - h - line) / 2 } else { r.y + (r.h - h) / 2 };
            let b = Rect::new(r.x + (r.w - w) / 2, y, w, h);
            // Some themes only tint what is chosen, which can't be read on a picture.
            cv.rrect(b, rad, c.raised | 0xff00_0000);
            cv.rrect(b, rad, if hot { c.accent } else { c.selected });
            self.centre(cv, words, b, Face::Ui, if hot { c.on_accent } else { c.selected_text });
            if let Some(why) = why {
                self.centre(cv, why, Rect { x: r.x, y: b.bottom(), w: r.w, h: line }, Face::Small, c.muted);
            }
        }
        cv.clip = old;
        cv.corners(r, rad, if separate { NIGHT } else { c.sidebar });
        let guild = self.voice.call.as_ref().map_or(0, |c| c.guild);
        let name = match own {
            Some(_) => "Your screen".into(),
            None => format!("{}'s screen", self.d.user_name(s.user, guild)),
        };
        self.tile_label(cv, r, &name, None, hot);
        self.live_mark(cv, r, &s.conn);
    }

    /// Our own screen has another picture, and the overview shows it.
    pub fn own_box_news(&mut self) {
        let me = self.d.me.id;
        let Some(w) = self.watch.as_mut().filter(|w| w.everyone) else { return };
        let own = |t: &Arc<Screen>| t.offer && t.user == me;
        let area = if w.grid {
            w.shown().iter().position(own).and_then(|i| w.cells.get(i)).copied()
        } else {
            own(&w.screen).then_some(w.area)
        };
        let Some(area) = area else { return };
        match &mut w.pop {
            Some(p) => p.dirty = p.dirty.union(&area),
            None => self.dirty = self.dirty.union(&area),
        }
    }

    // ---- resting on "live" ----

    /// Follows the pointer: starts, keeps or drops the picture.
    pub fn glimpse_follow(&mut self) {
        let over = match self.hit(self.mouse.0, self.mouse.1) {
            Some(Hit { act: Act::Watch(conn), r, .. }) if self.popup.is_none() && self.cfg.overview.shots => {
                (!self.watches(conn)).then(|| (conn.clone(), *r))
            }
            _ => None,
        };
        if over.as_ref().map(|o| &o.0) == self.glimpse.as_ref().map(|g| &g.conn) {
            return;
        }
        if let Some(g) = self.glimpse.take().filter(|g| g.at.is_none()) {
            self.dirty = self.dirty.union(&g.r);
        }
        self.glimpse = over.map(|(conn, by)| {
            let (gap, w) = (self.px(10.), self.px(288.).min(self.size.0));
            let h = w * 9 / 16 + self.px(48.);
            let x = (by.right() + gap).min(self.size.0 - w - gap).max(0);
            let y = (by.y + (by.h - h) / 2).min(self.size.1 - h - gap).max(gap);
            Glimpse { conn, at: Some(Instant::now() + Duration::from_millis(250)), r: Rect::new(x, y, w, h) }
        });
    }

    pub fn glimpse_view(&mut self, cv: &mut Canvas) {
        let Some(g) = self.glimpse.as_ref().filter(|g| g.at.is_none()) else { return };
        // The row may have moved away from under the pointer.
        let there = self.hit(self.mouse.0, self.mouse.1);
        if !there.is_some_and(|h| matches!(&h.act, Act::Watch(c) if *c == g.conn)) {
            return;
        }
        let (conn, r) = (g.conn.clone(), g.r);
        let Some(v) = self.d.voices.get(&conn) else { return };
        let ours = self.voice.call.as_ref().is_some_and(|c| c.chan == v.channel_id);
        let name = format!("{} is live", self.d.user_name(v.user_id, v.guild_id));
        let hint = match self.d.channels.get(&v.channel_id) {
            _ if ours => "Click to watch".to_string(),
            Some(c) if c.is_voice() => format!("Join {} to watch", self.d.chan_name(v.channel_id)),
            _ => "Join the call to watch".to_string(),
        };
        let t = self.theme.clone();
        let c = &t.colors;
        let (one, pad) = (self.px(1.), self.px(12.));
        cv.boxed(r, self.px(t.shape.radius as f32), one, c.border, c.raised);
        let pic = Rect::new(r.x + one, r.y + one, r.w - 2 * one, (r.w - 2 * one) * 9 / 16);
        if let Some(why) = self.shot_view(cv, pic, &conn) {
            self.centre(cv, why, pic, Face::Small, c.muted);
        }
        let line = (r.bottom() - pic.bottom()) / 2;
        self.txt(cv, &name, r.x + pad, pic.bottom() + line * 5 / 8, r.w - 2 * pad, Face::Name, c.bright);
        self.txt(cv, &hint, r.x + pad, pic.bottom() + line * 11 / 8, r.w - 2 * pad, Face::Small, c.muted);
    }
}
