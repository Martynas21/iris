use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum TvCommand {
    Home,
    PlayPause,
    Open { tile: String },
    VolumeUp,
    VolumeDown,
    Mute,
    Back,
    ShowPairing,
    Select { card: String },
    ScrollTo { card: String },
    Search { query: String },
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Page {
    #[serde(default)]
    pub home: bool,
    pub url: String,
    pub searchable: bool,
    pub cards: Vec<Card>,
    pub details: Option<Details>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Card {
    pub id: String,
    pub title: String,
    pub image: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Details {
    #[serde(flatten)]
    pub card: Card,
    pub synopsis: String,
    pub play: Option<String>,
    pub episodes: Vec<Card>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Outcome {
    pub status: Status,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Opened,
    Playing,
    Paused,
    NoVideo,
    NoCard,
    Volume(u8),
    Muted,
    Done,
    PairingShown,
}
