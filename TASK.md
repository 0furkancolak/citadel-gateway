# citadel-gateway

Hız sınırı, anahtar kontrolü ve yönlendirme yapar.

## Requirements

- Route by path prefix to upstreams defined in a TOML file.
- API key check with constant-time comparison; the config stores key hashes, never keys.
- Token-bucket rate limit per key; clear 401, 429, 502 and 504 answers.
- Upstream timeout, body size limit, correct hop-by-hop header handling, streaming responses.
- Use `hyper` or a crate built on it for HTTP parsing. Do not write an HTTP parser.

## Done

Every check in `CLAUDE.md` passes, the program was run and its output seen, the README is complete, and a pull request to `main` is open with its CI green.
