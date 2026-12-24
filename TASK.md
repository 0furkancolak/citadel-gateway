# citadel-gateway

Hız sınırı, anahtar kontrolü ve yönlendirme yapar.

## Requirements

- Route by path prefix to upstreams defined in a TOML file.
- API key check with constant-time comparison; the config stores key hashes, never keys.
- Token-bucket rate limit per key; clear 401, 429, 502 and 504 answers.
- Upstream timeout, body size limit, correct hop-by-hop header handling, streaming responses.
- Optional path permissions per key (`allowed_prefixes`), answered with 403; no path spelling escapes them.
- SIGHUP rereads the config: a broken one changes nothing, connections and rate limit counters survive.
- Several upstream targets per route in turn; an unreachable one is skipped for a while, and only a request that was never sent moves to another target.
- Optional CORS policy per route: preflights without a key, listed origins, never `*` with credentials.
- Optional limit on wrong keys per client address, and a `/healthz` without a key that can be disabled.
- Optional WebSocket upgrades per route.
- Use `hyper` or a crate built on it for HTTP parsing. Do not write an HTTP parser.

## Done

Every check in `CLAUDE.md` passes, the program was run and its output seen, the README is complete, and a pull request to `main` is open with its CI green.
