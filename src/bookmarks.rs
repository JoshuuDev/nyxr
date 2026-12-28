//! Saved messages have their own snapshots and cursor, separate from saved media.

use crate::app::{Act, App, Popup};
use crate::model::*;
use crate::net::{enc, Ev};
use serde::Deserialize;
use serde_json::json;
use std::time::Instant;

#[derive(Debug, Clone, Copy)]
pub enum Action {
    Open,
    More,
    Check(Id, Id),
    Save(Id, Id, bool),
    Remove(Id),
    Reopen(Id, Id, Id),
}

#[derive(Deserialize)]
pub struct Item {
    #[serde(deserialize_with = "id")]
    pub id: Id,
    kind: String,
    pub name: Option<String>,
    pub source: Source,
    origin: Option<Origin>,
    pub available: bool,
    #[serde(default, deserialize_with = "nul")]
    pub content_hidden: bool,
    message: Option<SnapshotText>,
    /// The saved copy as a message to show, or nothing where there is none.
    #[serde(skip)]
    pub copy: Vec<Message>,
}

impl Item {
    /// Makes the message out of the saved copy.
    fn unpack(&mut self) {
        let Some(m) = self.message.take().filter(|_| !self.content_hidden) else { return };
        let content = if m.content.is_empty() { m.poll_question.unwrap_or_default() } else { m.content };
        self.copy = vec![Message {
            id: self.source.message_id,
            channel_id: self.source.channel_id,
            author: m.author,
            content,
            attachments: m.attachments,
            saved: Some(true),
            ..Default::default()
        }];
    }

    /// Who a direct message was with.
    pub fn partner(&self) -> Option<&User> {
        self.origin.as_ref().filter(|o| o.kind == "dm").and_then(|o| o.recipients.first())
    }
}

#[derive(Deserialize)]
struct Origin {
    kind: String,
    #[serde(default, deserialize_with = "nul")]
    recipients: Vec<User>,
}

#[derive(Deserialize)]
pub struct Source {
    #[serde(deserialize_with = "id")]
    pub channel_id: Id,
    #[serde(deserialize_with = "id")]
    pub message_id: Id,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SnapshotText {
    author: User,
    #[serde(deserialize_with = "nul")]
    content: String,
    attachments: Vec<Attachment>,
    poll_question: Option<String>,
}

#[derive(Deserialize)]
pub struct Page {
    items: Vec<Item>,
    next_cursor: Option<String>,
}

#[derive(Default)]
pub struct Bookmarks {
    pub items: Vec<Item>,
    pub next: Option<String>,
    pub loading: Option<Instant>,
    /// A page in flight can still have copies just removed elsewhere.
    removed: Vec<Id>,
    pub failed: bool,
}

pub enum News {
    Page(Instant, Result<Page, String>),
    Checked(Id, Id, Result<Option<bool>, String>),
    Changed(Action, Result<(), String>),
    Added(Box<Item>),
    Gone(Vec<Id>, Vec<Id>, bool),
}

pub fn event(name: &str, data: &str) -> Option<Ev> {
    #[derive(Deserialize)]
    struct Added {
        item: Box<Item>,
    }
    #[derive(Deserialize)]
    struct Gone {
        kind: String,
        #[serde(deserialize_with = "ids")]
        item_ids: Vec<Id>,
        #[serde(deserialize_with = "ids")]
        message_ids: Vec<Id>,
        resync: bool,
    }
    let news = if name == "FAVORITE_ITEM_DELETE" {
        let v: Gone = serde_json::from_str(data).ok()?;
        (v.kind == "message").then_some(News::Gone(v.item_ids, v.message_ids, v.resync))?
    } else {
        let v: Added = serde_json::from_str(data).ok()?;
        (v.item.kind == "message").then_some(News::Added(v.item))?
    };
    Some(Ev::Bookmarks(news))
}

fn entry(c: Id, id: Id, saved: Option<bool>) -> (String, Act) {
    let (label, action) = match saved {
        None => ("Check bookmark", Action::Check(c, id)),
        Some(true) => ("Remove bookmark", Action::Save(c, id, false)),
        Some(false) => ("Bookmark message", Action::Save(c, id, true)),
    };
    (label.into(), Act::Bookmark(action))
}

impl App {
    pub fn bookmark_entry(&self, m: &Message) -> (String, Act) {
        if m.saved.is_none() {
            self.check_bookmark(m.channel_id, m.id);
        }
        entry(m.channel_id, m.id, m.saved)
    }

    fn check_bookmark(&self, c: Id, id: Id) {
        self.net.side(move |h| {
            let path = format!("/channels/{c}/messages/{id}?with_saved=true");
            let r = h.get::<Message>(&path).map(|m| m.saved);
            Some(Ev::Bookmarks(News::Checked(c, id, r)))
        });
    }

    fn saved_state(&mut self, id: Id, saved: Option<bool>) {
        for log in self.logs.values_mut() {
            if let Some(m) = log.msgs.iter_mut().find(|m| m.id == id) {
                m.saved = saved;
                break;
            }
        }
        if let Some(Popup::Menu { items, .. }) = &mut self.popup {
            for item in items {
                if let Act::Bookmark(Action::Check(c, m) | Action::Save(c, m, _)) = item.1 {
                    if m == id {
                        *item = entry(c, id, saved);
                    }
                }
            }
        }
    }

    fn bookmarks(&mut self) -> Option<&mut Bookmarks> {
        self.inbox()?.bookmarks.as_deref_mut()
    }

    pub fn bookmark_act(&mut self, a: Action) {
        match a {
            Action::Open | Action::More => {
                let Some(i) = self.inbox() else { return };
                if matches!(a, Action::Open) {
                    i.scroll = 0.0;
                    i.bookmarks = Some(Box::default());
                    self.inbox_tab(crate::inbox::Tab::Bookmarks);
                }
                let Some(i) = self.inbox() else { return };
                let Some(b) = i.bookmarks.as_mut() else { return };
                if b.loading.is_some() {
                    return;
                }
                let now = Instant::now();
                b.loading = Some(now);
                b.removed.clear();
                b.failed = false;
                let mut path = "/users/@me/favorites?kind=message&limit=50".to_owned();
                if let Some(cursor) = &b.next {
                    path += &format!("&cursor={}", enc(cursor));
                }
                self.net.side(move |h| Some(Ev::Bookmarks(News::Page(now, h.get(&path)))));
            }
            Action::Check(c, id) => self.check_bookmark(c, id),
            Action::Reopen(user, chan, msg) => {
                let from = self.chan;
                self.net.job(move |h| {
                    let body = json!({"recipient_id":user.to_string()});
                    let r = h
                        .call("POST", "/users/@me/channels", Some(body))
                        .and_then(|b| serde_json::from_slice::<Channel>(&b).map_err(|e| e.to_string()));
                    Some(match r {
                        Ok(c) if c.kind == 1 && c.id == chan => Ev::Fetched(Box::new(c), msg, from),
                        _ => Ev::Failed("Couldn't reopen the conversation. Try again.".into()),
                    })
                });
            }
            _ => self.net.post(move |h| {
                let r = match a {
                    Action::Save(c, id, true) => {
                        let body = json!({"channel_id": c.to_string(), "message_id": id.to_string()});
                        h.call("POST", "/users/@me/saved-messages", Some(body))
                    }
                    Action::Save(_, id, false) => h.call("DELETE", &format!("/users/@me/saved-messages/{id}"), None),
                    Action::Remove(id) => h.call("DELETE", &format!("/users/@me/favorites/{id}"), None),
                    _ => unreachable!(),
                };
                Some(Ev::Bookmarks(News::Changed(a, r.map(drop))))
            }),
        }
    }

    pub fn bookmark_news(&mut self, news: News) {
        match news {
            News::Checked(c, id, result) => {
                let Some(m) = self.logs.get(&c).and_then(|l| l.msgs.iter().find(|m| m.id == id)) else { return };
                if m.saved.is_none() {
                    match result {
                        Ok(Some(saved)) => self.saved_state(id, Some(saved)),
                        _ => self.say("Couldn't check the bookmark. Open the message menu to try again."),
                    }
                }
            }
            News::Changed(_, Err(e)) => self.say(format!("Couldn't change the bookmark. Try again. {e}")),
            News::Changed(Action::Save(_, id, saved), _) => {
                self.saved_state(id, Some(saved));
                self.say(if saved { "Saved in Inbox under Bookmarks" } else { "Bookmark removed" });
            }
            News::Changed(Action::Remove(id), _) => {
                if let Some(b) = self.bookmarks() {
                    let msg = b.items.iter().find(|i| i.id == id).map(|i| i.source.message_id);
                    b.items.retain(|i| i.id != id);
                    // An older copy of this message may still be saved.
                    if let Some(msg) = msg {
                        self.saved_state(msg, None);
                    }
                }
            }
            News::Changed(_, _) => {}
            News::Page(now, res) => {
                let Some(b) = self.bookmarks().filter(|b| b.loading == Some(now)) else { return };
                b.loading = None;
                match res {
                    Ok(page) => {
                        b.next = page.next_cursor;
                        for mut item in page.items {
                            if item.kind == "message"
                                && !b.removed.contains(&item.id)
                                && !b.items.iter().any(|i| i.id == item.id)
                            {
                                item.unpack();
                                b.items.push(item);
                            }
                        }
                    }
                    Err(_) => b.failed = true,
                }
            }
            News::Added(mut item) => {
                item.unpack();
                self.saved_state(item.source.message_id, Some(true));
                if let Some(b) = self.bookmarks() {
                    if let Some(old) = b.items.iter_mut().find(|i| i.id == item.id) {
                        *old = *item;
                    } else {
                        b.items.insert(0, *item);
                    }
                }
            }
            News::Gone(_, _, true) => self.refresh_bookmarks(),
            News::Gone(items, messages, false) => {
                for id in messages {
                    self.saved_state(id, Some(false));
                }
                if let Some(b) = self.bookmarks() {
                    b.items.retain(|i| !items.contains(&i.id));
                    if b.loading.is_some() {
                        b.removed.extend(items);
                    }
                }
            }
        }
        self.all();
    }

    pub fn bookmark_deleted(&mut self, ids: &[Id]) {
        if let Some(b) = self.bookmarks() {
            for item in &mut b.items {
                if ids.contains(&item.source.message_id) {
                    item.available = false;
                }
            }
            self.all();
        }
    }

    pub fn refresh_bookmarks(&mut self) {
        for l in self.logs.values_mut() {
            for m in &mut l.msgs {
                m.saved = None;
            }
        }
        if self.bookmarks().is_some() {
            self.bookmark_act(Action::Open);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_events_are_separate_from_media_events() {
        let saved = json!({"item": {"kind":"message","id":"17", "name":null,
            "source":{"type":"message","channel_id":5,"message_id":"6"},
            "available":false,"message":null}});
        assert!(
            matches!(event("FAVORITE_ITEM_CREATE", &saved.to_string()), Some(Ev::Bookmarks(News::Added(i))) if i.source.message_id == 6)
        );
        let gone = json!({"kind":"message","item_ids":["17"],"message_ids":[6],"resync":false});
        assert!(
            matches!(event("FAVORITE_ITEM_DELETE", &gone.to_string()), Some(Ev::Bookmarks(News::Gone(i,m,false))) if i == [17] && m == [6])
        );
        assert!(event("FAVORITE_ITEM_CREATE", r#"{"item":{"id":"3","kind":"image"}}"#).is_none());
    }
}
