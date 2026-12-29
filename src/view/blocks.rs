//! Wrapping list items and table cells independently keeps their columns aligned.

use super::*;

impl App {
    pub(super) fn list_item(
        &mut self,
        out: &mut Vec<Part>,
        runs: &[Run],
        depth: u8,
        at: Rect,
        guild: Id,
        left: Option<i32>,
    ) -> (i32, bool) {
        let t = self.theme.clone();
        let size = t.fonts.size;
        let c = &t.colors;
        let step = self.px(size * 1.25 * self.cfg.size(Sz::Text));
        let x = at.x + (step * depth as i32).min(at.w / 3);
        let width = at.right() - x;
        let mark = self.rich(&runs[..1], size, c.muted, width / 3, guild, false);
        let dx = mark.w.max(step);
        let mut body = self.rich(&runs[1..], size, c.text, width - dx, guild, false);
        let cut = left.is_some_and(|room| self.fold_text(&mut body, room, false));
        let end = at.y + body.h.max(mark.h);
        out.push(Part { r: Rect::new(x, at.y, mark.w, mark.h), k: Pk::Mark(mark, c.muted), act: None });
        out.push(Part { r: Rect::new(x + dx, at.y, body.w, body.h), k: Pk::Text(body, c.text), act: None });
        (end, cut)
    }

    pub(super) fn table_row(
        &mut self,
        out: &mut Vec<Part>,
        runs: &[Run],
        head: bool,
        at: Rect,
        guild: Id,
        left: Option<i32>,
    ) -> (i32, bool) {
        let t = self.theme.clone();
        let c = &t.colors;
        let col = if head { c.bright } else { c.text };
        let bg = if head { c.raised } else { c.bg };
        let mut cells = runs
            .iter()
            .enumerate()
            .filter_map(|(i, r)| match r.span.as_ref()?.visible(true) {
                Span::Cell(a) => Some((i, *a)),
                _ => None,
            })
            .peekable();
        let count = cells.clone().count() as i32;
        // Very wide tables are easier to read as plain text in small windows.
        if count == 0 || at.w / count < self.px(56.0 * self.cfg.size(Sz::Text)) {
            let mut tb = self.rich(runs, t.fonts.size, col, at.w, guild, false);
            let cut = left.is_some_and(|room| self.fold_text(&mut tb, room, false));
            let r = Rect::new(at.x, at.y, tb.w, tb.h);
            out.push(Part { r, k: Pk::Text(tb, col), act: None });
            return (r.bottom(), cut);
        }
        let pad = self.px(8.0);
        let border = self.px(1.0);
        let start = out.len();
        let mut height = self.px(20.0);
        let mut index = 0;
        let mut cut = false;
        while let Some((i, align)) = cells.next() {
            let end = cells.peek().map_or(runs.len(), |c| c.0);
            let x = at.x + at.w * index / count;
            index += 1;
            let w = at.x + at.w * index / count - x;
            let mut tb = self.rich(&runs[i + 1..end], t.fonts.size, col, w - 2 * pad, guild, false);
            cut |= left.is_some_and(|room| self.fold_text(&mut tb, room, false));
            let dx = match align {
                text::Align::Left => pad,
                text::Align::Center => (w - tb.w) / 2,
                text::Align::Right => w - pad - tb.w,
            };
            height = height.max(tb.h);
            let r = Rect::new(x, at.y, w + border, 0);
            out.push(Part { r, k: Pk::Box(c.border, bg, 0), act: None });
            let r = Rect::new(x + dx, at.y + pad, tb.w, tb.h);
            out.push(Part { r, k: Pk::Cell(tb, col, index > 1), act: None });
        }
        for cell in out[start..].iter_mut().step_by(2) {
            cell.r.h = height + 2 * pad;
        }
        (at.y + height + 2 * pad - border, cut)
    }
}
