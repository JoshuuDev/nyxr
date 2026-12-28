//! "Something's wrong": keeps a picture of the window, what nyxr was doing and what
//! went on in the last minutes, in a folder on this computer. Nothing is sent.

use crate::app::*;
use crate::canvas::{Canvas, Rect};
use std::io::Write;
use std::path::{Path, PathBuf};

/// How many reports stay.
const KEEP: usize = 10;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Do {
    Report,
    /// Shows the report being written about, or where they all are.
    Folder,
    Erase,
}

fn dir() -> PathBuf {
    crate::cache_dir().join("trouble")
}

/// Whether a folder has the name of a report, such as `2026-12-28 09-43-07`.
fn named(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() >= 19
        && b.iter().take(19).enumerate().all(|(i, c)| match i {
            4 | 7 | 13 | 16 => *c == b'-',
            10 => *c == b' ',
            _ => c.is_ascii_digit(),
        })
}

/// Makes the folder for a new report, and removes the oldest ones.
fn make(dir: &Path, now: i64) -> std::io::Result<PathBuf> {
    crate::os::own_dir(dir)?;
    let name = crate::trace::stamp(now).replace(':', "-");
    let names = std::iter::once(name.clone()).chain((2..100).map(|n| format!("{name} {n}")));
    let new = names.map(|n| dir.join(n)).find(|p| !p.exists()).ok_or(std::io::ErrorKind::AlreadyExists)?;
    crate::os::own_dir(&new)?;
    let mut all: Vec<PathBuf> = (std::fs::read_dir(dir)?.flatten())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && e.file_name().to_str().is_some_and(named))
        .map(|e| e.path())
        .filter(|p| *p != new)
        .collect();
    all.sort();
    for old in all.iter().rev().skip(KEEP - 1) {
        let _ = std::fs::remove_dir_all(old);
    }
    Ok(new)
}

fn write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    crate::os::private_file(path)?.write_all(data)
}

/// Adds what the person says about it.
pub fn describe(report: &Path, text: &str) -> std::io::Result<()> {
    write(&report.join("note.txt"), text.as_bytes())
}

fn kind(p: &Popup) -> String {
    match p {
        Popup::Picker { .. } => "emoji, stickers or GIFs",
        Popup::Switcher { .. } => "find a channel",
        Popup::Forward(_) => "forwarding",
        Popup::Audience { .. } => "audience",
        Popup::Topic { .. } => "topic",
        Popup::Gate(..) => "age check",
        Popup::Ask(_) => "a question",
        Popup::Verify(_) => "confirming who you are",
        Popup::Zone(_) => "time zone",
        Popup::Fonts(_) => "choosing a font",
        Popup::Note(_) => "a note",
        Popup::Way(_) => "opening a link",
        Popup::Admin(a) => return format!("server settings {:?}", a.page),
        Popup::Case(_) => "moderating someone",
        Popup::Report(_) => "reporting to Fluxer",
        Popup::Threads(_) => "threads",
        Popup::Friends { .. } => "friends",
        Popup::Menu { .. } => "a menu",
        Popup::Zoom(_) => "a picture",
        Popup::Movie => "a video",
        Popup::Profile(_) => "a profile",
        Popup::Settings { page, .. } => return format!("settings {page:?}"),
        Popup::Maker(_) => "making a theme",
        Popup::Inbox(_) => "inbox",
        Popup::News { .. } => "what's new",
        Popup::Places(_) => "joining a server",
        Popup::Group(_) => "a group",
        Popup::Invite(_) => "inviting",
        Popup::Polls(_) => "a poll",
        Popup::Pins(_) => "pinned messages",
    }
    .into()
}

impl App {
    pub fn trouble(&mut self, d: Do) {
        let open = match &self.popup {
            Some(Popup::Note(f)) => f.report().map(Path::to_path_buf),
            _ => None,
        };
        match (d, open) {
            (Do::Report, _) => self.report_trouble(),
            (Do::Folder, open) => {
                let dir = open.unwrap_or_else(crate::cache_dir);
                if self.headless {
                    println!("opened folder {}", dir.file_name().unwrap_or_default().to_string_lossy());
                } else {
                    crate::os::open_url(&dir.to_string_lossy());
                }
            }
            (Do::Erase, Some(report)) => {
                self.act(Act::Close);
                self.say(match std::fs::remove_dir_all(report) {
                    Ok(()) => "Report deleted.".into(),
                    Err(e) => format!("Couldn't delete the report: {e}"),
                });
            }
            (Do::Erase, None) => {}
        }
    }

    fn report_trouble(&mut self) {
        if !self.cfg.trouble {
            return self.say("Turn on the \"Something's wrong\" button in Settings, About first.");
        }
        // First of all, before anything changes.
        let picture = self.picture();
        let state = self.state_words();
        let saved = make(&dir(), crate::now()).and_then(|report| {
            write(&report.join("state.txt"), state.as_bytes())?;
            write(&report.join("events.txt"), crate::trace::recent().as_bytes())?;
            if let Some(png) = picture {
                write(&report.join("screen.png"), &png)?;
            }
            Ok(report)
        });
        match saved {
            Err(e) => self.say(format!("Couldn't save the report: {e}")),
            // Whatever is being written in another window must not get lost.
            Ok(_) if self.under.is_some() || self.popup.as_ref().is_some_and(|p| !p.stays()) => {
                self.say("Report saved. Settings, About opens its folder.")
            }
            Ok(report) => self.describe_trouble(report),
        }
        self.all();
    }

    /// The window as it is now. Not while a password may be on it.
    fn picture(&mut self) -> Option<Vec<u8>> {
        let secret = |p: &Popup| matches!(p, Popup::Verify(_));
        if self.screen != Screen::Main || self.popup.as_ref().is_some_and(secret) {
            return None;
        }
        let (w, h) = self.size;
        let mut buf = vec![0; (w * h) as usize];
        self.paint(&mut Canvas { buf: &mut buf, w, clip: Rect::new(0, 0, w, h) });
        let px: Vec<u8> = buf.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
        let im = image::RgbImage::from_raw(w as u32, h as u32, px)?;
        let mut png = std::io::Cursor::new(Vec::new());
        im.write_to(&mut png, image::ImageFormat::Png).ok()?;
        Some(png.into_inner())
    }

    /// What nyxr is doing, in numbers and its own words, never in anyone else's.
    pub fn state_words(&self) -> String {
        let mut v = vec![
            format!("time: {}", crate::trace::stamp(crate::now())),
            format!("nyxr: {} on {}", crate::updates::VERSION, crate::os::NAME),
            format!("connection: {}", self.offline.as_ref().map_or("fine".into(), |e| crate::trace::why(e))),
            format!("server: {}", self.guild_of(self.chan)),
            format!("channel: {}", self.chan),
        ];
        if let Some(c) = self.d.channels.get(&self.chan) {
            v.push(format!("channel type: {}", c.kind));
        }
        if let Some(l) = self.logs.get(&self.chan) {
            v.push(format!(
                "messages: {} loaded, loading {}, failed {}, older ones {}, newer ones {}, scrolled {}",
                l.msgs.len(),
                l.loading,
                l.error.is_some(),
                l.more,
                l.newer,
                l.scroll
            ));
        }
        for (what, p) in [("open on top", self.popup.as_ref()), ("open below", self.under.as_deref())] {
            v.push(format!("{what}: {}", p.map_or("nothing".into(), kind)));
        }
        v.push(format!("searching: {}, mod view: {}", self.search.is_some(), self.mod_open()));
        v.push(match &self.voice.call {
            None => "call: none".into(),
            Some(c) => format!(
                "call: channel {}, sound {}, answered {}, muted {}, deafened {}",
                c.chan,
                c.live,
                !c.conn.is_empty(),
                self.voice.muted,
                self.voice.deaf
            ),
        });
        let (w, h) = self.size;
        v.push(format!("window: {w} x {h}, scale {}, in front {}, pointer {:?}", self.scale, self.focused, self.mouse));
        v.push(format!(
            "settings: icons {}, animations {}, streamer mode {}, tabs {}, sizes {:?}",
            self.cfg.icons, self.cfg.animate, self.cfg.streamer, self.cfg.tab_bar, self.cfg.sizes
        ));
        v.join("\n") + "\n"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_reports_stay_and_nothing_else_is_touched() {
        let dir = std::env::temp_dir().join(format!("nyxr-trouble-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("my own")).unwrap();
        let made: Vec<_> = (0..KEEP as i64 + 3).map(|i| make(&dir, 1_700_000_000 + i).unwrap()).collect();
        assert!(made[..3].iter().all(|p| !p.exists()) && made[3..].iter().all(|p| p.exists()));
        assert!(dir.join("my own").exists());
        // Twice in a second makes two.
        assert_ne!(make(&dir, 1_700_000_100).unwrap(), make(&dir, 1_700_000_100).unwrap());
        describe(&made[5], "it went blank").unwrap();
        assert_eq!(std::fs::read_to_string(made[5].join("note.txt")).unwrap(), "it went blank");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
