//! Upstream NASA client with D1-backed response cache and retry logic.

use crate::models::ApiError;
use serde::de::DeserializeOwned;
use std::time::Duration;
use worker::{console_warn, Env, Fetch, Headers, Method, Request, RequestInit};

const NASA_HOST: &str = "api.nasa.gov";
const NASA_SCHEME: &str = "https";
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_RETRIES: u32 = 2;

/// D1 cache TTL in seconds (30 min).
pub const DEFAULT_CACHE_TTL_SECS: i64 = 60 * 30;

pub struct NasaClient<'a> {
    env: &'a Env,
    api_key: String,
}

impl<'a> NasaClient<'a> {
    pub fn from_env(env: &'a Env) -> Result<Self, ApiError> {
        let api_key = env
            .secret("NASA_API_KEY")
            .or_else(|_| env.var("NASA_API_KEY"))
            .map(|v| v.to_string().trim().to_string())
            .map_err(|_| ApiError::new("service_misconfigured", "Service is not configured."))?;

        if api_key.is_empty() {
            return Err(ApiError::new("service_misconfigured", "Service is not configured."));
        }

        worker::console_log!("NasaClient: Initialized with key length {}", api_key.len());

        Ok(Self { env, api_key })
    }

    /// Fetch a NASA endpoint, returning cached data when available.
    pub async fn get_json<T: DeserializeOwned>(
        &self,
        path: &'static str,
        query: &[(&str, String)],
        cache_ttl_secs: i64,
    ) -> Result<T, ApiError> {
        let url = self.build_url(path, query)?;
        let cache_key = format!("nasa:{}", url);

        if let Some(body) = cache_get(self.env, &cache_key).await {
            if let Ok(parsed) = serde_json::from_str::<T>(&body) {
                return Ok(parsed);
            }
        }

        let body = self.fetch_with_retry(&url).await?;

        let parsed: T = serde_json::from_str(&body).map_err(|_| {
            ApiError::new("upstream_invalid", "Upstream returned malformed data.")
        })?;

        let _ = cache_put(self.env, &cache_key, &body, cache_ttl_secs).await;

        Ok(parsed)
    }

    /// Build an SSRF-safe upstream URL from hard-coded constants + validated params.
    fn build_url(&self, path: &'static str, query: &[(&str, String)]) -> Result<String, ApiError> {
        if !path.starts_with('/') || path.contains("//") {
            return Err(ApiError::new("internal", "Invalid upstream path."));
        }
        let base = format!("{NASA_SCHEME}://{NASA_HOST}{path}");
        let mut url = url::Url::parse(&base)
            .map_err(|_| ApiError::new("internal", "Invalid upstream URL."))?;
        {
            let mut qp = url.query_pairs_mut();
            for (k, v) in query {
                if *k == "api_key" {
                    return Err(ApiError::new("invalid_request", "Reserved parameter."));
                }
                qp.append_pair(k, v);
            }
            qp.append_pair("api_key", &self.api_key);
        }
        // Defense-in-depth: re-parse and verify host/scheme.
        let parsed = url::Url::parse(url.as_str())
            .map_err(|_| ApiError::new("internal", "Invalid upstream URL."))?;
        if parsed.scheme() != NASA_SCHEME || parsed.host_str() != Some(NASA_HOST) {
            return Err(ApiError::new("internal", "Upstream host rejected."));
        }
        Ok(url.into())
    }

    /// Fetch with retry/backoff on transient failures (5xx, 429, network errors).
    async fn fetch_with_retry(&self, url: &str) -> Result<String, ApiError> {
        let mut last_err: ApiError =
            ApiError::new("upstream_unavailable", "NASA service is unavailable.");

        for attempt in 0..=MAX_RETRIES {
            match fetch_once(url).await {
                Ok(FetchOutcome::Ok(body)) => return Ok(body),
                Ok(FetchOutcome::Retryable(status)) => {
                    last_err = match status {
                        429 => ApiError::new("upstream_rate_limited", "NASA upstream rate limited."),
                        _ => ApiError::new("upstream_unavailable", "NASA service is unavailable."),
                    };
                    console_warn!("upstream retryable status={status} attempt={attempt}");
                }
                Ok(FetchOutcome::Fatal(status)) => {
                    worker::console_error!("NASA Upstream Fatal Error: status={}", status);
                    return Err(match status {
                        400 | 404 | 422 => ApiError::new("invalid_request", "Invalid upstream request."),
                        401 | 403 => ApiError::new("unauthorized", "Upstream authentication failed (check NASA_API_KEY)."),
                        _ => ApiError::new("upstream_unavailable", format!("Upstream returned fatal status: {status}")),
                    });
                }
                Err(e) => {
                    last_err = ApiError::new("upstream_unavailable", "NASA service is unavailable.");
                    console_warn!("upstream fetch error attempt={attempt}: {e}");
                }
            }
            if attempt < MAX_RETRIES {
                backoff_sleep(attempt).await;
            }
        }
        Err(last_err)
    }
}

// --- Low-level fetch ---

enum FetchOutcome {
    Ok(String),
    Retryable(u16),
    Fatal(u16),
}

async fn fetch_once(url: &str) -> Result<FetchOutcome, String> {
    let mut headers = Headers::new();
    let _ = headers.set("Accept", "application/json");
    let _ = headers.set("User-Agent", "asteria-nasa-proxy/0.2");

    let mut init = RequestInit::new();
    init.with_method(Method::Get).with_headers(headers);

    let req = Request::new_with_init(url, &init).map_err(|e| e.to_string())?;

    let _ = UPSTREAM_TIMEOUT; // documented for future native-runtime parity

    let mut resp = Fetch::Request(req).send().await.map_err(|e| e.to_string())?;
    let status = resp.status_code();

    if (200..300).contains(&status) {
        let text = resp.text().await.map_err(|e| e.to_string())?;
        Ok(FetchOutcome::Ok(text))
    } else if status == 429 || (500..600).contains(&status) {
        Ok(FetchOutcome::Retryable(status))
    } else {
        Ok(FetchOutcome::Fatal(status))
    }
}

async fn backoff_sleep(attempt: u32) {
    let base_ms: u64 = 150u64.saturating_mul(1u64 << attempt);
    let mut jitter = [0u8; 1];
    let _ = getrandom::getrandom(&mut jitter);
    let jitter_ms = (jitter[0] as u64) * 100 / 255;
    let total = base_ms + jitter_ms;
    worker::Delay::from(Duration::from_millis(total)).await;
}

// --- D1 response cache ---

async fn cache_get(env: &Env, key: &str) -> Option<String> {
    let db = env.d1("nasa_mirror_db").ok()?;
    let _ = db
        .exec("CREATE TABLE IF NOT EXISTS response_cache (k TEXT PRIMARY KEY, v TEXT NOT NULL, expires_at INTEGER NOT NULL)")
        .await;

    let now = chrono::Utc::now().timestamp();
    let stmt = db
        .prepare("SELECT v FROM response_cache WHERE k = ?1 AND expires_at > ?2")
        .bind(&[key.into(), (now as i32).into()])
        .ok()?;

    let row: Option<serde_json::Value> = stmt.first(None).await.ok().flatten();
    row.and_then(|v| v.get("v").and_then(|s| s.as_str()).map(|s| s.to_string()))
}

async fn cache_put(env: &Env, key: &str, value: &str, ttl_secs: i64) -> Result<(), ()> {
    let db = env.d1("nasa_mirror_db").map_err(|_| ())?;
    let expires_at = chrono::Utc::now().timestamp() + ttl_secs;
    let stmt = db
        .prepare("INSERT OR REPLACE INTO response_cache (k, v, expires_at) VALUES (?1, ?2, ?3)")
        .bind(&[key.into(), value.into(), (expires_at as i32).into()])
        .map_err(|_| ())?;

    match stmt.run().await {
        Ok(_) => Ok(()),
        Err(e) => {
            worker::console_error!("Cache write failed: {e}");
            Err(())
        }
    }
}
