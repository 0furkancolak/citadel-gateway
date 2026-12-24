//! What the operating system asks of the running program.

use std::io::{self, IsTerminal};

use tokio::signal::unix::{Signal, SignalKind, signal};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Demand {
    Stop,
    ReloadConfig,
}

pub struct Signals {
    interrupt: Signal,
    terminate: Signal,
    hangup: Signal,
    started_with: AttachedTerminals,
}

impl Signals {
    pub fn register() -> io::Result<Self> {
        Ok(Self {
            interrupt: signal(SignalKind::interrupt())?,
            terminate: signal(SignalKind::terminate())?,
            hangup: signal(SignalKind::hangup())?,
            started_with: AttachedTerminals::now(),
        })
    }

    pub async fn next(&mut self) -> Demand {
        tokio::select! {
            _ = self.interrupt.recv() => Demand::Stop,
            _ = self.terminate.recv() => Demand::Stop,
            _ = self.hangup.recv() => self.meaning_of_hangup(),
        }
    }

    pub async fn stop(&mut self) {
        while self.next().await != Demand::Stop {}
    }

    /// A closed terminal window sends the same signal as a reload request. Without this check
    /// the gateway would live on unseen.
    fn meaning_of_hangup(&self) -> Demand {
        if AttachedTerminals::now() == self.started_with { Demand::ReloadConfig } else { Demand::Stop }
    }
}

/// Which standard streams are a working terminal. A terminal that hung up no longer counts.
#[derive(PartialEq, Eq)]
struct AttachedTerminals {
    input: bool,
    output: bool,
    errors: bool,
}

impl AttachedTerminals {
    fn now() -> Self {
        Self {
            input: io::stdin().is_terminal(),
            output: io::stdout().is_terminal(),
            errors: io::stderr().is_terminal(),
        }
    }
}
