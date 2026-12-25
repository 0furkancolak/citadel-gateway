//! What the operating system asks of the running program.

use std::fs::File;
use std::io::{self, IsTerminal, Write};
use std::os::fd::AsFd;

use tokio::signal::unix::{Signal, SignalKind, signal};

/// `EIO`, the same number on Linux and macOS.
const INPUT_OUTPUT_ERROR: i32 = 5;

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
            input: is_working_terminal(&io::stdin()),
            output: is_working_terminal(&io::stdout()),
            errors: is_working_terminal(&io::stderr()),
        }
    }
}

fn is_working_terminal(stream: &(impl IsTerminal + AsFd)) -> bool {
    stream.is_terminal() && !has_hung_up(stream)
}

/// macOS still calls it a terminal after its window was closed, but refuses even an empty write.
fn has_hung_up(terminal: &impl AsFd) -> bool {
    let empty_write = terminal.as_fd().try_clone_to_owned().and_then(|copy| File::from(copy).write(&[]));
    empty_write.is_err_and(|error| error.raw_os_error() == Some(INPUT_OUTPUT_ERROR))
}
