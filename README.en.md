<p align="center"><img src="assets/logo/logo.svg" width="128" alt="citadel-gateway logo"></p>

# citadel-gateway

[Türkçe](README.md)

A small gateway that stands in front of your HTTP services. It checks the API key of a request, applies rate limits and forwards the request to the right service by its path. One program, one TOML file, no database.

What it can do:

- Routes by path prefix and host name, with several weighted targets per route, health checks, retries and a circuit breaker
- API keys stored as SHA-256 hashes, with allowed paths, an expiry date, and daily or monthly quotas
- Rate limits per key and per route, address allow and deny lists
- HTTPS on the listening side and towards services; renewed certificate files are picked up while running
- WebSocket, CORS, header rules, fixed replies, maintenance mode and a small response cache
- Text or JSON access log, Prometheus metrics and a live terminal screen
- Reload on `SIGHUP` (not on Windows), or whenever the config file changes (`watch_config = true`)

Bodies are streamed, never collected in memory, except responses that go into the cache.

## Install

**macOS and Linux**, with [Homebrew](https://brew.sh). The Mac package runs on Apple Silicon and Intel:

```sh
brew install 0furkancolak/tap/citadel-gateway
```

**Windows**, with [Scoop](https://scoop.sh):

```powershell
scoop bucket add 0furkancolak https://github.com/0furkancolak/scoop-bucket
scoop install citadel-gateway
```

Installers are on [the page of the latest release](https://github.com/0furkancolak/citadel-gateway/releases/latest): `-setup.exe` for Windows, `.deb` for Debian and Ubuntu. The Windows file is not signed, so Windows warns when it is opened.

**From a package.** Download the file for your system from the [Releases](https://github.com/0furkancolak/citadel-gateway/releases) page. There are packages for macOS on Apple Silicon and Intel and for Windows on x86_64 (`.zip`), and for Linux on x86_64 (`.tar.gz`, needs glibc 2.35 or newer, such as Ubuntu 22.04). On Linux:

```sh
sha256sum --ignore-missing -c SHA256SUMS
tar -xzf citadel-gateway-0.2.0-x86_64-unknown-linux-gnu.tar.gz
cd citadel-gateway-0.2.0-x86_64-unknown-linux-gnu
./citadel-gateway --version
```

On macOS:

```sh
shasum -a 256 --ignore-missing -c SHA256SUMS
unzip citadel-gateway-0.2.0-universal-apple-darwin.zip
cd citadel-gateway-0.2.0-universal-apple-darwin
./citadel-gateway --version
```

The Mac package is signed and approved by Apple. Its Intel half was tried with Rosetta, not on a real Intel Mac. The Windows package is not signed, so Windows warns when a copy downloaded by hand is opened.

To call it by name from any folder, copy it to `~/.local/bin`. That folder is not in `PATH` on macOS; this line in `~/.zshrc` adds it: `export PATH="$HOME/.local/bin:$PATH"`

**From source.** You need the current stable Rust and a C compiler:

```sh
cargo build --release
```

The program is then at `target/release/citadel-gateway`. The examples below assume that you are in the folder of the program and that `gateway.example.toml` is there too.

## Try it

```sh
mkdir -p site
echo hello > site/a.txt
python3 -m http.server 9002 --bind 127.0.0.1 -d site &
./citadel-gateway gateway.example.toml &
curl -i -H 'X-API-Key: ornek-anahtar-gercekte-kullanmayin' http://127.0.0.1:8080/api/files/a.txt
```

The key above is a public example. Make your own:

```sh
./citadel-gateway new-key mobile
```

This shows the key once and prints the `[[keys]]` entry for the config. A complete config can be this short:

```toml
[rate_limit]
requests_per_second = 5
burst = 10

[[keys]]
name = "mobile"
sha256 = "8870895223703bb755483b5051e73d32cd9d64a35691a1c71fc5425341b61239"

[[routes]]
prefix = "/api/files"
upstream = "http://127.0.0.1:9002"
strip_prefix = true
```

Other commands:

| Command | What it does |
| --- | --- |
| `check <config.toml>` | Explains what is wrong with a config, without listening |
| `routes <config.toml>` | Shows which path goes where |
| `hash-key` | Reads a key from standard input and prints its hash |
| `monitor <address>` | Watches a running gateway through its `metrics_listen` address |

Every setting is in [gateway.example.toml](gateway.example.toml), with comments in Turkish.

## Limits

- Only HTTP/1.1. No HTTP/2, HTTP/3 or gRPC.
- It does not get certificates; another tool has to renew the files.
- Without `tls`, keys travel in the clear. It listens on `127.0.0.1` unless told otherwise.
- Rate limits, cache and metrics live in memory and are not shared between copies of the program.
- A crash can lose the quota counts of about the last second.
- A request that was already sent is repeated only at the same target, and only if it is safe to repeat.
- Hashes are unsalted SHA-256: good for long random keys, not for guessable passwords.
- On Windows the tests run on a Windows Server 2022 machine of GitHub, but nobody has used it by hand. There is no `SIGHUP`; `watch_config = true` rereads the config instead. Ctrl+C and Ctrl+Break stop the program after the running requests, and so does closing the window, but Windows ends the program about 5 seconds after that. The tests use Ctrl+Break; Ctrl+C, closing the window and the `monitor` screen were not tried there. It does not install itself as a Windows service.
- The quota file is readable only by its owner on Linux and macOS. On Windows it gets the permissions of its folder; it holds key names and counts, never a key.
- On macOS it was tried only on macOS 27.3, Apple M4, built from source and with local services: commands, error answers, streaming, WebSocket, CORS, rereading the config and the certificate, the quota file, shutdown, IPv6 and the `monitor` screen. A real terminal window, a public https service, running under launchd and long load were not tried.
- A request can use two open files (client and service connection). On macOS the program raises its limit of open files to fit `max_connections`; on Linux you may have to raise it yourself (`ulimit -n`).
- On macOS, `monitor` does not open when its standard input is not a terminal.
- The `openssl` of macOS (LibreSSL) writes elliptic curve keys in a form that the TLS library refuses by default. Add `-pkeyopt ec_param_enc:named_curve`.

The [Turkish README](README.md) has the full list and describes every step a request takes.

## License

[Apache-2.0](LICENSE). The licenses of the libraries inside the program are in [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt).
