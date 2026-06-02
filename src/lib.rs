//! Cloudflare Workers entry point for the NASA proxy API (v2).
//!
//! Routes:
//!   GET /v2/healthz                              → health check
//!   GET /v2/nasa/apod/today                      → today's APOD
//!   GET /v2/nasa/apod?date=YYYY-MM-DD            → APOD by date
//!   GET /v2/nasa/apod/range?start_date&end_date  → APOD date range
//!   GET /v2/nasa/neows/feed?start_date&end_date  → NeoWs asteroid feed

mod handlers;
mod models;
mod nasa;
mod ratelimit;

use worker::*;

#[event(fetch)]
pub async fn main(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    console_error_panic_hook::set_once();

    Router::new()
        .get_async("/v2/healthz", handlers::health)
        .get_async("/v2/nasa/apod/today", handlers::apod_today)
        .get_async("/v2/nasa/apod", handlers::apod_by_date)
        .get_async("/v2/nasa/apod/range", handlers::apod_range)
        .get_async("/v2/nasa/neows/feed", handlers::neows_feed)
        .run(req, env)
        .await
}
