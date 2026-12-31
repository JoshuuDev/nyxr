//! Who is named in the text of a message. Fluxer lists those it mentions beside it, but
//! not for every bot, and not for what stands in a preview. Whoever has left a server
//! can't be asked for there, and is looked up by ID.

use crate::app::App;
use crate::model::{Id, Message, User};
use crate::net::Ev;
use std::collections::HashSet;

/// How many are looked up in one go. Those on screen shouldn't wait for all others.
const BATCH: usize = 8;

/// Accounts nobody has told about yet.
#[derive(Default)]
pub struct Strangers {
    /// Being looked up, or about to be.
    known: HashSet<Id>,
    queue: Vec<Id>,
    busy: bool,
}

/// The IDs in `<@1>` and `<@!1>`.
pub fn named(text: &str) -> impl Iterator<Item = Id> + '_ {
    text.split("<@").skip(1).filter_map(|s| s.trim_start_matches('!').split_once('>')?.0.parse().ok())
}

/// Everyone a message shows by name: who wrote it, then the others.
pub fn people_in(m: &Message) -> impl Iterator<Item = Id> + '_ {
    let answered = m.referenced_message.iter();
    let quoted = answered.clone().flat_map(|r| named(&r.content));
    let answered = answered.filter(|r| r.webhook_id == 0).map(|r| r.author.id);
    let author = if m.webhook_id == 0 { m.author.id } else { 0 };
    let previews = m.embeds.iter().flat_map(|e| {
        let fields = e.fields.iter().flat_map(|f| [&f.name, &f.value]);
        [&e.title, &e.description].into_iter().chain(fields).flat_map(|s| named(s))
    });
    let copies = m.message_snapshots.iter().flat_map(|s| named(&s.content));
    std::iter::once(author)
        .chain(m.mentions.iter().map(|u| u.id))
        .chain(answered)
        .chain(named(&m.content))
        .chain(quoted)
        .chain(previews)
        .chain(copies)
}

impl App {
    /// Asks who is named in a message, except for `skip` of them.
    pub(crate) fn ask_named(&mut self, m: &Message, skip: usize) {
        let guild = self.guild_of(m.channel_id);
        let who: Vec<Id> = people_in(m).skip(skip).collect();
        if guild == 0 {
            return self.look_up(who);
        }
        who.into_iter().for_each(|u| self.ask.want(guild, u));
    }

    /// Looks up accounts by ID, unless they are known.
    pub(crate) fn look_up(&mut self, who: impl IntoIterator<Item = Id>) {
        for u in who {
            if u != 0 && !self.d.users.contains_key(&u) && self.strangers.known.insert(u) {
                self.strangers.queue.push(u);
            }
        }
        self.look_on();
    }

    fn look_on(&mut self) {
        let s = &mut self.strangers;
        if s.busy || s.queue.is_empty() {
            return;
        }
        s.busy = true;
        // The latest first: they are what is on screen.
        let who = s.queue.split_off(s.queue.len().saturating_sub(BATCH));
        self.net.side(move |h| {
            let (mut gone, mut found) = (Vec::new(), Vec::new());
            for u in who {
                match h.ask::<User>(&format!("/users/{u}")) {
                    Ok(user) => found.push(user),
                    // Any other failure says nothing about whether the account exists.
                    Err((code, _)) if code == "UNKNOWN_USER" => gone.push(u),
                    Err(_) => {}
                }
            }
            Some(Ev::Strangers(gone, found))
        });
    }

    pub(crate) fn strangers_came(&mut self, gone: Vec<Id>, found: Vec<User>) {
        self.strangers.busy = false;
        for u in found {
            // Not over what came by itself in the meantime.
            self.d.users.entry(u.id).or_insert(u);
        }
        self.d.nobody.extend(gone);
        self.lay.clear();
        self.settle();
        if self.search.as_ref().is_some_and(|s| s.focus && s.pick.unwrap_or(0) == 0) {
            self.offer();
        }
        self.all();
        self.look_on();
    }

    /// Another conversation opens. Whoever wasn't found may be tried again, and those of
    /// the last one no longer matter.
    pub(crate) fn strangers_left(&mut self) {
        let s = &mut self.strangers;
        s.queue.clear();
        s.known.clear();
        self.d.nobody.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Embed;

    #[test]
    fn everyone_in_the_text_counts() {
        assert_eq!(named("hi <@12>, <@!34>and <@&5> <@x> <@6").collect::<Vec<_>>(), [12, 34]);
        // A bot's message without the list of those it mentions.
        let mut m = Message { content: "Welcome <@7>".into(), ..Default::default() };
        m.author.id = 1;
        m.embeds.push(Embed { description: "By <@8>".into(), ..Default::default() });
        m.referenced_message = Some(Box::new(Message { content: "<@9>".into(), ..Default::default() }));
        assert_eq!(people_in(&m).filter(|u| *u != 0).collect::<Vec<_>>(), [1, 7, 9, 8]);
    }
}
