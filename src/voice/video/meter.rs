//! How many pictures of a stream are shown each second, as it changes.

use std::time::{Duration, Instant};

/// How long pictures are counted before it is said. The first time it is enough to be about right.
const FIRST: Duration = Duration::from_secs(1);
const SPAN: Duration = Duration::from_secs(2);
/// Nothing new for this long: the screen stands still, and there is nothing to count.
const STILL: Duration = Duration::from_millis(1500);

#[derive(Default)]
pub struct Meter {
    /// When counting began, how many came since, and when the last did.
    count: Option<(Instant, u32, Instant)>,
    /// Something was said since it last stood still.
    said: bool,
}

/// A stream of 60 is counted as 59 one second and 61 the next. That is no news.
fn usual(rate: f32) -> u32 {
    let near = |u: &u32| (rate - *u as f32).abs() <= *u as f32 / 25.;
    [15, 30, 60, 120].into_iter().find(near).unwrap_or(rate.round() as u32)
}

impl Meter {
    /// There is another picture. Says how many a second there are, every other second.
    pub fn seen(&mut self, now: Instant) -> Option<u32> {
        let Some((began, n, last)) = &mut self.count else {
            self.count = Some((now, 0, now));
            return None;
        };
        (*n, *last) = (*n + 1, now);
        let took = now - *began;
        if took < if self.said { SPAN } else { FIRST } {
            return None;
        }
        let rate = usual(*n as f32 / took.as_secs_f32());
        *self = Meter { count: Some((now, 0, now)), said: true };
        Some(rate)
    }

    /// How long until the screen counts as still. It costs nothing when it already does.
    pub fn left(&self, now: Instant) -> Duration {
        self.count.map_or(Duration::MAX, |(_, _, last)| (last + STILL).saturating_duration_since(now))
    }

    /// Whether it has just come to stand still.
    pub fn stops(&mut self, now: Instant) -> bool {
        let stops = self.left(now).is_zero();
        if stops {
            *self = Meter::default();
        }
        stops
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is said while pictures come this many milliseconds apart.
    fn said(m: &mut Meter, from: Instant, gaps: impl Iterator<Item = u64>) -> (Vec<u32>, Instant) {
        let mut now = from;
        let mut all = vec![];
        for gap in gaps {
            now += Duration::from_millis(gap);
            all.extend(m.seen(now));
        }
        (all, now)
    }

    #[test]
    fn it_follows_a_stream_that_gets_worse_and_better() {
        let mut m = Meter::default();
        let (v, now) = said(&mut m, Instant::now(), [16, 17, 17].into_iter().cycle().take(320));
        assert_eq!(v, [60, 60, 60]);
        let (v, now) = said(&mut m, now, [50].into_iter().cycle().take(90));
        assert_eq!(v.last(), Some(&20));
        let (v, _) = said(&mut m, now, [33, 33, 34].into_iter().cycle().take(150));
        assert_eq!(v.last(), Some(&30));
    }

    #[test]
    fn one_more_or_less_is_no_news_but_other_rates_are_exact() {
        assert_eq!([58.2, 61., 29.4, 24., 25., 50., 45.4].map(usual), [60, 60, 30, 24, 25, 50, 45]);
    }

    #[test]
    fn a_still_screen_has_no_rate_and_wakes_nobody() {
        let mut m = Meter::default();
        let (_, now) = said(&mut m, Instant::now(), [20; 60].into_iter());
        assert!(!m.stops(now + STILL / 2));
        assert_eq!(m.left(now), STILL);
        assert!(m.stops(now + STILL));
        assert!(!m.stops(now + STILL) && m.left(now + STILL) == Duration::MAX);
        // The time it stood still doesn't count when it moves again.
        let (v, _) = said(&mut m, now + STILL * 9, [20; 51].into_iter());
        assert_eq!(v, [50]);
    }
}
