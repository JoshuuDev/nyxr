//! What a text field said before, for Ctrl+Z. The message box has its own, see
//! compose/history.rs, because it also has to remember mentions. Only one other field
//! takes keys at a time, so these share one. Nothing is written to disk.

use crate::app::{App, KeyIn, Popup, Screen, K};
use cosmic_text::{Action, Cursor, Edit, Editor, FontSystem, Motion, Selection};
use std::time::{Duration, Instant};

/// How many steps are kept, and how much text in all.
const STEPS: usize = 50;
const BYTES: usize = 256 * 1024;
/// Letters typed in a row are one step, up to a pause this long.
const PAUSE: Duration = Duration::from_secs(1);

/// `P` is where the cursor and the selection are.
pub struct Past<P> {
    back: Vec<(String, P)>,
    forward: Vec<(String, P)>,
    run: Option<(K, P, Instant)>,
}

impl<P> Default for Past<P> {
    fn default() -> Self {
        Self { back: vec![], forward: vec![], run: None }
    }
}

fn push<P>(stack: &mut Vec<(String, P)>, step: (String, P)) {
    stack.push(step);
    let mut bytes = 0;
    let fits = |s: &&(String, P)| {
        bytes += s.0.len();
        bytes <= BYTES
    };
    let keep = stack.iter().rev().take(STEPS).take_while(fits).count();
    stack.drain(..stack.len() - keep);
}

impl<P: PartialEq + Copy> Past<P> {
    /// Before the text changes. `kind` is the key, if others like it may join this step.
    pub fn before(&mut self, kind: Option<K>, text: &str, at: P) {
        let joins = self.run.take().is_some_and(|(k, p, t)| kind == Some(k) && p == at && t.elapsed() < PAUSE);
        if !joins {
            self.forward.clear();
            push(&mut self.back, (text.into(), at));
        }
        self.run = kind.map(|k| (k, at, Instant::now()));
    }

    /// After it changed, with where the cursor is now.
    pub fn after(&mut self, at: P) {
        if let Some(r) = &mut self.run {
            r.1 = at;
        }
    }

    /// Goes one step back or forward, from what the text is now.
    pub fn turn(&mut self, redo: bool, text: &str, at: P) -> Option<(String, P)> {
        self.run = None;
        let (from, to) = if redo { (&mut self.forward, &mut self.back) } else { (&mut self.back, &mut self.forward) };
        let mut step = from.pop()?;
        // A key that changed nothing isn't worth a step.
        while step.0 == text {
            step = from.pop()?;
        }
        push(to, (text.into(), at));
        Some(step)
    }

    pub fn can(&self, redo: bool, text: &str) -> bool {
        (if redo { &self.forward } else { &self.back }).iter().any(|s| s.0 != text)
    }
}

/// Whether a key asks for that. True for redo.
pub fn asked(e: &KeyIn) -> Option<bool> {
    if e.k != K::Char || !e.ctrl || e.alt {
        return None;
    }
    match e.text.to_lowercase().as_str() {
        "z" => Some(e.shift),
        "y" if !e.shift => Some(true),
        _ => None,
    }
}

type Place = (Cursor, Selection);

/// The same for fields that are editors.
#[derive(Default)]
pub struct Pages {
    past: Past<Place>,
    /// What the field said last. Anything else means that it is another one.
    was: String,
    /// Which field it is. Two that are empty say the same.
    of: String,
}

impl App {
    /// A name for the field that keys go to. A menu is about the one below it.
    fn field_name(&self) -> String {
        let top = match &self.popup {
            Some(Popup::Menu { .. }) => self.under.as_deref(),
            p => p.as_ref(),
        };
        let Some(p) = top else {
            let forum = self.forum.as_ref().map(|f| (f.id, f.writing, f.in_title));
            let search = self.search.as_ref().is_some_and(|s| s.focus);
            return format!("{} {search} {forum:?}", self.screen == Screen::Main);
        };
        let part = match p {
            Popup::Profile(s) => s.user.to_string(),
            Popup::Note(f) => f.user.to_string(),
            Popup::Bug(f) => f.on.to_string(),
            Popup::Forward(f) => f.writing.to_string(),
            Popup::Settings { page, .. } => format!("{page:?} {:?}", self.edits.as_ref().map(|f| f.on)),
            Popup::Case(c) => format!("{} {:?}", c.guild, c.who),
            Popup::Ask(a) => format!("{} {}", a.title, a.req.path),
            Popup::Admin(a) => format!("{} {:?}", a.guild, a.typing()),
            Popup::Make(m) => format!("{} {}", m.choosing, m.on_url),
            Popup::Places(p) => (p.tab as u8).to_string(),
            Popup::Polls(crate::polls::Panel::Form(c)) => {
                format!("{c} {:?}", self.polls.drafts.get(c).map(|d| (d.on, d.picking.is_some())))
            }
            _ => String::new(),
        };
        format!("{:?} {part}", std::mem::discriminant(p))
    }

    /// Before anything is written: another field starts without a past.
    pub(crate) fn same_field(&mut self) {
        let now = self.field_name();
        if now != self.fonts.pages.of {
            self.fonts.pages = Pages { of: now, ..Default::default() };
            self.line.forget();
        }
    }
}

fn words(ed: &Editor<'static>) -> String {
    ed.with_buffer(|b| b.lines.iter().map(|l| l.text()).collect::<Vec<_>>().join("\n"))
}

fn place(ed: &Editor<'static>) -> Place {
    (ed.cursor(), ed.selection())
}

impl Pages {
    fn open(&mut self, ed: &Editor<'static>) -> String {
        let now = words(ed);
        if now != self.was {
            self.past = Past::default();
        }
        now
    }

    /// Before a key changes it. See `Past::before`.
    pub fn before(&mut self, ed: &Editor<'static>, kind: Option<K>) {
        let now = self.open(ed);
        self.past.before(kind, &now, place(ed));
    }

    pub fn after(&mut self, ed: &Editor<'static>) {
        self.was = words(ed);
        self.past.after(place(ed));
    }

    /// Puts text at the cursor, as when it is pasted.
    pub fn put(&mut self, ed: &mut Editor<'static>, text: &str) {
        self.before(ed, None);
        ed.insert_string(text, None);
        self.after(ed);
    }

    /// Says whether there was something to go back or forward to.
    pub fn turn(&mut self, ed: &mut Editor<'static>, fs: &mut FontSystem, redo: bool) -> bool {
        let now = self.open(ed);
        let Some((text, (cursor, selection))) = self.past.turn(redo, &now, place(ed)) else { return false };
        // Written over what is there, which keeps the font.
        let start = Cursor::new(0, 0);
        ed.set_cursor(start);
        ed.set_selection(Selection::Normal(start));
        ed.action(fs, Action::Motion(Motion::BufferEnd));
        ed.insert_string(&text, None);
        ed.set_selection(selection);
        ed.set_cursor(cursor);
        self.after(ed);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{edit_key, Edited};

    #[test]
    fn letters_in_a_row_are_one_step() {
        let mut p = Past::default();
        for (text, at) in [("", 0), ("a", 1), ("ab", 2)] {
            p.before(Some(K::Char), text, at);
            p.after(at + 1);
        }
        p.before(Some(K::Back), "abc", 3);
        p.after(2);
        assert_eq!(p.turn(false, "ab", 2), Some(("abc".into(), 3)));
        assert_eq!(p.turn(false, "abc", 3), Some((String::new(), 0)));
        assert_eq!(p.turn(false, "", 0), None);
        assert_eq!(p.turn(true, "", 0), Some(("abc".into(), 3)));
        assert!(p.can(true, "abc") && p.can(false, "abc"));
        // Something new ends what could be done again.
        p.before(None, "abc", 3);
        assert!(!p.can(true, "abcd"));
    }

    #[test]
    fn long_texts_do_not_pile_up() {
        let mut p = Past::default();
        for i in 0..200 {
            p.before(None, &"x".repeat(i), i);
        }
        assert_eq!(p.back.len(), STEPS);
        p.before(None, &"y".repeat(BYTES), 0);
        assert_eq!(p.back.len(), 1);
    }

    #[test]
    fn editors_go_back_and_forward() {
        let mut fonts = crate::text::Fonts::new();
        let mut ed = Editor::new(cosmic_text::Buffer::new(&mut fonts.fs, cosmic_text::Metrics::new(14., 20.)));
        let key = |k, text: &str, ctrl, shift| KeyIn { k, text: text.into(), ctrl, shift, alt: false };
        for c in ["o", "n", "e"] {
            edit_key(&mut ed, &mut fonts, &key(K::Char, c, false, false), true);
        }
        edit_key(&mut ed, &mut fonts, &key(K::Enter, "", false, false), true);
        fonts.pages.put(&mut ed, "two\nthree");
        assert_eq!(words(&ed), "one\ntwo\nthree");
        let z = key(K::Char, "z", true, false);
        for left in ["one\n", "one", ""] {
            assert!(matches!(edit_key(&mut ed, &mut fonts, &z, true), Edited::Changed(None)));
            assert_eq!(words(&ed), left);
        }
        assert!(matches!(edit_key(&mut ed, &mut fonts, &z, true), Edited::No));
        edit_key(&mut ed, &mut fonts, &key(K::Char, "Z", true, true), true);
        edit_key(&mut ed, &mut fonts, &key(K::Char, "y", true, false), true);
        assert_eq!(words(&ed), "one\n");
        // Another field has nothing of this one.
        let mut other = Editor::new(cosmic_text::Buffer::new(&mut fonts.fs, cosmic_text::Metrics::new(14., 20.)));
        other.insert_string("else", None);
        assert!(matches!(edit_key(&mut other, &mut fonts, &z, true), Edited::No));
    }
}
