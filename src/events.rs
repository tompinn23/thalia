//! Phoenix.PubSub's stand-in: one broadcast channel every part of the server publishes to and
//! anything (SSE streams, background queues) may subscribe to, filtering by topic.

use serde_json::Value;
use tokio::sync::broadcast;

#[derive(Clone, Debug)]
pub struct Event {
    /// What it's about, as the Elixir topics were named: "scans", "library:3", "now_playing", ...
    pub topic: String,
    /// The event's name within the topic: "scan_updated", ...
    pub name: String,
    pub payload: Value,
}

#[derive(Clone)]
pub struct Events(broadcast::Sender<Event>);

impl Default for Events {
    fn default() -> Self {
        Events(broadcast::channel(1024).0)
    }
}

impl Events {
    pub fn publish(&self, topic: impl Into<String>, name: impl Into<String>, payload: Value) {
        // No subscribers is fine.
        let _ = self.0.send(Event {
            topic: topic.into(),
            name: name.into(),
            payload,
        });
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.0.subscribe()
    }
}
