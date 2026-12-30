//! Several shared screens next to each other, each with its own sound.

use super::*;
use crate::admin::gap;
use crate::app::Popup;

impl App {
    /// A place for the screen of someone in our call. Says why there is none.
    pub(super) fn screen_of(&mut self, conn: &str) -> Option<Arc<Screen>> {
        let v = self.d.voices.get(conn)?;
        if self.voice.call.as_ref().is_none_or(|c| c.chan != v.channel_id) {
            self.say("Join the channel to watch.");
            return None;
        }
        if voice::formats().is_empty() && !self.headless {
            self.say("Watching needs libavcodec 61, 62 or 63 on this computer.");
            return None;
        }
        Some(Arc::new(Screen::new(conn, v.user_id)))
    }

    /// Who shares a screen in our call that `w` doesn't have.
    pub fn unwatched(&self, w: Option<&Watch>) -> Vec<String> {
        let Some(c) = &self.voice.call else { return vec![] };
        let live = self.d.in_voice(c.chan).into_iter().filter(|v| v.self_stream && v.user_id != self.d.me.id);
        live.filter(|v| w.is_none_or(|w| w.place(&v.connection_id).is_none()))
            .map(|v| v.connection_id.clone())
            .collect()
    }

    /// Everyone who shares a screen in our call.
    fn sharers(&self) -> Vec<(String, String)> {
        let Some(c) = &self.voice.call else { return vec![] };
        let live = self.d.in_voice(c.chan).into_iter().filter(|v| v.self_stream && v.user_id != self.d.me.id);
        live.map(|v| (self.d.user_name(v.user_id, c.guild), v.connection_id.clone())).collect()
    }

    /// Whether there is more than the screen that `w` shows already.
    pub fn may_choose(&self, w: Option<&Watch>) -> bool {
        self.sharers().len() > 1 || w.is_some() && !self.unwatched(w).is_empty()
    }

    pub fn watches(&self, conn: &str) -> bool {
        self.watch.as_ref().is_some_and(|w| w.place(conn).is_some())
    }

    /// Everyone who shares, to tick those to watch.
    pub(super) fn stream_list(&self, w: Option<&Watch>) -> Vec<(String, Act)> {
        let mut items: Vec<_> = self.sharers().into_iter().map(|(name, conn)| (name, Act::PickStream(conn))).collect();
        if items.len() > 1 && !self.unwatched(w).is_empty() {
            items.push(gap());
            items.push(("Watch all streams".into(), Act::WatchAll));
        }
        items
    }

    pub fn choose_streams(&mut self) {
        let items = self.stream_list(self.watch.as_ref());
        self.popup = Some(Popup::Menu { x: self.mouse.0, y: self.mouse.1, items });
        self.all();
    }

    pub fn pick_stream(&mut self, conn: &str) {
        if self.watches(conn) {
            self.unwatch(conn);
        } else if self.sharers().iter().any(|(_, c)| c == conn) {
            self.watch_more(&[conn.to_string()]);
        }
        let list = self.stream_list(self.watch.as_ref());
        if let Some(Popup::Menu { items, .. }) = &mut self.popup {
            *items = list;
        }
        self.all();
    }

    /// Someone who shares, with a box that is ticked while they are watched.
    pub fn stream_row(&mut self, cv: &mut Canvas, row: Rect, view: Rect, name: &str, conn: &str, on: bool) {
        let t = self.theme.clone();
        let c = &t.colors;
        let seen = row.intersect(&view);
        let hot = self.hot(&seen);
        if hot {
            cv.rrect(row, self.px(t.shape.radius as f32), c.selected);
        }
        let col = if hot { c.selected_text } else { c.text };
        let (pad, side) = (self.px(10.), self.px(14.));
        let square = Rect::new(row.right() - pad - side, row.y + (row.h - side) / 2, side, side);
        let corner = self.px((t.shape.radius as f32).min(3.));
        cv.outline(square, corner, self.px(1.).max(1), if hot { col } else { c.muted });
        if on {
            cv.rrect(square.inset(self.px(3.)), corner / 2, if hot { col } else { c.accent });
        }
        self.txt(cv, name, row.x + pad, row.y + row.h / 2, square.x - row.x - 2 * pad, Face::Ui, col);
        self.on(seen, Act::PickStream(conn.into()));
    }

    /// Those on show that are still shared.
    pub(super) fn screen_tiles(&self) -> Vec<Arc<Screen>> {
        let (Some(c), Some(w)) = (&self.voice.call, &self.watch) else { return vec![] };
        let live = |s: &&Arc<Screen>| {
            !s.camera && self.d.voices.get(&s.conn).is_some_and(|v| v.self_stream && v.channel_id == c.chan)
        };
        w.tiles.iter().filter(live).cloned().collect()
    }

    /// Shows one more screen, or enlarges it when it is there already.
    pub fn watch_too(&mut self, conn: &str) {
        match self.watch.as_ref().map(|w| w.place(conn)) {
            None => self.watch(conn),
            Some(Some(i)) => self.select_tile(i),
            Some(None) => self.watch_more(&[conn.to_string()]),
        }
    }

    pub fn watch_all(&mut self) {
        let more = self.unwatched(self.watch.as_ref());
        self.watch_more(&more);
    }

    fn watch_more(&mut self, conns: &[String]) {
        let mut new = vec![];
        for conn in conns {
            let Some(s) = self.screen_of(conn) else { return };
            new.push(s);
        }
        let Some(first) = new.first().cloned() else { return };
        self.toast = None;
        let Some(w) = &mut self.watch else {
            let grid = new.len() > 1;
            return self.open_video(first, new, grid, false);
        };
        let at = w.screens();
        w.tiles.splice(at..at, new);
        self.camera_page(at / 4);
    }

    pub fn watch_grid(&mut self) {
        let Some(w) = &self.watch else { return };
        let at = w.tiles.iter().position(|t| Arc::ptr_eq(t, &w.screen));
        self.camera_page(at.unwrap_or(0) / 4);
    }

    /// Stops watching one of several.
    pub fn unwatch(&mut self, conn: &str) {
        let Some(w) = &mut self.watch else { return };
        let Some(i) = w.place(conn) else { return };
        w.tiles.remove(i);
        if w.tiles.is_empty() {
            return self.stop_watching();
        }
        self.tiles_changed();
    }

    /// Shows what is left after some came or went.
    pub(super) fn tiles_changed(&mut self) {
        let Some(w) = &self.watch else { return };
        if !w.grid && w.tiles.iter().any(|t| Arc::ptr_eq(t, &w.screen)) {
            // The bar may offer less now.
            return self.all();
        }
        let page = w.page;
        if w.streams && w.tiles.len() == 1 {
            self.select_tile(0);
        } else {
            self.camera_page(page);
        }
    }

    /// What can be done about someone's screen, for their menu.
    pub fn watch_choices(&self, conn: &str) -> Vec<(String, Act)> {
        let one = |s: &str, act: fn(String) -> Act| (s.to_string(), act(conn.into()));
        match &self.watch {
            Some(w) if w.place(conn).is_some() => vec![one("Stop watching their screen", Act::Unwatch)],
            Some(w) if w.screens() == 1 => {
                vec![one("Watch their screen", Act::Watch), one("Watch it next to the other", Act::WatchToo)]
            }
            _ => vec![one("Watch their screen", Act::Watch)],
        }
    }

    pub fn stream_menu(&mut self, conn: &str) {
        let Some(s) = self.watch.as_ref().and_then(|w| w.place(conn).map(|i| &w.tiles[i])) else { return };
        let mut items = self.stream_controls(s.user);
        items.extend(self.watch_choices(conn));
        items.push(gap());
        items.extend(self.watch_items());
        self.popup = Some(Popup::Menu { x: self.mouse.0, y: self.mouse.1, items });
    }
}

impl Watch {
    /// Which tile has the screen of this connection.
    pub(super) fn place(&self, conn: &str) -> Option<usize> {
        self.tiles.iter().position(|t| !t.camera && t.conn == conn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Config;
    use crate::model::{Channel, VoiceState};

    fn peer(conn: &str, user: Id, live: bool) -> VoiceState {
        VoiceState { user_id: user, channel_id: 7, self_stream: live, connection_id: conn.into(), ..Default::default() }
    }

    /// In a call where these share their screens.
    fn call(live: &[&str]) -> App {
        let (net, _, _) = crate::net::fake("http://127.0.0.1:1".into());
        let mut a = App::new(net, Config::from_table(Default::default()), 1.);
        a.headless = true;
        a.d.me.id = 42;
        a.resize(1400, 900, 1.);
        a.d.channels.insert(7, Channel { id: 7, kind: 1, ..Default::default() });
        a.join(7);
        a.pretend(vec![]);
        for (i, conn) in live.iter().enumerate() {
            a.voice_state(peer(conn, 50 + i as Id, true));
        }
        a
    }

    fn on(a: &App) -> Vec<String> {
        let mut conns: Vec<_> = a.watch.iter().flat_map(|w| w.shown()).map(|t| t.conn.clone()).collect();
        conns.sort();
        conns
    }

    #[test]
    fn one_more_screen_joins_the_first_and_fluxer_hears_of_both() {
        let mut a = call(&["one", "two", "three"]);
        a.watch("one");
        let first = a.watch.as_ref().unwrap().screen.clone();
        a.act(Act::WatchToo("two".into()));
        let w = a.watch.as_ref().unwrap();
        assert!(w.grid && w.streams && Arc::ptr_eq(&w.tiles[0], &first), "the first must go on");
        assert_eq!(a.watch_keys(), json!(["dm:7:one", "dm:7:two"]));
        // From now on "live" adds, and a second click enlarges.
        a.watch("three");
        assert_eq!(on(&a), ["one", "three", "two"]);
        a.watch("three");
        assert_eq!(on(&a), ["three"]);
        assert_eq!(a.watch_keys(), json!(["dm:7:three"]));
        a.act(Act::WatchGrid);
        assert_eq!(on(&a).len(), 3);
    }

    #[test]
    fn the_list_stays_open_while_streams_are_ticked() {
        let mut a = call(&["one"]);
        a.watch("one");
        assert!(!a.may_choose(a.watch.as_ref()), "nothing to choose from");
        a.voice_state(peer("two", 51, true));
        a.voice_state(peer("three", 52, true));
        a.act(Act::ChooseStreams);
        let open = |a: &App| matches!(&a.popup, Some(Popup::Menu { items, .. }) if items.len() >= 3);
        a.act(Act::PickStream("three".into()));
        assert!(open(&a) && a.watches("one") && a.watches("three") && !a.watches("two"));
        a.act(Act::PickStream("one".into()));
        assert_eq!(on(&a), ["three"]);
        a.act(Act::PickStream("three".into()));
        assert!(open(&a) && a.watch.is_none(), "the last one ends it, and another can be ticked");
        a.act(Act::PickStream("two".into()));
        assert_eq!(on(&a), ["two"]);
        a.act(Act::WatchAll);
        assert!(a.popup.is_none());
        assert_eq!(on(&a).len(), 3);
    }

    #[test]
    fn choosing_another_screen_still_replaces_a_single_one() {
        let mut a = call(&["one", "two"]);
        a.watch("one");
        a.watch("two");
        assert_eq!(on(&a), ["two"]);
        assert!(!a.watch.as_ref().unwrap().grid);
    }

    #[test]
    fn screens_that_end_leave_the_others_and_the_last_is_large_again() {
        let mut a = call(&["one", "two", "three"]);
        a.watch_all();
        assert_eq!(on(&a).len(), 3);
        // Cameras don't join streams by themselves.
        a.voice_state(VoiceState { self_video: true, ..peer("three", 52, true) });
        assert_eq!(on(&a).len(), 3);
        a.watch("two");
        a.voice_state(peer("two", 51, false));
        assert_eq!(on(&a), ["one", "three"]);
        assert_eq!(a.watch_keys().as_array().unwrap().len(), 2);
        a.unwatch("three");
        assert_eq!(on(&a), ["one"]);
        assert!(!a.watch.as_ref().unwrap().grid);
        a.voice_state(peer("one", 50, false));
        assert!(a.watch.is_none());
    }

    #[test]
    fn more_than_four_take_turns() {
        let mut a = call(&["a", "b", "c", "d", "e"]);
        a.watch_all();
        assert_eq!((a.watch.as_ref().unwrap().tiles.len(), on(&a).len()), (5, 4));
        a.camera_page(1);
        assert_eq!(on(&a).len(), 1);
        assert_eq!(a.watch_keys().as_array().unwrap().len(), 1);
        assert!(a.unwatched(a.watch.as_ref()).is_empty());
    }

    #[test]
    fn small_streams_ask_for_less_and_each_has_its_own_sound() {
        let mut a = call(&["one", "two"]);
        a.watch_all();
        a.watch_pop(true);
        let draw = |a: &mut App| {
            let mut buf = vec![0; 1000 * 320];
            a.paint_pop(&mut Canvas { buf: &mut buf, w: 1000, clip: Rect::new(0, 0, 1000, 320) }, 1.);
        };
        draw(&mut a);
        let w = a.watch.as_ref().unwrap();
        assert_eq!(w.wanted().iter().map(|(_, q)| *q).collect::<Vec<_>>(), [1, 1]);
        assert_eq!(a.pop_title().unwrap(), "2 streams · nyxr");
        let mutes: Vec<_> = w.pop.as_ref().unwrap().mutes();
        assert_eq!(mutes.len(), 2);
        a.local_mute(mutes[0]);
        assert_eq!((a.volume(mutes[0]), a.volume(mutes[1])), (0, 100));
    }

    #[test]
    fn menus_offer_what_fits() {
        let mut a = call(&["one", "two"]);
        let says = |a: &App, conn: &str| a.watch_choices(conn).into_iter().map(|(s, _)| s).collect::<Vec<_>>();
        assert_eq!(says(&a, "one"), ["Watch their screen"]);
        a.watch("one");
        assert_eq!(says(&a, "one"), ["Stop watching their screen"]);
        assert_eq!(says(&a, "two"), ["Watch their screen", "Watch it next to the other"]);
        assert!(a.watch_items().iter().any(|(_, act)| matches!(act, Act::ChooseStreams)));
        a.watch_all();
        assert!(!a.stream_list(a.watch.as_ref()).iter().any(|(_, act)| matches!(act, Act::WatchAll)));
        a.stream_menu("two");
        let Some(Popup::Menu { items, .. }) = &a.popup else { panic!("no menu") };
        assert!(items.iter().any(|(_, act)| matches!(act, Act::Unwatch(c) if c == "two")));
        assert!(items.iter().any(|(_, act)| matches!(act, Act::Volume(u) if *u == 51 | SCREEN)));
    }
}
