//! Messages away from their conversation: what was searched for, and the pins. Each is a
//! card that shows all that the message does, and leads to where it was written.
use super::*;
use crate::admin::{gap, req, sure};
use serde_json::Value;

/// The room left and right of what a card says.
const SIDE: f32 = 12.0;
/// The room above and below that, and between two cards.
const GAP: f32 = 8.0;
/// How tall the name of a channel above its messages is.
const PLACE: f32 = 30.0;
/// How much of a long message shows at first, and what may go beyond that before the rest
/// is hidden behind a button.
const MOST: f32 = 420.0;
const SPARE: f32 = 90.0;
const REST: f32 = 32.0;

#[derive(Clone, Copy, Debug)]
pub enum Do {
    /// Shows the rest of a long one.
    Whole(Id),
    /// What can be done with one.
    Menu(Id),
}

/// What a list of cards is like.
#[derive(Clone, Copy)]
pub struct Style {
    /// Whether the messages of a channel stand below its name.
    pub places: bool,
    /// Whether messages of people you blocked wait for a click.
    pub hides: bool,
    /// Whether they come from everywhere, and are listed in the inbox.
    pub inbox: bool,
}

pub(super) struct Card {
    lay: Lay,
    /// Where it is cut off, if it is a long one.
    cut: Option<i32>,
    pub(super) used: u64,
}

impl App {
    /// Lays out messages as cards `w` wide. Gives the room for a channel above each, which
    /// only the first of several has, and how tall it is.
    pub fn cards(&mut self, all: &[Message], w: i32, style: Style) -> Vec<(i32, i32)> {
        let place = self.px(PLACE);
        let mut last = 0;
        let mut out = Vec::with_capacity(all.len());
        for m in all {
            let new = style.places && last != m.channel_id;
            last = m.channel_id;
            let key = (m.id, w, self.reaction_button(m));
            let h = match self.lay.tall.get(&key) {
                Some(h) => *h,
                None => {
                    let card = self.lay_card(m, w, style);
                    let h = card.lay.h;
                    self.lay.tall.insert(key, h);
                    self.lay.cards.insert(key, card);
                    h
                }
            };
            out.push((if new { place } else { 0 }, h));
        }
        out
    }

    /// How much room they take.
    pub fn cards_high(&self, hs: &[(i32, i32)]) -> i32 {
        hs.iter().map(|(top, h)| top + h + self.px(GAP)).sum()
    }

    /// Draws them from the top of `at` on. `hs` is what `cards` gave.
    pub fn cards_view(
        &mut self,
        cv: &mut Canvas,
        all: &[Message],
        hs: &[(i32, i32)],
        at: Rect,
        view: Rect,
        style: Style,
    ) {
        let gap = self.px(GAP);
        let mut y = at.y;
        for (m, (top, h)) in all.iter().zip(hs) {
            if *top > 0 {
                self.place_view(cv, m.channel_id, Rect::new(at.x, y, at.w, *top), view);
            }
            let r = Rect::new(at.x, y + top, at.w, *h);
            y = r.bottom() + gap;
            if !r.intersect(&view).empty() {
                self.card_view(cv, m, r, view, style);
            }
        }
    }

    /// The channel that the messages below it are from.
    fn place_view(&mut self, cv: &mut Canvas, chan: Id, r: Rect, view: Rect) {
        if r.intersect(&view).empty() {
            return;
        }
        let c = self.theme.colors.clone();
        let ch = self.d.channels.get(&chan).cloned().unwrap_or_default();
        let name = self.d.chan_name(chan);
        let sign = Rect::new(r.x, r.y, self.px(if self.cfg.icons { 16. } else { 12. }), r.h);
        let x = sign.right() + self.px(5.0);
        let w = self.tw(&name, Face::Name).min(r.right() - x);
        let seen = Rect::new(r.x, r.y, x + w - r.x, r.h).intersect(&view);
        let hot = self.hot(&seen) && self.popup.is_none();
        self.chan_mark(cv, &ch, sign, if hot { c.text } else { c.muted });
        self.txt(cv, &name, x, r.y + r.h / 2, w + 1, Face::Name, if hot { c.bright } else { c.text });
        if hot {
            cv.fill(Rect::new(x, r.y + r.h / 2 + self.px(9.0), w, self.px(1.0)), c.bright);
        }
        self.hits.push(Hit { r: seen, act: Act::Open(chan), alt: Some(Act::ChanMenu(chan)) });
    }

    fn card_view(&mut self, cv: &mut Canvas, m: &Message, r: Rect, view: Rect, style: Style) {
        let t = self.theme.clone();
        let c = &t.colors;
        let key = (m.id, r.w, self.reaction_button(m));
        let mut card = match self.lay.cards.remove(&key) {
            Some(card) => card,
            None => self.lay_card(m, r.w, style),
        };
        card.used = self.imgs.frame;
        let seen = r.intersect(&view);
        let hot = self.hot(&seen) && self.popup.is_none();
        let edge = if hot { c.accent } else { c.border };
        cv.boxed(r, self.px(t.shape.radius as f32), self.px(1.0), edge, c.raised);
        // What is in it lies on top of this, and does something of its own.
        let menu = Act::Found(Do::Menu(m.id));
        let open = if style.inbox {
            Act::Inbox(crate::inbox::Do::Visit(m.channel_id, m.id))
        } else {
            Act::Goto(m.channel_id, m.id)
        };
        self.hits.push(Hit { r: seen, act: open, alt: Some(menu.clone()) });
        let body = Rect { h: card.cut.unwrap_or(r.h), ..r }.intersect(&view);
        let guild = self.home_of(m, style.inbox);
        let old = cv.push_clip(body);
        (self.listed, self.lively) = (Some(menu), hot);
        self.parts_view(cv, &card.lay.parts, (r.x, r.y), body, m.id, guild);
        (self.listed, self.lively) = (None, false);
        cv.clip = old;
        if let Some(cut) = card.cut {
            let line = self.px(1.0);
            let b = Rect::new(r.x + line, r.y + cut, r.w - 2 * line, r.h - cut - line);
            cv.fill(Rect { h: line, ..b }, c.border);
            self.button(cv, b, "Show all of it", Act::Found(Do::Whole(m.id)), false);
            if let Some(h) = self.hits.last_mut() {
                h.r = h.r.intersect(&view);
            }
        }
        self.lay.cards.insert(key, card);
    }

    fn lay_card(&mut self, m: &Message, w: i32, style: Style) -> Card {
        let t = self.theme.clone();
        let c = &t.colors;
        let guild = self.home_of(m, style.inbox);
        let (x, gap) = (self.px(SIDE), self.px(GAP));
        let inner = w - 2 * x;
        let mut out = Vec::new();
        let mut y = gap;

        // Who wrote it, and when.
        let person = m.webhook_id == 0;
        let (name, col) = if person {
            (self.d.user_name(m.author.id, guild), self.d.guild(guild).and_then(|g| g.color_of(m.author.id)))
        } else {
            (m.author.display().to_string(), None)
        };
        let h = self.px(20.0 * self.cfg.size(Sz::Text));
        let nw = self.tw(&name, Face::MsgName).min(inner / 2);
        let (col, dot) = self.role_ink(col, c.bright);
        let act = person.then_some(Act::Profile(m.author.id));
        let mut nx = x;
        if let Some(dot) = dot {
            self.role_dot(&mut out, &mut nx, y + h / 2, dot);
        }
        out.push(Part { r: Rect::new(nx, y, nw + 1, h), k: Pk::Label(name, Face::MsgName, col), act });
        let mut right = nx + nw;
        let side = self.px(18.0 * self.cfg.size(Sz::Text));
        if let Some(k) = self.role_icon(m, guild, side).filter(|_| right + gap + side < x + inner) {
            let r = Rect::new(right + self.px(4.0), y + (h - side) / 2, side, side);
            right = r.right();
            out.push(Part { r, k, act: None });
        }
        let tag = match (person, m.author.bot) {
            (false, _) => "WEBHOOK",
            (_, true) => "BOT",
            _ => "",
        };
        if !tag.is_empty() {
            right = self.tag(&mut out, tag, right + gap, y + h / 2).right();
        }
        let at = unix_secs(m.id);
        let when = match crate::day_name(at).as_str() {
            "today" => self.cfg.display.clock(at),
            day => format!("{day}, {}", self.cfg.display.clock(at)),
        };
        let r = Rect::new(right + gap, y, x + inner - right - gap, h);
        if r.w > 0 {
            let w = self.tw(&when, Face::MsgSmall).min(r.w);
            out.push(Part { r: Rect { w, ..r }, k: Pk::Clock(when, at), act: None });
        }
        y += h + self.px(2.0);

        let size = t.fonts.size * 0.95;
        let plain = |s: &str| vec![Run { text: s.into(), st: 0, span: None }];
        let blocked = style.hides && person && self.d.blocked(m.author.id) && !self.revealed.contains(&m.id);
        // A thread begins with the message it was started from.
        let first = m.referenced_message.as_ref().filter(|_| m.kind == 21);
        let (runs, act) = if blocked {
            (plain("A message from someone you blocked. Click to read it."), Some(Act::Spoiler(m.id)))
        } else if first.is_none() && crate::polls::brief(m).is_none() && system::is(m.kind) {
            (system::line(m, &self.d, guild), None)
        } else {
            let mut own = first.map_or_else(|| m.clone(), |r| Message { reactions: vec![], ..(**r).clone() });
            // Votes are cast in the conversation.
            if let Some(s) = crate::polls::brief(&own) {
                (own.content, own.poll, own.embeds) = (s, None, vec![]);
            }
            let from = out.len();
            // A card has a button of its own for what is long.
            let (id, folds) = (own.id, self.lay.expanded.insert(own.id));
            y = self.inside(&mut out, &own, (x, x), y, inner, guild, self.reaction_button(&own));
            if folds {
                self.lay.expanded.remove(&id);
            }
            (if out.len() == from { plain("Nothing that nyxr can show.") } else { vec![] }, None)
        };
        if !runs.is_empty() {
            let b = self.rich(&runs, size, c.muted, inner, guild, false);
            let r = Rect::new(x, y, b.w, b.h);
            y = r.bottom();
            out.push(Part { r, k: Pk::Text(b, c.muted), act });
        }

        let (all, most) = (y + gap, self.px(MOST));
        let long = self.cfg.display.fold && all > most + self.px(SPARE) && !self.lay.whole.contains(&m.id);
        let cut = long.then_some(most);
        if long {
            out.retain(|p| p.r.y < most);
        }
        Card { lay: Lay { h: if long { most + self.px(REST) } else { all }, parts: out }, cut, used: self.imgs.frame }
    }

    pub fn found_do(&mut self, d: Do) {
        match d {
            Do::Whole(id) => {
                self.lay.whole.insert(id);
                self.lay.forget(id);
            }
            Do::Menu(id) => self.found_menu(id),
        }
    }

    /// The server a listed message is from, or 0. Its channel may be unknown, such as an old
    /// thread. One that was found is then from the open server, where the search was. One in
    /// the inbox can be from anywhere, so only the message itself can tell.
    fn home_of(&self, m: &Message, inbox: bool) -> Id {
        match self.d.channels.get(&m.channel_id) {
            Some(c) => c.guild_id,
            None if inbox => m.guild_id,
            None => self.guild_of(self.chan),
        }
    }

    fn found_menu(&mut self, id: Id) {
        let Some(m) = self.shown(id).cloned() else { return };
        let chan = m.channel_id;
        let mut items = vec![("Go to it".to_string(), Act::Goto(chan, id))];
        if self.may_react(&m) {
            items.push(("Add reaction".into(), Act::Picker(Tab::Emoji, Some(id))));
        }
        items.push(gap());
        items.extend(self.file_items(&m));
        items.extend(self.text_items(&m));
        items.push(("Copy message link".into(), Act::CopyText(self.link_to(&m))));
        items.push(("Copy message ID".into(), Act::CopyText(id.to_string())));
        items.push(gap());
        if m.webhook_id == 0 {
            let inbox = self.inbox().is_some_and(|i| i.messages().any(|x| x.id == id));
            items.push(("User actions".into(), Act::PersonMenu(m.author.id, self.home_of(&m, inbox))));
        }
        if self.may_delete(&m) {
            let path = format!("/channels/{chan}/messages/{id}");
            let mut q = "Delete this message".to_string();
            if let Some(c) = self.d.channels.get(&chan).filter(|c| c.guild_id != 0) {
                q = format!("{q} in {}{}", c.mark(), self.d.chan_name(chan));
            }
            items.push(("Delete message".into(), sure(q, req("DELETE", path, Value::Null, "Message deleted."))));
        }
        let (x, y) = self.mouse;
        self.over(Popup::Menu { x, y, items });
    }
}
