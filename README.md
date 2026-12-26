<div align="center">

<img src="assets/logo/logo.svg" width="112" alt="Citadel Gateway logo">

<h1>Citadel Gateway</h1>

A small API gateway for HTTP services: it checks API keys, applies rate limits and forwards each request by its path.

[Website](https://citadel-gateway.nafru.com/en/) | [Download](https://github.com/0furkancolak/citadel-gateway/releases/latest) | [Sponsor](https://github.com/sponsors/nafrucom)

English | [Türkçe](README.tr.md) | [Deutsch](README.de.md)

[![Latest release](https://img.shields.io/github/v/release/0furkancolak/citadel-gateway)](https://github.com/0furkancolak/citadel-gateway/releases/latest)
[![CI status](https://github.com/0furkancolak/citadel-gateway/actions/workflows/ci.yml/badge.svg)](https://github.com/0furkancolak/citadel-gateway/actions/workflows/ci.yml)
[![Licence: Apache-2.0](https://img.shields.io/badge/licence-Apache--2.0-blue)](LICENSE)

</div>

![The monitor screen of Citadel Gateway in a terminal: requests per second, totals and errors for each route and key, and the state of each target](docs/ekran.png)

## Why

You have a few HTTP services, and each of them now needs API keys, rate limits and a log. Writing that into every service means doing the same work several times, and a large gateway is a system of its own to run.

Citadel Gateway does this work once, in front of the services. It is one program with one TOML file. It checks the key, applies the limits and passes the request on to the right service. Request and response bodies are streamed and not collected in memory.

## Features

- **Keys stay secret.** The config holds only a SHA-256 hash. Each key can have allowed paths, a last day, a rate limit of its own and a daily or monthly quota.
- **Routing by path and domain name**, with several weighted targets per route.
- **Targets that do not answer are skipped.** Health checks, limited retries and a circuit breaker are available for each route.
- **HTTPS** for clients and towards services. Renewed certificate files are picked up without a restart.
- **New settings without a stop**, on `SIGHUP` or whenever the file changes. A broken config changes nothing.
- **WebSocket, CORS, header rules, fixed responses, maintenance mode and a response cache** are there when you need them, and off until then.
- **Text or JSON log, Prometheus metrics and a live terminal screen.**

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

**Installers and archives** are on the [page of the latest release](https://github.com/0furkancolak/citadel-gateway/releases/latest):

| System | File |
| --- | --- |
| Windows (x86_64) | `-setup.exe` or `.zip` |
| Debian and Ubuntu (x86_64) | `.deb` |
| Other Linux systems (x86_64, glibc 2.35 or newer) | `.tar.gz` |
| macOS (Apple Silicon and Intel) | `.zip` |

The Mac package is signed and approved by Apple. The Windows files are not signed, so Windows warns when you open a copy that you downloaded by hand. `SHA256SUMS` on the same page lets you check a download.

**From source**, with the current stable Rust and a C compiler:

```sh
git clone https://github.com/0furkancolak/citadel-gateway
cd citadel-gateway
cargo install --locked --path .
```

## Quick start

Create a key. It is shown once and stored nowhere:

```sh
citadel-gateway new-key mobile
```

Put the printed hash into `gateway.toml`, together with a route to your service:

```toml
# needed only for the monitor command
metrics_listen = "127.0.0.1:9464"

[rate_limit]
requests_per_second = 5
burst = 10

[[keys]]
name = "mobile"
sha256 = "<hash printed by new-key>"

[[routes]]
prefix = "/api/files"
upstream = "http://127.0.0.1:9002"
strip_prefix = true
```

Check the config, start the gateway, and send a request from a second terminal:

```sh
citadel-gateway check gateway.toml           # explains what is wrong with a config
citadel-gateway routes gateway.toml          # shows which path goes where
citadel-gateway gateway.toml                 # listens on 127.0.0.1:8080
citadel-gateway monitor 127.0.0.1:9464       # live screen, q closes it
curl -H 'X-API-Key: cgw_...' http://127.0.0.1:8080/api/files/a.txt
```

After a change, the running gateway reads the config again:

```sh
kill -HUP "$(pgrep -x citadel-gateway)"
```

On Windows, set `watch_config = true` instead, because there is no `SIGHUP`.

## Limits

- **Without `tls`, keys travel over the network in the clear.** The gateway listens on `127.0.0.1` unless you choose another address, and warns when it is open to others without TLS.
- The hashes are SHA-256 without salt. That suits long random keys such as those from `new-key`, not guessable passwords.
- Only HTTP/1.1. There is no HTTP/2, HTTP/3 or gRPC.
- It does not obtain certificates. Another tool has to renew the files.
- Rate limits, cache and metrics live in memory. They are lost on a restart and not shared between copies. A crash can lose the quota counts of about the last second.
- Behind another proxy, `trusted_proxies` has to be set, otherwise `failed_key_limit` can block all clients together.
- On macOS it was tried on one machine with local services. A public https service, launchd and long load were not tried. The Intel half of the Mac package was tried only with Rosetta.
- On Windows only the automatic tests ran, nobody has used it by hand. Ctrl+C, closing the window and the `monitor` screen were not tried there.

The [full list](docs/usage.md#limits) has more details.

## Documentation

- [Usage reference](docs/usage.md): all commands, optional features, error codes and how a request is handled
- [gateway.example.toml](gateway.example.toml): every setting, with comments in Turkish
- [CHANGELOG.md](CHANGELOG.md): what changed in each version

## Contributing

Found a bug or missing something? Open an [issue](https://github.com/0furkancolak/citadel-gateway/issues). For a pull request, run the tests first:

```sh
cargo test
```

Please do not report a security problem in a public issue. [SECURITY.md](SECURITY.md) describes the private way. For anything else, there is the [Nafru contact page](https://nafru.com/en/contact).

## Support

Citadel Gateway is free, and every feature stays free whether or not you support it. If it is useful to you, you can support the work through [GitHub Sponsors](https://github.com/sponsors/nafrucom).

## Licence

[Apache-2.0](LICENSE). The licences of the libraries inside the program are in [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt).
