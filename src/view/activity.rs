//! Fluxer derives profile activity from visible voice states.
use super::{Data, Id, VoiceState};

impl Data {
    /// Prefer the current server and then a shared screen. A voice state
    /// alone doesn't give permission to see where someone is.
    pub(crate) fn activity(&self, user: Id, guild: Id) -> Option<&VoiceState> {
        if self.blocked(user) {
            return None;
        }
        self.voices
            .values()
            .filter(|v| v.user_id == user)
            .filter(|v| {
                let Some(c) = self.channels.get(&v.channel_id) else { return false };
                if c.guild_id != v.guild_id || self.gate(c.id).is_some() {
                    return false;
                }
                if c.guild_id == 0 {
                    return matches!(c.kind, 1 | 3) && c.recipients.iter().any(|u| u.id == user);
                }
                c.is_voice()
                    && self.powers_in(c.id).is_some_and(|p| p & (1 << 10) != 0)
                    && (c.kind != 13 || v.part() == crate::stage::Part::Speaks)
            })
            .min_by_key(|v| (v.guild_id != guild, !v.self_stream, !v.self_video, v.channel_id))
    }

    /// What they do there, and the name of the place if it has one.
    pub(crate) fn activity_words(&self, v: &VoiceState) -> (&'static str, Option<String>) {
        let c = &self.channels[&v.channel_id];
        let what = if v.self_stream {
            "Sharing screen"
        } else if v.self_video {
            "On camera"
        } else if c.kind == 13 {
            "On stage"
        } else {
            "In a call"
        };
        (what, (c.kind != 1).then(|| self.chan_name(c.id)))
    }

    pub(crate) fn activity_label(&self, v: &VoiceState) -> String {
        match self.activity_words(v) {
            (what, Some(place)) => format!("{what} in {place}"),
            (what, None) => what.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Channel, Guild, Overwrite};

    #[test]
    fn activity_only_uses_visible_channels_and_prefers_a_stream() {
        let mut d = Data::default();
        d.me.id = 1;
        d.guilds.push(Guild { id: 8, owner: 1, ..Default::default() });
        for id in [42, 43] {
            d.channels.insert(id, Channel { id, kind: 2, guild_id: 8, name: "Lounge".into(), ..Default::default() });
            d.voices.insert(
                id.to_string(),
                VoiceState { user_id: 3, guild_id: 8, channel_id: id, self_stream: id == 43, ..Default::default() },
            );
        }
        assert_eq!(d.activity_label(d.activity(3, 8).unwrap()), "Sharing screen in Lounge");
        d.guilds[0].owner = 4;
        assert!(d.activity(3, 8).is_none());
        d.guilds[0].members.insert(1, Default::default());
        d.channels.get_mut(&42).unwrap().permission_overwrites.push(Overwrite {
            id: 1,
            allow: 1024,
            ..Default::default()
        });
        assert_eq!(d.activity(3, 8).unwrap().channel_id, 42);
        d.channels.get_mut(&42).unwrap().kind = 13;
        d.voices.get_mut("42").unwrap().suppress = true;
        assert!(d.activity(3, 8).is_none());
    }
}
