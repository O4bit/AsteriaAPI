# AsteriaAPI

A Rust and WebAssembly Cloudflare Worker that provides Asteria with a cached, rate-limited proxy for NASA APOD and NeoWs data. NASA credentials stay server-side.

## Endpoints

| Method and path | Purpose |
|---|---|
| `GET /v2/healthz` | Health check |
| `GET /v2/nasa/apod/today` | Today's APOD |
| `GET /v2/nasa/apod?date=YYYY-MM-DD` | APOD for a date |
| `GET /v2/nasa/apod/range?start_date=…&end_date=…` | APOD entries (up to 30 days) |
| `GET /v2/nasa/neows/feed?start_date=…&end_date=…` | Near-Earth asteroid feed (up to 7 days) |

## Run locally

Requirements: Rust, the `wasm32-unknown-unknown` target, Node.js, Wrangler, and a Cloudflare D1 database.

```bash
git clone https://github.com/O4bit/AsteriaAPI.git
cd AsteriaAPI
npm install
cargo install worker-build --version 0.1.5
rustup target add wasm32-unknown-unknown
npm run dev
```

Configure the D1 database in `wrangler.toml` and set `NASA_API_KEY` with `wrangler secret put NASA_API_KEY` before deploying with `npm run deploy`.

## Safeguards

- D1 response caching and a per-IP limit of 100 requests per hour
- Upstream host allowlists, input validation, and retry handling
- Consistent JSON errors and security response headers

Run `cargo fmt -- --check`, `cargo clippy`, and `cargo test` before submitting changes. See [CONTRIBUTING.md](CONTRIBUTING.md) and [SECURITY.md](SECURITY.md).

## License

[MIT](LICENSE)
