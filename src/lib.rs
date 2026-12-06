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
        .get_async("/v2/admin/stats", handlers::stats)
        .get_async("/v2/stats", handlers::stats)
        .get_async("/v2/nasa/apod/today", handlers::apod_today)
        .get_async("/v2/nasa/apod", handlers::apod_by_date)
        .get_async("/v2/nasa/apod/range", handlers::apod_range)
        .get_async("/v2/nasa/neows/feed", handlers::neows_feed)
        .run(req, env)
        .await
}
