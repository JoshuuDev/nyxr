//! What colour the box of a person has. It comes from their picture, but is as light or as
//! dark as the theme needs, stands out from the rim of the picture, and isn't the same as
//! that of someone else in the call.

use super::*;
use crate::canvas::{Color, Img};
use crate::images::{media_key, Decoded, ImgReq};
use crate::model::User;
use crate::tint::{contrast, from_lab, pole, to_lab, unlike};
use std::collections::HashMap;

/// A small copy of the picture says enough.
const SIDE: u32 = 32;
/// Parts of the colour wheel that are counted apart.
const PARTS: usize = 24;
/// Weaker than this on average, and a picture counts as grey.
const GREY: f32 = 0.012;
/// Boxes that differ less than this could be mistaken for each other.
const APART: f32 = 0.05;
/// What the outline, the ring and the sound graph need on a box.
const SEEN: f32 = 2.5;

/// What matters of a picture: its main colours, the strongest first and without their
/// lightness, and how light its rim is.
#[derive(Clone, Debug, PartialEq)]
struct Tone {
    main: Vec<(f32, f32)>,
    rim: f32,
}

enum Known {
    /// Asked for under this number.
    Asked(u64),
    /// None if there is no picture to be had.
    Tone(Option<Tone>),
}

/// A picture in the window of its own. The chat knows nothing about that window, so what is
/// drawn there is kept here.
#[derive(Default)]
struct Far {
    /// Which picture it is, whatever its size.
    from: u64,
    img: Option<Img>,
    asked: Option<u64>,
    /// There is none to be had.
    bad: bool,
}

#[derive(Default)]
pub struct Tones {
    /// By person, with the address of the picture it is from.
    known: HashMap<Id, (u64, Known)>,
    boxes: HashMap<Id, Color>,
    faces: HashMap<Id, Far>,
}

impl Tone {
    fn of(img: &Img) -> Option<Tone> {
        let (w, h) = (img.w as f32, img.h as f32);
        // How much there is of each hue, and the sum of its colours.
        let mut wheel = [[0f32; 3]; PARTS];
        let (mut all, mut strength) = (0f32, 0f32);
        let (mut rim, mut round) = (0f32, 0f32);
        for (i, p) in img.px.iter().enumerate() {
            let alpha = p >> 24;
            let x = ((i as u32 % img.w) as f32 + 0.5) / w * 2. - 1.;
            let y = ((i as u32 / img.w) as f32 + 0.5) / h * 2. - 1.;
            let out = x.hypot(y);
            // The corners are cut off most of the time.
            if alpha < 128 || out > 1. {
                continue;
            }
            let part = |s: u32| ((p >> s & 255) * 255 / alpha).min(255) << s;
            let [light, a, b] = to_lab(part(16) | part(8) | part(0));
            let much = a.hypot(b);
            let at = (b.atan2(a) / std::f32::consts::TAU).rem_euclid(1.) * PARTS as f32;
            let sum = &mut wheel[at as usize % PARTS];
            // A small bright spot shouldn't outweigh all the rest.
            let weight = much.min(0.12);
            *sum = [sum[0] + weight, sum[1] + a * weight, sum[2] + b * weight];
            all += 1.;
            strength += much;
            if out > 0.78 {
                rim += light;
                round += 1.;
            }
        }
        if all == 0. {
            return None;
        }
        let rim = if round > 0. { rim / round } else { 0.5 };
        let mut main = Vec::new();
        if strength / all < GREY {
            main.push((0., 0.));
        } else {
            let near = |i: usize| [i + PARTS - 1, i, i + 1].map(|i| i % PARTS);
            let mut first = 0.;
            while main.len() < 3 {
                let much = |i: usize| near(i).iter().map(|i| wheel[*i][0]).sum::<f32>();
                let Some(top) = (0..PARTS).max_by(|a, b| much(*a).total_cmp(&much(*b))) else { break };
                let there = much(top);
                if there <= 0. || there < first * 0.15 {
                    break;
                }
                first = there.max(first);
                let [a, b] = [1, 2].map(|k| near(top).iter().map(|i| wheel[*i][k]).sum::<f32>() / there);
                main.push((a, b));
                // Its neighbours are shades of the same.
                for i in [top + PARTS - 2, top + PARTS - 1, top, top + 1, top + 2] {
                    wheel[i % PARTS] = [0.; 3];
                }
            }
        }
        Some(Tone { main, rim })
    }

    /// For those without a picture, who have a letter on this colour.
    fn plain(c: Color) -> Tone {
        let [light, a, b] = to_lab(c);
        Tone { main: vec![(a, b)], rim: light }
    }
}

/// A colour for the box of each of these, in their order. `spare` helps those whose picture
/// is grey, if there is another grey box already.
fn choose(people: &[(Tone, Color)], bg: Color, accent: Color) -> Vec<Color> {
    let dark = pole(bg) == 0xffff_ffff;
    let ground = to_lab(bg)[0];
    let ends = if dark {
        [ground.max(0.25) + 0.06, ground.max(0.25) + 0.18]
    } else {
        [ground.min(0.96) - 0.05, ground.min(0.96) - 0.16]
    };
    let make = |(a, b): (f32, f32), light: f32, turn: f32| {
        let much = a.hypot(b);
        // Strong enough to be told apart, but weaker than the picture.
        let want = if much < GREY { much } else { (much * 0.75).clamp(0.045, 0.085) };
        let (sin, cos) = turn.to_radians().sin_cos();
        let k = if much > 0. { want / much } else { 0. };
        let (a, b) = ((a * cos - b * sin) * k, (a * sin + b * cos) * k);
        // Nearer to the background if the accent couldn't be seen on it otherwise.
        let at = |i: i32| from_lab([light + (ground - light) * i as f32 / 10., a, b]);
        (0..=10).map(at).find(|c| contrast(accent, *c) >= SEEN).unwrap_or_else(|| at(0))
    };
    let mut taken: Vec<[f32; 3]> = Vec::new();
    let mut out = Vec::new();
    for (tone, spare) in people {
        // Whichever is further from the rim of the picture.
        let [near, far] =
            if (tone.rim - ends[0]).abs() < (tone.rim - ends[1]).abs() { ends } else { [ends[1], ends[0]] };
        let first = tone.main[0];
        let [_, a, b] = to_lab(*spare);
        // Other colours of the picture come before made up ones.
        let picture = tone.main.iter().map(|m| (*m, far, 0.));
        let other = [(first, near, 0.)].into_iter();
        let turned = [30., -30., 60., -60.].into_iter().map(|t| (first, far, t));
        let last = [((a, b), far, 0.), ((a, b), near, 0.)].into_iter();
        let free = |c: [f32; 3]| taken.iter().map(|t| unlike(*t, c)).fold(1., f32::min);
        let mut best: Option<(f32, Color)> = None;
        for (m, light, turn) in picture.chain(other).chain(turned).chain(last) {
            let c = make(m, light, turn);
            let room = free(to_lab(c));
            if best.is_none_or(|b| room > b.0) {
                best = Some((room, c));
            }
            if room >= APART {
                break;
            }
        }
        let c = best.map_or(bg, |b| b.1);
        taken.push(to_lab(c));
        out.push(c);
    }
    out
}

impl App {
    /// Finds a colour for everyone in the call. Comes before the boxes are drawn.
    /// `apart` is for a window of its own.
    pub(super) fn tones_ready(&mut self, apart: bool) {
        if !apart {
            self.voice.tones.faces = HashMap::new();
        }
        let Some(call) = &self.voice.call else { return };
        let (chan, guild) = (call.chan, call.guild);
        let mut who: Vec<Id> = self.d.voices.values().filter(|v| v.channel_id == chan).map(|v| v.user_id).collect();
        who.push(self.d.me.id);
        // Always in the same order, or colours would move from one to the other.
        who.sort_unstable();
        who.dedup();
        self.voice.tones.known.retain(|u, _| who.binary_search(u).is_ok());
        let mut people = Vec::new();
        let mut ids = Vec::new();
        for id in who {
            let spare = self.theme.colors.avatars[(id % 6) as usize];
            let user = if id == self.d.me.id { Some(&self.d.me) } else { self.d.users.get(&id) };
            let url = user.and_then(|u: &User| self.avatar_url(u, guild, 128));
            let Some(url) = url else {
                ids.push(id);
                people.push((Tone::plain(spare), spare));
                continue;
            };
            let from = media_key(&url);
            match self.voice.tones.known.get(&id) {
                Some((f, Known::Tone(t))) if *f == from => {
                    ids.push(id);
                    people.push((t.clone().unwrap_or_else(|| Tone::plain(spare)), spare));
                }
                Some((f, Known::Asked(_))) if *f == from => {}
                _ => {
                    let req = ImgReq { url, w: SIDE, h: SIDE, animate: false };
                    self.voice.tones.known.insert(id, (from, Known::Asked(req.key())));
                    self.net.image(req);
                }
            }
        }
        let c = &self.theme.colors;
        let found = choose(&people, c.bg, c.accent);
        self.voice.tones.boxes = ids.into_iter().zip(found).collect();
    }

    /// A picture has come, maybe one that was asked for here.
    pub fn tone_came(&mut self, key: u64, img: Option<&Decoded>) {
        let mut ours = false;
        for (_, k) in self.voice.tones.known.values_mut() {
            if matches!(k, Known::Asked(n) if *n == key) {
                *k = Known::Tone(match img {
                    Some(Decoded::Still(i)) => Tone::of(i),
                    _ => None,
                });
                ours = true;
            }
        }
        for f in self.voice.tones.faces.values_mut().filter(|f| f.asked == Some(key)) {
            f.asked = None;
            match img {
                Some(Decoded::Still(i)) => f.img = Some(Img { w: i.w, h: i.h, px: i.px.clone(), opaque: i.opaque }),
                _ => f.bad = true,
            }
            ours = true;
        }
        // It can change the colour of others too.
        if let Some(w) = self.watch.as_mut().filter(|w| ours && w.everyone) {
            match &mut w.pop {
                Some(p) => p.all = true,
                None => self.dirty = self.dirty.union(&w.all),
            }
        }
    }

    /// Someone's picture in the window of its own, or their letter until it is there.
    pub(super) fn far_face(&mut self, cv: &mut Canvas, r: Rect, user: &User, guild: Id) {
        let rad = r.w * self.round() / 100;
        let url = self.avatar_url(user, guild, if r.w > 128 { 300 } else { 128 });
        let mut drawn = false;
        if let Some(url) = url {
            let from = media_key(url.split('?').next().unwrap_or(&url));
            let f = self.voice.tones.faces.entry(user.id).or_default();
            if f.from != from {
                *f = Far { from, ..Default::default() };
            }
            // One at a time, or pulling at the window would ask for every size on the way.
            let fits = f.img.as_ref().is_some_and(|i| (i.w as i32, i.h as i32) == (r.w, r.h));
            if !fits && !f.bad && f.asked.is_none() {
                let req = ImgReq { url, w: r.w as u32, h: r.h as u32, animate: false };
                f.asked = Some(req.key());
                self.net.image(req);
            }
            if let Some(i) = &f.img {
                cv.image(r, i, rad);
                drawn = true;
            }
        }
        if !drawn {
            self.icon(cv, r, None, user.display(), user.id, rad);
        }
    }

    /// The colour of someone's box. Plain until their picture is there.
    pub(super) fn tone(&self, user: Id, hot: bool) -> Color {
        let c = &self.theme.colors;
        let own = self.voice.tones.boxes.get(&user).copied();
        let own = own.unwrap_or_else(|| crate::tint::mix(c.bg, c.text, 0.07)) | 0xff00_0000;
        if hot {
            crate::tint::mix(own, pole(own), 0.06)
        } else {
            own
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(f: impl Fn(i32, i32) -> Color) -> Img {
        let n = SIDE as i32;
        Img { w: SIDE, h: SIDE, px: (0..n * n).map(|i| f(i % n, i / n)).collect(), opaque: false }
    }

    fn hue(c: Color) -> f32 {
        let [_, a, b] = to_lab(c);
        b.atan2(a).to_degrees().rem_euclid(360.)
    }

    fn turned(a: Color, b: Color) -> f32 {
        let d = (hue(a) - hue(b)).abs();
        d.min(360. - d)
    }

    #[test]
    fn the_box_has_the_hue_most_of_the_picture_has() {
        // Mostly blue, some orange, and a grey background.
        let t = Tone::of(&picture(|x, y| match (x, y) {
            (8..=23, 6..=21) => 0xff30_50c0,
            (8..=23, 22..=26) => 0xffe0_8020,
            _ => 0xff70_7070,
        }));
        let t = t.unwrap();
        assert_eq!(t.main.len(), 2, "{t:?}");
        let c = choose(&[(t, WHITE)], 0xff0c_0a12, 0xffb3_9df2);
        assert!(turned(c[0], 0xff30_50c0) < 12., "{:x}", c[0]);
    }

    const WHITE: Color = 0xffff_ffff;

    #[test]
    fn grey_and_empty_pictures() {
        let grey = Tone::of(&picture(|x, _| if x < 16 { 0xff20_2020 } else { WHITE })).unwrap();
        assert_eq!(grey.main, [(0., 0.)]);
        assert_eq!(Tone::of(&picture(|_, _| 0)), None);
        // What can be seen through has its real colour, not a darker one.
        let half = Tone::of(&picture(|_, _| 0xa0a0_0000)).unwrap();
        assert!((half.rim - to_lab(0xffff_0000)[0]).abs() < 0.02, "{half:?}");
        // Several grey ones can still be told apart.
        let c = choose(
            &[1, 2, 3].map(|i| (grey.clone(), [0, 0xffb0_4040, 0xff40_b040, 0xff40_40b0][i])),
            0xff0c_0a12,
            WHITE,
        );
        for (a, b) in [(0, 1), (0, 2), (1, 2)] {
            assert!(unlike(to_lab(c[a]), to_lab(c[b])) >= APART, "{c:x?}");
        }
    }

    #[test]
    fn every_theme_tells_boxes_apart_and_keeps_the_accent_in_sight() {
        for name in crate::theme::builtin() {
            let c = crate::theme::load(&name).unwrap().colors;
            // The same blue picture four times, a light, a dark and a red one.
            let of = [0xff30_50c0, 0xff30_50c0, 0xff30_50c0, 0xff30_50c0, 0xffd0_e0ff, 0xff10_1010, 0xffc0_3030];
            let people: Vec<_> = of.iter().enumerate().map(|(i, p)| (Tone::plain(*p), c.avatars[i % 6])).collect();
            let boxes = choose(&people, c.bg, c.accent);
            for (i, a) in boxes.iter().enumerate() {
                assert!(contrast(c.accent, *a) >= SEEN, "{name}: accent on {a:x}");
                assert!(unlike(to_lab(*a), to_lab(c.bg)) >= 0.04, "{name}: {a:x} on the background");
                for b in &boxes[..i] {
                    assert!(unlike(to_lab(*a), to_lab(*b)) >= 0.04, "{name}: {a:x} and {b:x}");
                }
            }
            // The box keeps away from the rim: light on dark, dark on light.
            let light = |p| to_lab(choose(&[(Tone::plain(p), WHITE)], c.bg, c.accent)[0])[0];
            assert!(light(0xff10_1010) >= light(0xfff0_f0f0), "{name}");
        }
    }
}
