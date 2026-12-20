//! Platform- and GUI-independent core of Chronos.
//!
//! Everything in this library is free of egui and Windows API code, so it can be
//! unit-tested in isolation and reused on another operating system. The GUI,
//! renderer and Windows integration live in the binary crate (`main.rs`).

pub mod clock;
pub mod media;
pub mod settings;
pub mod utils;
