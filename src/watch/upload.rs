//! The small picture of our own screen that others see before they watch it. Fluxer wants
//! one soon after sharing began and then every few minutes. Like that of the official app
//! it is a plain picture, also when the call itself is encrypted.

use super::*;
use crate::canvas::Canvas;
use crate::net::{enc, Ev, Http};
use crate::voice::Picture;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};

/// How often to look for a first picture, how many times, and how long one stays good.
const FIRST: Duration = Duration::from_secs(1);
const TRIES: u8 = 10;
const AGAIN: Duration = Duration::from_secs(4 * 60);

/// How long one may take, and its removal.
const SEND: Duration = Duration::from_secs(10);
const REMOVE: Duration = Duration::from_secs(3);
/// How long to wait before each try to remove one. Nobody leaves before the second.
const TRY: [u64; 6] = [0, 1, 3, 10, 30, 60];

/// The stream that has a picture at Fluxer, or gets one.
pub struct Sent {
    key: String,
    chan: Id,
    due: Instant,
    /// A new picture was asked for, which takes a moment while the window is hidden.
    asked: bool,
    tries: u8,
    /// Whether one was sent, so that it has to go when the sharing ends.
    there: bool,
}

pub enum Say {
    Show(Vec<u8>),
    /// Remove it, and say when that was tried.
    End(Box<dyn FnOnce() + Send>),
}

/// The removal of a picture that others wait for: Fluxer only takes it from someone who is
/// still in the call.
pub struct Going {
    no: u64,
    until: Instant,
    done: Receiver<()>,
}

/// Sends the pictures of one stream in their order. It has its own thread and keeps the
/// session it began with, so that signing out or another account can't get between.
fn show(http: &Http, token: &str, key: &str, chan: Id, rx: Receiver<Say>) {
    let path = format!("/streams/{}/preview", enc(key));
    let (mut next, mut there) = (None, false);
    while let Some(s) = next.take().or_else(|| rx.recv().ok()) {
        match s {
            Say::Show(photo) => {
                let photo = crate::prefs::base64(&photo);
                let body = json!({"channel_id": chan.to_string(), "thumbnail": photo, "content_type": "image/jpeg"});
                http.once(token, "POST", &path, Some(&body), SEND);
                there = true;
            }
            Say::End(said) => (next, there) = (remove(http, token, &path, said, &rx), false),
        }
    }
    if there {
        remove(http, token, &path, Box::new(|| ()), &rx);
    }
}

/// Gives what came meanwhile. The same stream may be shared again by then, and its new
/// picture takes the place of the old one.
fn remove(http: &Http, token: &str, path: &str, said: Box<dyn FnOnce() + Send>, rx: &Receiver<Say>) -> Option<Say> {
    let mut said = Some(said);
    let mut say = || said.take().map(|said| said());
    for (i, wait) in TRY.into_iter().enumerate() {
        let wait = Duration::from_secs(wait);
        match rx.recv_timeout(wait) {
            Ok(next) => {
                say();
                return Some(next);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => std::thread::sleep(wait),
        }
        let got = http.once(token, "DELETE", path, None, REMOVE);
        let done = got.is_some_and(|s| s != 429 && s < 500);
        if done || i > 0 {
            say();
        }
        if done {
            break;
        }
    }
    None
}

/// A JPEG of it.
fn photo(p: &Picture) -> Option<Vec<u8>> {
    let (w, h) = (p.w as i32, p.h as i32);
    if w < 2 || h < 2 {
        return None;
    }
    let mut buf = vec![0xff00_0000u32; p.w * p.h];
    let r = Rect::new(0, 0, w, h);
    Canvas { buf: &mut buf, w, clip: r }.video(r, p);
    let rgb: Vec<u8> = buf.iter().flat_map(|x| [(x >> 16) as u8, (x >> 8) as u8, *x as u8]).collect();
    let mut out = Vec::new();
    let e = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 70);
    image::ImageEncoder::write_image(e, &rgb, w as u32, h as u32, image::ExtendedColorType::Rgb8).ok()?;
    Some(out)
}

impl App {
    /// The name of our own stream while it should have a picture.
    fn own_stream(&self) -> Option<(String, Id)> {
        let c = self.voice.call.as_ref().filter(|c| c.sharing() && !c.conn.is_empty())?;
        // Settings that can't be read may have said no.
        let wanted = self.cfg.overview.mine && !self.d.prefs.no_previews && !self.cfg.settings_unreadable;
        wanted.then(|| (key(c.guild, c.chan, &c.conn), c.chan))
    }

    pub fn upload_wake(&self) -> Option<Instant> {
        let due = self.voice.sent.as_ref().map(|s| s.due);
        due.into_iter().chain(self.voice.going.as_ref().map(|g| g.until)).min()
    }

    /// Removes the picture. What tells Fluxer that we leave has to come after this, and
    /// waits until it is gone.
    pub fn upload_end(&mut self) {
        if !self.voice.sent.take().is_some_and(|s| s.there) {
            return;
        }
        let Some((_, to)) = &self.voice.sender else { return };
        self.voice.goings += 1;
        let (no, tx) = (self.voice.goings, self.net.tx.clone());
        let (did, done) = channel();
        let said = move || {
            let _ = did.send(());
            tx(Ev::Unshown(no));
        };
        if to.send(Say::End(Box::new(said))).is_ok() {
            self.net.hold();
            self.voice.going = Some(Going { no, until: Instant::now() + REMOVE, done });
        }
    }

    pub fn upload_gone(&mut self, no: u64) {
        if self.voice.going.as_ref().is_some_and(|g| g.no == no) {
            self.voice.going = None;
            self.net.let_go();
        }
    }

    /// The same, before the session or the program ends. This waits for it, but not long.
    pub fn upload_finish(&mut self) {
        self.upload_end();
        if let Some(g) = self.voice.going.take() {
            let _ = g.done.recv_timeout(g.until.saturating_duration_since(Instant::now()));
            self.net.let_go();
        }
    }

    pub fn upload_tick(&mut self, now: Instant) {
        if let Some(no) = self.voice.going.as_ref().filter(|g| g.until <= now).map(|g| g.no) {
            self.upload_gone(no);
        }
        if self.voice.call.is_none() {
            // It ends once it is done.
            self.voice.sender = None;
        }
        let own = self.own_stream();
        if self.voice.sent.as_ref().map(|s| &s.key) != own.as_ref().map(|o| &o.0) {
            self.upload_end();
            let new = |(key, chan)| Sent { key, chan, due: now + FIRST, asked: false, tries: 0, there: false };
            self.voice.sent = own.map(new);
        }
        let Some(s) = self.voice.sent.as_mut().filter(|s| s.due <= now) else { return };
        let Some(own) = self.voice.call.as_ref().and_then(|c| c.own_screen()) else {
            s.due = now + FIRST;
            return;
        };
        if !s.asked {
            own.drawn();
            (s.asked, s.due) = (true, now + FIRST);
            return;
        }
        let picture = photo(&own.pic.lock().unwrap());
        s.asked = false;
        let Some(photo) = picture else {
            s.tries = s.tries.saturating_add(1);
            s.due = now + if s.tries < TRIES { FIRST } else { AGAIN };
            return;
        };
        (s.there, s.due) = (true, now + AGAIN);
        if self.voice.sender.as_ref().is_none_or(|t| t.0 != s.key) {
            let (to, rx) = channel();
            let (http, token) = (self.net.http.clone(), self.net.http.token());
            let (key, chan) = (s.key.clone(), s.chan);
            crate::net::spawn("preview", move || show(&http, &token, &key, chan, rx));
            self.voice.sender = Some((s.key.clone(), to));
        }
        if let Some((_, to)) = &self.voice.sender {
            let _ = to.send(Say::Show(photo));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_is_a_small_jpeg() {
        assert!(photo(&Picture::default()).is_none());
        let jpeg = photo(&Picture::sample(480, 270)).unwrap();
        assert!(jpeg.starts_with(&[0xff, 0xd8]) && jpeg.len() < 200_000, "{}", jpeg.len());
        let (img, ..) = crate::attach::shrink(&jpeg, 640, 360).unwrap();
        assert_eq!((img.w, img.h), (480, 270));
    }
}
