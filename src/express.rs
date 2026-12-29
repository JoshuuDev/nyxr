//! What an emoji or a sticker is and where it comes from, and who reacted.

use crate::admin::{gap, Line, Listing};
use crate::app::{Act, App, Place, Popup};
use crate::canvas::{Canvas, Rect};
use crate::model::*;
use crate::net::{enc, Ev};
use crate::text::Run;
use crate::view::menu::arranged;
use crate::view::Face;
use serde::Deserialize;
use std::collections::HashMap;

/// An emoji or a sticker that was pressed.
#[derive(Clone, PartialEq, Debug)]
pub struct Piece {
    pub e: Emoji,
    pub sticker: bool,
}

#[derive(Clone, Debug)]
pub enum Do {
    /// Says what it is.
    Card(Piece),
    /// The menu of a message, with what can be done with a piece of it.
    InMessage(Id, Piece),
    /// The menu of a reaction.
    Reaction(Id, Emoji),
    /// Lists who reacted, with this emoji first.
    Who(Id, Emoji),
}

/// The server that it belongs to, as far as Fluxer tells.
#[derive(Deserialize, Default, Clone, Debug)]
#[serde(default)]
pub struct Home {
    #[serde(deserialize_with = "oid")]
    id: Id,
    #[serde(deserialize_with = "nul")]
    name: String,
    #[serde(deserialize_with = "nul")]
    icon: String,
    #[serde(deserialize_with = "nul")]
    features: Vec<String>,
}

pub struct Card {
    piece: Piece,
    at: (i32, i32),
    /// None until known, and then None if it is kept to itself.
    home: Option<Option<Home>>,
}

pub struct Who {
    msg: Id,
    emoji: Emoji,
    users: HashMap<String, Option<Vec<Id>>>,
    pub scroll: f32,
}

const PAGE: usize = 100;

/// An emoji as a menu can write it.
pub fn label(e: &Emoji) -> String {
    if e.id == 0 {
        format!("{} {}", e.name, crate::tips::called(e))
    } else {
        crate::tips::called(e)
    }
}

impl Piece {
    pub fn emoji(e: &Emoji) -> Piece {
        Piece { e: e.clone(), sticker: false }
    }

    fn word(&self) -> &'static str {
        if self.sticker {
            "sticker"
        } else {
            "emoji"
        }
    }
}

impl App {
    pub fn express(&mut self, d: Do) {
        match d {
            Do::Card(piece) => self.piece_card(piece),
            Do::InMessage(id, piece) => self.msg_menu(id, Some(&piece)),
            Do::Reaction(id, e) => self.reaction_menu(id, e),
            Do::Who(msg, emoji) => {
                if !matches!(self.popup, Some(Popup::Who(_))) {
                    let who = Who { msg, emoji: emoji.clone(), users: HashMap::new(), scroll: 0.0 };
                    self.over(Popup::Who(who));
                }
                let Some(Popup::Who(w)) = &mut self.popup else { return };
                (w.emoji, w.scroll) = (emoji.clone(), 0.0);
                let chan = self.shown(msg).map_or(self.chan, |m| m.channel_id);
                let path =
                    format!("/channels/{chan}/messages/{msg}/reactions/{}?limit={PAGE}", crate::tips::code(&emoji));
                self.net.side(move |h| {
                    let users = h.get::<Vec<User>>(&path).ok();
                    Some(Ev::Reactors { all: true, message: msg, emoji, users })
                });
            }
        }
    }

    pub fn who_known(&mut self, msg: Id, emoji: &Emoji, users: Option<&[User]>) {
        let Some(Popup::Who(w)) = &mut self.popup else { return };
        if w.msg == msg {
            w.users.insert(crate::tips::code(emoji), users.map(|v| v.iter().map(|u| u.id).collect()));
            self.all();
        }
    }

    /// Keeps the list right when someone reacts, or no longer does, while it is open.
    pub fn who_changed(&mut self, msg: Id, emoji: &Emoji, user: Id, add: bool) {
        let open = [self.popup.as_mut(), self.under.as_deref_mut()];
        for p in open.into_iter().flatten() {
            let Popup::Who(w) = p else { continue };
            if let Some(Some(v)) = w.users.get_mut(&crate::tips::code(emoji)).filter(|_| w.msg == msg) {
                v.retain(|u| *u != user);
                if add {
                    v.push(user);
                }
            }
        }
    }

    pub fn who_view(&mut self, cv: &mut Canvas, w: &mut Who) {
        let m = self.shown(w.msg).cloned();
        let labels: Vec<(String, Emoji)> = (m.iter())
            .flat_map(|m| &m.reactions)
            .map(|r| {
                let name = if r.emoji.id == 0 { r.emoji.name.clone() } else { crate::tips::called(&r.emoji) };
                (format!("{name} {}", r.count), r.emoji.clone())
            })
            .collect();
        let pick = |e: &Emoji| Act::Express(Do::Who(w.msg, e.clone()));
        // Many long names would leave no room for the people. Then they stand below those.
        let room = (self.size.0 - self.px(60.0)).max(1);
        let long: i32 = labels.iter().map(|(s, _)| (self.tw(s, Face::Ui) + self.px(28.0)).min(room)).sum();
        let below = (long / room + 1) * self.px(34.0) > self.size.1 / 4;
        let tabs = (labels.iter())
            .filter(|(_, e)| !below || *e == w.emoji)
            .map(|(s, e)| (s.as_str(), pick(e), *e == w.emoji))
            .collect();
        let area = self.shell(cv, "Reactions", tabs);
        let mut list = self.who_lines(m.as_ref(), w);
        if below {
            list.2.push(Line { text: "Other reactions".into(), head: true, ..Default::default() });
            let others = labels.iter().filter(|(_, e)| *e != w.emoji);
            list.2.extend(others.map(|(s, e)| Line { text: s.clone(), main: Some(pick(e)), ..Default::default() }));
        }
        w.scroll = self.rows_view(cv, area, list, w.scroll);
    }

    fn who_lines(&self, m: Option<&Message>, w: &Who) -> Listing {
        let count = m.and_then(|m| m.reactions.iter().find(|r| r.emoji == w.emoji)).map_or(0, |r| r.count as usize);
        let ids = match w.users.get(&crate::tips::code(&w.emoji)) {
            _ if count == 0 => return ("Nobody reacted with this any more.".into(), vec![], vec![]),
            None => return ("Loading".into(), vec![], vec![]),
            Some(None) => return ("Couldn't load who reacted.".into(), vec![], vec![]),
            Some(Some(v)) => v,
        };
        let guild = self.guild_of(m.map_or(self.chan, |m| m.channel_id));
        let clear = m.filter(|m| self.clears_reactions(m));
        let line = |u: &Id| Line {
            text: self.d.user_name(*u, guild),
            sub: self.d.users.get(u).map(|u| self.handle_of(u)).unwrap_or_default(),
            friend: Some(*u),
            main: Some(Act::FullProfile(*u)),
            alt: Some(Act::PersonMenu(*u, guild)),
            acts: clear
                .map(|m| {
                    let at = format!("/channels/{}/messages/{}/reactions", m.channel_id, m.id);
                    let path = format!("{at}/{}/{u}", crate::tips::code(&w.emoji));
                    let r = crate::admin::req("DELETE", path, serde_json::Value::Null, "");
                    vec![("Remove", Act::Do(Box::new(r)))]
                })
                .unwrap_or_default(),
            ..Default::default()
        };
        let note = if count > ids.len() && ids.len() >= PAGE {
            format!("The first {} of {count} people.", ids.len())
        } else {
            String::new()
        };
        (note, vec![], ids.iter().map(line).collect())
    }

    fn piece_url(&self, p: &Piece) -> String {
        let (host, kind) = (&self.net.http.media, if p.sticker { "stickers" } else { "emojis" });
        let more = if p.e.animated { "&animated=true" } else { "" };
        format!("{host}/{kind}/{}.webp?size=240{more}", p.e.id)
    }

    /// What can be done with an emoji or a sticker.
    pub(crate) fn piece_items(&self, p: &Piece) -> Vec<(String, Act)> {
        let mut v: Vec<(String, Act)> = Vec::new();
        let word = p.word();
        let guild = self.piece_guild(p);
        let on = if p.sticker {
            self.d.prefs.stickers.contains(&p.e.id)
        } else {
            self.d.prefs.emoji.iter().any(|k| p.e.is_key(k))
        };
        if p.e.id == 0 || guild.is_some() {
            let s = if on { format!("Unpin from {word} picker") } else { format!("Pin to {word} picker") };
            v.push((s, if p.sticker { Act::FavSticker(p.e.id) } else { Act::FavEmoji(p.e.clone()) }));
        }
        if p.e.id == 0 {
            v.push(("Copy emoji".into(), Act::CopyText(p.e.name.clone())));
            return v;
        }
        let url = self.piece_url(p);
        v.push((format!("Copy {word} ID"), Act::CopyText(p.e.id.to_string())));
        v.push(gap());
        v.push((format!("Copy {word} URL"), Act::CopyText(url.clone())));
        v.push((format!("Open {word} in browser"), Act::Url(url.clone())));
        let find = format!("https://lens.google.com/uploadbyurl?url={}", enc(&url));
        v.push(("Reverse image search".into(), Act::Url(find)));
        v
    }

    fn reaction_menu(&mut self, id: Id, e: Emoji) {
        let Some(m) = self.shown(id).cloned() else { return };
        let mut v = self.piece_items(&Piece::emoji(&e));
        v.push(gap());
        v.push(("View reactions".into(), Act::Express(Do::Who(id, e.clone()))));
        if self.clears_reactions(&m) {
            v.push(("Remove this reaction".into(), self.clear_reaction(&m, &e)));
        }
        let (x, y) = self.mouse;
        self.over(Popup::Menu { x, y, items: arranged(v) });
    }

    /// The server it is from, if it is one of our own.
    fn piece_guild(&self, p: &Piece) -> Option<&Guild> {
        self.d.guilds.iter().find(|g| {
            if p.sticker {
                g.stickers.iter().any(|s| s.image.id == p.e.id)
            } else {
                g.emojis.iter().any(|e| e.id == p.e.id)
            }
        })
    }

    fn piece_card(&mut self, piece: Piece) {
        let ours = self.piece_guild(&piece).map(|g| Home {
            id: g.id,
            name: g.name.clone(),
            icon: g.icon.clone(),
            features: g.features.clone(),
        });
        if ours.is_none() && piece.e.id != 0 {
            let path = format!("/{}/{}/source", if piece.sticker { "stickers" } else { "emojis" }, piece.e.id);
            let id = piece.e.id;
            self.net.side(move |h| Some(Ev::PieceHome(id, h.get::<Home>(&path).ok().map(Box::new))));
        }
        let at = self.mouse;
        self.over(Popup::Piece(Box::new(Card { piece, at, home: ours.map(Some) })));
    }

    pub fn piece_known(&mut self, id: Id, home: Option<Box<Home>>) {
        if let Some(Popup::Piece(c)) = &mut self.popup {
            if c.piece.e.id == id {
                c.home = Some(home.map(|h| *h).filter(|h| h.id != 0));
                self.all();
            }
        }
    }

    /// What the card says about it.
    fn piece_about(&self, c: &Card) -> String {
        let word = c.piece.word();
        if c.piece.e.id == 0 {
            return "A default emoji. It works everywhere on Fluxer.".into();
        }
        match &c.home {
            Some(Some(h)) if h.id == self.guild_of(self.chan) => format!("A custom {word} from this server."),
            Some(Some(h)) if self.d.guild(h.id).is_some() => format!("A custom {word} from one of your servers."),
            _ => format!("A custom {word} from another server."),
        }
    }

    pub fn piece_view(&mut self, cv: &mut Canvas, card: &mut Card) {
        let t = self.theme.clone();
        let c = &t.colors;
        let (p, side) = (self.px(16.), self.px(if card.piece.sticker { 80. } else { 48. }));
        let w = self.px(320.).min(self.size.0 - self.px(16.));
        let tx = p + side + self.px(12.);
        let about = [Run { text: self.piece_about(card), st: 0, span: None }];
        let about = self.rich(&about, t.fonts.size * 0.92, c.muted, w - tx - p, 0, false);
        let line = self.px(20.);
        let top = side.max(line + self.px(2.) + about.h) + 2 * p;
        let custom = card.piece.e.id != 0;
        let (cap, face) = (self.px(26.), self.px(40.));
        let h = top + if custom { cap + face + p } else { 0 };
        let gap = self.px(8.);
        let r = Rect::new(
            card.at.0.min(self.size.0 - w - gap).max(gap),
            card.at.1.min(self.size.1 - h - gap).max(gap),
            w,
            h,
        );
        self.panel(cv, r);
        let pic = Rect::new(r.x + p, r.y + p, side, side);
        if card.piece.sticker {
            let req = self.sticker_req(&card.piece.e, side);
            self.pic(cv, pic, &req, 0);
        } else {
            self.emoji_large(cv, &card.piece.e, pic);
        }
        let name = crate::tips::called(&card.piece.e);
        let y = r.y + p + ((top - 2 * p - line - self.px(2.) - about.h) / 2).max(0);
        self.txt(cv, &name, r.x + tx, y + line / 2, w - tx - p, Face::Name, c.bright);
        self.fonts.draw(cv, &about.buf, r.x + tx, y + line + self.px(2.), c.muted, &|_| true);
        if !custom {
            return;
        }
        let y = r.y + top;
        self.rule(cv, r.x + p, y - self.px(6.), w - 2 * p);
        let from = format!("This {} is from", card.piece.word());
        self.txt(cv, &from, r.x + p, y + cap / 2 - self.px(2.), w - 2 * p, Face::Small, c.muted);
        let row = Rect::new(r.x + p, y + cap, w - 2 * p, face);
        let home = match &card.home {
            None => {
                self.txt(cv, "Loading", row.x, row.y + face / 2, row.w, Face::Ui, c.muted);
                return;
            }
            Some(h) => h.clone(),
        };
        let public = |h: &Home| h.features.iter().any(|f| f == "DISCOVERABLE");
        let (name, kind) = match &home {
            Some(h) if public(h) => (h.name.clone(), "Public server"),
            Some(h) => (h.name.clone(), "Invite only"),
            None => ("Unknown server".into(), "It is invite only or gone"),
        };
        let member = home.as_ref().map(|h| h.id).filter(|id| self.d.guild(*id).is_some());
        let rad = self.px(t.shape.radius as f32);
        let hit = row.inset(-self.px(6.));
        if member.is_some() && self.hot(&hit) {
            cv.rrect(hit, rad, c.hover);
        }
        let mark = Rect::new(row.x, row.y, face, face);
        let h = home.unwrap_or_default();
        let url = self.server_icon(h.id, &h.icon);
        self.icon(cv, mark, url, &name, h.id, face * self.round() / 100);
        let x = mark.right() + self.px(10.);
        self.txt(cv, &name, x, row.y + face / 4 + self.px(1.), row.right() - x, Face::Name, c.text);
        self.txt(cv, kind, x, row.y + face * 3 / 4, row.right() - x, Face::Small, c.muted);
        if let Some(id) = member {
            self.on(hit, Act::View(Place::Guild(id)));
        }
    }

    fn emoji_large(&mut self, cv: &mut Canvas, e: &Emoji, r: Rect) {
        if e.id != 0 {
            let req = self.emoji_req(e, r.w);
            self.pic(cv, r, &req, 0);
        } else {
            let b = self.plain_text(&e.name, r.h as f32 * 0.78, self.theme.colors.text);
            let (x, y) = (r.x + (r.w - b.w) / 2, r.y + (r.h - b.h) / 2);
            self.fonts.draw(cv, &b.buf, x, y, self.theme.colors.text, &|_| true);
        }
    }
}
