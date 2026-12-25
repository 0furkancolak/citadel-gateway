//! `monitor`: a live view of a running gateway, read from its metrics address.

use std::io::{self, IsTerminal};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use http_body_util::{BodyExt, Empty, Limited};
use hyper::StatusCode;
use hyper::body::Bytes;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyModifiers};
use tokio::runtime::{Builder, Runtime};
use tokio::time::timeout;

mod samples;
mod traffic;
mod view;

use traffic::{Snapshot, Traffic};

const REFRESH_INTERVAL: Duration = Duration::from_secs(1);
/// Also the longest time a key press can go unanswered.
const ANSWER_TIMEOUT: Duration = Duration::from_millis(900);
const MAX_ANSWER_BYTES: usize = 16 * 1024 * 1024;

type HttpClient = Client<HttpConnector, Empty<Bytes>>;

/// What the screen shows about the connection to the gateway.
pub enum Status {
    Connected,
    Unreachable(String),
}

pub fn run(address: &str) -> Result<(), String> {
    let address: SocketAddr = address
        .parse()
        .map_err(|_| "the address must look like 127.0.0.1:9464, as in `metrics_listen`".to_owned())?;
    if !io::stdout().is_terminal() {
        return Err("`monitor` needs a terminal; scripts can read /metrics directly".to_owned());
    }
    let runtime = Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("cannot start: {error}"))?;
    let mut terminal = ratatui::try_init().map_err(|error| format!("cannot use the terminal: {error}"))?;
    let outcome = show_until_quit(&mut terminal, &runtime, address);
    ratatui::restore();
    outcome.map_err(|error| format!("the terminal failed: {error}"))
}

fn show_until_quit(terminal: &mut DefaultTerminal, runtime: &Runtime, address: SocketAddr) -> io::Result<()> {
    let client = Client::builder(TokioExecutor::new()).build(HttpConnector::new());
    let mut traffic = Traffic::default();
    loop {
        let started = Instant::now();
        let status = match runtime.block_on(fetch(&client, address)) {
            Ok(text) => {
                traffic.update(Snapshot::read(&text), Instant::now());
                Status::Connected
            }
            Err(problem) => Status::Unreachable(problem),
        };
        terminal.draw(|frame| view::draw(frame, address, &status, &traffic))?;
        while started.elapsed() < REFRESH_INTERVAL {
            if !event::poll(REFRESH_INTERVAL.saturating_sub(started.elapsed()))? {
                break;
            }
            match event::read()? {
                Event::Key(key) if asks_to_quit(key.code, key.modifiers) => return Ok(()),
                Event::Resize(..) => {
                    terminal.draw(|frame| view::draw(frame, address, &status, &traffic))?;
                }
                _ => {}
            }
        }
    }
}

/// The terminal is in raw mode, so Ctrl-C arrives as a key and not as a signal.
fn asks_to_quit(code: KeyCode, modifiers: KeyModifiers) -> bool {
    let is_interrupt = code == KeyCode::Char('c') && modifiers.contains(KeyModifiers::CONTROL);
    is_interrupt || matches!(code, KeyCode::Char('q') | KeyCode::Esc)
}

async fn fetch(client: &HttpClient, address: SocketAddr) -> Result<String, String> {
    let url = format!("http://{address}/metrics").parse().map_err(|_| "unusable address".to_owned())?;
    let exchange = async {
        let response = client.get(url).await.map_err(|_| "no connection".to_owned())?;
        if response.status() != StatusCode::OK {
            return Err(format!("it answered {}", response.status()));
        }
        let body = Limited::new(response.into_body(), MAX_ANSWER_BYTES);
        body.collect().await.map(|body| body.to_bytes()).map_err(|_| "unreadable answer".to_owned())
    };
    let bytes = timeout(ANSWER_TIMEOUT, exchange).await.map_err(|_| "no answer in time".to_owned())??;
    String::from_utf8(bytes.into()).map_err(|_| "unreadable answer".to_owned())
}
