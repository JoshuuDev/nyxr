//! The small picture of our own screen that others see before they watch it. Fluxer wants
//! one soon after sharing began and then every few minutes. Like that of the official app
//! it is a plain picture, also when the call itself is encrypted.

use super::*;
use crate::canvas::Canvas;
use crate::net::enc;
use crate::voice::Picture;

/// How often to look for a first picture, how many times, and how long one stays good.
const FIRST: Duration = Duration::from_secs(1);
const TRIES: u8 = 10;
const AGAIN: Duration = Duration::from_secs(4 * 60);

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
        self.cfg.overview.mine.then(|| (key(c.guild, c.chan, &c.conn), c.chan))
    }

    pub fn upload_wake(&self) -> Option<Instant> {
        self.voice.sent.as_ref().map(|s| s.due)
    }

    pub fn upload_tick(&mut self, now: Instant) {
        let own = self.own_stream();
        if self.voice.sent.as_ref().map(|s| &s.key) != own.as_ref().map(|o| &o.0) {
            if let Some(old) = self.voice.sent.take().filter(|s| s.there) {
                let path = format!("/streams/{}/preview", enc(&old.key));
                self.net.job(move |h| {
                    let _ = h.call("DELETE", &path, None);
                    None
                });
            }
            let new = |(key, chan)| Sent { key, chan, due: now + FIRST, asked: false, tries: 0, there: false };
            self.voice.sent = own.map(new);
        }
        let Some(s) = self.voice.sent.as_mut().filter(|s| s.due <= now) else { return };
        let Some(own) = self.voice.call.as_ref().and_then(|c| c.own_screen()) else { return };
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
        let path = format!("/streams/{}/preview", enc(&s.key));
        let chan = s.chan.to_string();
        // In the same line as its removal, so that it can't come after that.
        self.net.job(move |h| {
            let body =
                json!({"channel_id": chan, "thumbnail": crate::prefs::base64(&photo), "content_type": "image/jpeg"});
            if let Err(e) = h.call("POST", &path, Some(body)) {
                crate::trace::note(|| format!("stream preview: {e}"));
            }
            None
        });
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
