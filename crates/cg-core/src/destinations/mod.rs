//! Which site a connection is for: names learned from DNS answers and from a
//! connection's first bytes. Memory only; nothing here logs a name or address.

pub mod dns;
pub mod host_peek;
mod names;

pub use names::{NAMES_CAPACITY, Names};
