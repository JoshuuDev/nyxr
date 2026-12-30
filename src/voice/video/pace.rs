//! When to show each picture of a stream. Pictures leave at even times, but the way here takes
//! longer for some of them, most of all for those that had to be sent twice. All of them wait
//! as long as the slowest usually take, so that they show as evenly as they were made.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How many of the last pictures tell what the way is like: five seconds at 60 a second.
const KNOWN: usize = 300;
/// One in so many may come too late. Waiting for the very slowest would cost everyone else.
const RARE: usize = 40;
/// The longest wait, in microseconds. Beyond that, what is shown would be too old to talk about.
const MOST: i64 = 250_000;
/// How much shorter the wait may get with each picture: this, and one part in so many of what
/// is too much. Nobody sees a stream run a little faster for a second.
const EASE: i64 = 200;
const PART: i64 = 60;
/// The first pictures come in a rush, before the connection has settled. They are forgotten when
/// there are enough others.
const RUSH: usize = 30;
/// A jump of the stream's own clock: something else is being sent.
const JUMP: i64 = 2_000_000;

#[derive(Default)]
pub struct Pace {
    /// When the first picture came, and its own time.
    first: Option<(Instant, i64)>,
    /// How much longer than the first each of the last pictures took, in microseconds.
    took: VecDeque<i64>,
    /// The first ones are still among them.
    fresh: bool,
    sorted: Vec<i64>,
    wait: i64,
}

impl Pace {
    /// When to show a picture that came at `at`. Its own time is in microseconds.
    pub fn due(&mut self, at: Instant, time: i64) -> Instant {
        let since = |(first, began): (Instant, i64)| at.duration_since(first).as_micros() as i64 - (time - began);
        let jumped = |took: i64| self.took.back().is_some_and(|last| (took - last).abs() > JUMP);
        let first = match self.first {
            Some(f) if !jumped(since(f)) => f,
            _ => {
                *self = Pace { first: Some((at, time)), fresh: true, ..Pace::default() };
                (at, time)
            }
        };
        let took = since(first);
        if self.took.len() == KNOWN {
            self.took.pop_front();
        }
        self.took.push_back(took);
        if self.fresh && self.took.len() == 3 * RUSH {
            self.took.drain(..RUSH);
            self.fresh = false;
        }
        self.sorted.clear();
        self.sorted.extend(&self.took);
        self.sorted.sort_unstable();
        let quickest = self.sorted[0];
        let slow = self.sorted[self.sorted.len() - 1 - self.sorted.len() / RARE] - quickest;
        // Longer at once, shorter bit by bit.
        let enough = slow.min(MOST);
        self.wait = enough.max(self.wait - EASE - (self.wait - enough).max(0) / PART);
        // Never long before it came: a picture that is late is shown when it is here.
        let from_first = time - first.1 + quickest + self.wait;
        first.0 + Duration::from_micros(from_first.max(0) as u64)
    }

    /// How long pictures wait now for slower ones.
    pub fn wait(&self) -> Duration {
        Duration::from_micros(self.wait.max(0) as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How uneven a stream of 60 pictures a second is shown, and how long after it was sent, both
    /// in milliseconds. `way` says how long each one takes.
    fn show(n: i64, way: impl Fn(i64) -> i64) -> (f64, f64) {
        let start = Instant::now();
        let (mut p, mut last, mut came) = (Pace::default(), None::<(Instant, i64)>, 0);
        let (mut uneven, mut late, mut count) = (0., 0., 0.);
        for i in 0..n {
            let time = i * 16_667;
            // In order, as they are handed over.
            came = (time + way(i) * 1000).max(came);
            let at = start + Duration::from_micros(came as u64);
            let shown = p.due(at, 5_000_000 + time).max(at);
            if let Some((before, t)) = last.filter(|_| i > n / 2) {
                let gap = (shown - before).as_micros() as f64;
                uneven += (gap - (time - t) as f64).abs() / 1000.;
                late += (shown - start).as_micros() as f64 / 1000. - time as f64 / 1000.;
                count += 1.;
            }
            last = Some((shown, time));
        }
        (uneven / count, late / count)
    }

    #[test]
    fn an_even_way_costs_no_time() {
        let (uneven, late) = show(600, |_| 20);
        assert!(uneven < 0.01 && late < 20.1, "{uneven} {late}");
    }

    #[test]
    fn an_uneven_way_is_hidden() {
        // Every tenth picture is sent again, and takes 60 ms longer.
        let (uneven, late) = show(1200, |i| 20 + if i % 10 == 0 { 60 } else { i * 7 % 5 });
        assert!(uneven < 0.3, "{uneven}");
        assert!((80. ..86.).contains(&late), "{late}");
    }

    #[test]
    fn it_waits_less_again_when_the_way_gets_better() {
        let (_, late) = show(3000, |i| if i < 600 && i % 9 == 0 { 120 } else { 20 });
        assert!(late < 25., "{late}");
    }

    #[test]
    fn a_rush_at_the_beginning_is_soon_forgotten() {
        let start = Instant::now();
        let mut p = Pace::default();
        // Half a second of pictures at once, then evenly.
        for i in 0..300i64 {
            p.due(start + Duration::from_millis((i * 16).max(500) as u64), i * 16_000);
        }
        assert!(p.wait() < Duration::from_millis(15), "{:?}", p.wait());
    }

    #[test]
    fn a_wait_has_a_limit_and_a_new_clock_begins_anew() {
        let start = Instant::now();
        let mut p = Pace::default();
        for i in 0..400i64 {
            let at = start + Duration::from_millis((i * 33 + i % 3 * 900) as u64);
            p.due(at, i * 33_000);
        }
        assert_eq!(p.wait(), Duration::from_micros(MOST as u64));
        let at = start + Duration::from_secs(60);
        assert_eq!(p.due(at, 9_000_000_000), at);
        assert_eq!(p.wait(), Duration::ZERO);
        // Back to a time before the first.
        assert_eq!(p.due(at + Duration::from_secs(1), 5), at + Duration::from_secs(1));
    }

    #[test]
    fn a_still_screen_that_moves_again_is_shown_at_once() {
        let start = Instant::now();
        let mut p = Pace::default();
        for i in 0..100i64 {
            p.due(start + Duration::from_millis(i as u64 * 33), i * 33_000);
        }
        // Nothing for a minute. The clocks have drifted a little.
        let at = start + Duration::from_millis(63_300 + 4);
        assert!(p.due(at, 63_300_000) <= at);
    }
}
