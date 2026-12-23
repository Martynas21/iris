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
    Volume(u8),
    Muted,
    Done,
    PairingShown,
}
