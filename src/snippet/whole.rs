//! A text file in a window of its own, and the list of languages to colour it as.

use super::{extension, shorten, Do};
use crate::app::{Act, App};
use crate::bars::Pane;
use crate::canvas::{Canvas, Rect};
use crate::icons::Sign;
use crate::model::{Attachment, Id};
use crate::syntax;
use crate::text::TextBlock;
use crate::view::{bytes, Face};

pub struct Whole {
    msg: Id,
    file: Box<Attachment>,
    /// The laid out text, with its language and size.
    block: Option<(String, u32, TextBlock)>,
    pub at: (f32, f32),
}

impl Whole {
    pub fn new(msg: Id, file: Box<Attachment>) -> Self {
        Self { msg, file, block: None, at: (0.0, 0.0) }
    }
}

pub struct Languages {
    msg: Id,
    file: Box<Attachment>,
    pub q: String,
    now: &'static str,
    sel: usize,
    pub scroll: f32,
    reveal: bool,
}

impl Languages {
    pub fn new(msg: Id, file: Box<Attachment>, now: &'static str) -> Self {
        Self { msg, file, q: String::new(), now, sel: 0, scroll: 0.0, reveal: true }
    }

    /// Each name that fits, and what it is another name of. The one in use comes first.
    fn rows(&self) -> Vec<(&'static str, &'static str)> {
        let q = self.q.trim().to_lowercase();
        let mut all: Vec<_> = syntax::NAMES.iter().collect();
        all.sort_by_key(|n| n.0 != self.now);
        let names = all
            .into_iter()
            .flat_map(|(name, others)| std::iter::once((*name, "")).chain(others.iter().map(|o| (*o, *name))));
        let mut found: Vec<_> = names.filter(|n| n.0.contains(&q)).collect();
        found.sort_by_key(|n| (!q.is_empty(), n.0 != q, !n.0.starts_with(&q)));
        found
    }

    pub fn typed(&mut self) {
        (self.sel, self.scroll, self.reveal) = (0, 0.0, true);
    }

    pub fn step(&mut self, down: bool) {
        let last = self.rows().len().saturating_sub(1);
        self.sel = if down { (self.sel + 1).min(last) } else { self.sel.saturating_sub(1) };
        self.reveal = true;
    }

    pub fn chosen(&self) -> Option<Act> {
        self.rows().get(self.sel).map(|r| self.choose(*r))
    }

    fn choose(&self, (name, of): (&'static str, &'static str)) -> Act {
        Act::TextFile(Do::Choose(if of.is_empty() { name } else { of }), self.msg, self.file.clone())
    }
}

impl App {
    pub(crate) fn whole_view(&mut self, cv: &mut Canvas, w: &mut Whole) {
        let t = self.theme.clone();
        let c = &t.colors;
        let Some(p) = self.file_text.get((w.msg, w.file.id)) else { return };
        let lang = p.lang.unwrap_or_else(|| extension(&w.file)).to_string();
        let size = (t.fonts.size * self.scale * self.cfg.size(crate::app::Sz::Text)).to_bits();
        if w.block.as_ref().is_none_or(|b| b.0 != lang || b.1 != size) {
            let text = shorten(&p.text, usize::MAX);
            w.block = Some((lang.clone(), size, self.code_lines(&text, &lang)));
        }
        let Some((_, _, b)) = &w.block else { return };
        let (edge, pad, foot) = (self.px(12.0), self.px(14.0), self.px(48.0));
        let (ww, wh) = ((self.size.0 - 2 * edge).min(self.px(1280.0)), self.size.1 - 2 * edge);
        let r = Rect::new((self.size.0 - ww) / 2, edge, ww, wh);
        self.panel(cv, r);
        self.on(r, Act::Block);
        let gap = self.px(12.0);
        let view = Rect::new(r.x + pad, r.y + pad, r.w - pad - gap - self.px(4.0), r.h - foot - pad - gap);
        w.at.0 = w.at.0.clamp(0.0, (b.w - view.w).max(0) as f32);
        w.at.1 = w.at.1.clamp(0.0, (b.h - view.h).max(0) as f32);
        let old = cv.push_clip(view);
        self.fonts.draw(cv, &b.buf, view.x - w.at.0 as i32, view.y - w.at.1 as i32, c.code_text, &|_| true);
        cv.clip = old;
        let thin = self.px(4.0);
        let track = Rect::new(view.right() + self.px(5.0), view.y, thin, view.h);
        self.scroll_bar(cv, Pane::Page, track, (view.h, b.h, w.at.1), false);
        let track = Rect::new(view.x, view.bottom() + self.px(4.0), view.w, thin);
        self.scroll_bar(cv, Pane::Sideways, track, (view.w, b.w, w.at.0), true);

        let side = self.px(32.0);
        let of = |what| Act::TextFile(what, w.msg, w.file.clone());
        let copy = self.sign_w(Sign::CopyText).max(side);
        let at = Rect::new(view.right() - copy, view.y, copy, side);
        cv.boxed(at, self.px(t.shape.radius as f32), self.px(1.0), c.border, c.raised);
        self.sign_button(cv, at, Sign::CopyText, of(Do::Copy));

        let bar = Rect::new(r.x, r.bottom() - foot, r.w, foot);
        cv.fill(Rect::new(r.x + self.px(3.0), bar.y, r.w - self.px(6.0), self.px(1.0)), c.border);
        let mut right = bar.right() - gap;
        for (sign, what) in [(Sign::More, Do::Menu), (Sign::Language, Do::Languages)] {
            let w = self.sign_w(sign).max(side);
            right -= w;
            self.sign_button(cv, Rect::new(right, bar.y + (foot - side) / 2, w, side), sign, of(what));
        }
        let room = right - view.x - gap;
        self.txt(cv, &w.file.filename, view.x, bar.y + self.px(16.0), room, Face::Name, c.bright);
        self.txt(cv, &bytes(w.file.size), view.x, bar.y + self.px(33.0), room, Face::Small, c.muted);
    }

    pub(crate) fn languages_view(&mut self, cv: &mut Canvas, l: &mut Languages) {
        let t = self.theme.clone();
        let c = &t.colors;
        let (p, fh, rh) = (self.px(12.0), self.px(36.0), self.px(34.0));
        let rows = l.rows();
        let (r, _) = self.result_panel(10, 0, fh + 3 * p, rh);
        self.panel(cv, r);
        let field = Rect::new(r.x + p, r.y + p, r.w - 2 * p, fh);
        self.field(cv, field, &l.q, "Search language code…");
        let view = Rect::new(r.x + p, field.bottom() + p, r.w - 2 * p, r.h - fh - 3 * p);
        let total = rows.len() as i32 * rh;
        if total == 0 {
            return self.centre(cv, "No matches", Rect { h: rh, ..view }, Face::Ui, c.muted);
        }
        l.sel = l.sel.min(rows.len() - 1);
        if std::mem::take(&mut l.reveal) {
            let at = l.sel as i32 * rh;
            l.scroll = l.scroll.clamp((at + rh - view.h) as f32, at as f32);
        }
        l.scroll = l.scroll.clamp(0.0, (total - view.h).max(0) as f32);
        let old = cv.push_clip(view);
        for (i, row) in rows.iter().enumerate() {
            let line = Rect::new(view.x, view.y + i as i32 * rh - l.scroll as i32, view.w, rh);
            let hit = line.intersect(&view);
            if hit.empty() {
                continue;
            }
            let on = i == l.sel;
            if on || self.hot(&hit) {
                cv.rrect(line, self.px(t.shape.radius as f32), if on { c.selected } else { c.hover });
            }
            let (col, faint) = if on { (c.selected_text, c.selected_text) } else { (c.text, c.muted) };
            let (x, cy) = (line.x + p, line.y + rh / 2);
            let w = self.txt(cv, row.0, x, cy, line.w / 2, Face::Ui, col);
            self.txt(cv, &row.1.to_uppercase(), x + w + p, cy, line.right() - x - w - 2 * p, Face::Small, faint);
            if row.0 == l.now {
                let s = self.px(16.0);
                self.drawing(cv, Sign::Tick, Rect::new(line.right() - p - s, line.y, s, rh), s, col);
            }
            self.on(hit, l.choose(*row));
        }
        cv.clip = old;
        self.bar_beside(cv, Pane::Page, Rect { w: view.w + p, ..view }, total, l.scroll);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_in_use_leads_the_list() {
        let mut l = Languages::new(1, Default::default(), "markdown");
        assert_eq!(l.rows()[..2], [("markdown", ""), ("md", "markdown")]);
        assert!(l
            .rows()
            .windows(2)
            .skip(4)
            .filter(|w| w[0].1.is_empty() && w[1].1.is_empty())
            .all(|w| w[0].0 < w[1].0));
        l.q = "rs".into();
        l.typed();
        assert_eq!(l.rows()[0], ("rs", "rust"));
        assert!(matches!(l.chosen(), Some(Act::TextFile(Do::Choose("rust"), 1, _))));
        l.step(false);
        assert_eq!(l.sel, 0);
    }
}
