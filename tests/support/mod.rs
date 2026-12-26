//! Runs the real binary against fake upstreams on ephemeral loopback ports.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[cfg_attr(unix, path = "unix.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod platform;

pub const KEY: &str = "e2e-first-key-not-a-real-secret";
pub const OTHER_KEY: &str = "e2e-second-key-not-a-real-secret";
const KEY_SHA256: &str = "cc3221459479cf036f9d8fe908f4ab7451702b30cff77262235c2a571b674832";
const OTHER_KEY_SHA256: &str = "d8f2302878b1488bcd3dd3b6adbe0b2916b404ea2cd6fc771e0dbe7dc7c38372";

/// Generous, so that only a real hang trips it.
pub const PATIENCE: Duration = Duration::from_secs(20);

pub struct Settings {
    pub max_body_bytes: u64,
    pub upstream_timeout_ms: u64,
    pub stream_idle_timeout_ms: u64,
    pub shutdown_timeout_ms: u64,
    pub max_connections: u32,
    pub burst: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            max_body_bytes: 1024,
            upstream_timeout_ms: 15_000,
            stream_idle_timeout_ms: 15_000,
            shutdown_timeout_ms: 15_000,
            max_connections: 100,
            burst: 100,
        }
    }
}

impl Settings {
    pub fn to_toml(&self, upstream: SocketAddr) -> String {
        format!(
            r#"
listen = "127.0.0.1:0"
max_body_bytes = {}
upstream_timeout_ms = {}
stream_idle_timeout_ms = {}
shutdown_timeout_ms = {}
max_connections = {}

[rate_limit]
requests_per_second = 0.01
burst = {}

[[keys]]
name = "first"
sha256 = "{KEY_SHA256}"

[[keys]]
name = "second"
sha256 = "{OTHER_KEY_SHA256}"

[[routes]]
prefix = "/up"
upstream = "http://{upstream}"

[[routes]]
prefix = "/strip"
upstream = "http://{upstream}"
strip_prefix = true
"#,
            self.max_body_bytes,
            self.upstream_timeout_ms,
            self.stream_idle_timeout_ms,
            self.shutdown_timeout_ms,
            self.max_connections,
            self.burst,
        )
    }
}

/// Adds settings to the `/up` route of a config made by `Settings`.
pub fn with_route_settings(toml: &str, settings: &str) -> String {
    let prefix = "prefix = \"/up\"";
    assert!(toml.contains(prefix));
    toml.replace(prefix, &format!("{prefix}\n{settings}"))
}

pub struct TempFile(pub PathBuf);

impl TempFile {
    pub fn new(content: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("citadel-gateway-test-{}-{number}.toml", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::write(&path, content).unwrap();
        Self(path)
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub fn gateway_command() -> Command {
    Command::new(env!("CARGO_BIN_EXE_citadel-gateway"))
}

pub struct Gateway {
    process: Child,
    pub address: SocketAddr,
    output: Arc<Mutex<String>>,
    config: TempFile,
}

impl Gateway {
    pub fn start(settings: Settings, upstream: SocketAddr) -> Self {
        Self::start_with(&settings.to_toml(upstream))
    }

    pub fn start_with(toml: &str) -> Self {
        Self::start_through(gateway_command(), toml)
    }

    /// Starts a command that runs the gateway with the config path as its last argument.
    pub fn start_through(mut command: Command, toml: &str) -> Self {
        let config = TempFile::new(&platform::reloadable(toml));
        platform::prepare(&mut command);
        let mut process =
            command.arg(&config.0).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let output = Arc::new(Mutex::new(String::new()));
        collect_lines(process.stdout.take().unwrap(), output.clone());
        collect_lines(process.stderr.take().unwrap(), output.clone());
        let address = wait_for_address(&mut process, &output);
        Self { process, address, output, config }
    }

    pub fn output(&self) -> String {
        self.output.lock().unwrap().clone()
    }

    pub fn wait_for_output(&self, expected: &str) {
        wait_until(expected, || self.output().contains(expected));
    }

    pub fn terminate(&self) {
        platform::terminate(self.process.id());
    }

    #[cfg(unix)]
    pub fn signal(&self, signal: &str) {
        platform::signal(self.process.id(), signal);
    }

    #[cfg(unix)]
    pub fn process_id(&self) -> String {
        self.process.id().to_string()
    }

    /// Replaces the config file, asks for a reload and waits for the outcome.
    pub fn reload_with(&self, toml: &str, outcome: &str) {
        let count = || self.output().matches(outcome).count();
        let before = count();
        self.rewrite_config(toml);
        platform::ask_for_reload(self.process.id());
        wait_until(outcome, || count() > before);
    }

    pub fn wait_for_exit(&mut self) -> ExitStatus {
        let mut status = None;
        wait_until("process exit", || {
            status = self.process.try_wait().unwrap();
            status.is_some()
        });
        status.unwrap()
    }

    pub fn connect(&self) -> TcpStream {
        let stream = TcpStream::connect(self.address).unwrap();
        stream.set_read_timeout(Some(PATIENCE)).unwrap();
        stream.set_write_timeout(Some(PATIENCE)).unwrap();
        stream
    }

    /// Sends raw bytes and reads until the gateway closes the connection.
    pub fn exchange(&self, request: &str) -> Reply {
        let mut stream = self.connect();
        stream.write_all(request.as_bytes()).unwrap();
        Reply::read_from(stream)
    }

    /// Replaces the config file without telling the gateway.
    pub fn rewrite_config(&self, toml: &str) {
        fs::write(&self.config.0, platform::reloadable(toml)).unwrap();
    }

    pub fn get(&self, path: &str, key: &str) -> Reply {
        self.exchange(&get_request(path, key))
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

pub fn get_request(path: &str, key: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: gateway\r\nX-API-Key: {key}\r\nConnection: close\r\n\r\n")
}

fn collect_lines(source: impl Read + Send + 'static, output: Arc<Mutex<String>>) {
    thread::spawn(move || {
        for line in BufReader::new(source).lines().map_while(Result::ok) {
            output.lock().unwrap().push_str(&(line + "\n"));
        }
    });
}

fn wait_for_address(process: &mut Child, output: &Mutex<String>) -> SocketAddr {
    let mut address = None;
    wait_until("listening line", || {
        address = output
            .lock()
            .unwrap()
            .lines()
            .find_map(|line| line.strip_prefix("listening on "))
            .and_then(|url| url.split_once("://").map(|(_, address)| address))
            .and_then(|text| text.parse().ok());
        let exited = process.try_wait().unwrap();
        assert!(address.is_some() || exited.is_none(), "the gateway did not start");
        address.is_some()
    });
    address.unwrap()
}

pub fn wait_until(what: &str, condition: impl FnMut() -> bool) {
    assert!(is_true_in_time(condition), "timed out waiting for: {what}");
}

pub fn is_true_in_time(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + PATIENCE;
    while !condition() {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
    true
}

pub struct Reply {
    pub status: u16,
    head: String,
    pub body: String,
}

impl Reply {
    pub fn read_from(mut stream: impl Read) -> Self {
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        let (head, body) = text.split_once("\r\n\r\n").expect("a complete response head");
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        Self { status, head: head.to_owned(), body: body.to_owned() }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        header(&self.head, name)
    }

    pub fn headers(&self, name: &str) -> Vec<&str> {
        headers(&self.head, name)
    }
}

pub fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    headers(head, name).first().copied()
}

fn headers<'a>(head: &'a str, name: &str) -> Vec<&'a str> {
    head.lines()
        .filter_map(|line| line.split_once(':'))
        .filter(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim())
        .collect()
}

/// Starts a server that hands every connection to `handler` on its own thread.
pub fn upstream(handler: impl Fn(TcpStream) + Send + Sync + 'static) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let handler = Arc::new(handler);
    thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            stream.set_read_timeout(Some(PATIENCE)).unwrap();
            let handler = handler.clone();
            thread::spawn(move || handler(stream));
        }
    });
    address
}

/// An address that refuses connections until the test process ends.
pub fn unused_address() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    // The outgoing end of a connection keeps its port reserved, and nobody listens there. A socket
    // that is only bound would do on Linux, but macOS leaves attempts to reach it unanswered.
    let connection = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let address = connection.local_addr().unwrap();
    // Closing either end would free the port, and the server of another test could get it.
    std::mem::forget((listener, connection));
    address
}

/// Reads a head and its body, whether sized or chunked, and returns the raw text.
pub fn read_request(stream: &mut TcpStream) -> String {
    let mut received = Vec::new();
    while !is_complete_request(&received) {
        let mut buffer = [0; 4096];
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(count) => received.extend_from_slice(&buffer[..count]),
        }
    }
    String::from_utf8(received).unwrap()
}

fn is_complete_request(received: &[u8]) -> bool {
    let text = String::from_utf8_lossy(received);
    let Some((head, body)) = text.split_once("\r\n\r\n") else {
        return false;
    };
    if header(head, "transfer-encoding").is_some() {
        return body.ends_with("0\r\n\r\n");
    }
    let expected = header(head, "content-length").map_or(0, |length| length.parse().unwrap());
    body.len() >= expected
}

/// Ignores failures: the gateway may already have cut the connection on purpose.
pub fn respond(stream: &mut TcpStream, response: &str) {
    let _ = stream.write_all(response.as_bytes());
}

pub fn respond_ok(stream: &mut TcpStream, body: &str) {
    let length = body.len();
    let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
    respond(stream, &(head + body));
}

/// Replies with the raw request it received.
pub fn echo_upstream() -> SocketAddr {
    upstream(|mut stream| {
        let request = read_request(&mut stream);
        respond_ok(&mut stream, &request);
    })
}

/// Blocks until the other side closes the connection.
pub fn wait_for_close(stream: &mut TcpStream) -> bool {
    let mut buffer = [0; 4096];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => return true,
            Ok(_) => {}
            Err(error) => return error.kind() == std::io::ErrorKind::ConnectionReset,
        }
    }
}

/// Reads a request or response head, one byte at a time so that no body byte is consumed.
pub fn read_head(stream: &mut TcpStream) -> String {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        stream.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    String::from_utf8(head).unwrap()
}
