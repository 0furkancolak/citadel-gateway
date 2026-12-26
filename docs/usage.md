# Citadel Gateway: usage reference

[Back to the README](../README.md) | [Türkçe](usage.tr.md)

## Packages and source

Installation with Homebrew, Scoop or an installer is described in the [README](../README.md#install).

**From an archive:** the [Releases](https://github.com/0furkancolak/citadel-gateway/releases) page has a `.zip` for Mac (Apple Silicon and Intel) and for x86_64 Windows, and a `.tar.gz` for x86_64 Linux. The Linux package needs glibc 2.35 or newer (Ubuntu 22.04, for example). On Linux:

```sh
sha256sum --ignore-missing -c SHA256SUMS
tar -xzf citadel-gateway-*-x86_64-unknown-linux-gnu.tar.gz
cd citadel-gateway-*-x86_64-unknown-linux-gnu
./citadel-gateway --version
```

On a Mac:

```sh
shasum -a 256 --ignore-missing -c SHA256SUMS
unzip citadel-gateway-*-universal-apple-darwin.zip
cd citadel-gateway-*-universal-apple-darwin
./citadel-gateway --version
```

The Mac package is signed and approved by Apple. Its Intel half was tried with Rosetta, not on a real Intel Mac. The Windows package is not signed, so Windows warns when a copy downloaded by hand is opened.

To call the program by its name from any folder, copy it to `~/.local/bin`. On macOS that folder is not in `PATH`. This line in `~/.zshrc` adds it: `export PATH="$HOME/.local/bin:$PATH"`

**From source:** the current stable Rust and a C compiler are enough (the TLS library `aws-lc-rs` contains C code). On a Mac the compiler comes with the Xcode command line tools.

```sh
cargo build --release
```

The program is then at `target/release/citadel-gateway`.

## Running

The examples below assume that the program and `gateway.example.toml` are in the current folder. That is the case after unpacking an archive. After a build from source, write `./target/release/citadel-gateway` instead of `./citadel-gateway`.

Create a new key. It appears only in this output and is not written to a file:

```sh
./citadel-gateway new-key mobile
```

```
API key, shown only this once:

cgw_<64 hexadecimal digits>

Entry for the config:

[[keys]]
name = "mobile"
sha256 = "<hash of the key>"
```

You can also get the hash of a key that you already have. The key is read from standard input, so it does not end up in the shell history or the process list:

```sh
./citadel-gateway hash-key < key.txt
```

Add the `[[keys]]` section from the output of `new-key` to the config file. All settings are in [gateway.example.toml](../gateway.example.toml), with comments in Turkish. The shortest form:

```toml
[rate_limit]
requests_per_second = 5
burst = 10

[[keys]]
name = "mobile"
sha256 = "8870895223703bb755483b5051e73d32cd9d64a35691a1c71fc5425341b61239"
# Optional, only for this key:
rate_limit = { requests_per_second = 50, burst = 100 }

[[routes]]
prefix = "/api/files"
upstream = "http://127.0.0.1:9002"
strip_prefix = true
```

You can try the example config with a file server. The files are served from a folder of their own, so the current folder is not exposed:

```sh
mkdir -p site
echo hello > site/a.txt
python3 -m http.server 9002 --bind 127.0.0.1 -d site &
./citadel-gateway gateway.example.toml &
curl -i -H 'X-API-Key: ornek-anahtar-gercekte-kullanmayin' http://127.0.0.1:8080/api/files/a.txt
```

```
HTTP/1.1 200 OK
server: SimpleHTTP/0.6 Python/3.13.18
content-type: text/plain
content-length: 6

hello
```

The output of the gateway itself:

```
metrics on http://127.0.0.1:9464/metrics
listening on http://127.0.0.1:8080
200 GET /api/files/a.txt client=ornek 4ms
401 GET /api/files/a.txt client=- 0ms
429 GET /api/files/a.txt client=ornek 0ms
```

Other commands:

- `check <config.toml>`: checks the config as if the program were starting, but listens on no address and writes no file. It names the line of an error, and warns about things such as an expired key or an address that is open to others without TLS.
- `routes <config.toml>`: shows which path goes where, in order of priority.
- `monitor <address>`: watches a running gateway. The address is the `metrics_listen` value of the config. `q` closes the screen.

Output of `routes gateway.example.toml`:

```
/api/files  -> http://127.0.0.1:9002, without the prefix
/users      -> http://127.0.0.1:9001 | http://127.0.0.1:9003 (weight 2)
```

A shortened example of the `monitor 127.0.0.1:9464` screen (there is a similar table for the keys, without the time column):

```
citadel-gateway 127.0.0.1:9464   19.0 req/s
┌Routes─────────────────────────────────────────────────────────────────┐
│name                      req/s     total     4xx/s     5xx/s    avg ms│
│/users                     10.0        53       0.0       0.0       4.1│
│/api/files                  9.0        55       0.0       0.0       2.0│
└───────────────────────────────────────────────────────────────────────┘
┌Targets────────────────────────────────────────────────────────────────┐
│route                          target                         state    │
│/users                         127.0.0.1:9001                 in use   │
└───────────────────────────────────────────────────────────────────────┘
```

After a change to the config, the running program can read it again:

```sh
kill -HUP "$(pgrep -x citadel-gateway)"
```

If the new config is valid, `config reloaded` is printed. If it is broken, the error is printed and the old config stays in use. Open connections are not cut, running requests finish with the config they started with, and the rate limit counters are not reset. `listen`, `max_connections`, `metrics_listen` and whether TLS is on change only after a restart. With `watch_config = true` the config is read again whenever the file changes. When the program runs in a terminal, it stops when the terminal window is closed.

Windows has no `SIGHUP`. There, `watch_config = true` rereads the config without a stop.

On Ctrl-C or `SIGTERM` no new connections are accepted, running requests get `shutdown_timeout_ms` to finish, and the program ends. A second signal ends it without this wait. On Windows, Ctrl+C and Ctrl+Break do the same. When the window is closed there, the program also waits for running requests, but Windows ends it by force after about 5 seconds.

Exit codes: 0 success, 1 runtime or config error, 2 wrong usage. `--version` prints the version.

The time in the log runs from the arrival of the request until the response headers are ready. The transfer of the body is not included.

## How it works

Every request goes through these steps in order:

1. **Address:** `allowed_ips` and `denied_ips` are checked first, if they are set. The address of the client is taken from the connection. `X-Forwarded-For` counts only when it comes from a proxy in `trusted_proxies`.
2. **Key:** the SHA-256 hash of the `X-API-Key` value is compared with all stored hashes in constant time. The config contains only the hash.
3. **Rate limit:** every key has its own token bucket. Up to `burst` requests can pass at once, and the bucket refills at `requests_per_second`. After that come the path permission of the key, the rate limit of the route and the quota of the key.
4. **Routing:** routes for the domain name of the request (`host`) come first, and among them the longest matching prefix wins. `/users` covers `/users/1` but not `/users-old`. Paths that contain `..` are refused, including forms such as `%2e%2e`, `%252e%252e` and `..;`. Different spellings of percent encoding are equal when matching: the prefix `/ürün` also covers `/%C3%BCr%C3%BCn` and `/%c3%bcr%c3%bcn`. The service receives the path as the client wrote it.
5. **Choice of target:** the targets in `upstreams` take turns according to their weights. A target that cannot be connected to moves to the end of the list for 10 seconds, and one that fails its health check stays there until it recovers. A request is tried at another target only if it was never sent, so nothing is done twice.
6. **Forwarding:** headers that concern a single connection (`Connection`, `Transfer-Encoding`, `Upgrade` and similar ones) are removed in both directions. `X-API-Key` is deleted, `Host` is written for the target service, the connecting address is added to `X-Forwarded-For`, and `X-Forwarded-Proto` tells the protocol of the client. Every request has an `X-Request-Id`: a suitable one from the client is kept, otherwise a new one is made, and it goes to the service and into the response. With `strip_prefix`, the prefix is put back into redirects of the service such as `Location: /folder/`.

`hyper` parses HTTP and `rustls` handles TLS.

Responses of the gateway itself have the form `{"error":"..."}`:

| Code | Meaning |
| --- | --- |
| 400 | The path contains `..`, or the body is malformed |
| 401 | The key is missing, wrong, given more than once or expired |
| 403 | The key may not use this path, or the address may not use the gateway |
| 404 | No route matches the path |
| 408 | The client did not send the body in time |
| 413 | The body is larger than `max_body_bytes` |
| 429 | The rate limit, the quota or the limit for wrong keys is used up. `Retry-After` gives the seconds to wait |
| 431 | The request line and headers exceed 64 KB or 100 headers (response without a body) |
| 502 | The service could not be reached or its response is malformed |
| 503 | The route is under maintenance, or the circuit breaker of every target is open |
| 504 | The service did not start to answer within `upstream_timeout_ms`, or did not accept the connection within 3 seconds at most |

If the service falls silent for `stream_idle_timeout_ms` after the response has started, the connection is cut. The status code was already sent, so the client sees an incomplete response.

A client connection is closed when not a single byte moves for `upstream_timeout_ms` plus `stream_idle_timeout_ms`. A client that abandons an upload or does not read its response therefore cannot hold a connection forever.

Config errors give the line number and the known field name. Values from the file and unknown names are not printed, so a key written in the wrong place does not appear on the screen.

Layout of the code:

| File | Task |
| --- | --- |
| `server.rs`, `connections.rs`, `client_stream.rs`, `tls.rs` | Accepting connections, TLS and orderly shutdown |
| `proxy.rs`, `forward.rs` | The way of a request and its delivery to the service |
| `peer.rs`, `addresses.rs`, `keys.rs`, `rate_limit.rs`, `failed_keys.rs`, `quota.rs` | Rules about the client |
| `routes.rs`, `hosts.rs`, `limits.rs`, `headers.rs`, `header_rules.rs`, `fixed_reply.rs`, `cors.rs`, `websocket.rs` | Rules about the route |
| `targets.rs`, `health.rs`, `breaker.rs`, `upstream_client.rs` | Choice of target and connections to services |
| `cache.rs`, `body.rs` | Response cache, limits of streamed bodies |
| `live.rs`, `signals.rs`, `file_watch.rs` | Rereading the config and the certificate, signals |
| `open_files.rs` | Raising the limit of open files on macOS |
| `log.rs`, `request_id.rs`, `metrics.rs`, `metrics_server.rs`, `monitor.rs` | Log, metrics and the monitor screen |
| `config.rs`, `inspect.rs`, `new_key.rs`, `reply.rs`, `calendar.rs` | Config, commands, error responses, date arithmetic |

`cargo test` runs the tests. The end-to-end tests start the built program and talk to local fake services. They do not use the internet.

### Optional features

All of them are in [gateway.example.toml](../gateway.example.toml) with examples. They are off unless they are set. Only `/healthz` is on by default. Old config files work unchanged.

- **Path permission (`allowed_prefixes`):** the key can use only the listed paths and gets 403 everywhere else. Matching follows the same rules as routing: permission for `/api` does not open `/api-old`, and `..`, `%2e%2e` or a double slash does not lead outside the permission.
- **CORS (`cors`):** preflight requests of browsers from the listed origins are answered without a key, and responses are marked readable for those origins. This setting replaces the `Access-Control-Allow-Origin` and `Access-Control-Allow-Credentials` headers of the service. `*` cannot be combined with `allow_credentials`.
- **WebSocket (`websocket`):** the handshake passes the key, permission and rate limit checks. After that, data flows unchanged in both directions.
- **Limit for wrong keys (`failed_key_limit`):** an address that tries many wrong keys gets 429. During that time correct keys from the same address are refused too, because otherwise a correct guess would still be visible.
- **Gateway health (`health_check`):** `GET /healthz` without a key returns `{"status":"ok"}`. It only says that the gateway is running and does not try the services. Requests that carry a key are routed as usual.
- **HTTPS (`tls`):** the certificate chain and the key are read from PEM files. When the files are renewed, new connections use them within a few seconds. If the new file is broken, the old one stays in use.
- **https services:** `upstream` can start with `https://`. The certificate of the service is verified with the roots of the system and, if set, with the `upstream_ca` file. Verification cannot be turned off.
- **Health checks of targets (`health_path`):** every target gets a GET at intervals of `health_interval_ms`. A target that answers with anything but 2xx `health_threshold` times in a row moves to the end of the list, and returns with the first successful check. If all targets are bad, the request is still tried.
- **Retries (`retries`):** only GET, HEAD, OPTIONS and TRACE requests without a body are tried again, at the same target, when the connection breaks or 502, 503 or 504 comes back. All attempts have to fit into `upstream_timeout_ms`.
- **Circuit breaker (`circuit_breaker`):** a target with `failures` connection errors, timeouts or 502, 503, 504 responses in a row gets no requests for `open_ms`. Then a single trial request decides.
- **Settings per route:** `rate_limit` (for all keys together), `max_body_bytes`, `upstream_timeout_ms`, `stream_idle_timeout_ms`, `request_headers`, `response_headers`. Header rules cannot touch `Host`, `X-API-Key`, `X-Forwarded-For` and headers that belong to the connection.
- **Domain name (`host`), fixed response (`respond`), maintenance (`maintenance`):** all three still need a key.
- **Last day and quota (`valid_until`, `quota`):** days change in UTC. Usage is kept in `usage_file` by key name. The file is replaced once per second and on shutdown, in a way that never leaves it half written.
- **Cache (`cache`):** only 200 responses with `Cache-Control: max-age` or `s-maxage` are kept in memory. Every key has its own copy. Responses with `private`, `no-store` or `Set-Cookie` and requests with `Authorization`, `Cookie` or `Range` are not cached. A POST, PUT, DELETE or similar request to the same path deletes the copies.
- **Metrics (`metrics_listen`):** `/metrics` offers request counts, times and target states in the Prometheus format. It asks for no key, so only a local address such as `127.0.0.1` is accepted.
- **JSON log (`access_log = "json"`):** every request becomes one line of JSON with the time, request id, client address, key name and path.

## Limits

- On Windows the tests run on a Windows Server 2022 machine of GitHub, and nobody has used the program there by hand. The tests stop it with Ctrl+Break. Ctrl+C, closing the window and the `monitor` screen were not tried there. It does not install itself as a Windows service.
- The quota file is open only to its owner on Linux and macOS. On Windows it gets the permissions of its folder. It contains key names and counts, never a key.
- On macOS it was tried only on macOS 27.3, Apple M4, built from source and with local services: commands, error responses, streaming, WebSocket, CORS, rereading the config and the certificate, the quota file, shutdown, IPv6 and the `monitor` screen. A real terminal window, a public https service, permanent operation with launchd and long load were not tried.
- Every request can use two open files (client and service connection). On macOS the program raises the limit of open files itself to fit `max_connections`. On Linux you may have to raise the limit (`ulimit -n`).
- On macOS, `monitor` does not open when its standard input is not a terminal (for example `< /dev/null`).
- It does not obtain or renew certificates (there is no Let's Encrypt), another tool has to provide the files. One certificate is used, there is no choice by domain name. Client certificates are not supported, and there is no warning about the end date of the certificate.
- Without TLS, keys travel over the network in the clear. The program prints a warning when it listens without TLS on anything but `127.0.0.1`.
- A certificate made with `openssl req -x509` is a CA certificate by default and is refused for an https service. Add `-addext basicConstraints=critical,CA:FALSE` when you create it.
- The `openssl` of macOS (LibreSSL) writes elliptic curve keys by default in a form that the TLS library does not accept, and the program says that `certificate` and `private_key` cannot be used together. Add `-pkeyopt ec_param_enc:named_curve` when you create the key.
- Only HTTP/1.1 is supported. There is no HTTP/2, no gRPC and no trailers. Protocol upgrades other than WebSocket do not pass.
- Rate limits, cache and metrics are kept in memory: they are reset when the program restarts and are not shared between several copies.
- If the program crashes or is killed, the quota counts of about the last second can be lost. Two copies cannot use the same `usage_file`.
- Without `trusted_proxies`, `failed_key_limit` knows a client by the address of its connection. Behind another proxy it can block all clients together.
- `allowed_prefixes` looks only at the path: if the same path exists under several domain names, the key can use it on all of them. `host` takes one name, patterns such as `*.example` do not exist.
- A request that was already sent does not move to another target when it is retried. This is intended: only a request that was never sent may change its target.
- The cache does not use `Expires` and `ETag`, and does not ask the service to refresh an expired copy. Responses larger than 1 MiB are not kept. Rereading the config empties the cache. Identical requests at the same time are not merged.
- Response times are measured per route only, not per key.
- `monitor` keeps no history and shows only the last second. Its numbers cover all 4xx and 5xx responses and do not separate those of the gateway from those of the service.
- With `strip_prefix`, only `Location` values that start with `/` are translated. Full addresses (`http://...`), cookie paths and links inside pages are not changed.
- `strip_prefix` assumes that the service does not know the prefix. If the service adds the prefix to its redirects itself, the client gets a path with the prefix twice (`/s/s/login` instead of `/s/login`). For such a service, turn `strip_prefix` off or leave the base path setting of the service empty.
- On routes without CORS settings and for origins that are not listed, preflight requests of browsers get 401. Methods and headers cannot be restricted separately for allowed origins.
- Browsers cannot send `X-API-Key` when they open a WebSocket. WebSocket therefore works only with clients that can add headers.
- A silent WebSocket connection is closed after `upstream_timeout_ms` plus `stream_idle_timeout_ms`, a ping is enough to keep it. Open WebSocket connections are not waited for on shutdown.
- Idle keep-alive connections are closed after 15 seconds.
- Clients that close their sending side after the request (such as some versions of `nc`) count as gone and may get no response.
- The `name` of a key appears in the log, so it must not contain a secret.
- Without `health_path`, the program notices that a target is unreachable only when it sends a request there, and a target that accepts connections but returns errors stays in the rotation. There are no sticky sessions.
- `upstream_timeout_ms` also covers sending the request body. Slow and large uploads need a higher value.
- If the service answers and closes the connection without reading the body, the client may see 502 instead of the response of the service.
- There is no total time limit for clients that move very slowly without stopping, only `max_connections` limits them.
- Without `trusted_proxies`, an incoming `X-Forwarded-For` is passed on to the service as it is. The service has to decide whether to trust the value. The address added by the gateway is always the last one.
- The hashes are SHA-256 without salt. They suit long random keys, not guessable passwords.
