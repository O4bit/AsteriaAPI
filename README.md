# NASA Mirror API

A Cloudflare Workers proxy to [NASA's open APIs](https://api.nasa.gov/) — APOD and NeoWs — built with Rust and compiled to WASM. Handles API key injection, per-IP rate limiting, D1 response caching, and SSRF protection so clients can call a single endpoint without managing NASA credentials.

## Features

- **Rust + WASM** on Cloudflare Workers (`workers-rs`)
- **APOD proxy** — fetches from NASA's WordPress API (`science.nasa.gov/wp-json/wp/v2/apod-basic`) — no API key required for APOD
- **NeoWs proxy** — near-Earth asteroid feed via `api.nasa.gov` with server-side API key injection
- **Per-IP rate limiting** — 100 requests/hour, enforced before upstream calls
- **D1 response cache** — reduces upstream traffic, 30-minute TTL
- **SSRF protection** — hard-coded allowlists for `science.nasa.gov` and `api.nasa.gov`
- **Retry with backoff** — transient upstream failures are retried automatically
- **Structured errors** — consistent `{ code, message }` JSON on every failure

## API

Base path: `/v2`

| Endpoint | Description |
|----------|-------------|
| `GET /v2/healthz` | Service health check |
| `GET /v2/nasa/apod/today` | Today's Astronomy Picture of the Day |
| `GET /v2/nasa/apod?date=YYYY-MM-DD` | APOD for a specific date |
| `GET /v2/nasa/apod/range?start_date=…&end_date=…` | APOD array (max 30 days) |
| `GET /v2/nasa/neows/feed?start_date=…&end_date=…` | Near-Earth asteroids (max 7 days) |

### Example

```bash
curl -s https://your-worker.workers.dev/v2/nasa/apod/today | jq .
```

```json
{
  "date": "2024-10-05",
  "title": "NGC 1365: A Barred Spiral Galaxy",
  "explanation": "NGC 1365 is a giant barred spiral galaxy...",
  "media_type": "image",
  "url": "https://apod.nasa.gov/apod/image/2410/ngc1365.jpg",
  "hdurl": "https://apod.nasa.gov/apod/image/2410/ngc1365_hd.jpg"
}
```

### Error Response

Every error returns the same shape:

```json
{
  "code": "invalid_request",
  "message": "Missing query parameter: date",
  "retry_after_seconds": null
}
```

| HTTP Status | `code` |
|-------------|--------|
| 400 | `invalid_request` |
| 429 | `rate_limit_exceeded` |
| 500 | `service_misconfigured` |
| 502 | `upstream_rate_limited`, `upstream_invalid` |
| 503 | `upstream_unavailable`, `service_unavailable` |

## Quick Start

### Requirements

- Rust 1.70+ with `wasm32-unknown-unknown` target
- Node.js 18+
- Wrangler CLI
- Cloudflare account with a D1 database
- NASA API key ([free, instant](https://api.nasa.gov/))

### Setup

```bash
git clone https://github.com/o4s/NASA-API-Proxy.git
cd NASA-API-Proxy

npm install
cargo install worker-build
rustup target add wasm32-unknown-unknown
```

Create a D1 database and update `wrangler.toml` with the database ID:

```bash
wrangler d1 create nasa_mirror_db
```

Set your NASA API key:

```bash
wrangler secret put NASA_API_KEY
```

### Run Locally

```bash
npm run dev
# → http://localhost:8787/v2/nasa/apod/today
```

### Deploy

```bash
wrangler login
npm run deploy
```

## Project Structure

```
src/
├── lib.rs          # Entry point, router
├── handlers.rs     # Request handlers, validation, pipeline
├── models.rs       # AstronomyPicture, NeoFeedResponse, ApiError
├── nasa.rs         # Upstream NASA client, caching, retry logic
└── ratelimit.rs    # Per-IP rate limiter (D1-backed)
```

## Security

- Server-side API key injection (never exposed to clients)
- Per-IP rate limiting (100 req/hour, D1-backed)
- SSRF protection via hard-coded host allowlist + defense-in-depth URL re-parse
- Strict input validation (date format, allowed params, range bounds)
- Security headers (`X-Content-Type-Options: nosniff`)
- No PII in error responses; upstream details are never leaked

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). In short: fork, branch, `cargo fmt && cargo clippy && cargo test`, open a PR.

## License

[MIT](LICENSE)