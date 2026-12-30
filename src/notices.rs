//! Strips above a channel with what someone should know: news from those who run Fluxer,
//! what is wrong with the account, and what is unusual in the server that is open.

use crate::admin::{req, GUILD, INVITE};
use crate::app::{Act, App};
use crate::canvas::{with_alpha, Canvas, Rect};
use crate::model::{iso_secs, Id};
use crate::view::{Face, EDGE};
use serde::Deserialize;
use serde_json::Value;
use std::time::{Duration, Instant};

/// No more than this many at once.
const MOST: usize = 2;
const PAUSED: &str = "INVITES_DISABLED";
/// What someone needs a second factor for, where the server asks for one.
const ELEVATED: u64 = {
    let (kick, ban, all, channels, guild) = (1 << 1, 1 << 2, 1 << 3, 1 << 4, 1 << 5);
    let (messages, roles, webhooks, expressions) = (1 << 13, 1 << 28, 1 << 29, 1 << 30);
    kick | ban | all | channels | guild | messages | roles | webhooks | expressions | 1 << 40 | 1 << 56
};

/// What only comes with one's own account.
#[derive(Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Own {
    pub traits: Vec<String>,
    /// Missing on servers that don't say.
    pub mfa_enabled: Option<bool>,
    pub verification_need: Option<String>,
    pub email_bounced: Option<bool>,
    pub account_limited: Option<bool>,
}

/// What those who run the instance tell everyone.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Notice {
    pub id: String,
    pub words: String,
    pub url: Option<String>,
    /// Seconds. None for no limit.
    pub from: Option<i64>,
    pub to: Option<i64>,
}

impl Notice {
    pub fn read(v: &Value) -> Option<Notice> {
        let s = |k: &str| v[k].as_str().map(str::trim).filter(|s| !s.is_empty());
        let time = |k: &str| s(k).and_then(iso_secs);
        Some(Notice {
            id: s("id")?.chars().take(80).collect(),
            words: crate::text::line(&s("message")?.chars().take(600).collect::<String>()).into_owned(),
            url: s("url").filter(|u| u.starts_with("https://")).map(str::to_string),
            from: time("starts_at"),
            to: time("ends_at"),
        })
    }

    fn on(&self, now: i64) -> bool {
        self.from.is_none_or(|t| t <= now) && self.to.is_none_or(|t| now < t)
    }

    /// Seconds until it comes or goes.
    fn turns(&self, now: i64) -> Option<i64> {
        [self.from, self.to].into_iter().flatten().filter(|t| *t > now).min().map(|t| t - now)
    }
}

struct Strip {
    /// Under which it is remembered that someone closed it.
    key: String,
    words: String,
    act: Option<(&'static str, Act)>,
    grave: bool,
}

impl App {
    fn strips(&self) -> Vec<Strip> {
        let mut v = Vec::new();
        if let Some(n) = self.net.http.notice.as_ref().filter(|n| n.on(crate::now())) {
            let act = n.url.clone().map(|u| ("Read more", Act::Url(u)));
            v.push(Strip { key: format!("notice:{}", n.id), words: n.words.clone(), act, grave: false });
        }
        let own = &self.standing;
        if own.verification_need.as_deref() == Some("confirm_email") && self.net.http.emails {
            let (words, act) = if own.email_bounced == Some(true) {
                ("Fluxer can't reach your email address. Set another one in your account on Fluxer's website.", None)
            } else {
                let again = req("POST", "/auth/verify/resend".into(), Value::Null, "Email sent.");
                ("Please confirm your email address with the link Fluxer sent you.", Some(again))
            };
            let act = act.map(|r| ("Send it again", Act::Do(Box::new(r))));
            v.push(Strip { key: "email".into(), words: words.into(), act, grave: false });
        }
        if own.account_limited == Some(true) {
            let words = "Fluxer has limited your account, so some messages and requests don't go through.";
            v.push(Strip { key: "limited".into(), words: words.into(), act: None, grave: true });
        }
        let g = self.guild_of(self.chan);
        if let Some(guild) = self.d.guild(g).filter(|_| g != 0) {
            let has = |f: &str| guild.features.iter().any(|x| x == f);
            if has(PAUSED) && (self.d.can(g, INVITE) || self.d.can(g, GUILD)) {
                let why = if has("RAID_DETECTED") { " because Fluxer noticed a possible raid" } else { "" };
                let act = self.d.can(g, GUILD).then(|| {
                    let yes = ("Enable invites again".into(), Act::GuildFeature(g, PAUSED, false));
                    ("Enable invites again", Act::More(vec![yes, ("Cancel".into(), Act::Close)]))
                });
                v.push(Strip {
                    key: format!("invites:{g}"),
                    words: format!("Invites to {} are paused{why}. Nobody new can join.", guild.name),
                    act,
                    grave: true,
                });
            }
            if guild.mfa && own.mfa_enabled == Some(false) && self.d.powers(g) & ELEVATED != 0 {
                v.push(Strip {
                    key: format!("mfa:{g}"),
                    words: format!(
                        "{} asks its moderators for two-factor authentication. Turn it on in your account on Fluxer's website.",
                        guild.name
                    ),
                    act: None,
                    grave: false,
                });
            }
        }
        v.retain(|s| !self.cfg.shut.contains(&s.key) && !self.shut.contains(&s.key));
        // Nobody who watches has to know what is wrong with the account.
        let own = |k: &str| k == "email" || k == "limited" || k.starts_with("mfa:");
        v.retain(|s| !(self.cfg.streamer && own(&s.key)));
        v.truncate(MOST);
        v
    }

    /// Draws them from the top of `area`. Gives how high they are together.
    pub(crate) fn strips_view(&mut self, cv: &mut Canvas, area: Rect) -> i32 {
        let turns = self.net.http.notice.as_ref().and_then(|n| n.turns(crate::now()));
        self.notice_at = turns.map(|s| Instant::now() + Duration::from_secs(s.min(86_400) as u64 + 1));
        let t = self.theme.clone();
        let c = &t.colors;
        let (pad, gap, side) = (self.px(EDGE), self.px(8.0), self.px(24.0));
        let mut y = area.y;
        for s in self.strips() {
            let shut = Rect::new(area.right() - pad / 2 - side, y, side, side);
            let mut end = shut.x - gap;
            let button = s.act.map(|(name, act)| (name, act, self.tw(name, Face::Ui) + self.px(20.0)));
            // Below the words where there is no room beside them.
            let beside = area.w >= self.px(520.0);
            if let Some((_, _, w)) = button.as_ref().filter(|_| beside) {
                end -= w + gap;
            }
            let lines = self.wrap(&s.words, (end - area.x - pad).max(self.px(60.0)), Face::Small);
            let (lh, high) = (self.px(18.0), self.px(26.0));
            let below = if button.is_some() && !beside { high + gap / 2 } else { 0 };
            let h = (lines.len() as i32 * lh + below + gap).max(self.px(36.0));
            // The messages come first.
            if y + h - area.y > area.h / 3 {
                break;
            }
            let r = Rect::new(area.x, y, area.w, h);
            let ink = if s.grave { c.danger } else { c.accent };
            cv.fill(r, crate::tint::over(c.bg, with_alpha(ink, 34)));
            let line = self.px(1.0);
            cv.fill(Rect::new(r.x, r.bottom() - line, r.w, line), crate::tint::mix(c.bg, ink, 0.6));
            let mut ty = y + (h - below - lines.len() as i32 * lh) / 2;
            for l in lines.iter() {
                self.txt(cv, l, r.x + pad, ty + lh / 2, end - r.x - pad, Face::Small, c.text);
                ty += lh;
            }
            if let Some((name, act, w)) = button {
                let b = if beside {
                    Rect::new(end + gap, y + (h - high) / 2, w, high)
                } else {
                    Rect::new(r.x + pad, ty, w.min(r.w - 2 * pad), high)
                };
                self.button(cv, b, name, act, false);
            }
            let shut = Rect { y: y + (self.px(36.0).min(h) - side) / 2, ..shut };
            self.cross(cv, shut, Act::ShutStrip(s.key));
            y += h;
        }
        y - area.y
    }

    /// Doesn't show one again. What is wrong with the account comes back with the next start.
    pub(crate) fn shut_strip(&mut self, key: String) {
        if key.contains(':') {
            self.cfg.shut.insert(key);
            self.cfg.save();
        } else {
            self.shut.insert(key);
        }
        self.all();
    }

    /// A server that takes invites again may tell about the next pause.
    pub(crate) fn strips_heal(&mut self, g: Id) {
        let Some(guild) = self.d.guild(g) else { return };
        let mut gone = Vec::new();
        if !guild.features.iter().any(|f| f == PAUSED) {
            gone.push(format!("invites:{g}"));
        }
        if !guild.mfa {
            gone.push(format!("mfa:{g}"));
        }
        let before = self.cfg.shut.len();
        self.cfg.shut.retain(|k| !gone.contains(k));
        if self.cfg.shut.len() != before {
            self.cfg.save();
        }
    }

    pub(crate) fn notice_tick(&mut self, now: Instant) {
        if self.notice_at.is_some_and(|t| t <= now) {
            self.notice_at = None;
            self.all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_notice_shows_in_its_time() {
        let v = json!({"id": "7", "message": " Maintenance\ntonight ", "url": "https://example.org/a",
            "starts_at": "2026-01-01T00:00:10.000Z", "ends_at": "2026-01-01T00:01:00.000Z"});
        let n = Notice::read(&v).unwrap();
        assert!(!n.words.contains('\n'));
        let t = iso_secs("2026-01-01T00:00:00.000Z").unwrap();
        assert_eq!([0, 10, 59, 60].map(|s| n.on(t + s)), [false, true, true, false]);
        assert_eq!([0, 10, 60].map(|s| n.turns(t + s)), [Some(10), Some(50), None]);
        let open =
            Notice::read(&json!({"id": "8", "message": "Hi", "url": "javascript:1", "starts_at": null})).unwrap();
        assert!(open.on(0) && open.url.is_none() && open.turns(0).is_none());
        for bad in [json!(null), json!({"id": "7"}), json!({"id": "7", "message": " "}), json!({"message": "x"})] {
            assert_eq!(Notice::read(&bad), None);
        }
    }

    #[test]
    fn the_own_account_says_what_it_lacks() {
        let own: Own =
            serde_json::from_value(json!({"id": "1", "mfa_enabled": false, "verification_need": null})).unwrap();
        assert_eq!((own.mfa_enabled, own.verification_need, own.account_limited), (Some(false), None, None));
    }
}
