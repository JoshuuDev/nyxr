//! What Fluxer says about a server besides what every member is told, and its stickers.

use crate::admin::*;
use crate::app::*;
use crate::model::*;
use crate::net::Ev;
use serde::Deserialize;
use serde_json::{json, Value};

mod choices;
pub(crate) use choices::Edit;
mod info;

/// The permission to add stickers, and to change one's own.
pub const CREATE_EXPRESSIONS: u8 = 43;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Overview {
    #[serde(deserialize_with = "nul")]
    self_assignable_role_sections: Vec<choices::Section>,
    #[serde(deserialize_with = "oid")]
    pub(crate) mfa_level: u64,
    #[serde(skip)]
    draft: Option<choices::Section>,
    #[serde(skip)]
    problem: String,
    #[serde(deserialize_with = "nul")]
    banner: String,
    #[serde(deserialize_with = "oid")]
    rules_channel_id: Id,
    #[serde(deserialize_with = "nul")]
    pub(crate) system_channel_flags: u64,
    #[serde(deserialize_with = "nul")]
    features: Vec<String>,
    /// The server's own invite code, where it may have one.
    #[serde(skip)]
    pub(crate) vanity: String,
    /// All of it, by Fluxer's own names.
    #[serde(skip)]
    pub(crate) raw: Value,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Vanity {
    #[serde(deserialize_with = "nul")]
    code: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Sticker {
    #[serde(deserialize_with = "oid")]
    id: Id,
    #[serde(deserialize_with = "nul")]
    name: String,
    #[serde(deserialize_with = "nul")]
    description: String,
    #[serde(deserialize_with = "nul")]
    tags: Vec<String>,
    animated: bool,
    #[serde(deserialize_with = "nul")]
    user: User,
}

impl Sticker {
    // Fluxer clears missing descriptions and tags, even on PATCH.
    fn fields(&self) -> Value {
        json!({"name":self.name, "description":(!self.description.is_empty()).then_some(&self.description),
            "tags":self.tags})
    }

    fn changed(&self, before: &Value, field: &str, value: Value) -> Result<Value, String> {
        let mut current = self.fields();
        if current[field] != before[field] {
            return Err("The sticker changed elsewhere. Check it and try again.".into());
        }
        current[field] = value;
        Ok(current)
    }
}

impl Overview {
    fn read(raw: Value) -> Result<Overview, String> {
        let o = serde_json::from_value::<Overview>(raw.clone()).map_err(|e| e.to_string())?;
        Ok(Overview { raw, ..o })
    }

    /// Takes over what was saved: what Fluxer answered, or else what it was asked for.
    pub(crate) fn renew(&mut self, sent: &std::collections::BTreeMap<String, Value>, new: Value) {
        if let Some(v) = sent.get("vanity") {
            self.vanity = v.as_str().unwrap_or_default().into();
        } else if new["id"] == self.raw["id"] && new.is_object() {
            if let Ok(o) = Self::read(new) {
                *self = Overview { vanity: std::mem::take(&mut self.vanity), ..o };
            }
        }
    }

    fn feature_line(&self, g: Id, text: &str, feature: &'static str, enable: &str, disable: &str) -> Line {
        let on = self.features.iter().any(|f| f == feature);
        let question = if on { disable } else { enable };
        let items = vec![(question.into(), Act::GuildFeature(g, feature, !on)), ("Cancel".into(), Act::Close)];
        Line { text: text.into(), on: Some(on), main: Some(Act::More(items)), ..Default::default() }
    }
}

impl App {
    /// This endpoint replaces every feature. Read the current set on the
    /// serial queue so two quick changes don't undo one another.
    pub(crate) fn guild_feature(&self, g: Id, feature: &'static str, enabled: bool) {
        if !self.d.can(g, GUILD) || feature == "SELF_ASSIGNABLE_ROLES_ENABLED" && !self.d.can(g, ROLES) {
            return;
        }
        let page = self.admin_page();
        self.net.job(move |h| {
            let path = format!("/guilds/{g}");
            let update = h.get::<Overview>(&path).and_then(|o| {
                let mut features = o.features;
                if features.iter().any(|f| f == feature) == enabled {
                    return Ok("");
                }
                if enabled {
                    features.push(feature.into());
                } else {
                    features.retain(|f| f != feature);
                }
                h.call("PATCH", &path, Some(json!({"features":features}))).map(|_| "")
            });
            Some(Ev::Done(page, update))
        });
    }

    pub fn fetch_overview(&self, guild: Id, page: Page) {
        self.net.side(move |h| {
            let rows = h.get::<Value>(&format!("/guilds/{guild}")).and_then(Overview::read).and_then(|mut o| {
                if page == Page::Vanity && o.features.iter().any(|f| f == "VANITY_URL") {
                    o.vanity = h.get::<Vanity>(&format!("/guilds/{guild}/vanity-url"))?.code;
                }
                Ok(Rows::Overview(Box::new(o)))
            });
            Some(Ev::AdminRows { guild, page, rows })
        });
    }

    pub fn fetch_stickers(&self, guild: Id, page: Page) {
        self.net.side(move |h| {
            let rows = h.get(&format!("/guilds/{guild}/stickers")).map(Rows::Stickers);
            Some(Ev::AdminRows { guild, page, rows })
        });
    }

    pub(crate) fn edit_sticker(&mut self, r: Req, field: &'static str, value: Value) {
        self.popup = self.under.take().map(|p| *p);
        self.all();
        if r.body[field] == value {
            return;
        }
        let page = self.admin_page();
        self.net.job(move |h| {
            let (path, id) = r.path.rsplit_once('/')?;
            let id = id.parse::<Id>().ok()?;
            let result = h.get::<Vec<Sticker>>(path).and_then(|list| {
                let current = list.iter().find(|s| s.id == id).ok_or("This sticker was deleted.")?;
                let body = current.changed(&r.body, field, value)?;
                h.call("PATCH", &r.path, Some(body)).map(|_| "")
            });
            Some(Ev::Done(page, result))
        });
    }

    pub fn sticker_lines(&self, a: &Admin) -> Listing {
        let g = a.guild;
        let mut top = Vec::new();
        if self.d.can(g, CREATE_EXPRESSIONS) {
            top.push(("Add sticker", Act::PickSticker));
        }
        let list = match &a.rows {
            Some(Ok(Rows::Stickers(v))) => v,
            Some(Err(e)) => return (e.clone(), top, vec![]),
            _ => return ("Loading".into(), top, vec![]),
        };
        let rows: Vec<Line> = list
            .iter()
            .map(|s| {
                let mine = s.user.id == self.d.me.id;
                let may = self.d.can(g, EXPRESSIONS) || mine && self.d.can(g, CREATE_EXPRESSIONS);
                let mut acts = Vec::new();
                if may {
                    let path = format!("/guilds/{g}/stickers/{}", s.id);
                    let edit = || req("PATCH", path.clone(), s.fields(), "");
                    let title = |what: &str| format!("{what} {}", s.name);
                    acts.push(("Rename", ask(title("Rename"), &s.name, "Sticker name", "sticker_name", edit())));
                    let about = ask(title("Describe"), &s.description, "Empty for none", "description", edit());
                    acts.push(("Describe", about));
                    let tags = ask(title("Tags of"), &s.tags.join(", "), "Words, with commas", "tags", edit());
                    acts.push(("Tags", tags));
                    let del = req("DELETE", path, Value::Null, "");
                    acts.push(("Delete", sure(format!("Delete {} for everyone", s.name), del)));
                }
                let sub = [s.tags.join(", "), s.description.clone()];
                let sub = sub.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" - ");
                let picture = Emoji { id: s.id, name: s.name.clone(), animated: s.animated };
                Line { text: s.name.clone(), sub, emoji: Some(picture), sticker: true, acts, ..Default::default() }
            })
            .collect();
        let note = if rows.is_empty() { "There are no stickers.".into() } else { String::new() };
        let mut all = Vec::new();
        if self.d.can(g, GUILD) {
            let hint = "Members can take them along to servers of their own.";
            all.push(self.feature_line(a, "CLONE_STICKER_ENABLED", "Let others copy the stickers", hint));
        }
        all.extend(rows);
        (note, top, all)
    }
}

/// When sharing older messages begins, for a day as it is typed.
pub(crate) fn cutoff(g: Id, date: &str, now: i64) -> Result<i64, &'static str> {
    let Some((t, _)) = crate::find::day(&date.to_lowercase()) else {
        return Err("Use YYYY-MM-DD, today or yesterday.");
    };
    if t < unix_secs(g) {
        return Err("Choose a date after the server was created.");
    }
    if t > now {
        return Err("Choose today or an earlier date.");
    }
    Ok(t)
}

/// Sticker tags as they are typed: at most ten words or phrases.
pub fn tags(s: &str) -> Vec<String> {
    let tags = s.split(',').map(str::trim).filter(|t| !t.is_empty());
    tags.map(|t| t.chars().take(30).collect()).take(10).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn history_starts_at_a_real_midnight_during_the_servers_lifetime() {
        use super::*;
        let today = crate::find::day("today").unwrap().0;
        let old = first_id(today - 3600);
        assert_eq!(cutoff(old, "today", today), Ok(today));
        assert!(cutoff(old, "yesterday", today).is_err());
        assert!(cutoff(old, "today", today - 1).is_err());
        assert!(cutoff(old, "2026-02-31", today).is_err());
    }

    #[test]
    fn sticker_rename_keeps_new_tags_and_detects_a_concurrent_rename() {
        use super::*;
        let mut s = Sticker { name: "First".into(), ..Default::default() };
        let before = s.fields();
        s.tags.push("new".into());
        assert_eq!(
            s.changed(&before, "name", json!("Second")).unwrap(),
            json!({"name":"Second", "description":null, "tags":["new"]})
        );
        s.name = "Third".into();
        assert!(s.changed(&before, "name", json!("Second")).is_err());
    }

    #[test]
    fn tags_are_split_and_cut() {
        assert_eq!(super::tags(" wave, ,hello there,"), ["wave", "hello there"]);
        assert_eq!(super::tags(&"a,".repeat(20)).len(), 10);
        assert_eq!(super::tags(&"x".repeat(40))[0].len(), 30);
    }
}
