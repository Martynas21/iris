use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use serde_json::json;
use tokio::time::{Instant, MissedTickBehavior, interval};

use super::devtools::Connection;

const FRAME: Duration = Duration::from_millis(16);
/// A page that was stuck for longer than this carries on from there, instead of jumping.
const LONGEST_FRAME: Duration = Duration::from_millis(50);
/// How long it takes to cover about two thirds of what's left, however much that is.
const PACE: Duration = Duration::from_millis(80);

/// Turns the mouse wheel in small steps, one for each frame. Phones send bigger ones, less often.
///
/// These are real turns of the wheel, so they scroll whatever is under the pointer.
#[derive(Clone, Debug, Default)]
pub struct Glide(Arc<Mutex<State>>);

#[derive(Debug, Default)]
struct State {
    x: f64,
    y: f64,
    left: f64,
    is_moving: bool,
}

impl Glide {
    /// Adds to the distance that's left, or replaces it if it's in the other direction.
    pub fn push(&self, tab: Connection, x: f64, y: f64, by: f64) {
        let mut state = self.lock();
        (state.x, state.y) = (x, y);
        state.left = if state.left * by < 0.0 {
            by
        } else {
            state.left + by
        };
        if !state.is_moving {
            state.is_moving = true;
            tokio::spawn(self.clone().run(tab));
        }
    }

    pub fn stop(&self) {
        self.lock().left = 0.0;
    }

    async fn run(self, tab: Connection) {
        let mut frames = interval(FRAME);
        // After a slow frame, the next ones don't hurry to make up for it.
        frames.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut last = Instant::now().checked_sub(FRAME);
        loop {
            let now = frames.tick().await;
            let passed = last.map_or(FRAME, |last| now.saturating_duration_since(last));
            last = Some(now);
            let Some(event) = self.lock().next_event(passed.min(LONGEST_FRAME)) else {
                return;
            };
            // The next command finds out what's wrong with the tab, and says so.
            if tab.run("Input.dispatchMouseEvent", event).await.is_err() {
                self.stop();
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl State {
    /// The next turn of the wheel, or nothing if it has arrived.
    fn next_event(&mut self, passed: Duration) -> Option<serde_json::Value> {
        if self.left == 0.0 {
            self.is_moving = false;
            return None;
        }
        let share = 1.0 - (-passed.as_secs_f64() / PACE.as_secs_f64()).exp();
        // Whole pixels, and at least one, so that it arrives.
        let distance = (self.left.abs() * share).ceil().min(self.left.abs());
        let by = distance.copysign(self.left);
        self.left -= by;
        Some(json!({ "type": "mouseWheel", "x": self.x, "y": self.y, "deltaX": 0, "deltaY": by }))
    }
}
