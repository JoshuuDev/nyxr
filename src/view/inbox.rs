//! The inbox as a panel below the header: mentions, bookmarks, and channels with something
//! new. Each message stands below the channel it is from.

use super::found::Style;
use super::*;
use crate::admin::gap as line;
use crate::bookmarks::{Action as Saved, Bookmarks};
use crate::inbox::{Do as Inside, Inbox, FILTERS};

const WIDE: f32 = 510.0;
/// The tabs at the side.
const RAIL: f32 = 46.0;
const HEAD: f32 = 50.0;
const STYLE: Style = Style { places: false, hides: true, inbox: true };

/// A channel, and the messages below its name.
struct Block<'a> {
    chan: Id,
    /// Where a click on the name leads: the channel, or one message.
    to: Id,
    /// Where one leads instead, or that it leads nowhere.
    open: Option<Option<Act>>,
    messages: &'a [Message],
    /// Buttons beside the name.
    acts: Vec<(Sign, Act)>,
    note: (String, Color),
    /// Says that there is more than what is listed.
    more: bool,
    /// Who it was with, if the conversation is closed.
    with: Option<(User, String)>,
}

impl App {
    pub fn inbox_view(&mut self, cv: &mut Canvas, i: &mut Inbox) {
        let c = self.theme.colors.clone();
        let (edge, pad) = (self.px(8.0), self.px(12.0));
        let top = self.px(48.0) + self.px(3.0) + edge;
        let w = self.px(WIDE).min(self.size.0 - 2 * edge);
        // Beside the button that opened it.
        let right = self.size.0 - edge - w;
        let x = if i.left { (self.area_rail.right() + edge).min(right) } else { right };
        let r = Rect::new(x, top, w, self.size.1 - top - edge);
        self.panel(cv, r);
        let one = self.px(1.0);
        let saved = i.bookmarks.is_some();
        let tabs = [
            (Sign::InboxUnread, Act::Inbox(Inside::Tab(false)), !saved && !i.mentions),
            (Sign::InboxSaved, Act::Bookmark(Saved::Open), saved),
            (Sign::InboxMentions, Act::Inbox(Inside::Tab(true)), !saved && i.mentions),
        ];
        let side = self.px(30.0);
        let rail = if self.cfg.icons {
            self.px(RAIL)
        } else {
            tabs.iter().map(|(s, ..)| self.sign_w(*s)).max().unwrap_or(0) + 2 * edge
        };
        let rad = self.px(self.theme.shape.radius as f32);
        let bw = if self.cfg.icons { side } else { rail - 2 * edge };
        let mut b = Rect::new(r.x + (rail - bw) / 2, r.y + edge, bw, side);
        for (sign, act, on) in tabs {
            let hot = self.hot(&b);
            if on || hot {
                cv.rrect(b, rad, if on { c.selected } else { c.hover });
            }
            let col = match (on, hot) {
                (true, _) => c.selected_text,
                (_, true) => c.bright,
                _ => c.muted,
            };
            self.sign(cv, sign, b, Face::Small, col);
            self.on(b, act);
            b.y += side + edge;
        }
        let menu = self.inbox_menu(i);
        if !menu.is_empty() {
            let b = Rect { y: r.bottom() - side - edge, ..b };
            self.sign_button(cv, b, Sign::More, Act::More(menu));
        }
        cv.fill(Rect::new(r.x + rail, r.y + 3 * one, one, r.h - 6 * one), c.border);
        let view = Rect::new(r.x + rail + pad, r.y + 3 * one, r.w - rail - 2 * pad, r.h - 6 * one);
        if let Some(b) = &mut i.bookmarks {
            i.scroll = self.saved_view(cv, view, b, i.scroll);
        } else if i.mentions {
            self.mentions_view(cv, view, i);
        } else {
            self.unread_view(cv, view, i);
        }
    }

    /// What counts as a mention, and marking all as read.
    fn inbox_menu(&self, i: &Inbox) -> Vec<(String, Act)> {
        if i.bookmarks.is_some() {
            return vec![];
        }
        let mut menu = Vec::new();
        if i.mentions {
            for (label, bit) in FILTERS {
                let mark = if self.cfg.inbox_off & bit == 0 { "[x]" } else { "[ ]" };
                menu.push((format!("{mark} {label}"), Act::Inbox(Inside::Filter(bit))));
            }
            if !i.hits.is_empty() {
                menu.extend([line(), ("Mark all as read".into(), Act::Inbox(Inside::ReadMentions))]);
            }
        } else if self.d.any_unread() {
            menu.push(("Mark all as read".into(), Act::Inbox(Inside::AskReadAll)));
        }
        menu
    }

    fn mentions_view(&mut self, cv: &mut Canvas, view: Rect, i: &mut Inbox) {
        if i.hits.is_empty() {
            return match &i.error {
                Some(e) => self.inbox_empty(cv, view, "Couldn't load your mentions", e),
                None if i.waits() => self.inbox_empty(cv, view, "Loading", ""),
                None => self.inbox_empty(cv, view, "No mentions yet", "Mentions of you show up here for 7 days."),
            };
        }
        let blocks = (i.hits.iter())
            .map(|m| Block {
                chan: m.channel_id,
                to: m.id,
                open: None,
                messages: std::slice::from_ref(m),
                acts: vec![(Sign::Stop, Act::Inbox(Inside::Remove(m.id)))],
                note: Default::default(),
                more: false,
                with: None,
            })
            .collect();
        let foot = match (&i.error, i.waits()) {
            (Some(e), _) => Some((e.clone(), false)),
            (_, true) if i.more => Some(("Loading".into(), false)),
            _ => i.more.then(|| ("Show more".into(), true)),
        };
        i.scroll = self.blocks_view(cv, view, blocks, foot, i.scroll, Act::Inbox(Inside::More));
    }

    fn saved_view(&mut self, cv: &mut Canvas, view: Rect, b: &Bookmarks, scroll: f32) -> f32 {
        // One narrower than the others: a saved copy can differ from the message, and what is
        // laid out is kept by width.
        let view = Rect { w: view.w - 1, ..view };
        if b.items.is_empty() && !b.failed && b.next.is_none() {
            match b.loading {
                Some(_) => self.inbox_empty(cv, view, "Loading", ""),
                None => self.inbox_empty(cv, view, "No bookmarks yet", "Bookmark a message to find it here later."),
            }
            return 0.0;
        }
        let blocks = (b.items.iter())
            .map(|i| {
                let (chan, msg) = (i.source.channel_id, i.source.message_id);
                let closed = i.partner().filter(|_| !self.d.channels.contains_key(&chan));
                let open = match closed {
                    _ if !i.available || i.content_hidden => Some(None),
                    Some(u) => Some(Some(Act::Bookmark(Saved::Reopen(u.id, chan, msg)))),
                    None => None,
                };
                let note = if i.content_hidden {
                    "Content hidden"
                } else if !i.available {
                    "Original unavailable"
                } else if i.copy.is_empty() {
                    "No saved copy"
                } else {
                    i.name.as_deref().unwrap_or_default()
                };
                Block {
                    chan,
                    to: msg,
                    open,
                    messages: &i.copy,
                    acts: vec![(Sign::Stop, Act::Bookmark(Saved::Remove(i.id)))],
                    note: (note.into(), self.theme.colors.muted),
                    more: false,
                    with: closed.map(|u| (u.clone(), self.d.direct_name(u).to_owned())),
                }
            })
            .collect();
        let foot = match (b.loading, b.failed) {
            (Some(_), _) => Some(("Loading".into(), false)),
            (_, true) => Some(("Couldn't load bookmarks. Try again".into(), true)),
            _ => b.next.is_some().then(|| ("Show more".into(), true)),
        };
        self.blocks_view(cv, view, blocks, foot, scroll, Act::Bookmark(Saved::More))
    }

    fn unread_view(&mut self, cv: &mut Canvas, view: Rect, i: &mut Inbox) {
        let all = self.d.inbox_unread();
        if all.is_empty() {
            return self.inbox_empty(cv, view, "No unread messages", "You have read everything.");
        }
        let blocks = (all.iter().take(i.length))
            .map(|&id| {
                let shut = i.shut.contains(&id);
                let known = i.previews.get(&id).map(Vec::as_slice).unwrap_or_default();
                // Some may have been read meanwhile.
                let read = Some(self.d.read_to(id)).filter(|r| *r != Id::MAX).unwrap_or(0);
                let known = &known[known.partition_point(|m| m.id <= read)..];
                let most = crate::inbox::PREVIEW;
                let mut acts = Vec::new();
                if self.guild_of(id) != 0 {
                    acts.push((Sign::Notifications, Act::Levels(id)));
                }
                acts.push((Sign::InboxRead, Act::MarkRead(id)));
                acts.push((if shut { Sign::InboxExpand } else { Sign::InboxCollapse }, Act::Inbox(Inside::Fold(id))));
                let note = match self.d.mentions(id) {
                    0 => String::new(),
                    1 => "1 mention".into(),
                    n => format!("{n} mentions"),
                };
                Block {
                    chan: id,
                    to: 0,
                    open: None,
                    messages: if shut { &[] } else { &known[..known.len().min(most)] },
                    acts,
                    note: (note, self.theme.colors.danger),
                    more: !shut && known.len() > most,
                    with: None,
                }
            })
            .collect();
        let foot = if i.lost {
            Some(("Couldn't load some messages. Try again".into(), true))
        } else {
            (all.len() > i.length).then(|| ("Show more".into(), true))
        };
        i.scroll = self.blocks_view(cv, view, blocks, foot, i.scroll, Act::Inbox(Inside::More));
    }

    fn inbox_empty(&mut self, cv: &mut Canvas, view: Rect, title: &str, words: &str) {
        let c = self.theme.colors.clone();
        let line = self.px(24.0);
        let y = view.y + view.h / 2 - line;
        self.centre(cv, title, Rect { y, h: line, ..view }, Face::Name, c.text);
        self.centre(cv, words, Rect { y: y + line, h: line, ..view }, Face::Small, c.muted);
    }

    /// Draws them one below the other, and gives how far down the list is.
    fn blocks_view(
        &mut self,
        cv: &mut Canvas,
        view: Rect,
        blocks: Vec<Block>,
        foot: Option<(String, bool)>,
        scroll: f32,
        more: Act,
    ) -> f32 {
        let c = self.theme.colors.clone();
        let (head, gap, fh) = (self.px(HEAD), self.px(8.0), self.px(34.0));
        let sizes: Vec<_> = blocks.iter().map(|b| self.cards(b.messages, view.w, STYLE)).collect();
        let extra = |b: &Block| if b.more { fh } else { 0 };
        let all = blocks.iter().zip(&sizes).map(|(b, hs)| head + self.cards_high(hs) + extra(b) + gap).sum::<i32>();
        let all = all + if foot.is_some() { fh + gap } else { 0 };
        let scroll = scroll.min((all - view.h).max(0) as f32);
        let mut y = view.y - scroll as i32;
        let old = cv.push_clip(view);
        for (b, hs) in blocks.into_iter().zip(sizes) {
            let from = self.hits.len();
            self.block_head(cv, &b, Rect::new(view.x, y, view.w, head), view);
            y += head;
            self.cards_view(cv, b.messages, &hs, Rect::new(view.x, y, view.w, 0), view, STYLE);
            y += self.cards_high(&hs);
            if let Some(open) = b.open {
                self.lead(from, open);
            }
            if b.more {
                let r = Rect::new(view.x, y, view.w, fh);
                self.in_view(cv, r, view, "View all unread", Act::Inbox(Inside::Visit(b.chan, 0)));
                y += fh;
            }
            y += gap;
        }
        if let Some((words, press)) = foot {
            let r = Rect::new(view.x, y, view.w, fh);
            if press {
                self.in_view(cv, r, view, &words, more);
            } else {
                self.centre(cv, &words, r, Face::Ui, c.muted);
            }
        }
        cv.clip = old;
        self.bar_beside(cv, Pane::Page, view, all, scroll);
        scroll
    }

    /// Changes where what was drawn last leads.
    fn lead(&mut self, from: usize, open: Option<Act>) {
        let last = self.hits.split_off(from);
        self.hits.extend(last.into_iter().filter_map(|h| match (&h.act, &open) {
            (Act::Inbox(Inside::Visit(..)), None) => None,
            (Act::Inbox(Inside::Visit(..)), Some(a)) => Some(Hit { act: a.clone(), ..h }),
            _ => Some(h),
        }));
    }

    /// A button in a list, which can't be pressed where it is scrolled away.
    fn in_view(&mut self, cv: &mut Canvas, r: Rect, view: Rect, words: &str, act: Act) {
        if !r.intersect(&view).empty() {
            self.button(cv, r, words, act, false);
            if let Some(h) = self.hits.last_mut() {
                h.r = h.r.intersect(&view);
            }
        }
    }

    /// Who else is in a direct message.
    fn other(&self, b: &Block, ch: &Channel) -> Option<User> {
        let with = b.with.as_ref().map(|w| &w.0);
        with.or_else(|| ch.recipients.first().filter(|_| ch.kind == 1)).cloned()
    }

    /// The server's picture, the channel, where it is, and what can be done with it.
    fn block_head(&mut self, cv: &mut Canvas, b: &Block, r: Rect, view: Rect) {
        let seen = r.intersect(&view);
        if seen.empty() {
            return;
        }
        let c = self.theme.colors.clone();
        let ch = self.d.channels.get(&b.chan).cloned().unwrap_or_default();
        let name = match &b.with {
            Some((_, name)) => name.clone(),
            None if ch.id == 0 => "Unknown channel".into(),
            None => self.d.chan_name(ch.id),
        };
        let face = self.px(32.0);
        let hot = self.hot(&seen);
        self.on(seen, Act::Inbox(Inside::Visit(b.chan, b.to)));
        if let Some(h) = self.hits.last_mut() {
            h.alt = Some(Act::ChanMenu(b.chan));
        }
        let at = Rect::new(r.x, r.y + (r.h - face) / 2, face, face);
        let mut path = Vec::new();
        if let Some(g) = self.d.guild(ch.guild_id) {
            let (url, name, id) = (self.guild_picture(g), g.name.clone(), g.id);
            self.icon(cv, at, url, &name, id, face * self.round() / 100);
            path.push(name);
        } else if let Some(u) = self.other(b, &ch) {
            self.avatar(cv, at, &u, 0);
            path.push("Direct message".into());
        } else {
            let url = self.group_picture(&ch);
            self.icon(cv, at, url, &name, ch.id, face * self.round() / 100);
            if ch.id != 0 {
                path.push("Group".into());
            }
        }
        // A thread is in a channel, which is in a category.
        let mut up = ch.parent_id;
        let mut over = Vec::new();
        while let Some(p) = self.d.channels.get(&up).filter(|p| p.id != 0 && over.len() < 2) {
            over.push(p.name.clone());
            up = p.parent_id;
        }
        path.extend(over.into_iter().rev());
        let mut right = r.right();
        let side = self.px(28.0);
        for (sign, act) in b.acts.iter().rev() {
            let w = if self.cfg.icons { side } else { self.sign_w(*sign).max(side) };
            let k = Rect::new(right - w, r.y + (r.h - side) / 2, w, side);
            if *sign == Sign::Stop {
                self.cross(cv, k, act.clone());
            } else {
                self.sign_button(cv, k, *sign, act.clone());
            }
            if let Some(h) = self.hits.last_mut() {
                h.r = h.r.intersect(&view);
            }
            right -= w + self.px(6.0);
        }
        let x = at.right() + self.px(10.0);
        let (upper, lower) = (r.y + r.h / 2 - self.px(9.0), r.y + r.h / 2 + self.px(10.0));
        let mut nx = x;
        if ch.guild_id != 0 {
            let w = self.px(if self.cfg.icons { 16.0 } else { 12.0 });
            let h = self.px(18.0);
            self.chan_mark(cv, &ch, Rect::new(x, upper - h / 2, w, h), c.muted);
            nx += w + self.px(4.0);
        }
        let col = if hot { c.bright } else { c.text };
        nx += self.txt(cv, &name, nx, upper, right - nx, Face::Name, col) + self.px(8.0);
        if !b.note.0.is_empty() && nx < right {
            self.txt(cv, &b.note.0, nx, upper, right - nx, Face::Small, b.note.1);
        }
        self.txt(cv, &path.join(" › "), x, lower, right - x, Face::Small, c.muted);
    }
}
