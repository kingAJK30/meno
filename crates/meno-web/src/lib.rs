//! The web front-end of Meno: a local or self-hosted server over the same
//! library, store and study sessions as the terminal app.

pub mod auth;
pub mod routes;
pub mod serve;
pub mod state;
pub mod view;

#[cfg(test)]
mod tests;

pub use auth::Guard;
pub use routes::router;
pub use serve::{run, WebArgs};
pub use state::{default_factory, Factory, Inner, Shared};
