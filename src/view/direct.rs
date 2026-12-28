use super::*;

impl App {
    pub(super) fn quick_switcher(&mut self, cv: &mut Canvas, header: Rect) {
        let t = self.theme.clone();
        let c = &t.colors;
        let pad = self.px(8.);
        let r = header.inset(pad);
        cv.rrect(r, self.px(t.shape.radius as f32), c.input);
        if self.hot(&r) {
            cv.rrect(r, self.px(t.shape.radius as f32), c.hover);
        }
        let mut room = r.w - 2 * pad;
        if let Some(key) = self.cfg.keys.of(crate::keys::Cmd::Find) {
            let key = key.to_string();
            let w = (self.tw(&key, Face::Small) + pad).min(room / 2);
            let b = Rect::new(r.right() - pad - w, r.y + pad, w, r.h - 2 * pad);
            cv.rrect(b, self.px(4.), c.raised);
            self.centre(cv, &key, b, Face::Small, c.bright);
            room -= w + pad;
        }
        self.txt(cv, "Quick switcher", r.x + pad, r.y + r.h / 2, room, Face::Small, c.text);
        self.on(r, Act::Switcher);
    }

    pub(super) fn direct_nav(&mut self, cv: &mut Canvas, list: Rect, y: i32, rh: i32, notes: Option<Id>) {
        let t = self.theme.clone();
        let c = &t.colors;
        let pad = self.px(8.);
        let s = self.px(self.metrics().picture);
        let mut row = Rect::new(list.x + pad, y, list.w - 2 * pad, rh);
        let n = self.d.requests();
        let circle = if n > 0 { Circle::Requests } else { Circle::Friends };
        let friends = ("Friends", Sign::Friends, Act::Friends(circle), false);
        let own = notes.map(|id| ("Personal notes", Sign::Notes, Act::Open(id), id == self.chan));
        for (label, sign, act, on) in std::iter::once(friends).chain(own) {
            let hit = row.intersect(&list);
            if !hit.empty() {
                let col = if on { c.selected_text } else { c.text };
                if on || self.hot(&hit) {
                    cv.rrect(row, self.px(t.shape.radius as f32), if on { c.selected } else { c.hover });
                }
                let cy = row.y + rh / 2;
                let mut x = row.x + pad;
                if self.cfg.icons {
                    let icon = Rect::new(x, cy - s / 2, s, s);
                    cv.rrect(icon, s / 2, c.raised);
                    self.drawing(cv, sign, icon, self.px(18.), c.bright);
                    x += s + self.px(12.);
                }
                let mut right = row.right() - pad;
                if sign == Sign::Friends && n > 0 {
                    self.badge(cv, right, cy, n);
                    right -= self.px(34.);
                }
                self.txt(cv, label, x, cy, right - x, Face::Ui, col);
                let alt = if sign == Sign::Notes { notes.map(Act::ChanMenu) } else { None };
                self.hits.push(Hit { r: hit, act, alt });
            }
            row.y += rh;
        }
        cv.fill(Rect::new(row.x, row.y, row.w, self.px(1.)), c.border);
        let mut right = row.right() - pad;
        if !self.d.dms_disabled {
            let w = self.sign_w(Sign::Group).min(row.w / 2);
            let b = Rect { x: row.right() - w, w, ..row };
            let hit = b.intersect(&list);
            if !hit.empty() {
                if self.hot(&hit) {
                    cv.rrect(b, self.px(t.shape.radius as f32), c.hover);
                }
                if self.cfg.icons {
                    self.drawing(cv, Sign::Plus, b, self.px(18.), c.text);
                    self.signs.push((hit, Caption::Icon(Sign::Group)));
                } else {
                    self.sign(cv, Sign::Group, b, Face::Small, c.text);
                }
                self.on(hit, Act::Group(crate::group::Do::Pick(0)));
            }
            right = b.x;
        }
        self.txt(cv, "Direct messages", row.x + pad, row.y + rh / 2, right - row.x - pad, Face::Small, c.muted);
    }

    pub(super) fn direct_picture(
        &mut self,
        cv: &mut Canvas,
        ch: &Channel,
        av: Rect,
        row: &Rect,
        name: &str,
        bg: Color,
    ) {
        match ch.recipients.first() {
            Some(u) if ch.kind == 1 => {
                self.avatar_in(cv, row, av, u, 0);
                self.mark_view(cv, av, self.mark_of(u.id), bg);
            }
            _ => self.icon(cv, av, self.group_picture(ch), name, ch.id, av.w * self.round() / 100),
        }
    }
}
