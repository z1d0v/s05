//! In-memory scripted client backend for deterministic testing without
//! spawning `session-client` or touching the Session network.

use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;

use crate::protocol::{HelperCommand, HelperEvent};

/// Scripted in-memory backend pairing a command log with an event push channel.
#[derive(Debug, Clone)]
pub struct FakeClient {
    tx: mpsc::Sender<HelperEvent>,
    commands: Arc<Mutex<Vec<HelperCommand>>>,
}

impl FakeClient {
    /// Create a new `(FakeClient, Receiver<HelperEvent>)` pair.
    pub fn pair() -> (Self, mpsc::Receiver<HelperEvent>) {
        let (tx, rx) = mpsc::channel(128);
        (
            Self {
                tx,
                commands: Arc::new(Mutex::new(Vec::new())),
            },
            rx,
        )
    }

    /// Record a command sent by the caller.
    pub fn record_command(&self, cmd: HelperCommand) {
        if let Ok(mut guard) = self.commands.lock() {
            guard.push(cmd);
        }
    }

    /// Push a scripted `HelperEvent` to the receiver.
    pub async fn push_event(&self, ev: HelperEvent) {
        let _ = self.tx.send(ev).await;
    }

    /// Snapshot all recorded commands.
    pub fn recorded_commands(&self) -> Vec<HelperCommand> {
        self.commands.lock().map(|g| g.clone()).unwrap_or_default()
    }
}
