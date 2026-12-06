//! HTTP handlers for `/v2/nasa/...`.
//!
//! Each handler validates query parameters, applies the IP rate limit,
//! calls the appropriate upstream client, and returns JSON (success or `ApiError`).

use crate::models::{ApiError, NeoFeedResponse};
use crate::nasa::{ApodClient, NasaClient, DEFAULT_CACHE_TTL_SECS};
use crate::ratelimit;
use chrono::NaiveDate;
use serde_json::json;
use worker::{Request, Response, Result as WorkerResult, RouteContext};

const NEOWS_FEED_PATH: &str = "/neo/rest/v1/feed";

pub async fn apod_today(req: Request, ctx: RouteContext<()>) -> WorkerResult<Response> {
    run(req, ctx, |env, req| async move {
        deny_extra_params(&req, &[])?;
        ApodClient::get_today(&env).await
    })
    .await
}

pub async fn apod_by_date(req: Request, ctx: RouteContext<()>) -> WorkerResult<Response> {
    run(req, ctx, |env, req| async move {
        let date = require_query(&req, "date")?;
        validate_date(&date)?;
        deny_extra_params(&req, &["date"])?;
        ApodClient::get_by_date(&env, &date).await
    })
    .await
}

pub async fn apod_range(req: Request, ctx: RouteContext<()>) -> WorkerResult<Response> {
    run(req, ctx, |env, req| async move {
        let start = require_query(&req, "start_date")?;
        let end = require_query(&req, "end_date")?;
        let start_d = validate_date(&start)?;
        let end_d = validate_date(&end)?;
        deny_extra_params(&req, &["start_date", "end_date"])?;

        if end_d < start_d {
            return Err(ApiError::new(
                "invalid_request",
                "end_date must be >= start_date.",
            ));
        }
        if (end_d - start_d).num_days() > 30 {
            return Err(ApiError::new(
                "invalid_request",
                "Date range too large (max 30 days).",
            ));
        }

        ApodClient::get_range(&env, &start, &end).await
    })
    .await
}

pub async fn neows_feed(req: Request, ctx: RouteContext<()>) -> WorkerResult<Response> {
    run(req, ctx, |env, req| async move {
        let start = require_query(&req, "start_date")?;
        let end = require_query(&req, "end_date")?;
        let start_d = validate_date(&start)?;
        let end_d = validate_date(&end)?;
        deny_extra_params(&req, &["start_date", "end_date"])?;

        if end_d < start_d {
            return Err(ApiError::new(
                "invalid_request",
                "end_date must be >= start_date.",
            ));
        }
        if (end_d - start_d).num_days() > 7 {
            return Err(ApiError::new(
                "invalid_request",
                "NeoWs date range cannot exceed 7 days.",
            ));
        }

        let client = NasaClient::from_env(&env)?;
        client
            .get_json::<NeoFeedResponse>(
                NEOWS_FEED_PATH,
                &[("start_date", start), ("end_date", end)],
                DEFAULT_CACHE_TTL_SECS,
            )
            .await
    })
    .await
}

pub async fn health(_req: Request, _ctx: RouteContext<()>) -> WorkerResult<Response> {
    Response::from_json(&json!({ "status": "ok", "service": "AsteriaAPI", "version": "v2" }))
}

pub async fn stats(req: Request, ctx: RouteContext<()>) -> WorkerResult<Response> {
    let configured_token = ctx
        .env
        .secret("ADMIN_TOKEN")
        .or_else(|_| ctx.env.var("ADMIN_TOKEN"))
        .map(|v| v.to_string())
        .unwrap_or_default();

    if configured_token.is_empty() {
        return error_response(
            ApiError::new("service_misconfigured", "ADMIN_TOKEN is not configured."),
            500,
        );
    }

    let auth_header = req
        .headers()
        .get("authorization")
        .ok()
        .flatten()
        .unwrap_or_default();
    let bearer_token = auth_header
        .strip_prefix("Bearer ")
        .map(|s| s.trim())
        .unwrap_or("");

    if bearer_token != configured_token {
        return error_response(
            ApiError::new("unauthorized", "Valid admin token required."),
            401,
        );
    }

    match ratelimit::stats(&ctx.env).await {
        Ok(data) => {
            let mut resp = Response::from_json(&data)?;
            let headers = resp.headers_mut();
            let _ = headers.set("Cache-Control", "no-store, no-cache, must-revalidate");
            let _ = headers.set("X-Content-Type-Options", "nosniff");
            Ok(resp)
        }
        Err(e) => error_response(e, 500),
    }
}

// --- Request pipeline ---

/// Runs the standard pipeline: extract IP → rate limit → handler → JSON response.
async fn run<F, Fut, T>(req: Request, ctx: RouteContext<()>, handler: F) -> WorkerResult<Response>
where
    F: FnOnce(worker::Env, Request) -> Fut,
    Fut: std::future::Future<Output = Result<T, ApiError>>,
    T: serde::Serialize,
{
    let ip = client_ip(&req);

    match ratelimit::check(&ctx.env, &ip).await {
        ratelimit::Outcome::Allowed => {}
        ratelimit::Outcome::Limited {
            retry_after_seconds,
        } => {
            return error_response(
                ApiError::new("rate_limit_exceeded", "Rate limit exceeded (100/hour).")
                    .with_retry(retry_after_seconds),
                429,
            );
        }
        ratelimit::Outcome::Unavailable => {
            return error_response(
                ApiError::new("service_unavailable", "Service temporarily unavailable."),
                503,
            );
        }
    }

    match handler(ctx.env, req).await {
        Ok(v) => {
            let mut resp = Response::from_json(&v)?;
            let headers = resp.headers_mut();
            let _ = headers.set("Cache-Control", "public, max-age=300");
            let _ = headers.set("X-Content-Type-Options", "nosniff");
            Ok(resp)
        }
        Err(e) => {
            let status = status_for(e.code);
            if status >= 500 {
                worker::console_error!("Handler failed: code={}, message={}", e.code, e.message);
            } else {
                worker::console_warn!(
                    "Handler client response: code={}, status={}, message={}",
                    e.code,
                    status,
                    e.message
                );
            }
            error_response(e, status)
        }
    }
}

fn error_response(err: ApiError, status: u16) -> WorkerResult<Response> {
    let resp = Response::from_json(&err)?;
    let resp = resp.with_status(status);
    Ok(resp)
}

fn status_for(code: &str) -> u16 {
    match code {
        "not_found" => 404,
        "invalid_request" => 400,
        "unauthorized" => 401,
        "rate_limit_exceeded" => 429,
        "upstream_rate_limited" => 502,
        "upstream_invalid" => 502,
        "upstream_unavailable" => 503,
        "service_unavailable" => 503,
        "service_misconfigured" => 500,
        _ => 500,
    }
}

// --- Param validation ---

fn require_query(req: &Request, name: &str) -> Result<String, ApiError> {
    let url = req
        .url()
        .map_err(|_| ApiError::new("invalid_request", "Invalid URL."))?;
    url.query_pairs()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.into_owned())
        .ok_or_else(|| {
            ApiError::new(
                "invalid_request",
                format!("Missing query parameter: {name}"),
            )
        })
}

fn deny_extra_params(req: &Request, allowed: &[&str]) -> Result<(), ApiError> {
    let url = req
        .url()
        .map_err(|_| ApiError::new("invalid_request", "Invalid URL."))?;
    for (k, _) in url.query_pairs() {
        if !allowed.iter().any(|a| *a == k) {
            return Err(ApiError::new(
                "invalid_request",
                format!("Unknown query parameter: {k}"),
            ));
        }
    }
    Ok(())
}

/// Validate a `YYYY-MM-DD` date. Range: 1995-06-16 (first APOD) to tomorrow.
fn validate_date(s: &str) -> Result<NaiveDate, ApiError> {
    if s.len() != 10 {
        return Err(ApiError::new("invalid_request", "Date must be YYYY-MM-DD."));
    }
    let d = NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .map_err(|_| ApiError::new("invalid_request", "Date must be YYYY-MM-DD."))?;
    let min = NaiveDate::from_ymd_opt(1995, 6, 16).unwrap();
    let max = chrono::Utc::now().date_naive() + chrono::Duration::days(1);
    if d < min || d > max {
        return Err(ApiError::new(
            "invalid_request",
            "Date out of supported range.",
        ));
    }
    Ok(d)
}

// --- Client IP ---

/// Extract client IP from CF-Connecting-IP or X-Forwarded-For.
/// Falls back to "unknown" in local dev (safe: groups all local requests).
fn client_ip(req: &Request) -> String {
    if let Ok(Some(v)) = req.headers().get("cf-connecting-ip") {
        if !v.is_empty() {
            return v;
        }
    }
    if let Ok(Some(v)) = req.headers().get("x-forwarded-for") {
        if let Some(first) = v.split(',').next() {
            let t = first.trim();
            if !t.is_empty() {
                return t.to_string();
            }
        }
    }
    "unknown".to_string()
}
