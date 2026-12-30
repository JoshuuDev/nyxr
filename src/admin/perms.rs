//! What a role or a channel can allow, in the groups Fluxer shows them in. Each has
//! its bit, its name and what it lets someone do.

use super::*;

pub const PRIORITY: u8 = 8;
pub const VIEW: u8 = 10;
pub const EVERYONE: u8 = 17;
pub const CONNECT: u8 = 20;
pub const SPEAK: u8 = 21;
pub const HOOKS: u8 = 29;
pub const REGION: u8 = 53;

pub type Power = (u8, &'static str, &'static str);

pub const PERMS: [(&str, &[Power]); 6] = [
    (
        "Whole server",
        &[
            (ADMIN, "Administrator", "Everything below, in every channel, whatever a channel says."),
            (GUILD, "Manage the server", "Change its name, pictures and settings."),
            (ROLES, "Manage roles", "Make, change and hand out roles below their own, and set who can use a channel."),
            (CHANNELS, "Manage channels", "Create, change, move and delete channels."),
            (AUDIT, "See the activity log", "Read who changed what."),
            (43, "Add emoji and stickers", "Add new ones, and change or delete their own."),
            (EXPRESSIONS, "Manage emoji and stickers", "Change and delete those of everyone."),
            (HOOKS, "Manage webhooks", "Create, change and delete webhooks."),
        ],
    ),
    (
        "Channel access",
        &[
            (VIEW, "See channels", "Without it, channels are hidden."),
            (PEOPLE, "See the member list", "See who is in a channel."),
            (INVITE, "Create invites", "Bring new people in."),
        ],
    ),
    (
        "Messages",
        &[
            (SEND, "Send messages", "Write in text channels, and start posts in forums."),
            (IN_THREADS, "Write in threads", "Answer in threads and posts."),
            (PUBLIC, "Start threads", "Start threads that everyone in the channel sees."),
            (PRIVATE, "Start private threads", "Start threads that only invited people see."),
            (16, "Read older messages", "Without it, only what arrives while they watch is shown."),
            (14, "Show link previews", "Their links get a preview."),
            (ATTACH, "Attach files", "Send pictures, films and other files."),
            (REACT, "Add reactions", "React with emoji nobody has used on a message yet."),
            (18, "Use emoji from other servers", ""),
            (37, "Use stickers from other servers", ""),
            (49, "Create polls", ""),
            (EVERYONE, "Mention everyone", "Notify @everyone, @here and roles that can't be mentioned otherwise."),
            (12, "Send spoken messages", "Send messages that are read aloud."),
            (HURRY, "Ignore slow mode", "Never wait between two messages."),
        ],
    ),
    (
        "Moderation",
        &[
            (MESSAGES, "Delete messages of others", "Also hides their link previews."),
            (PINS, "Pin messages", "Pin and unpin messages."),
            (THREADS, "Manage threads and posts", "Rename, lock, close and delete them, and see private ones."),
            (56, "See votes in secret polls", "See who voted for what, where the channel allows it."),
            (OWN_NICK, "Change their own nickname", ""),
            (NICKS, "Change nicknames of others", ""),
            (TIMEOUT, "Time people out", "Keep someone from writing and speaking for a while."),
            (KICK, "Kick people", "Take someone out. They can come back with an invite."),
            (BAN, "Ban people", "Take someone out for good."),
        ],
    ),
    (
        "Voice",
        &[
            (CONNECT, "Join voice channels", ""),
            (SPEAK, "Speak", ""),
            (9, "Share video", "Turn on a camera, or share a screen."),
            (25, "Speak without a key", "Without it, they have to hold a key to talk."),
            (PRIORITY, "Speak above others", "Everyone else gets quieter while they hold a key."),
            (42, "Play sounds", "Use the soundboard."),
            (45, "Play sounds from other servers", ""),
            (22, "Mute people", "Mute someone for everyone."),
            (23, "Deafen people", "Keep someone from hearing the others."),
            (24, "Move people", "Move someone to another voice channel, or out of it."),
            (REGION, "Choose the voice region", "Choose where a voice channel is hosted."),
        ],
    ),
    (
        "Stages",
        &[
            (32, "Ask to speak", "Raise a hand on a stage."),
            (55, "Run stages", "Start and end a stage, and decide who speaks."),
        ],
    ),
];

/// Whether a permission means anything in one channel.
pub fn applies(kind: u16, bit: u8) -> bool {
    let server = matches!(bit, ADMIN | KICK | BAN | GUILD | AUDIT | NICKS | OWN_NICK | TIMEOUT | EXPRESSIONS | 43);
    let voice = matches!(bit, 8 | 9 | 20..=25 | 42 | 45 | REGION);
    let stage = matches!(bit, 32 | 55);
    !server
        && match kind {
            2 => !stage,
            4 => true,
            // Whether someone may speak there is not a permission.
            13 => !matches!(bit, 8 | 21 | 23 | 25 | 42 | 45),
            // A link only opens a page.
            998 => matches!(bit, VIEW | CHANNELS | ROLES),
            _ => !voice && !stage,
        }
}

/// What a power is called.
#[cfg(test)]
pub fn name(bit: u8) -> &'static str {
    PERMS.iter().flat_map(|g| g.1).find(|p| p.0 == bit).map_or("", |p| p.1)
}

#[test]
fn every_permission_is_listed_once() {
    let mut all: Vec<u8> = PERMS.iter().flat_map(|g| g.1.iter().map(|p| p.0)).collect();
    let n = all.len();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), n);
    assert_eq!(name(VIEW), "See channels");
    // Text channels have nothing to do with voice, and links with writing.
    assert!(applies(0, SEND) && !applies(0, CONNECT) && !applies(998, SEND));
    assert!(applies(2, CONNECT) && !applies(2, 32) && applies(13, 32) && !applies(13, SPEAK));
    assert!(!applies(4, BAN) && applies(4, CONNECT) && applies(4, SEND));
}
