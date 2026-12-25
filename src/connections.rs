//! Tells open connections to finish, and waits until they have.

use tokio::sync::watch;

pub struct Connections(watch::Sender<bool>);

/// Held by a connection for as long as the shutdown has to wait for it.
pub struct OpenConnection(watch::Receiver<bool>);

impl Connections {
    pub fn new() -> Self {
        Self(watch::Sender::new(false))
    }

    pub fn open(&self) -> OpenConnection {
        OpenConnection(self.0.subscribe())
    }

    pub async fn finish(self) {
        self.0.send_replace(true);
        self.0.closed().await;
    }
}

impl OpenConnection {
    pub async fn asked_to_finish(&mut self) {
        // An error means that the server is gone, which asks for the same.
        let _ = self.0.wait_for(|finishing| *finishing).await;
    }
}
