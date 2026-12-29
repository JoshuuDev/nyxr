//! What was open lately. It shows at once when it is opened again, while Fluxer is asked
//! what has changed since. All of it is in memory only, and there is little of it.

use crate::app::{App, Log};
use crate::model::*;
use crate::net::At;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How many conversations stay, and how many messages they may have together.
const LOGS: usize = 20;
const MESSAGES: usize = 2000;
/// What stays of a conversation that was left at its end.
const TAIL: usize = 50;
const SEARCHES: usize = 10;
const PROFILES: usize = 30;
const LINKS: usize = 200;
/// For how long a profile isn't asked for again, the name of a linked thread, and one that
/// couldn't be read.
const PROFILE: Duration = Duration::from_secs(300);
const NAME: Duration = Duration::from_secs(3600);
const NOTHING: Duration = Duration::from_secs(600);

#[derive(Default)]
pub struct Shelf {
    /// The latest last.
    searches: Vec<Search>,
    profiles: Vec<(Id, Id, Instant, Box<Profile>)>,
    /// Threads that messages link to. None for one that didn't arrive.
    links: HashMap<Id, (Instant, Option<Box<Channel>>)>,
}

/// The first page of what was found.
struct Search {
    key: String,
    hits: Vec<Message>,
    total: u32,
}

impl Shelf {
    /// A new session began. Names may stay, or everybody's messages would blink. But a
    /// private thread may have been left in the meantime.
    pub fn renew(&mut self) {
        self.searches.clear();
        self.profiles.clear();
        self.links.retain(|_, l| l.1.as_ref().is_some_and(|c| c.kind != 12));
    }

    pub fn found(&self, key: &str) -> Option<(Vec<Message>, u32)> {
        self.searches.iter().find(|s| s.key == key).map(|s| (s.hits.clone(), s.total))
    }

    pub fn keep_found(&mut self, key: String, hits: Vec<Message>, total: u32) {
        self.searches.retain(|s| s.key != key);
        if self.searches.len() >= SEARCHES {
            self.searches.remove(0);
        }
        self.searches.push(Search { key, hits, total });
    }

    /// The copies of a message in here.
    pub fn copies(&mut self, id: Id) -> impl Iterator<Item = &mut Message> {
        self.searches.iter_mut().flat_map(|s| &mut s.hits).filter(move |m| m.id == id)
    }

    pub fn deleted(&mut self, ids: &[Id]) {
        for s in &mut self.searches {
            let n = s.hits.len();
            s.hits.retain(|m| !ids.contains(&m.id));
            s.total = s.total.saturating_sub((n - s.hits.len()) as u32);
        }
    }

    /// What is known of someone, and whether that is recent enough.
    pub fn profile(&self, user: Id, guild: Id) -> Option<(Box<Profile>, bool)> {
        let p = self.profiles.iter().find(|p| (p.0, p.1) == (user, guild))?;
        Some((p.3.clone(), p.2.elapsed() < PROFILE))
    }

    pub fn keep_profile(&mut self, user: Id, guild: Id, p: Box<Profile>) {
        self.profiles.retain(|p| (p.0, p.1) != (user, guild));
        if self.profiles.len() >= PROFILES {
            self.profiles.remove(0);
        }
        self.profiles.push((user, guild, Instant::now(), p));
    }

    pub fn forget_profile(&mut self, user: Id) {
        self.profiles.retain(|p| p.0 != user);
    }

    /// Looks for a linked thread. Err says whether it has to be asked for.
    pub fn link(&mut self, id: Id) -> Result<Box<Channel>, bool> {
        match self.links.get(&id) {
            Some((at, Some(c))) if at.elapsed() < NAME => return Ok(c.clone()),
            Some((at, None)) if at.elapsed() < NOTHING => return Err(false),
            _ => {}
        }
        if self.links.len() >= LINKS && !self.links.contains_key(&id) {
            if let Some(old) = self.links.iter().min_by_key(|l| l.1 .0).map(|l| *l.0) {
                self.links.remove(&old);
            }
        }
        self.links.insert(id, (Instant::now(), None));
        Err(true)
    }

    /// Without the membership: whoever is in a thread has it in the lists.
    pub fn keep_link(&mut self, c: &Channel) {
        let c = Channel { member: None, ..c.clone() };
        self.links.insert(c.id, (Instant::now(), Some(Box::new(c))));
    }

    /// It was left or deleted.
    pub fn forget_link(&mut self, id: Id) {
        self.links.remove(&id);
    }
}

impl Log {
    /// From here on something may be missed. Says whether it is worth keeping.
    pub fn doubt(&mut self) -> bool {
        self.halt();
        self.shorten();
        self.old = Some(self.msgs.last().map_or(0, |m| m.id));
        self.loaded && !self.newer
    }

    /// Nobody needs all that was read, unless they go on reading there.
    pub fn shorten(&mut self) {
        if !self.loading && !self.newer && self.scroll <= 0.0 && self.msgs.len() > TAIL {
            self.msgs.drain(..self.msgs.len() - TAIL);
            self.more = true;
        }
    }
}

impl App {
    /// Shows what is known of the open conversation, and asks for how it is now.
    pub fn open_again(&mut self) {
        let chan = self.chan;
        let Some(log) = self.logs.get_mut(&chan) else { return };
        // Whoever was reading further up goes on there.
        let place = log.anchor.filter(|a| log.scroll > 0.0 && a.2 == log.scroll);
        let msgs = std::mem::take(&mut log.msgs);
        self.links_seen(msgs.iter().map(Message::displayed));
        self.log().msgs = msgs;
        self.ask_members(chan);
        self.load(place.map_or(At::Newest, |(id, y, _)| At::Return(id, y)));
    }

    /// Forgets the conversations that weren't open for the longest time.
    pub fn spare_logs(&mut self) {
        loop {
            let all: usize = self.logs.values().map(|l| l.msgs.len()).sum();
            if self.logs.len() <= LOGS && all <= MESSAGES {
                return;
            }
            let others = self.logs.iter().filter(|(c, _)| **c != self.chan);
            let Some(c) = others.min_by_key(|(_, l)| l.used).map(|(c, _)| *c) else { return };
            self.logs.remove(&c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: Id) -> Message {
        Message { id, ..Default::default() }
    }

    #[test]
    fn what_was_deleted_is_not_found_again() {
        let mut s = Shelf::default();
        s.keep_found("a".into(), vec![message(1), message(2)], 9);
        s.deleted(&[1]);
        let (hits, total) = s.found("a").unwrap();
        assert_eq!((hits.len(), hits[0].id, total), (1, 2, 8));
        s.copies(2).for_each(|m| m.content = "new".into());
        assert_eq!(s.found("a").unwrap().0[0].content, "new");
        assert!(s.found("b").is_none());
    }

    #[test]
    fn little_is_kept() {
        let mut s = Shelf::default();
        for i in 1..=500 {
            s.keep_found(i.to_string(), vec![], 0);
            s.keep_profile(i, 0, Box::default());
            assert!(matches!(s.link(i), Err(true)));
        }
        assert_eq!((s.searches.len(), s.profiles.len(), s.links.len()), (SEARCHES, PROFILES, LINKS));
        assert!(s.found("500").is_some() && s.found("1").is_none());
        assert!(s.profile(500, 0).is_some_and(|p| p.1) && s.profile(500, 1).is_none());
        s.forget_profile(500);
        assert!(s.profile(500, 0).is_none());
    }

    #[test]
    fn a_linked_thread_is_asked_for_once() {
        let mut s = Shelf::default();
        assert!(matches!(s.link(7), Err(true)));
        assert!(matches!(s.link(7), Err(false)));
        s.keep_link(&Channel { id: 7, ..Default::default() });
        s.renew();
        assert!(s.link(7).is_ok());
        // One that couldn't be read may be there in a new session.
        assert!(matches!(s.link(8), Err(true)));
        s.renew();
        assert!(matches!(s.link(8), Err(true)));
    }
}
