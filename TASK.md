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
- Optional HTTPS on the listening side; renewed certificate files are picked up without a restart. Optional `https://` upstreams with certificate checks.
- Optional health checks (`health_path`, interval, threshold) and weights for targets.
- Optional rate limit, timeouts and body limit per route.
- Optional last day and daily or monthly quota per key; the quota is counted in a file that is replaced atomically.
- Commands: `check` explains a config and listens on nothing, `routes` shows which path goes where, `new-key` makes a random key and shows it once, `monitor` is a live terminal screen.
- Optional Prometheus `/metrics` on a separate loopback address; optional JSON access log; an `X-Request-Id` for every request.
- Optional header rules per route; they cannot touch the headers that the gateway manages.
- Optional address allow and deny lists; `X-Forwarded-For` names the client only when it comes from a trusted proxy.
- Optional repeats of safe requests without a body, limited in number and only at the target that already got the request; optional circuit breaker per target.
- Optional response cache for GET that obeys `Cache-Control` and never shares a response between keys.
- Optional routes by host name, fixed replies and a maintenance mode; optional watching of the config file.
- Path spelling rules, constant-time key comparison and hop-by-hop rules hold on every route kind. No output contains a key, except the first display by `new-key`.
- Use `hyper` or a crate built on it for HTTP parsing. Do not write an HTTP parser.

## Done

Every check in `CLAUDE.md` passes, the program was run and its output seen, the README is complete, and a pull request to `main` is open with its CI green.
