//! Count the text Fluxer receives, including the IDs behind mentions.
use crate::app::{Act, App};
use crate::canvas::{Canvas, Color, Rect};
use crate::upload::Source;
use crate::view::Face;

/// From here on it is said how many more characters fit.
const NEAR: u64 = 500;

/// Themes have a soft colour for danger, which is hard to tell from amber.
const RED: Color = 0xfff0_4438;

/// From the usual colour through amber to red, as less and less fits.
fn warmth(left: i64, calm: Color) -> Color {
    const AMBER: Color = 0xffe8_a33d;
    let used = 1.0 - left.clamp(0, NEAR as i64) as f32 / NEAR as f32;
    if used < 0.5 {
        crate::tint::mix(calm, AMBER, used * 2.0)
    } else {
        crate::tint::mix(AMBER, RED, used * 2.0 - 1.0)
    }
}

impl App {
    pub(crate) fn message_count(&self) -> Option<u64> {
        // Where a server allows very little, only the last fifth is worth counting.
        let most = self.d.max_message;
        let near = if most > NEAR { most - NEAR } else { most.saturating_mul(4) / 5 };
        let s = &self.ed_text;
        // Even a two-character mention grows by less than sixteen times on the wire.
        if (s.len() as u64) < near / 16
            || s.is_empty()
            || (s.len() as u64) < near && self.picked.is_empty() && !s.contains(':')
        {
            return None;
        }
        let encoded = self.encode(s);
        let text = if self.editing.is_none() && !self.in_forum() {
            super::silent_content(&encoded).unwrap_or(&encoded)
        } else {
            &encoded
        };
        let used = text.encode_utf16().count() as u64;
        (used >= near).then_some(used)
    }

    /// How many more characters fit into the message, once that is worth saying.
    pub fn room_left(&self) -> Option<i64> {
        self.ed_count.map(|used| self.d.max_message as i64 - used as i64)
    }

    pub(crate) fn too_long(&mut self, text: &str) -> bool {
        let limit = self.d.max_message;
        if text.encode_utf16().count() as u64 <= limit {
            return false;
        }
        self.say(format!("Shorten the message to {limit} characters."));
        true
    }

    fn can_convert(&self) -> bool {
        // A private command's arguments must never become a channel attachment.
        let text = self.ed_text.trim_start();
        let body = super::silent_content(text).unwrap_or(text);
        self.editing.is_none()
            && (self.in_forum() || !body.starts_with('/'))
            && self.ed_count.is_some_and(|used| used > self.d.max_message)
    }

    pub(crate) fn attach_text(&mut self) {
        if !self.can_convert() {
            return;
        }
        if let Some(why) = self.no_files() {
            return self.say(why);
        }
        let before = self.files.len();
        let silent = !self.in_forum() && super::silent_content(&self.encode(&self.ed_text)).is_some();
        let text = if silent { super::silent_content(&self.ed_text).unwrap_or(&self.ed_text) } else { &self.ed_text };
        self.add_file("message.txt".into(), Source::Memory(text.as_bytes().to_vec().into()));
        // A full queue or a file size limit must leave the entire draft in place.
        if self.files.len() > before {
            self.clear_editor();
            if silent {
                self.set_editor("@silent ");
            }
            self.save_drafts();
        }
    }

    /// Says how many more characters fit, or how many are too many, once that is worth saying.
    /// Gives the right edge left for slow mode and the names of people typing.
    pub(crate) fn count_view(&mut self, cv: &mut Canvas, area: Rect) -> i32 {
        let Some(left) = self.room_left() else { return area.right() };
        let c = self.theme.colors.clone();
        let text = left.to_string();
        let gap = self.px(8.0);
        let w = self.tw(&text, Face::Small).min(area.w);
        let x = area.right() - w;
        self.txt(cv, &text, x, area.y + area.h / 2, w, Face::Small, self.theme.readable(warmth(left, c.muted)));
        if self.can_convert() && self.d.can_attach(self.chan) {
            let name = "Attach text";
            let w = self.tw(name, Face::Small).min((x - gap - area.x).max(0));
            let r = Rect::new(x - gap - w, area.y, w, area.h);
            self.txt(cv, name, r.x, r.y + r.h / 2, w, Face::Small, c.accent);
            self.on(r, Act::AttachText);
            return r.x - gap;
        }
        x - gap
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_count_warms_up_as_less_fits() {
        let calm = 0xff80_80a0;
        assert_eq!(warmth(NEAR as i64, calm), calm);
        assert_eq!((warmth(0, calm), warmth(-293, calm)), (RED, RED));
        // Always a little redder than bluer than before, without a jump.
        let warm = |left| {
            let c = warmth(left, calm);
            (c >> 16 & 255) as i32 - (c & 255) as i32
        };
        assert!(warm(400) > warm(500) && warm(300) > warm(400) && warm(250) > warm(300));
        assert!((0..NEAR as i64).all(|n| {
            let (a, b) = (warmth(n, calm), warmth(n + 1, calm));
            [16, 8, 0].iter().all(|s| (a >> s & 255).abs_diff(b >> s & 255) <= 2)
        }));
    }
}
