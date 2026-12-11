# Rename the terminal crate to meno-tui

Status: resolved

`crates/meno` is now `crates/meno-tui`; the binary is still `meno`. The settings table moved to `meno-core::settings` so both front-ends share it.
