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
    Seek { seconds: f64 },
    Skip { seconds: f64 },
    Point { x: f64, y: f64 },
    Tap,
    Scroll { by: f64 },
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Page {
    #[serde(default)]
    pub home: bool,
    pub url: String,
    pub searchable: bool,
    pub sections: Vec<Action>,
    pub rows: Vec<Row>,
    pub details: Option<Details>,
    pub player: Option<Player>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Action {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Row {
    pub title: String,
    pub strip: bool,
    pub cards: Vec<Card>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Card {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub image: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Details {
    pub title: String,
    pub image: String,
    pub synopsis: String,
    pub actions: Vec<Action>,
    pub menus: Vec<Menu>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Player {
    pub title: String,
    pub subtitle: String,
    pub image: String,
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    pub seekable: bool,
    pub level: u8,
    pub muted: bool,
    pub actions: Vec<Action>,
    pub menus: Vec<Menu>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Menu {
    pub title: String,
    pub options: Vec<MenuOption>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MenuOption {
    pub id: String,
    pub title: String,
    pub on: bool,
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
