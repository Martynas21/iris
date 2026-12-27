use serde::{Deserialize, Serialize};

use crate::protocol::Status;

const STEP: u8 = 10;
const LOUDEST: u8 = 100;

#[derive(Clone, Copy, Debug)]
pub enum VolumeChange {
    Up,
    Down,
    To(u8),
    ToggleMute,
}

/// How loud a video is, from 0 to 100, and whether it's muted.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct Audio {
    pub level: u8,
    pub muted: bool,
}

impl Audio {
    /// Turning the volume up or choosing a level also unmutes. Turning it down doesn't.
    pub fn after(self, change: VolumeChange) -> Self {
        match change {
            VolumeChange::Up => Self {
                level: self.level.saturating_add(STEP).min(LOUDEST),
                muted: false,
            },
            VolumeChange::Down => Self {
                level: self.level.saturating_sub(STEP),
                ..self
            },
            VolumeChange::To(level) => Self {
                level: level.min(LOUDEST),
                muted: false,
            },
            VolumeChange::ToggleMute => Self {
                muted: !self.muted,
                ..self
            },
        }
    }
}

impl From<Audio> for Status {
    fn from(audio: Audio) -> Self {
        if audio.muted {
            Self::Muted
        } else {
            Self::Volume(audio.level)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_stays_between_0_and_100() {
        for (level, change, expected) in [
            (50, VolumeChange::Up, 60),
            (50, VolumeChange::Down, 40),
            (95, VolumeChange::Up, 100),
            (100, VolumeChange::Up, 100),
            (5, VolumeChange::Down, 0),
            (0, VolumeChange::Down, 0),
            (50, VolumeChange::To(37), 37),
            (50, VolumeChange::To(255), 100),
        ] {
            let muted = false;
            let audio = Audio { level, muted }.after(change);
            assert_eq!(audio.level, expected, "{level} {change:?}");
        }
    }

    #[test]
    fn unmuting_restores_the_previous_level() {
        let audio = Audio {
            level: 70,
            muted: false,
        };
        let muted = audio.after(VolumeChange::ToggleMute);
        assert!(muted.muted);
        assert_eq!(muted.after(VolumeChange::ToggleMute), audio);
        assert!(!muted.after(VolumeChange::Up).muted);
        assert!(!muted.after(VolumeChange::To(40)).muted);
        assert!(muted.after(VolumeChange::Down).muted);
    }
}
