//! Holds the active gateway and replaces it when the config is reread.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, PoisonError, RwLock};

use crate::config::{self, Config};
use crate::log;
use crate::proxy::Gateway;

pub struct LiveGateway {
    config_path: PathBuf,
    startup: StartupSettings,
    current: RwLock<Arc<Gateway>>,
}

/// Settings of the listening socket, which a reload does not touch.
#[derive(PartialEq, Eq)]
struct StartupSettings {
    listen: SocketAddr,
    max_connections: u32,
}

impl StartupSettings {
    fn of(config: &Config) -> Self {
        Self { listen: config.listen, max_connections: config.max_connections() }
    }
}

impl LiveGateway {
    pub fn new(config_path: PathBuf, config: Config) -> Self {
        let startup = StartupSettings::of(&config);
        Self { config_path, startup, current: RwLock::new(Arc::new(Gateway::new(config))) }
    }

    /// Requests keep the gateway they started with, so a reload never changes one midway.
    pub fn current(&self) -> Arc<Gateway> {
        self.current.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Only a complete and valid config takes effect.
    pub fn reload(&self) {
        let config = match config::load(&self.config_path) {
            Ok(config) => config,
            Err(message) => {
                log::problem(&format!("config not reloaded, the old one stays active: {message}"));
                return;
            }
        };
        if StartupSettings::of(&config) != self.startup {
            log::problem("`listen` and `max_connections` change only after a restart");
        }
        let gateway = Arc::new(self.current().succeeded_by(config));
        *self.current.write().unwrap_or_else(PoisonError::into_inner) = gateway;
        log::info("config reloaded");
    }
}
