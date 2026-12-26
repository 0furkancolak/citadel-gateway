//! What the operating system asks of the running program.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub use unix::Signals;
#[cfg(windows)]
pub use windows::Signals;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Demand {
    Stop,
    /// Windows has no such signal. `watch_config` does the same there.
    #[cfg(unix)]
    ReloadConfig,
}

impl Signals {
    pub async fn stop(&mut self) {
        while self.next().await != Demand::Stop {}
    }
}
