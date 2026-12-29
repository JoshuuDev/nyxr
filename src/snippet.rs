//! Small text attachments, fetched only when their card is visible. The file
//! is always literal text. Links, mentions and markup aren't chat actions.

mod whole;

pub use whole::{Languages, Whole};

use crate::app::{Act, App};
use crate::bars::Pane;
use crate::canvas::{Canvas, Rect};
use crate::icons::{Caption, Sign};
use crate::model::{Attachment, Id};
use crate::net::{Ev, Http};
use crate::syntax;
use crate::text::TextBlock;
use crate::view::{bytes, Face, Part, Pk};
use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::sync::Arc;

const LIMIT: u64 = 128 << 10;
/// How many lines show before the card is opened.
const LINES: usize = 6;
/// The longest line that is laid out. One of a packed file can be all of it.
const WIDE: usize = 2000;
/// How many stay, also those of other conversations, and how much they hold together.
const CACHE: usize = 48;
const HOLD: usize = 1 << 20;

/// What the buttons of a text file do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Do {
    Languages,
    Choose(&'static str),
    Whole,
    Menu,
    Copy,
}

pub struct Preview {
    text: Arc<str>,
    lines: usize,
    expanded: bool,
    /// The language it is coloured as, if it was chosen.
    lang: Option<&'static str>,
    /// How far it is scrolled inside its card.
    at: (f32, f32),
}

enum State {
    Loading,
    Failed,
    Ready(Preview),
}

#[derive(Default)]
pub struct Files(HashMap<(Id, Id), State>, VecDeque<(Id, Id)>);

impl Files {
    /// Another conversation opens. What failed may be tried again.
    pub fn left(&mut self) {
        self.0.retain(|_, s| !matches!(s, State::Failed));
        for s in self.0.values_mut() {
            if let State::Ready(p) = s {
                (p.expanded, p.at) = (false, (0.0, 0.0));
            }
        }
    }

    /// Notes that one is on show, so that others go first.
    fn used(&mut self, key: (Id, Id)) {
        self.1.retain(|k| *k != key);
        self.1.push_back(key);
        let size = |s: &State| if let State::Ready(p) = s { p.text.len() } else { 0 };
        while self.1.len() > CACHE || self.1.len() > 2 && self.0.values().map(size).sum::<usize>() > HOLD {
            self.1.pop_front().and_then(|k| self.0.remove(&k));
        }
    }

    fn get(&self, key: (Id, Id)) -> Option<&Preview> {
        self.0.get(&key).and_then(|s| if let State::Ready(p) = s { Some(p) } else { None })
    }

    fn get_mut(&mut self, key: (Id, Id)) -> Option<&mut Preview> {
        self.0.get_mut(&key).and_then(|s| if let State::Ready(p) = s { Some(p) } else { None })
    }

    /// Where a file is scrolled to.
    pub fn at(&self, msg: Id, file: Id) -> (i32, i32) {
        self.get((msg, file)).map_or((0, 0), |p| (p.at.0 as i32, p.at.1 as i32))
    }

    /// The same, after keeping it within what there is to scroll.
    pub fn hold(&mut self, msg: Id, file: Id, most: (i32, i32)) -> (i32, i32) {
        if let Some(p) = self.get_mut((msg, file)) {
            p.at = (p.at.0.clamp(0.0, most.0 as f32), p.at.1.clamp(0.0, most.1 as f32));
        }
        self.at(msg, file)
    }

    pub fn scroll_to(&mut self, msg: Id, file: Id, across: bool, at: f32) {
        if let Some(p) = self.get_mut((msg, file)) {
            *(if across { &mut p.at.0 } else { &mut p.at.1 }) = at;
        }
    }
}

fn extension(file: &Attachment) -> &str {
    file.filename.rsplit('.').next().unwrap_or("")
}

fn eligible(file: &Attachment, http: &Http) -> bool {
    let url = &file.media.proxy_url;
    let here = |root: &str| {
        !root.is_empty() && url.strip_prefix(root.trim_end_matches('/')).is_some_and(|s| s.starts_with('/'))
    };
    if file.id == 0 || file.size == 0 || file.size > LIMIT || !(here(&http.media) || here(&http.api)) {
        return false;
    }
    let mime = file.media.content_type.split(';').next().unwrap_or("");
    mime.starts_with("text/")
        || matches!(
            mime,
            "application/json"
                | "application/ld+json"
                | "application/xml"
                | "application/javascript"
                | "application/x-sh"
                | "application/x-shellscript"
                | "application/x-bash"
                | "application/sql"
                | "application/x-yaml"
        )
        || matches!(
            extension(file).to_ascii_lowercase().as_str(),
            "txt"
                | "md"
                | "markdown"
                | "log"
                | "json"
                | "js"
                | "jsx"
                | "ts"
                | "tsx"
                | "py"
                | "java"
                | "c"
                | "cc"
                | "cpp"
                | "h"
                | "hpp"
                | "cs"
                | "css"
                | "scss"
                | "html"
                | "htm"
                | "xml"
                | "yml"
                | "yaml"
                | "sh"
                | "bash"
                | "ps1"
                | "go"
                | "rb"
                | "php"
                | "rust"
                | "rs"
                | "sql"
                | "ini"
                | "cfg"
                | "conf"
                | "csv"
                | "toml"
                | "dockerfile"
        )
}

fn read(input: impl Read, size: Option<u64>) -> Option<Preview> {
    if size.is_some_and(|n| n > LIMIT) {
        return None;
    }
    let mut bytes = Vec::new();
    input.take(LIMIT).read_to_end(&mut bytes).ok()?;
    if bytes.is_empty() || bytes.contains(&0) || bytes.len() == LIMIT as usize && size != Some(LIMIT) {
        return None;
    }
    let s = std::str::from_utf8(&bytes).ok()?.trim_start_matches('\u{feff}');
    let text: Arc<str> = if s.contains('\r') { s.replace("\r\n", "\n").into() } else { s.into() };
    let lines = text.lines().count().max(1);
    Some(Preview { text, lines, expanded: false, lang: None, at: (0.0, 0.0) })
}

/// The first lines, each no longer than can be laid out quickly.
fn shorten(text: &str, lines: usize) -> String {
    let mut out = String::new();
    for (i, line) in text.lines().take(lines).enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let end = line.char_indices().nth(WIDE).map_or(line.len(), |c| c.0);
        out += &line[..end];
        if end < line.len() {
            out += " ...";
        }
    }
    out
}

impl App {
    pub fn fetch_text(&mut self, msg: Id, id: Id, url: &str) {
        let map = &mut self.file_text.0;
        if map.contains_key(&(msg, id)) || map.values().filter(|v| matches!(v, State::Loading)).count() >= 2 {
            return;
        }
        map.insert((msg, id), State::Loading);
        self.file_text.used((msg, id));
        let url = url.to_owned();
        self.net.side(move |h| {
            let got = h.text_request(&url).ok().and_then(|mut response| {
                let size = response.headers().get("content-length").and_then(|s| s.to_str().ok()?.parse().ok());
                read(response.body_mut().as_reader(), size)
            });
            Some(Ev::FileText(msg, id, got))
        });
    }

    pub fn received_text(&mut self, msg: Id, id: Id, got: Option<Preview>) {
        if let Some(slot) = self.file_text.0.get_mut(&(msg, id)) {
            *slot = got.map_or(State::Failed, State::Ready);
            self.lay.forget(msg);
            self.lay.forget_card(msg);
            self.all();
        }
    }

    pub fn expand_text(&mut self, msg: Id, id: Id) {
        if let Some(p) = self.file_text.get_mut((msg, id)) {
            p.expanded = !p.expanded;
            p.at.1 = 0.0;
            self.resize_message(msg);
        }
    }

    pub(crate) fn text_file(&mut self, what: Do, msg: Id, file: Box<Attachment>) {
        let Some(p) = self.file_text.get((msg, file.id)) else { return };
        match what {
            Do::Copy => self.act(Act::CopyText(p.text.to_string())),
            Do::Whole => self.over(crate::app::Popup::File(Box::new(Whole::new(msg, file)))),
            Do::Languages => {
                let now = p.lang.or_else(|| syntax::canon(extension(&file)));
                self.over(crate::app::Popup::Languages(Languages::new(msg, file, now.unwrap_or(syntax::PLAIN))));
            }
            Do::Choose(lang) => {
                if let Some(p) = self.file_text.get_mut((msg, file.id)) {
                    p.lang = Some(lang);
                }
                self.close();
                self.resize_message(msg);
            }
            Do::Menu => {
                let (url, name) = (file.media.url.clone(), file.filename.clone());
                let mut items = vec![("Copy text".to_string(), Act::TextFile(Do::Copy, msg, file))];
                if !self.cfg.streamer {
                    items.push(("Copy link".into(), Act::CopyText(url.clone())));
                }
                items.push(("Open link".into(), Act::Url(url.clone())));
                items.push(("Save file".into(), Act::Save(url, name)));
                self.act(Act::More(items));
            }
        }
        self.all();
    }

    /// Lines of code side by side with nothing else: they never wrap.
    fn code_lines(&mut self, text: &str, lang: &str) -> TextBlock {
        let t = self.theme.clone();
        let runs = crate::text::tinted(lang, &self.veil(text));
        self.rich(&runs, t.fonts.size * 0.9, t.colors.code_text, i32::MAX, 0, false)
    }

    /// A text file as a card: some of its lines, and below them its name and what can be
    /// done with it. Gives where it ends, or nothing for other files.
    pub(crate) fn text_card(&mut self, out: &mut Vec<Part>, file: &Attachment, msg: Id, r: Rect) -> Option<i32> {
        if !eligible(file, &self.net.http) {
            return None;
        }
        let key = (msg, file.id);
        if self.file_text.0.contains_key(&key) {
            self.file_text.used(key);
        }
        let t = self.theme.clone();
        let c = &t.colors;
        let (rad, pad, line) = (self.px(t.shape.radius as f32), self.px(10.0), self.px(1.0));
        let card = out.len();
        let mut y = r.y + line;
        let mut fold = None;
        if let Some(p) = self.file_text.get(key) {
            let (long, open, lines) = (p.lines > LINES, p.expanded, p.lines);
            let lang = p.lang.unwrap_or_else(|| extension(file)).to_string();
            // Part of a line more says that it goes on.
            let some = if long && !open { LINES + 1 } else { usize::MAX };
            let text = shorten(&p.text, some);
            let b = self.code_lines(&text, &lang);
            let row = b.h / text.lines().count().max(1) as i32;
            let h = if long && !open { row * LINES as i32 + row / 2 } else { b.h.min(self.px(480.0)) };
            let tall = open && b.h > h;
            let room = if tall { self.px(10.0) } else { 0 };
            let view = Rect::new(r.x + pad, y + pad, (r.w - 2 * pad - room).max(1), h);
            y = view.bottom() + if b.w > view.w { self.px(14.0) } else { pad };
            out.push(Part { r: view, k: Pk::Pane(b, c.code_text, file.id, tall), act: None });
            let rule = Rect::new(r.x, y, r.w, line);
            out.push(Part { r: rule, k: Pk::Box(c.border, c.border, 0), act: None });
            fold = long.then_some((open, lines));
        } else if matches!(self.file_text.0.get(&key), Some(State::Failed)) {
            let r = Rect::new(r.x, y, r.w, self.px(30.0));
            out.push(Part { r, k: Pk::Centre("Preview unavailable".into(), Face::Small, c.muted), act: None });
            y = r.bottom();
        } else {
            let r = Rect { h: self.px(46.0), ..r };
            out.push(Part { r, k: Pk::LoadText(file.id, file.media.proxy_url.clone()), act: None });
        }
        let foot = Rect::new(r.x, y, r.w, self.px(46.0));
        let side = self.px(32.0);
        let mid = foot.y + (foot.h - side) / 2;
        let (mut x, mut right) = (foot.x + pad, foot.right() - self.px(6.0));
        if let Some((open, lines)) = fold {
            let sign = if open { Sign::Fold } else { Sign::Unfold };
            let b = Rect::new(foot.x + self.px(7.0), mid, side.max(self.sign_w(sign)), side);
            out.push(Part { r: b, k: Pk::Box(c.border, c.raised, rad), act: None });
            let act = Some(Act::ExpandText(msg, file.id));
            out.push(Part { r: b, k: Pk::Press(sign, Caption::Fold(open, lines)), act });
            x = b.right() + self.px(8.0);
        }
        if self.file_text.get(key).is_some() {
            let tools = [(Sign::More, Do::Menu), (Sign::Whole, Do::Whole), (Sign::Language, Do::Languages)];
            for (sign, what) in tools {
                let w = side.max(self.sign_w(sign));
                // The name keeps some room in a narrow window.
                if right - w - x < self.px(90.0) {
                    break;
                }
                right -= w;
                let act = Some(Act::TextFile(what, msg, Box::new(file.clone())));
                out.push(Part { r: Rect::new(right, mid, w, side), k: Pk::Press(sign, Caption::Icon(sign)), act });
            }
        }
        let name = Rect::new(x, foot.y + self.px(5.0), (right - x - pad).max(1), self.px(20.0));
        let open = Some(Act::Url(file.media.url.clone()));
        let label = Pk::Label(file.filename.clone(), Face::Ui, c.link);
        out.push(Part { r: Rect { w: self.tw(&file.filename, Face::Ui).min(name.w), ..name }, k: label, act: open });
        let size = Rect { y: name.bottom(), h: self.px(16.0), ..name };
        out.push(Part { r: size, k: Pk::Label(bytes(file.size), Face::Small, c.muted), act: None });
        let whole = Rect { h: foot.bottom() - r.y, ..r };
        out.insert(card, Part { r: whole, k: Pk::Box(c.border, c.code_bg, rad), act: None });
        Some(whole.bottom())
    }

    /// The bars of a file in its card, and what of it the wheel scrolls.
    pub(crate) fn pane_bars(&mut self, cv: &mut Canvas, b: &TextBlock, view: Rect, key: (Id, Id), tall: bool) {
        let ((msg, file), (x, y)) = (key, self.file_text.at(key.0, key.1));
        let thin = self.px(4.0);
        if b.w > view.w {
            let track = Rect::new(view.x, view.bottom() + self.px(5.0), view.w, thin);
            self.scroll_bar(cv, Pane::File(msg, file, true), track, (view.w, b.w, x as f32), true);
        }
        if tall {
            let track = Rect::new(view.right() + self.px(6.0), view.y, thin, view.h);
            self.scroll_bar(cv, Pane::File(msg, file, false), track, (view.h, b.h, y as f32), false);
        }
    }

    /// The wheel over a file in a message or in its window. False where there is no more
    /// to see, so that the chat goes on.
    pub(crate) fn file_wheel(&mut self, dy: f32, across: bool) -> bool {
        if let Some(crate::app::Popup::File(w)) = &mut self.popup {
            let at = if across { &mut w.at.0 } else { &mut w.at.1 };
            *at = (*at - dy).max(0.0);
            self.all();
            return true;
        }
        let (x, y) = self.mouse;
        let over = self.panes.iter().rev().find(|p| p.0.contains(x, y)).filter(|_| self.popup.is_none());
        let Some(&(_, msg, file, most)) = over else { return false };
        let Some(p) = self.file_text.get_mut((msg, file)) else { return false };
        let (at, most) = if across { (&mut p.at.0, most.0) } else { (&mut p.at.1, most.1) };
        let to = (*at - dy).clamp(0.0, most as f32);
        if to == *at {
            return across && most > 0;
        }
        *at = to;
        self.all();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let (net, _, _) = crate::net::fake("http://127.0.0.1:1".into());
        let mut a = App::new(net, crate::app::Config::load(), 1.0);
        a.headless = true;
        a
    }

    fn file(a: &App, name: &str) -> Attachment {
        let mut file = Attachment { id: 2, size: 23, filename: name.into(), ..Default::default() };
        file.media.proxy_url = format!("{}/{name}", a.net.http.api);
        file
    }

    fn pane(parts: &[Part]) -> (&TextBlock, Rect, bool) {
        let found = parts.iter().find_map(|p| match &p.k {
            Pk::Pane(b, _, _, tall) => Some((b, p.r, *tall)),
            _ => None,
        });
        found.expect("the text")
    }

    #[test]
    fn cached_file_previews_follow_streamer_mode() {
        let mut a = app();
        let file = file(&a, "sample.txt");
        let sample = "fluxer.example/abc";
        a.file_text.0.insert((1, 2), State::Ready(read(sample.as_bytes(), None).unwrap()));
        for (streamer, expected) in [(false, sample), (true, "(invite hidden)")] {
            a.cfg.streamer = streamer;
            let mut parts = vec![];
            a.text_card(&mut parts, &file, 1, Rect::new(0, 0, 480, 0)).unwrap();
            assert_eq!(pane(&parts).0.buf.lines[0].text(), expected);
        }
    }

    #[test]
    fn a_card_opens_and_scrolls_both_ways() {
        let mut a = app();
        let file = file(&a, "sample.md");
        let text = format!("# Title\n{}\n{}", "word ".repeat(200), "line\n".repeat(107));
        a.file_text.0.insert((1, 2), State::Ready(read(text.as_bytes(), None).unwrap()));
        let lay = |a: &mut App| {
            let mut parts = vec![];
            let end = a.text_card(&mut parts, &file, 1, Rect::new(0, 0, 480, 0)).unwrap();
            let (b, r, tall) = pane(&parts);
            assert!(b.w > r.w && r.w <= 480, "a long line doesn't wrap");
            let caption = parts.iter().find_map(|p| match &p.k {
                Pk::Press(_, c @ Caption::Fold(..)) => Some(*c),
                _ => None,
            });
            (end, b.buf.lines.len(), tall, caption)
        };
        let (short, lines, tall, caption) = lay(&mut a);
        assert_eq!((lines, tall, caption), (LINES + 1, false, Some(Caption::Fold(false, 109))));
        a.expand_text(1, 2);
        let (long, lines, tall, caption) = lay(&mut a);
        assert_eq!((lines, tall, caption), (109, true, Some(Caption::Fold(true, 109))));
        assert!(long > short && long < 600);
        a.file_text.scroll_to(1, 2, true, 9000.0);
        assert_eq!(a.file_text.hold(1, 2, (300, 40)), (300, 0));
    }

    #[test]
    fn unknown_and_wrong_sizes_cannot_read_past_the_preview_limit() {
        let bytes = vec![b'x'; LIMIT as usize + 100];
        for size in [None, Some(12), Some(LIMIT + 1)] {
            let mut input = bytes.as_slice();
            assert!(read(&mut input, size).is_none());
            assert!(input.len() >= 100);
            if size == Some(LIMIT + 1) {
                assert_eq!(input.len(), bytes.len());
            }
        }
        assert!(read(&b"abc\0binary"[..], None).is_none());
        let p = read(&b"\xef\xbb\xbfhello\r\nworld"[..], None).unwrap();
        assert_eq!(&*p.text, "hello\nworld");
        // All of it is there to copy, but not every letter of a packed line is laid out.
        let p = read("x".repeat(9000).as_bytes(), None).unwrap();
        assert_eq!((p.text.len(), p.lines, shorten(&p.text, 9).len()), (9000, 1, WIDE + 4));
    }

    #[test]
    fn what_is_kept_has_a_limit() {
        let mut f = Files::default();
        for i in 0..20 {
            f.0.insert((i, 1), State::Ready(read("x".repeat(100_000).as_bytes(), None).unwrap()));
            f.used((i, 1));
        }
        assert_eq!(f.0.len(), HOLD / 100_000);
        assert!(f.get((19, 1)).is_some() && f.get((0, 1)).is_none());
    }
}
