# AsteriaAPI

A cached, rate-limited Cloudflare Worker proxy for NASA APOD and NeoWs data. NASA credentials stay server-side.

## Endpoints

| Method and path | Purpose |
|---|---|
| `GET /v2/healthz` | Health check |
| `GET /v2/nasa/apod/today` | Today's APOD |
| `GET /v2/nasa/apod?date=YYYY-MM-DD` | APOD for a date |
| `GET /v2/nasa/apod/range?start_date=…&end_date=…` | APOD entries (up to 30 days) |
| `GET /v2/nasa/neows/feed?start_date=…&end_date=…` | Near-Earth asteroid feed (up to 7 days) |

## Develop and deploy

Requires Rust with the `wasm32-unknown-unknown` target, Node.js, npm, and a Cloudflare D1 database.

```bash
git clone https://github.com/O4bit/AsteriaAPI.git
cd AsteriaAPI
npm install
rustup target add wasm32-unknown-unknown
cargo install worker-build --version 0.1.14
npm run dev # local Worker
```

Configure D1 in `wrangler.toml`, set `NASA_API_KEY` with `wrangler secret put NASA_API_KEY`, then deploy with `npm run deploy`.

## Safeguards

- D1 caching; 100 requests per IP per hour
- Upstream host allowlists, validation, retries, JSON errors, and security headers

See [CONTRIBUTING.md](CONTRIBUTING.md) and [SECURITY.md](SECURITY.md) before contributing or reporting a vulnerability.

## License

[MIT](LICENSE)
