//! The TV: a tab in a Chromium browser, driven through the Chrome `DevTools` Protocol.

mod audio;
mod cast;
mod devtools;
mod glide;
mod script;
mod session;
mod tabs;

pub use audio::VolumeChange;
pub use devtools::DevTools;
pub use script::PageAction;
pub use session::Session;
