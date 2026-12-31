//! How loud each voice was in the last second and a half, drawn behind the picture of its
//! owner. The newest is beside the picture and moves outwards. It only runs while someone
//! talks and the overview is in sight.

use super::*;
use std::collections::HashMap;

/// How many steps are kept, and how long each is.
const STEPS: usize = 30;
const EACH: Duration = Duration::from_millis(50);

#[derive(Default)]
pub struct Graph {
    voices: HashMap<Id, [f32; STEPS]>,
    at: Option<Instant>,
}

/// How high something this loud stands: nothing below -50 dB, all of it from -12 dB.
fn high(level: f32) -> f32 {
    ((20. * level.max(1e-6).log10() + 50.) / 38.).clamp(0., 1.)
}

impl Graph {
    fn push(&mut self, now: &[(Id, f32)]) {
        for (user, level) in now {
            if *level > 0. {
                self.voices.entry(*user).or_insert([0.; STEPS]);
            }
        }
        for (user, steps) in &mut self.voices {
            // Several devices of someone count as the loudest of them.
            let level = now.iter().filter(|n| n.0 == *user).fold(0f32, |m, n| m.max(high(n.1)));
            let fall = steps[0] * 0.55;
            steps.rotate_right(1);
            steps[0] = level.max(if fall < 0.03 { 0. } else { fall });
        }
        self.voices.retain(|_, s| s.iter().any(|h| *h > 0.));
    }
}

impl App {
    /// Whether there is anywhere to draw it.
    fn graph_on(&self, w: &Watch) -> bool {
        let hidden = w.pop.as_ref().map_or(self.voice.hidden, |p| p.hidden);
        self.cfg.overview.graph && w.everyone && w.painted && !hidden && !self.reduced()
    }

    /// Lets it run while someone talks.
    pub(super) fn graph_start(&mut self, w: &Watch) {
        if self.voice.graph.at.is_none() && !self.voice.talking.is_empty() && self.graph_on(w) {
            self.voice.graph.at = Some(Instant::now() + EACH);
        }
    }

    pub fn graph_wake(&self) -> Option<Instant> {
        self.voice.graph.at
    }

    pub fn graph_tick(&mut self, now: Instant) {
        if self.voice.graph.at.is_none_or(|t| t > now) {
            return;
        }
        let on = self.watch.as_ref().is_some_and(|w| self.graph_on(w));
        if !on {
            self.voice.graph = Graph::default();
            return;
        }
        // Without a real call, as in tests, whoever talks is about as loud as people are.
        let me = self.d.me.id;
        let levels = match self.sound() {
            Some(call) => call.levels().into_iter().map(|(u, l)| (if u == 0 { me } else { u }, l)).collect(),
            None => self.voice.talking.iter().map(|u| (*u, 0.05)).collect::<Vec<_>>(),
        };
        self.graph_dirty();
        self.voice.graph.push(&levels);
        self.graph_dirty();
        let goes_on = !self.voice.talking.is_empty() || !self.voice.graph.voices.is_empty();
        self.voice.graph.at = goes_on.then_some(now + EACH);
    }

    /// Only the boxes it is drawn in cost anything.
    fn graph_dirty(&mut self) {
        let Some(w) = &mut self.watch else { return };
        let moves = |t: &Arc<Screen>| t.portrait && !t.offer && self.voice.graph.voices.contains_key(&t.user);
        let mut area = Rect::default();
        if w.grid {
            for (_, r) in w.shown().iter().zip(&w.cells).filter(|(t, _)| moves(t)) {
                area = area.union(r);
            }
        } else if moves(&w.screen) {
            area = w.area;
        }
        if area.empty() {
            return;
        }
        match &mut w.pop {
            Some(p) => p.dirty = p.dirty.union(&area),
            None => self.dirty = self.dirty.union(&area),
        }
    }

    /// Draws it in `r`, beside the picture `face`.
    pub(super) fn graph_view(&self, cv: &mut Canvas, r: Rect, face: Rect, user: Id) {
        let Some(steps) = self.voice.graph.voices.get(&user).filter(|_| self.cfg.overview.graph) else { return };
        let (bar, step) = (self.px(3.).max(1), self.px(7.).max(2));
        let (x, y) = (face.x + face.w / 2, face.y + face.h / 2);
        let most = ((y - r.y).min(r.bottom() - y) - self.px(6.)) * 2;
        let from = face.w / 2 - step;
        let fits = ((r.w / 2 - from - self.px(6.)) / step).max(0) as usize;
        let n = fits.min(STEPS);
        for (i, h) in steps.iter().take(n).enumerate().filter(|(_, h)| **h > 0.) {
            // It fades towards the sides.
            let left = 1. - i as f32 / n as f32;
            let tall = ((h * (0.45 + 0.55 * left) * most as f32) as i32).max(bar);
            let col = with_alpha(self.theme.colors.accent, (30. + 170. * left) as u8);
            let off = from + i as i32 * step;
            for x in [x - off - bar, x + off] {
                cv.rrect(Rect::new(x, y - tall / 2, bar, tall), bar / 2, col);
            }
        }
    }

    /// For scripts: these people have been talking for a while, up and down.
    pub fn graph_pretend(&mut self, who: &[Id]) {
        for (n, u) in who.iter().enumerate() {
            let wave =
                |i: usize| 0.35 + 0.3 * ((i + n * 5) as f32 * 0.9).sin() + 0.3 * ((i * (n + 2)) as f32 * 0.37).cos();
            self.voice.graph.voices.insert(*u, std::array::from_fn(|i| wave(i).clamp(0.05, 1.)));
        }
        self.voice.graph.at = None;
        self.graph_dirty();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_ends_it() {
        let mut g = Graph::default();
        g.push(&[(1, 0.2), (2, 0.), (1, 0.01)]);
        assert_eq!(g.voices.len(), 1);
        assert_eq!(g.voices[&1][0], high(0.2));
        let mut steps = 0;
        while !g.voices.is_empty() {
            g.push(&[(1, 0.)]);
            steps += 1;
            assert!(steps < STEPS + 12, "it never ends");
        }
    }

    #[test]
    fn heights_go_with_loudness() {
        assert_eq!((high(0.), high(0.003), high(1.)), (0., 0., 1.));
        assert!(high(0.01) < high(0.05) && high(0.05) < high(0.2));
    }
}
