//! The second window owns its input, controls and repaint requests. The call
//! and the pictures stay with Watch when it moves between windows.

use super::*;
use std::mem::{replace, swap};

#[derive(Default)]
pub(super) struct Pop {
    pub dirty: bool,
    pub hidden: bool,
    pub full: bool,
    until: Option<Instant>,
    mouse: (i32, i32),
    scale: f32,
    hits: Vec<Hit>,
    volume: bool,
    slide: Option<(Id, Rect)>,
    down: Option<(i32, i32)>,
    last: Option<(Instant, i32, i32)>,
}

impl Pop {
    pub(super) fn reset(&mut self) {
        self.hits.clear();
        self.volume = false;
        self.slide = None;
        self.down = None;
        self.last = None;
        self.dirty = true;
        self.reveal();
    }

    fn reveal(&mut self) {
        self.dirty |= self.until.is_none();
        self.until = Some(Instant::now() + Duration::from_secs(2));
    }

    fn hit(&self) -> Option<&Hit> {
        self.hits.iter().rev().find(|h| h.r.contains(self.mouse.0, self.mouse.1))
    }
}

impl App {
    fn pop(&self) -> Option<&Pop> {
        self.watch.as_ref()?.pop.as_deref()
    }

    fn pop_mut(&mut self) -> Option<&mut Pop> {
        self.watch.as_mut()?.pop.as_deref_mut()
    }

    pub fn watch_pop(&mut self, on: bool) {
        let Some(w) = &mut self.watch else { return };
        if w.pop.is_some() == on {
            return;
        }
        w.pop = on.then(|| {
            let mut p = Box::new(Pop { scale: self.scale, mouse: (-1, -1), ..Default::default() });
            p.reset();
            p
        });
        (w.full, w.painted, w.changed, w.grip, w.pressed) = (false, false, None, None, None);
        (w.area, w.all) = (Rect::default(), Rect::default());
        self.floats = None;
        if !on && self.voice.hidden {
            self.request_video();
        }
        self.all();
    }

    pub fn pop_title(&self) -> Option<String> {
        let w = self.watch.as_ref().filter(|w| w.pop.is_some())?;
        Some(if self.cfg.streamer { "nyxr".into() } else { format!("{} · nyxr", self.video_name(w)) })
    }

    pub(super) fn video_name(&self, w: &Watch) -> String {
        if w.grid {
            return if w.everyone { "Call".into() } else { "Cameras".into() };
        }
        let name = self.d.user_name(w.screen.user, self.voice.call.as_ref().map_or(0, |c| c.guild));
        if w.screen.camera {
            name
        } else {
            format!("{name}'s screen")
        }
    }

    pub fn pop_size(&mut self) -> [u32; 2] {
        let w = self.watch.as_mut().unwrap();
        w.read();
        let width = broad(720, w.of).clamp(360, 960);
        [width as u32, tall(width, w.of).clamp(200, 720) as u32]
    }

    pub fn pop_dirty(&self) -> bool {
        self.pop().is_some_and(|p| p.dirty && !p.hidden)
    }

    pub fn pop_redraw(&mut self) {
        if let Some(p) = self.pop_mut() {
            p.dirty = true;
        }
    }

    pub fn pop_hidden(&mut self, hidden: bool) {
        let Some(p) = self.pop_mut() else { return };
        if p.hidden != hidden {
            p.hidden = hidden;
            p.dirty = true;
            if hidden {
                self.request_video();
            }
        }
    }

    pub fn pop_full(&self) -> Option<bool> {
        self.pop().map(|p| p.full)
    }

    pub fn pop_set_full(&mut self, full: bool) {
        if let Some(p) = self.pop_mut() {
            p.dirty |= p.full != full;
            p.full = full;
        }
    }

    pub fn pop_deadline(&self) -> Option<Instant> {
        let p = self.pop()?;
        p.until.filter(|_| p.slide.is_none() && p.down.is_none())
    }

    pub fn pop_tick(&mut self, now: Instant) {
        if self.pop_deadline().is_some_and(|t| t <= now) {
            let p = self.pop_mut().unwrap();
            p.until = None;
            p.volume = false;
            p.hits.clear();
            p.dirty = true;
        }
    }

    pub fn pop_cursor(&self) -> Option<CursorIcon> {
        let p = self.pop()?;
        p.until?;
        Some(match p.hit().map(|h| &h.act) {
            _ if p.down.is_some() => CursorIcon::Grabbing,
            None | Some(Act::Row) => CursorIcon::Default,
            _ => CursorIcon::Pointer,
        })
    }

    pub fn pop_move(&mut self, x: i32, y: i32) {
        let Some(w) = &mut self.watch else { return };
        let Some(p) = &mut w.pop else { return };
        let old = p.hit().map(|h| h.r);
        let (ox, oy) = replace(&mut p.mouse, (x, y));
        p.reveal();
        p.dirty |= old != p.hit().map(|h| h.r);
        if let Some((u, line)) = p.slide {
            self.volume_at(u, line, x);
        } else if p.down.is_some() && w.zoom > 1. {
            w.mid.0 -= (x - ox) as f32 / w.pic.w.max(1) as f32;
            w.mid.1 -= (y - oy) as f32 / w.pic.h.max(1) as f32;
            p.dirty = true;
        }
    }

    pub fn pop_wheel(&mut self, steps: f32) {
        let Some(w) = &mut self.watch else { return };
        let Some(p) = &mut w.pop else { return };
        let (x, y) = p.mouse;
        p.reveal();
        if !w.grid && !w.screen.portrait && w.area.contains(x, y) && p.hit().is_none() {
            p.dirty = true;
            w.enlarge(x, y, 1.25f32.powf(steps));
        }
    }

    pub fn pop_down(&mut self) {
        let Some(p) = self.pop_mut() else { return };
        p.reveal();
        let hit = p.hit().map(|h| (h.r, h.act.clone()));
        let (x, y) = p.mouse;
        if let Some((row, Act::Volume(u))) = hit {
            let pad = (p.scale * 10.).round() as i32;
            let line = Rect { x: row.x + pad, w: row.w - 2 * pad, ..row };
            p.slide = Some((u, line));
            return self.volume_at(u, line, x);
        }
        if p.volume {
            p.volume = false;
            p.dirty = true;
            return;
        }
        let Some((_, act)) = hit else {
            p.down = Some((x, y));
            return;
        };
        p.last = None;
        match act {
            Act::WatchVolume => {
                p.volume = true;
                p.dirty = true;
            }
            Act::WatchFull(on) => self.pop_set_full(on),
            Act::WatchPop(false) => self.watch_pop(false),
            Act::StopWatching => self.stop_watching(),
            Act::LocalMute(u) => self.local_mute(u),
            Act::WatchFit => {
                p.dirty = true;
                self.watch.as_mut().unwrap().zoom = 1.;
            }
            Act::Cameras => self.show_cameras(),
            Act::CallGrid => self.call_grid(),
            Act::PageOfCameras(i) => self.camera_page(i),
            Act::Tile(i) => self.select_tile(i),
            _ => {}
        }
    }

    pub fn pop_up(&mut self, cancel: bool) {
        let Some(p) = self.pop_mut() else { return };
        if p.slide.take().is_some() {
            self.cfg.save();
            return;
        }
        let Some(at) = p.down.take() else { return };
        let (x, y) = p.mouse;
        let near = |(a, b): (i32, i32)| (x - a).abs().max((y - b).abs()) <= (5. * p.scale) as i32;
        let last = p.last.take();
        if !cancel && near(at) {
            if last.is_some_and(|(t, a, b)| near((a, b)) && t.elapsed() < Duration::from_millis(400)) {
                p.full = !p.full;
                p.dirty = true;
            } else {
                p.last = Some((Instant::now(), x, y));
            }
        }
    }

    pub(super) fn away_bar(&mut self, cv: &mut Canvas, room: Rect, w: &Watch) -> i32 {
        let c = self.theme.colors.clone();
        let bar = Rect { h: self.px(BAR), ..room };
        cv.fill(bar, c.sidebar);
        let gap = self.px(EDGE);
        let mut right = bar.right() - gap / 2;
        let compact = bar.w < self.px(340.);
        for (text, act) in [("Stop watching", Act::StopWatching), ("Bring back", Act::WatchPop(false))] {
            let text = if compact && matches!(act, Act::StopWatching) { "Stop" } else { text };
            let width = self.tw(text, Face::Small) + gap;
            right -= width;
            let r = Rect { x: right, w: width, ..bar };
            let col = if self.hot(&r) { c.bright } else { c.accent };
            self.centre(cv, text, r, Face::Small, col);
            self.on(r, act);
        }
        let name = self.video_name(w);
        let text = format!("{name} in {} own window", if w.grid && !w.everyone { "their" } else { "its" });
        let width = right - bar.x - gap;
        let label = if self.tw(&text, Face::Small) <= width { &text } else { &name };
        self.txt(cv, label, bar.x + gap, bar.y + bar.h / 2, width, Face::Small, c.muted);
        self.rule(cv, bar.x, bar.bottom(), bar.w);
        bar.h + self.px(1.)
    }

    /// The caller supplies the surface itself. No saved RGB copy or chat layout.
    pub fn paint_pop(&mut self, cv: &mut Canvas, base: f32) {
        if self.pop().is_none_or(|p| p.hidden) {
            return;
        }
        let mut w = self.watch.take().unwrap();
        let p = w.pop.as_mut().unwrap();
        p.dirty = false;
        // Keep the controls reachable in a small window at high chat zoom.
        p.scale = (base * self.cfg.size(crate::app::Sz::Zoom)).min(cv.w as f32 / 320.);
        let controls = p.until.is_some();
        let volume = p.volume;
        // Reuse the call controls, with a different scale and hit list on this display.
        let scale = replace(&mut self.scale, p.scale);
        let mouse = replace(&mut self.mouse, p.mouse);
        let cover = std::mem::take(&mut self.cover);
        let signs = std::mem::take(&mut self.signs);
        let glows = std::mem::take(self.glows.get_mut());
        p.hits.clear();
        swap(&mut self.hits, &mut p.hits);
        let room = cv.clip;
        w.all = room;
        w.painted = true;
        w.read();
        self.watch_picture(cv, &mut w, room);
        if controls {
            let bar = Rect { h: self.px(BAR), ..room };
            cv.fill(bar, self.theme.colors.sidebar);
            self.watch_bar(cv, &w, bar);
            if let Some(s) = w.shown().iter().find(|s| volume && !s.camera) {
                let width = self.px(224.).min(room.w);
                let row = Rect::new(room.right() - width, bar.bottom(), width, self.px(48.));
                cv.fill(row, self.theme.colors.raised);
                self.volume_row(cv, row, s.user | SCREEN);
            }
        }
        swap(&mut self.hits, &mut w.pop.as_mut().unwrap().hits);
        (self.scale, self.mouse, self.cover, self.signs) = (scale, mouse, cover, signs);
        *self.glows.get_mut() = glows;
        self.watch = Some(w);
        self.request_video();
    }
}
