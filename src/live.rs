//! Holds the active gateway and replaces it when the config or a certificate is reread.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard};

use tokio_rustls::TlsAcceptor;

use crate::config::{self, Config};
use crate::file_watch::FileWatch;
use crate::log;
use crate::peer::Protocol;
use crate::proxy::Gateway;
use crate::tls::TlsFiles;

pub struct LiveGateway {
    config_path: PathBuf,
    startup: StartupSettings,
    active: RwLock<Active>,
    watches: Mutex<Watches>,
}

struct Active {
    gateway: Arc<Gateway>,
    tls: Option<Tls>,
}

#[derive(Clone)]
struct Tls {
    files: TlsFiles,
    acceptor: TlsAcceptor,
}

impl Tls {
    fn load(files: TlsFiles) -> Result<Self, String> {
        Ok(Self { acceptor: files.load()?, files })
    }
}

/// Settings of the listening socket, which a reload does not touch.
#[derive(PartialEq, Eq)]
struct StartupSettings {
    listen: SocketAddr,
    max_connections: u32,
    protocol: Protocol,
    metrics_listen: Option<SocketAddr>,
}

impl StartupSettings {
    fn of(config: &Config) -> Self {
        Self {
            listen: config.listen,
            max_connections: config.max_connections(),
            protocol: config.protocol(),
            metrics_listen: config.metrics_listen,
        }
    }
}

struct Watches {
    config: Option<FileWatch>,
    certificate: FileWatch,
}

impl Watches {
    fn new(config: Option<PathBuf>, tls: Option<&TlsFiles>) -> Self {
        let certificate_files = tls.iter().flat_map(|files| files.paths()).cloned().collect();
        Self {
            config: config.map(|path| FileWatch::new(vec![path])),
            certificate: FileWatch::new(certificate_files),
        }
    }
}

impl LiveGateway {
    pub fn start(config_path: PathBuf, mut config: Config) -> Result<Self, String> {
        let startup = StartupSettings::of(&config);
        let tls = config.tls.take().map(Tls::load).transpose()?;
        let watched_config = config.watch_config.then(|| config_path.clone());
        let watches = Mutex::new(Watches::new(watched_config, tls.as_ref().map(|tls| &tls.files)));
        let active =
            RwLock::new(Active { gateway: Arc::new(Gateway::new(config)?.with_health_checks()), tls });
        Ok(Self { config_path, startup, active, watches })
    }

    /// Requests keep the gateway they started with, so a reload never changes one midway.
    pub fn current(&self) -> Arc<Gateway> {
        self.active().gateway.clone()
    }

    /// What a new connection has to pass first, if the gateway serves HTTPS.
    pub fn tls_acceptor(&self) -> Option<TlsAcceptor> {
        self.active().tls.as_ref().map(|tls| tls.acceptor.clone())
    }

    /// Only a complete and valid config takes effect.
    pub fn reload(&self) {
        match self.try_reload() {
            Ok(()) => log::info("config reloaded"),
            Err(message) => {
                log::problem(&format!("config not reloaded, the old one stays active: {message}"));
            }
        }
    }

    fn try_reload(&self) -> Result<(), String> {
        let mut config = config::load(&self.config_path)?;
        let startup = StartupSettings::of(&config);
        let tls = match config.tls.take() {
            Some(files) if self.startup.protocol == Protocol::Https => Some(Tls::load(files)?),
            _ => self.active().tls.clone(),
        };
        let watched_config = config.watch_config.then(|| self.config_path.clone());
        let predecessor = self.current();
        let gateway = Arc::new(predecessor.succeeded_by(config)?);
        predecessor.save_usage();
        if startup != self.startup {
            log::problem(
                "`listen` and `max_connections` change only after a restart, and so does using `tls`",
            );
        }
        self.watches().follow(watched_config, tls.as_ref().map(|tls| &tls.files));
        *self.active.write().unwrap_or_else(PoisonError::into_inner) = Active { gateway, tls };
        Ok(())
    }

    /// Rereads what has changed on disk since the last look.
    pub fn check_files(&self) {
        let config_changed = self.watches().config.as_mut().is_some_and(FileWatch::has_settled_change);
        if config_changed {
            self.reload();
        }
        if self.watches().certificate.has_settled_change() {
            self.renew_certificate();
        }
    }

    fn renew_certificate(&self) {
        let Some(files) = self.active().tls.as_ref().map(|tls| tls.files.clone()) else {
            return;
        };
        match Tls::load(files) {
            Ok(tls) => {
                self.active.write().unwrap_or_else(PoisonError::into_inner).tls = Some(tls);
                log::info("certificate reloaded");
            }
            Err(message) => {
                log::problem(&format!("certificate not reloaded, the old one stays active: {message}"));
            }
        }
    }

    fn active(&self) -> RwLockReadGuard<'_, Active> {
        self.active.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn watches(&self) -> MutexGuard<'_, Watches> {
        self.watches.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Watches {
    /// Files that stay watched keep their history, so no change slips through in between.
    fn follow(&mut self, config: Option<PathBuf>, tls: Option<&TlsFiles>) {
        let wanted = Self::new(config, tls);
        if self.config.is_none() || wanted.config.is_none() {
            self.config = wanted.config;
        }
        if self.certificate.files() != wanted.certificate.files() {
            self.certificate = wanted.certificate;
        }
    }
}
