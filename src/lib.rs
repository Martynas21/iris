//! A TV interface for a second display, controlled from a phone.
//!
//! Iris opens a browser with a home page for the TV ([`browser`]), and serves that page and a
//! remote control for phones ([`server`]). What a phone asks for is described by [`protocol`],
//! and carried out in the browser through the Chrome `DevTools` Protocol.

pub mod app;
pub mod browser;
pub mod browser_choice;
pub mod cli;
pub mod client;
pub mod config;
pub mod pairing;
pub mod platform;
pub mod protocol;
pub mod server;
