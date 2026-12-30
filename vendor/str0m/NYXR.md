# str0m 0.26.0 with two changes

This is the crate from crates.io without its tests, examples and documentation. Each change
has a comment that begins with "nyxr:", except the first.

1. `MAX_MISORDER` in `src/streams/register_nack.rs` is 1000 instead of 100. str0m gives a
   missing packet up when so many newer ones have come. At the rate of a shared screen, 100 are
   a third of a second or a single whole picture, so what the server sent again came too late.
   It can go with the first release of str0m that has `StreamRx::set_nack_window` (#1178).
2. Missing packets are asked for sooner and more often. LiveKit doesn't answer str0m's questions
   about the round trip of a stream, so str0m took 100 ms for it and asked again after 105.
   LiveKit also ignores requests that come within 100 ms, or two round trips, of when it sent the
   packet, so the first one is often of no use. Now `path_rtt` in `src/streams/receive.rs` has the
   round trip that ICE measured, a request is repeated after half of it (up to `MAX_NACKS`, 12
   times instead of 5), and `NACK_PENDING_INTERVAL` in `src/session.rs` looks every 5 ms while
   something is missing, instead of every 33.
