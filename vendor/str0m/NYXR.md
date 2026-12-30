# str0m 0.26.0 with one change

This is the crate from crates.io without its tests, examples and documentation.
`MAX_MISORDER` in `src/streams/register_nack.rs` is 1000 instead of 100. str0m gives a
missing packet up when so many newer ones have come. At the rate of a shared screen, 100 are
a third of a second or a single whole picture, so what the server sent again came too late.

It can go with the first release of str0m that has `StreamRx::set_nack_window` (#1178).
