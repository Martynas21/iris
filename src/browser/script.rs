//! The script that Iris runs inside whatever page the TV shows.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::audio::Audio;
use crate::protocol::{Field, Menu, Status};

const SCRIPT: &str = concat!(
    "(request) => (",
    include_str!("scripts/page.js"),
    ")(request, [",
    include_str!("scripts/youtube.js"),
    ",",
    include_str!("scripts/youtube_music.js"),
    ",",
    include_str!("scripts/netflix.js"),
    ",",
    include_str!("scripts/google.js"),
    "],",
    include_str!("scripts/screen.js"),
    ",",
    include_str!("scripts/fields.js"),
    ")"
);

/// Something for the page's script to do. Each has a function of the same name in `page.js`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "action", content = "argument", rename_all = "snake_case")]
pub enum PageAction {
    /// Describes the page, after restoring the given volume if the page hasn't had it yet.
    Read(Option<Audio>),
    GetAudio,
    SetAudio(Audio),
    Toggle,
    Pause,
    /// Moves to a time, in seconds from the start.
    Seek(f64),
    /// Moves by a number of seconds, back if it's negative.
    Skip(f64),
    Search(String),
    /// Activates a card, section, button or menu option by its ID.
    Select(String),
    /// Scrolls the page to a place between two cards, or past the last one.
    ScrollTo {
        card: String,
        next: Option<String>,
        /// How far from the start of one to the start of the other, from 0 to 1.
        progress: f64,
    },
    /// Moves the pointer, by fractions of the screen's width.
    Point {
        x: f64,
        y: f64,
    },
    Tap,
    /// Turns the wheel under the pointer, by a fraction of the screen's height.
    Wheel(f64),
    Fullscreen(FullscreenChange),
    /// Describes the focused field.
    GetField,
    /// Gets a field ready for its text to be replaced.
    Type {
        field: String,
        text: String,
    },
    /// Gets a field ready for the Enter key.
    Enter(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FullscreenChange {
    Toggle,
    /// Stops filling the screen for a while, as if it had never been filled.
    Leave,
    /// Fills the screen for a video that starts, even if it was left on this page before.
    Fill,
    /// Fills the screen again on a new page, but not if it was left on this one.
    Restore,
    /// Does what the page wanted to do when it was tapped, if the browser refused that.
    Retry,
}

impl PageAction {
    /// Whether this can start or unmute a video, which a page may only do on behalf of the user.
    pub fn needs_user(&self) -> bool {
        matches!(
            self,
            Self::Read(Some(_))
                | Self::SetAudio(_)
                | Self::Toggle
                | Self::Seek(_)
                | Self::Skip(_)
                | Self::Select(_)
                | Self::Fullscreen(_)
        )
    }
}

/// An expression that carries out the action.
impl fmt::Display for PageAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // JSON is also valid JavaScript.
        let request = serde_json::to_string(self).map_err(|_| fmt::Error)?;
        write!(f, "({SCRIPT})({request})")
    }
}

/// What the page's script answers. It can't do everything itself, and leaves the rest to Iris.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Reaction {
    Done(Status),
    Navigate(String),
    MoveTo {
        x: f64,
        y: f64,
        /// The one under the pointer.
        #[serde(default)]
        field: Option<Field>,
    },
    Click {
        x: f64,
        y: f64,
    },
    Wheel {
        x: f64,
        y: f64,
        by: f64,
    },
    /// Replaces the focused field's text.
    Insert(String),
    PressEnter,
    /// The tap was on a dropdown, whose options these are.
    Choose(Vec<Menu>),
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn request(action: &PageAction) -> Value {
        let script = action.to_string();
        let request = script
            .strip_prefix(&format!("({SCRIPT})("))
            .and_then(|rest| rest.strip_suffix(')'))
            .unwrap();
        serde_json::from_str(request).unwrap()
    }

    #[test]
    fn typed_text_reaches_the_page_only_as_text() {
        for text in [
            r#"x"); document.title = "changed"; (""#,
            r"back\slash 'quotes' `${1}`",
            "two\nlines\u{2028}ąž 🎬",
        ] {
            assert_eq!(
                request(&PageAction::Search(text.into())),
                json!({ "action": "search", "argument": text })
            );
        }
    }

    #[test]
    fn arguments_keep_their_types() {
        let audio = Audio {
            level: 40,
            muted: true,
        };
        for (action, expected) in [
            (PageAction::Toggle, json!({ "action": "toggle" })),
            (
                PageAction::Read(None),
                json!({ "action": "read", "argument": null }),
            ),
            (
                PageAction::SetAudio(audio),
                json!({ "action": "set_audio", "argument": { "level": 40, "muted": true } }),
            ),
            (
                PageAction::Skip(-10.0),
                json!({ "action": "skip", "argument": -10.0 }),
            ),
            (
                PageAction::Point { x: 0.5, y: 0.25 },
                json!({ "action": "point", "argument": { "x": 0.5, "y": 0.25 } }),
            ),
        ] {
            assert_eq!(request(&action), expected);
        }
    }
}
