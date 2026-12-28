//! What an animation is read from: the frames of a GIF or a WebP, or a short film
//! without its sound. Many sites and Fluxer itself keep GIFs as such films.

use super::{delay, fit, frames, Img, Source};
use crate::canvas::{Canvas, Rect};
use crate::film;
use crate::os::{Movie, Sample};
use crate::voice::Picture;
use image::Frames;
use std::io::Read;
use std::time::Duration;

/// The largest film that plays like a GIF. It is in memory while it moves.
pub(super) const FILE: u64 = 8 << 20;
/// Full HD, with the lines that decoders add.
const PIXELS: usize = 1920 * 1088;
/// Frames closer together than this many milliseconds are left out.
const CLOSE: i64 = 25;

/// Whether a file is a film, going by how it starts.
pub(super) fn is_film(b: &[u8]) -> bool {
    b.starts_with(b"\x1aE\xdf\xa3") || b.get(4..8).is_some_and(|k| matches!(k, b"ftyp" | b"moov" | b"mdat" | b"wide"))
}

pub(super) enum Reel {
    Frames(Frames<'static>),
    Film(Box<Film>),
}

pub(super) struct Film {
    movie: Movie,
    size: (u32, u32),
    room: Picture,
    /// Already scaled, waiting for the next one to say how long it stays.
    held: Option<(Img, i64)>,
    wait: Duration,
}

impl Reel {
    pub fn open(file: &Source, size: (u32, u32)) -> Option<Self> {
        let mut start = [0; 8];
        file.open().read_exact(&mut start).ok()?;
        if !is_film(&start) {
            return frames(file).map(Self::Frames);
        }
        let mut bytes = Vec::new();
        file.open().read_to_end(&mut bytes).ok()?;
        let movie = Movie::open(film::Source::whole(bytes)).ok()?;
        let mut film = Film { movie, size, room: Picture::default(), held: None, wait: Duration::from_millis(100) };
        film.held = film.read(i64::MIN);
        film.held.is_some().then(|| Self::Film(Box::new(film)))
    }

    /// Goes past the first frame that can be read.
    pub fn skip(&mut self) -> Option<()> {
        match self {
            // A broken file can give the same error without an end.
            Self::Frames(all) => all.by_ref().take(9).find_map(Result::ok).map(drop),
            Self::Film(f) => f.next().map(drop),
        }
    }

    /// The next frame at its size, and how long it stays. None at the end or at damage.
    pub fn next(&mut self, (w, h): (u32, u32)) -> Option<(Img, Duration)> {
        match self {
            Self::Frames(all) => all.next()?.ok().map(|f| (fit(f.buffer(), w, h), delay(&f))),
            Self::Film(f) => f.next(),
        }
    }
}

impl Film {
    /// How many pixels a picture has in the file.
    pub fn area(&self) -> u64 {
        (self.room.w * self.room.h) as u64
    }

    fn next(&mut self) -> Option<(Img, Duration)> {
        let (img, at) = self.held.take()?;
        self.held = self.read(at.saturating_add(CLOSE));
        if let Some((_, then)) = self.held {
            self.wait = Duration::from_millis((then - at).clamp(CLOSE, 10_000) as u64);
        }
        Some((img, self.wait))
    }

    /// The first picture from a time on.
    fn read(&mut self, from: i64) -> Option<(Img, i64)> {
        let mut sound = Vec::new();
        loop {
            match self.movie.next(&mut self.room, &mut sound).ok()? {
                Sample::Video(at, _) if at >= from => {
                    if self.room.w * self.room.h > PIXELS {
                        return None;
                    }
                    let (w, h) = self.size;
                    let mut px = vec![0; w as usize * h as usize];
                    let all = Rect::new(0, 0, w as i32, h as i32);
                    Canvas { buf: &mut px, w: w as i32, clip: all }.video(all, &self.room);
                    px.iter_mut().for_each(|p| *p |= 0xff00_0000);
                    return Some((Img { w, h, px }, at));
                }
                Sample::End => return None,
                _ => {}
            }
        }
    }
}
