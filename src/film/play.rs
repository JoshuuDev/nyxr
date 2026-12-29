//! Two threads for one movie. This one decodes a little ahead. The other keeps the time:
//! it plays the sound and shows each picture when it is due, so that a picture that takes
//! long to decode is neither seen nor heard.
use super::{Clock, Shared, State};
use crate::net::{Ev, Tx};
use crate::os::{Movie, Sample};
use crate::voice::{Picture, Ports, Speakers, TAIL};
use std::collections::VecDeque;
use std::sync::MutexGuard;
use std::time::{Duration, Instant};

/// How much memory the pictures decoded ahead may take, and how many there are at least and at most.
const ROOM: usize = 24 << 20;
const FEW: usize = 2;
const MANY: usize = 16;
/// Pieces of sound that wait for the player.
const PIECES: usize = 200;
/// A file may have its sound a second or more before the pictures it belongs to. With more
/// samples than this, there are no pictures to wait for.
const HOLD: usize = 4 * 96000;
/// Every ten milliseconds of sound are written a little early. The speakers then set the
/// pace by making us wait now and then, and not by taking sound in bursts.
const STEP: Duration = Duration::from_micros(9980);

/// What is decoded and not played yet.
#[derive(Default)]
pub struct Ahead {
    pictures: VecDeque<(i64, f32, Picture)>,
    sounds: VecDeque<(i64, Vec<f32>)>,
    /// Pictures that were shown, to be used again.
    spare: Vec<Picture>,
    ended: bool,
    /// Counts the jumps, and says where the last one went.
    turn: u32,
    from: i64,
}
impl Ahead {
    fn full(&self) -> bool {
        let one = self.pictures.front().map_or(0, |(_, _, p)| p.w * p.h * 3 / 2);
        self.sounds.len() >= PIECES || self.pictures.len() >= (ROOM / one.max(1)).clamp(FEW, MANY)
    }
    fn jump(&mut self, ms: i64) {
        self.spare.extend(self.pictures.drain(..).map(|p| p.2));
        self.sounds.clear();
        self.ended = false;
        self.turn += 1;
        self.from = ms;
    }
}

pub fn run(mut movie: Movie, ports: Ports, shared: &Shared, tx: &Tx) -> Result<(), ()> {
    shared.state.lock().unwrap().duration = movie.duration;
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().name("film-play".into()).stack_size(crate::os::STACK);
        let player = thread.spawn_scoped(scope, || {
            let played = play(&ports, shared, tx);
            stop(shared);
            played
        });
        let player = player.map_err(|_| ())?;
        let decoded = decode(&mut movie, shared);
        if decoded.is_err() {
            stop(shared);
        }
        let played = player.join().map_err(|_| ())?;
        decoded.and(played)
    })
}

fn stop(shared: &Shared) {
    shared.state.lock().unwrap().stop = true;
    shared.wake.notify_all();
}

fn decode(movie: &mut Movie, shared: &Shared) -> Result<(), ()> {
    let mut samples = vec![];
    loop {
        let mut s = shared.state.lock().unwrap();
        let mut picture = loop {
            if s.stop {
                return Ok(());
            }
            if let Some(ms) = s.seek.take() {
                s.ahead.jump(ms);
                s.ms = ms;
                drop(s);
                shared.wake.notify_all();
                movie.seek(ms)?;
                s = shared.state.lock().unwrap();
            } else if s.ahead.ended || s.ahead.full() {
                s = shared.wake.wait(s).unwrap();
            } else {
                break s.ahead.spare.pop().unwrap_or_default();
            }
        };
        drop(s);
        let sample = movie.next(&mut picture, &mut samples)?;
        if let Sample::Video(ms, _) | Sample::Sound(ms) = sample {
            if !(-86_400_000..=86_400_000).contains(&ms) {
                return Err(());
            }
        }
        let a = &mut shared.state.lock().unwrap().ahead;
        match sample {
            Sample::Video(ms, aspect) => a.pictures.push_back((ms, aspect, picture)),
            Sample::Sound(ms) => {
                a.sounds.push_back((ms, samples.clone()));
                a.spare.push(picture);
            }
            Sample::End => a.ended = true,
        }
        shared.wake.notify_all();
    }
}

/// Waits for news, at most until `t`.
fn until<'a>(shared: &'a Shared, s: MutexGuard<'a, State>, t: Instant) -> MutexGuard<'a, State> {
    shared.wake.wait_timeout(s, t.saturating_duration_since(Instant::now())).unwrap().0
}

fn play(ports: &Ports, shared: &Shared, tx: &Tx) -> Result<(), ()> {
    let mut clock = Clock::default();
    let mut out = None;
    // When the next step of sound is to be written.
    let mut due: Option<Instant> = None;
    let (mut turn, mut tail) = (0, 0);
    // After a jump the first picture is shown at once, also while paused. Sound waits
    // until something is decoded ahead.
    let (mut preview, mut filling) = (true, true);
    let (mut shown, mut heard) = (false, false);
    let mut s = shared.state.lock().unwrap();
    loop {
        if s.stop {
            return Ok(());
        }
        if s.ahead.turn != turn {
            turn = s.ahead.turn;
            clock.seek(s.ahead.from);
            (out, due, tail) = (None, None, 0);
            (preview, filling) = (true, true);
        }
        if s.seek.is_some() || s.paused && !preview {
            if s.paused {
                out = None;
            }
            due = None;
            s = shared.wake.wait(s).unwrap();
            continue;
        }
        let a = &mut s.ahead;
        let mut took = false;
        while clock.samples.len() < 2 * HOLD {
            let Some((ms, data)) = a.sounds.pop_front() else { break };
            clock.append(ms, &data);
            (heard, took) = (true, true);
        }
        while let Some((_, _, p)) = a.pictures.pop_front_if(|p| clock.late(p.0)) {
            a.spare.push(p);
            took = true;
        }
        if took {
            shared.wake.notify_all();
        }
        let next = a.pictures.front().map(|p| p.0);
        let ended = a.ended;
        let ready = ended || a.full();
        if let Some(ms) = next.filter(|ms| preview || *ms < clock.ms) {
            let now = Instant::now();
            let at = due.filter(|_| !preview).map_or(now, |d| d - Duration::from_millis((clock.ms - ms) as u64));
            if now < at {
                s = until(shared, s, at);
                continue;
            }
            let (_, aspect, p) = a.pictures.pop_front().unwrap();
            let old = std::mem::replace(&mut s.picture, p);
            s.ahead.spare.push(old);
            (s.aspect, s.ms) = (aspect, ms.max(0));
            if s.paused {
                // Seeking while paused only asks for a still picture.
                let past = ((ms - clock.ms).max(0) * 96) as usize;
                clock.samples.drain(..past.min(clock.samples.len()));
                clock.ms = clock.ms.max(ms);
            }
            (shown, preview) = (true, false);
            shared.wake.notify_all();
            if !std::mem::replace(&mut s.fresh, true) {
                drop(s);
                tx(Ev::Film);
                s = shared.state.lock().unwrap();
            }
            continue;
        }
        if next.is_some_and(|ms| ms > clock.ms + 10_000) {
            return Err(());
        }
        let over = ended && next.is_none() && clock.samples.is_empty();
        if over && !shown {
            return Err(());
        }
        if s.paused {
            // Only a picture was to come. Where there is none, nothing is waited for, and
            // nothing is heard before it goes on.
            if ready {
                preview = false;
            } else {
                s = shared.wake.wait(s).unwrap();
            }
            continue;
        }
        // Nothing to show yet, or no sound although some may still come.
        let starved = next.is_none() && !ended && clock.samples.len() < HOLD;
        if starved || !ready && (filling || heard && clock.samples.len() < 960) {
            filling |= starved;
            due = None;
            s = shared.wake.wait(s).unwrap();
            continue;
        }
        filling = false;
        let start = *due.get_or_insert_with(Instant::now);
        if Instant::now() < start {
            s = until(shared, s, start);
            continue;
        }
        if over {
            tail += 1;
            if tail > TAIL {
                return Ok(());
            }
        }
        let gain = if s.mute { 0. } else { s.volume as f32 / 100. };
        drop(s);
        if out.is_none() {
            out = Some(Speakers::open(ports).map_err(|_| ())?);
        }
        let mut chunk = [0.; 960];
        for v in &mut chunk {
            *v = gain * clock.samples.pop_front().unwrap_or_default().clamp(-1., 1.);
        }
        out.as_mut().unwrap().write(&chunk).map_err(|_| ())?;
        clock.step();
        let now = Instant::now();
        // The speakers were full, or this thread was late.
        let kept = now < start + Duration::from_millis(3);
        due = Some(if kept { start } else { now } + STEP);
        s = shared.state.lock().unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// Plays 90 pictures at 60 a second with sound that is `early` milliseconds ahead in the file.
    /// Says which pictures were shown.
    fn shows(early: i64) -> Vec<usize> {
        let shared = Arc::new(Shared::default());
        let (send, got) = std::sync::mpsc::channel();
        let tx: Tx = Arc::new(move |_| _ = send.send(()));
        let to = shared.clone();
        let player = std::thread::spawn(move || {
            let r = play(&Ports::test(), &to, &tx);
            stop(&to);
            r
        });
        let feed = shared.clone();
        std::thread::spawn(move || {
            let mut sound = 0;
            for i in 0..90 {
                let ms = i as i64 * 1000 / 60;
                let mut s = feed.state.lock().unwrap();
                while sound <= (ms + early).min(1500) {
                    s.ahead.sounds.push_back((sound, vec![0.1; 1920]));
                    sound += 20;
                }
                while s.ahead.full() && !s.stop {
                    feed.wake.notify_all();
                    s = feed.wake.wait(s).unwrap();
                }
                s.ahead.pictures.push_back((ms, 1., Picture { w: i + 1, h: 1, ..Picture::default() }));
                s.ahead.ended = i == 89;
                drop(s);
                feed.wake.notify_all();
                // Every tenth takes long, as in real files.
                std::thread::sleep(Duration::from_millis(if i % 10 == 9 { 45 } else { 2 }));
            }
        });
        let mut seen = vec![];
        while got.recv().is_ok() {
            let mut s = shared.state.lock().unwrap();
            s.fresh = false;
            seen.push(s.picture.w);
        }
        assert_eq!(player.join().unwrap(), Ok(()));
        seen
    }

    #[test]
    fn slow_pictures_and_early_sound_cost_no_pictures() {
        for early in [0, 1200] {
            let seen = shows(early);
            assert!(seen.is_sorted());
            // On a busy machine some may come and go before we look.
            assert!(seen.len() > 75, "{} of 90 with sound {early} ms early", seen.len());
        }
    }

    #[test]
    fn a_jump_while_paused_to_where_only_sound_is_left_stays_silent() {
        let shared = Shared::default();
        {
            let mut s = shared.state.lock().unwrap();
            s.paused = true;
            s.ahead.jump(500);
            s.ahead.sounds.extend((0..10).map(|i| (500 + 20 * i, vec![0.1; 1920])));
            s.ahead.ended = true;
        }
        std::thread::scope(|scope| {
            let (send, got) = std::sync::mpsc::channel();
            let tx: Tx = Arc::new(move |_| _ = send.send(()));
            let to = &shared;
            let film = scope.spawn(move || play(&Ports::test(), to, &tx));
            // Playing all of that would take 200 ms.
            std::thread::sleep(Duration::from_millis(900));
            assert!(!film.is_finished());
            shared.state.lock().unwrap().paused = false;
            shared.wake.notify_all();
            // Now it plays to the end, which never had a picture.
            assert_eq!(film.join().unwrap(), Err(()));
            assert!(got.try_recv().is_err());
        });
    }

    #[test]
    fn large_pictures_stay_within_their_room() {
        let mut a = Ahead::default();
        while !a.full() {
            a.pictures.push_back((0, 1., Picture { w: 3840, h: 2160, ..Picture::default() }));
        }
        assert!(a.pictures.len() * 3840 * 2160 * 3 / 2 <= ROOM);
    }

    #[test]
    fn a_jump_while_paused_shows_one_picture() {
        let shared = Shared::default();
        {
            let mut s = shared.state.lock().unwrap();
            s.paused = true;
            s.ahead.jump(500);
            for ms in [400, 500, 516] {
                s.ahead.pictures.push_back((ms, 1., Picture { w: ms as usize, h: 1, ..Picture::default() }));
            }
        }
        std::thread::scope(|scope| {
            let (send, got) = std::sync::mpsc::channel();
            let tx: Tx = Arc::new(move |_| _ = send.send(()));
            let to = &shared;
            scope.spawn(move || play(&Ports::test(), to, &tx));
            got.recv().unwrap();
            assert!(got.recv_timeout(Duration::from_millis(100)).is_err());
            assert_eq!(shared.state.lock().unwrap().picture.w, 500);
            stop(&shared);
        });
    }
}
