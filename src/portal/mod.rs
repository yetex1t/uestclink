//! Checks campus network sessions and authenticates wired and Wi-Fi connections.

mod auth;
mod profile;
mod response;
mod session;
mod transport;

pub use profile::{PROFILES, Profile};
pub use session::probe;
