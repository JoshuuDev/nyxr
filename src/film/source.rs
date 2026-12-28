//! Seekable, bounded input. A thread loads ahead of the player, so that waiting for the
//! server is neither seen nor heard. A server ignoring Range is read sequentially,
//! restarting only if a backwards seek leaves what is kept.
use super::Shared;
use crate::net::{spawn, Http};
use std::collections::VecDeque;
use std::io::Read;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const LIMIT: usize = 2 << 30;
/// What is loaded before the player needs it, and what stays after that.
const AHEAD: usize = 8 << 20;
const BEHIND: usize = 1 << 20;
/// Each request takes a moment to be answered. The first ones are small, because a movie
/// is looked at in a few places before it starts. They grow while it is read on.
const FEW: usize = 512 << 10;
const MANY: usize = 16 << 20;
const CHUNK: usize = 64 << 10;

/// The part of the file that is in memory.
#[derive(Default)]
struct Kept {
    bytes: VecDeque<u8>,
    start: usize,
    pos: usize,
    len: Option<usize>,
    ranges: bool,
    /// The player went to where nothing is loaded.
    moved: bool,
    failed: bool,
    stop: bool,
}
impl Kept {
    fn next(&self) -> usize {
        self.start + self.bytes.len()
    }
    fn end(&self) -> usize {
        self.len.unwrap_or(LIMIT)
    }
    /// Starts over at the player's place, or at the beginning if that is all the server can do.
    fn restart(&mut self) {
        self.start = if self.ranges { self.pos } else { 0 };
        self.bytes.clear();
    }
}

#[derive(Default)]
struct Line {
    kept: Mutex<Kept>,
    wake: Condvar,
}

pub struct Source {
    line: Arc<Line>,
    shared: Arc<Shared>,
}
impl Drop for Source {
    fn drop(&mut self) {
        self.line.kept.lock().unwrap().stop = true;
        self.line.wake.notify_all();
    }
}

struct Loader {
    http: Arc<Http>,
    url: String,
    line: Arc<Line>,
    reader: Option<Box<dyn Read + Send>>,
    /// Where the reader is, and where what was asked for ends.
    at: usize,
    end: usize,
    size: usize,
    requests: usize,
}

fn number(n: &str) -> Result<usize, ()> {
    n.parse().map_err(|_| ())
}
fn range(s: &str, at: usize, length: Option<usize>, most: usize) -> Result<(usize, usize), ()> {
    let (a, b) = s.strip_prefix("bytes ").and_then(|s| s.split_once('/')).ok_or(())?;
    let (lo, hi) = a.split_once('-').ok_or(())?;
    let end = number(hi)?.checked_add(1).ok_or(())?;
    let total = number(b)?;
    if number(lo)? != at
        || end <= at
        || end > total
        || total > LIMIT
        || end - at > most
        || length.is_some_and(|n| n != end - at)
    {
        return Err(());
    }
    Ok((end, total))
}

impl Loader {
    /// Says how long the file is, if the server does, and whether it can start anywhere.
    fn request(&mut self, at: usize) -> Result<(Option<usize>, bool), ()> {
        self.requests += 1;
        if self.requests > 8192 {
            return Err(());
        }
        self.reader = None;
        let r = self.http.media_request(&self.url, Some((at, at + self.size - 1))).map_err(|_| ())?;
        let header = |k: &str| r.headers().get(k).and_then(|h| h.to_str().ok());
        let n = header("content-length").map(number).transpose()?;
        let (end, len, ranges) = match r.status().as_u16() {
            206 => {
                let (end, len) = range(header("content-range").ok_or(())?, at, n, self.size)?;
                (end, Some(len), true)
            }
            200 if at == 0 => (n.unwrap_or(LIMIT), n, false),
            _ => return Err(()),
        };
        if end > LIMIT {
            return Err(());
        }
        (self.at, self.end) = (at, end);
        self.reader = Some(Box::new(r.into_body().into_reader()));
        Ok((len, ranges))
    }

    /// Waits until something is missing and says where.
    fn wanted(&mut self) -> Option<(usize, Option<usize>)> {
        let mut k = self.line.kept.lock().unwrap();
        loop {
            if k.stop {
                return None;
            }
            if std::mem::take(&mut k.moved) {
                (self.reader, self.size) = (None, FEW);
            }
            let next = k.next();
            if next < k.end() && next < k.pos + AHEAD {
                return Some((next, k.len));
            }
            k = self.line.wake.wait(k).unwrap();
        }
    }

    /// The next bytes from `at`, none at the end of a file of unknown length.
    fn read(&mut self, at: usize, len: Option<usize>, chunk: &mut [u8]) -> Result<usize, ()> {
        if self.reader.is_none() || self.at != at || at == self.end {
            if self.reader.is_some() && self.at == at {
                self.size = (self.size * 2).min(MANY);
            }
            if self.request(at)?.0 != len {
                return Err(());
            }
        }
        let most = chunk.len().min(self.end - at);
        let n = self.reader.as_mut().ok_or(())?.read(&mut chunk[..most]).map_err(|_| ())?;
        self.at += n;
        (n > 0 || len.is_none()).then_some(n).ok_or(())
    }

    fn run(mut self) {
        let line = self.line.clone();
        let mut chunk = vec![0; CHUNK];
        let mut misses = 0;
        while let Some((at, len)) = self.wanted() {
            let got = self.read(at, len, &mut chunk);
            if got.is_err() {
                // The server may have hung up during a long pause, or the line is bad.
                (self.reader, self.size) = (None, FEW);
                misses += 1;
                std::thread::sleep(Duration::from_millis(200));
            }
            let mut k = line.kept.lock().unwrap();
            if k.moved || k.stop {
                continue;
            }
            match got {
                Ok(0) => k.len = Some(at),
                Ok(n) => {
                    misses = 0;
                    // What is no longer needed goes first, or it takes twice the memory from then on.
                    let old = k.pos.saturating_sub(BEHIND).saturating_sub(k.start).min(k.bytes.len());
                    k.bytes.drain(..old);
                    k.start += old;
                    k.bytes.extend(&chunk[..n]);
                }
                Err(()) if misses > 3 => k.failed = true,
                Err(()) if !k.ranges => k.restart(),
                Err(()) => {}
            }
            line.wake.notify_all();
            if k.failed {
                return;
            }
        }
    }
}

impl Source {
    pub(super) fn fetch(http: Arc<Http>, url: String, shared: Arc<Shared>) -> Result<Self, ()> {
        let line = Arc::new(Line::default());
        let mut l = Loader { http, url, line: line.clone(), reader: None, at: 0, end: 0, size: FEW, requests: 0 };
        let (len, ranges) = l.request(0)?;
        {
            let mut k = line.kept.lock().unwrap();
            (k.len, k.ranges) = (len, ranges);
            let most = k.end().min(AHEAD + BEHIND + CHUNK);
            k.bytes.reserve_exact(most);
        }
        spawn("film-load", move || l.run());
        Ok(Self { line, shared })
    }
    /// A file that is in memory as a whole.
    pub fn whole(bytes: Vec<u8>) -> Self {
        let kept = Kept { len: Some(bytes.len()), bytes: bytes.into(), ..Kept::default() };
        let line = Line { kept: Mutex::new(kept), wake: Condvar::new() };
        Self { line: Arc::new(line), shared: Arc::default() }
    }
    #[cfg(test)]
    pub fn test(bytes: &[u8]) -> Self {
        Self::whole(bytes.to_vec())
    }
    pub fn exact(&mut self, mut b: &mut [u8]) -> Result<(), ()> {
        while !b.is_empty() {
            let n = self.read(b)?;
            if n == 0 {
                return Err(());
            }
            b = &mut b[n..];
        }
        Ok(())
    }
    pub fn read(&mut self, b: &mut [u8]) -> Result<usize, ()> {
        let mut k = self.line.kept.lock().unwrap();
        loop {
            if self.shared.state.lock().unwrap().stop {
                return Err(());
            }
            if k.pos >= k.end() {
                return Ok(0);
            }
            if (k.start..k.next()).contains(&k.pos) {
                let at = k.pos - k.start;
                let (front, back) = k.bytes.as_slices();
                let from = front.get(at..).filter(|f| !f.is_empty()).unwrap_or_else(|| &back[at - front.len()..]);
                let n = b.len().min(from.len());
                b[..n].copy_from_slice(&from[..n]);
                k.pos += n;
                self.line.wake.notify_all();
                return Ok(n);
            }
            if k.failed {
                return Err(());
            }
            // A short way ahead, what is on its way arrives sooner than a new answer.
            if k.pos < k.start || k.ranges && k.pos > k.next() + FEW {
                k.restart();
                k.moved = true;
            }
            self.line.wake.notify_all();
            // Closing the movie doesn't wake this.
            k = self.line.wake.wait_timeout(k, Duration::from_millis(100)).unwrap().0;
        }
    }
    pub fn seek(&mut self, n: i64, how: i32) -> Result<i64, ()> {
        let mut k = self.line.kept.lock().unwrap();
        let base = match how {
            0 => 0,
            1 => k.pos as i64,
            2 => k.len.ok_or(())? as i64,
            65536 => return Ok(k.len.ok_or(())? as i64),
            _ => return Err(()),
        };
        let pos = base.checked_add(n).ok_or(())?;
        if !(0..=k.end() as i64).contains(&pos) {
            return Err(());
        }
        k.pos = pos as usize;
        Ok(pos)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges_must_describe_the_requested_bytes() {
        assert_eq!(range("bytes 8-11/16", 8, Some(4), 4), Ok((12, 16)));
        assert!(range("bytes 8-11/16", 8, Some(4), 3).is_err());
        for bad in [
            "bytes 0-11/16",
            "bytes 8-7/16",
            "bytes 8-16/16",
            "bytes 8-11/*",
            "bytes 8-10/16",
            "bytes 8-11/99999999999",
        ] {
            assert!(range(bad, 8, Some(4), FEW).is_err());
        }
    }
    /// Where each request starts and how much it is for.
    type Asked = Arc<Mutex<Vec<(usize, usize)>>>;

    /// Serves some bytes and notes what was asked for.
    /// With `hangs`, every other answer ends halfway.
    fn serve(body: Vec<u8>, ranges: bool, hangs: bool) -> (Source, Asked) {
        use std::io::Write;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let host = format!("http://{}", l.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(vec![]));
        let log = seen.clone();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let (mut request, mut b) = (vec![], [0; 1024]);
                while !request.ends_with(b"\r\n\r\n") {
                    let n = s.read(&mut b).unwrap();
                    request.extend(&b[..n]);
                }
                let request = String::from_utf8(request).unwrap().to_lowercase();
                let asked = request.split_once("range: bytes=").unwrap().1.lines().next().unwrap();
                let (lo, hi) = asked.split_once('-').unwrap();
                let (lo, hi) = (number(lo).unwrap(), number(hi).unwrap() + 1);
                let count = log.lock().unwrap().len();
                log.lock().unwrap().push((lo, hi - lo));
                let (lo, hi) = if ranges { (lo, hi.min(body.len())) } else { (0, body.len()) };
                let head = if ranges {
                    format!("206 Partial Content\r\nContent-Range: bytes {lo}-{}/{}", hi - 1, body.len())
                } else {
                    "200 OK".into()
                };
                let _ = write!(s, "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", hi - lo);
                let end = if hangs && count % 2 == 0 { lo + (hi - lo) / 2 } else { hi };
                let _ = s.write_all(&body[lo..end]);
            }
        });
        let url = format!("{host}/film");
        // Without HTTPS, media may only come from the server itself.
        let http = crate::net::fake(host).0.http.clone();
        (Source::fetch(http, url, Arc::default()).unwrap(), seen)
    }
    fn film() -> Vec<u8> {
        (0..5 << 20).map(|i: usize| (i * 7 + i / 251) as u8).collect()
    }
    fn part(s: &mut Source, at: usize, n: usize) -> Vec<u8> {
        s.seek(at as i64, 0).unwrap();
        let mut b = vec![0; n];
        s.exact(&mut b).unwrap();
        b
    }

    #[test]
    fn requests_grow_until_the_player_goes_elsewhere() {
        let body = film();
        let (mut s, seen) = serve(body.clone(), true, false);
        assert!(part(&mut s, 0, body.len()) == body);
        assert_eq!(s.read(&mut [0; 8]), Ok(0));
        assert_eq!(*seen.lock().unwrap(), [(0, FEW), (FEW, 2 * FEW), (3 * FEW, 4 * FEW), (7 * FEW, 8 * FEW)]);
        // A little way back is still there.
        let near = body.len() - BEHIND;
        assert!(part(&mut s, near, 5000) == body[near..][..5000]);
        assert_eq!(seen.lock().unwrap().len(), 4);
        // A slow player leaves all of it in memory, because nothing more is loaded.
        {
            let mut k = s.line.kept.lock().unwrap();
            let old = near - k.start;
            k.bytes.drain(..old);
            k.start = near;
        }
        assert!(part(&mut s, 1000, 5000) == body[1000..][..5000]);
        assert_eq!(seen.lock().unwrap()[4], (1000, FEW));
    }

    #[test]
    fn no_more_than_a_few_seconds_stay_in_memory() {
        let body = vec![7; 24 << 20];
        let (mut s, _) = serve(body, true, false);
        for at in [0, 12 << 20] {
            part(&mut s, at, 2 << 20);
            let full = || s.line.kept.lock().unwrap().next() >= at + (2 << 20) + AHEAD;
            for _ in 0..500 {
                if full() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(full(), "it loads ahead");
            let k = s.line.kept.lock().unwrap();
            assert!(k.bytes.len() <= AHEAD + BEHIND + CHUNK && k.bytes.capacity() <= AHEAD + BEHIND + CHUNK);
        }
    }

    #[test]
    fn it_takes_no_more_memory_while_a_movie_plays_on() {
        let body = vec![7; 24 << 20];
        let (mut s, _) = serve(body, true, false);
        for i in 0..40 {
            let at = i * 100_000;
            part(&mut s, at, 100_000);
            for _ in 0..500 {
                if s.line.kept.lock().unwrap().next() >= at + 100_000 + AHEAD {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let room = s.line.kept.lock().unwrap().bytes.capacity();
            assert!(room <= AHEAD + BEHIND + CHUNK, "{room} after {i}");
        }
    }

    #[test]
    fn a_server_without_ranges_is_read_from_the_start() {
        let body = film();
        let (mut s, seen) = serve(body.clone(), false, false);
        let far = 4 << 20;
        assert!(part(&mut s, far, 5000) == body[far..][..5000]);
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert!(part(&mut s, 1000, 5000) == body[1000..][..5000]);
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[test]
    fn a_line_that_drops_is_taken_up_again() {
        let body = film();
        let (mut s, seen) = serve(body.clone(), true, true);
        assert!(part(&mut s, 0, body.len()) == body);
        assert!(seen.lock().unwrap().len() > 4);
    }

    #[test]
    fn closing_a_movie_ends_a_wait() {
        let mut s = Source::test(b"abc");
        s.line.kept.lock().unwrap().len = Some(9);
        s.seek(5, 0).unwrap();
        s.shared.state.lock().unwrap().stop = true;
        assert!(s.read(&mut [0; 2]).is_err());
    }

    #[test]
    fn bounded_seeks() {
        let mut s = Source::test(b"abcdef");
        assert_eq!(s.seek(0, 65536), Ok(6));
        assert_eq!(s.seek(-2, 2), Ok(4));
        assert!(s.seek(i64::MAX, 1).is_err());
        assert!(s.seek(-1, 0).is_err());
        let mut b = [0; 2];
        s.exact(&mut b).unwrap();
        assert_eq!(&b, b"ef");
        assert_eq!(s.read(&mut b), Ok(0));
        s.seek(1, 0).unwrap();
        s.exact(&mut b).unwrap();
        assert_eq!(&b, b"bc");
    }
}
