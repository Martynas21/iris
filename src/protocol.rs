//! What phones and Iris say to each other, as JSON.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Something to do on the TV.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum TvCommand {
    Home,
    PlayPause,
    Open {
        tile: String,
    },
    VolumeUp,
    VolumeDown,
    /// Sets the volume, from 0 to 100, and unmutes.
    SetVolume {
        level: u8,
    },
    Mute,
    Back,
    ShowPairing,
    /// Shows only the page on the TV, without the browser around it, or stops doing so.
    Fullscreen,
    /// Shows the TV's tab on a TV over the network, by its name.
    Cast {
        tv: String,
    },
    StopCasting,
    Select {
        card: String,
    },
    /// Scrolls to a place between two cards, or past the last one.
    ScrollTo {
        card: String,
        next: Option<String>,
        /// How far from the start of one to the start of the other, from 0 to 1.
        #[serde(default)]
        progress: f64,
    },
    Search {
        query: String,
    },
    /// Moves to a time from the start of the video.
    Seek {
        seconds: f64,
    },
    /// Moves forward, or back if it's negative.
    Skip {
        seconds: f64,
    },
    /// Moves the pointer, by fractions of the screen's width.
    Point {
        x: f64,
        y: f64,
    },
    Tap,
    /// Scrolls under the pointer, by a fraction of the screen's height.
    Scroll {
        by: f64,
    },
    /// Replaces the text of a field on the TV.
    Type {
        field: String,
        text: String,
    },
    /// Presses Enter in a field on the TV.
    Enter {
        field: String,
    },
}

/// What the TV shows, as far as a phone needs to know.
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a separate fact about the page"
)]
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Page {
    /// Whether this is Iris's own home page. The page itself doesn't know.
    #[serde(default)]
    pub home: bool,
    /// The names of the apps that can be shown at once. The page doesn't know these either.
    #[serde(default)]
    pub ready: Vec<String>,
    /// The TV that was chosen to show this over the network, if one was.
    #[serde(default)]
    pub cast: Option<Cast>,
    pub url: String,
    /// Whether the page fills the TV, without the browser around it.
    pub fullscreen: bool,
    pub searchable: bool,
    /// Whether the touchpad suits the page better than a list of what's on it.
    pub pad: bool,
    pub sections: Vec<Action>,
    pub rows: Vec<Row>,
    /// The focused field, which is where text would go.
    pub field: Option<Field>,
    pub details: Option<Details>,
    pub player: Option<Player>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Cast {
    pub tv: String,
    pub state: CastState,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CastState {
    Connecting,
    On,
    /// It was on, and stopped without being asked to.
    Lost,
    Failed,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Action {
    pub id: String,
    pub title: String,
}

/// Something on the TV that can be typed into.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Field {
    pub id: String,
    pub label: String,
    /// Always empty for passwords.
    pub text: String,
    /// `password`, `frame` for something inside another site's frame, or an HTML `inputmode`.
    pub kind: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Row {
    pub title: String,
    /// Whether the cards scroll sideways in a single line.
    pub strip: bool,
    pub cards: Vec<Card>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Card {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub image: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Details {
    pub title: String,
    pub image: String,
    pub synopsis: String,
    pub actions: Vec<Action>,
    pub menus: Vec<Menu>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Player {
    pub title: String,
    pub subtitle: String,
    pub image: String,
    /// In seconds, like the duration.
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    pub seekable: bool,
    /// The volume, from 0 to 100.
    pub level: u8,
    pub muted: bool,
    pub actions: Vec<Action>,
    pub menus: Vec<Menu>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Menu {
    pub title: String,
    pub options: Vec<MenuOption>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct MenuOption {
    pub id: String,
    pub title: String,
    pub on: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Outcome {
    pub status: Status,
    /// The field that a tap led to, or that the pointer is over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<Field>,
    /// The options of a dropdown that was tapped, to select one of.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub menus: Vec<Menu>,
}

impl From<Status> for Outcome {
    fn from(status: Status) -> Self {
        Self {
            status,
            field: None,
            menus: Vec::new(),
        }
    }
}

/// What became of a command.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Opened,
    Playing,
    Paused,
    NoVideo,
    NoCard,
    NoField,
    Volume(u8),
    Muted,
    Done,
    PairingShown,
    Fullscreen,
    Windowed,
    /// The browser didn't let the page fill the screen.
    Refused,
}

/// The words for the command line.
impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Opened => f.write_str("Opened"),
            Self::Playing => f.write_str("Playing"),
            Self::Paused => f.write_str("Paused"),
            Self::NoVideo => f.write_str("No video on this page"),
            Self::NoCard => f.write_str("That card is no longer on the TV"),
            Self::NoField => f.write_str("That field is no longer on the TV"),
            Self::Volume(level) => write!(f, "Volume {level}%"),
            Self::Muted => f.write_str("Muted"),
            Self::Done => f.write_str("Done"),
            Self::PairingShown => f.write_str("The pairing code is on the TV."),
            Self::Fullscreen => f.write_str("Full screen"),
            Self::Windowed => f.write_str("Not full screen"),
            Self::Refused => f.write_str("The browser refused to go full screen"),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    #[test]
    fn a_page_matches_the_example_that_the_scripts_are_tested_against() {
        let example: Value =
            serde_json::from_str(include_str!("../tests/fixtures/page.json")).unwrap();
        let page: Page = serde_json::from_value(example.clone()).unwrap();
        assert_eq!(serde_json::to_value(page).unwrap(), example);
    }
}
