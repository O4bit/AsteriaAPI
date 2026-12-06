//! Upstream NASA clients with D1-backed response cache and retry logic.
//!
//! APOD now uses the NASA Science WordPress API (`science.nasa.gov/wp-json/wp/v2/apod-basic`)
//! which requires no API key. NeoWs still uses `api.nasa.gov` with `NASA_API_KEY`.

use crate::models::ApiError;
use serde::de::DeserializeOwned;
use std::time::Duration;
use worker::{console_warn, Env, Fetch, Headers, Method, Request, RequestInit};

// --- APOD client (science.nasa.gov, no API key) -------------------------

const APOD_HOST: &str = "science.nasa.gov";
const APOD_SCHEME: &str = "https";
const APOD_BASE_PATH: &str = "/wp-json/wp/v2/apod-basic";

// --- NeoWs client (api.nasa.gov, requires API key) ----------------------

const NEOWS_HOST: &str = "api.nasa.gov";
const NEOWS_SCHEME: &str = "https";

// --- Shared constants ---------------------------------------------------

const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_RETRIES: u32 = 2;

/// D1 cache TTL in seconds (30 min).
pub const DEFAULT_CACHE_TTL_SECS: i64 = 60 * 30;

// --- APOD client --------------------------------------------------------

pub struct ApodClient;

impl ApodClient {
    /// GET today's APOD. Returns the first element from the array response.
    pub async fn get_today(env: &Env) -> Result<crate::models::AstronomyPicture, ApiError> {
        let url = format!("{APOD_SCHEME}://{APOD_HOST}{APOD_BASE_PATH}");
        let cache_key = format!("apod:today:v2:{}", chrono::Utc::now().date_naive());
        fetch_apod_first(env, &url, &cache_key).await
    }

    /// GET APOD for a specific `YYYY-MM-DD` date. Returns the single matching entry.
    pub async fn get_by_date(
        env: &Env,
        date: &str,
    ) -> Result<crate::models::AstronomyPicture, ApiError> {
        let code = date_to_apod_code(date)?;
        let url = format!("{APOD_SCHEME}://{APOD_HOST}{APOD_BASE_PATH}/{code}");
        let cache_key = format!("apod:date:v2:{date}");
        let mut entry = fetch_apod_single(env, &url, &cache_key).await?;
        if entry.date.trim().is_empty() {
            entry.date = date.to_string();
        }
        Ok(entry)
    }

    /// GET APOD entries for a date range. Returns a `Vec` (may span multiple days).
    pub async fn get_range(
        env: &Env,
        start_date: &str,
        end_date: &str,
    ) -> Result<Vec<crate::models::AstronomyPicture>, ApiError> {
        if start_date == end_date {
            let single = Self::get_by_date(env, start_date).await?;
            return Ok(vec![single]);
        }

        let url = format!("{APOD_SCHEME}://{APOD_HOST}{APOD_BASE_PATH}");
        let cache_key = format!("apod:feed:v2:{}", chrono::Utc::now().date_naive());
        let feed = fetch_apod_array(env, &url, &cache_key).await?;
        let filtered: Vec<crate::models::AstronomyPicture> = feed
            .into_iter()
            .filter(|item| item.date.as_str() >= start_date && item.date.as_str() <= end_date)
            .collect();

        if !filtered.is_empty() {
            return Ok(filtered);
        }

        let first = Self::get_by_date(env, start_date).await?;
        if let Ok(last) = Self::get_by_date(env, end_date).await {
            Ok(vec![first, last])
        } else {
            Ok(vec![first])
        }
    }
}

/// Fetch an APOD URL that returns a single JSON object.
async fn fetch_apod_single(
    env: &Env,
    url: &str,
    cache_key: &str,
) -> Result<crate::models::AstronomyPicture, ApiError> {
    let parsed =
        url::Url::parse(url).map_err(|_| ApiError::new("internal", "Invalid upstream URL."))?;
    if parsed.scheme() != APOD_SCHEME || parsed.host_str() != Some(APOD_HOST) {
        return Err(ApiError::new("internal", "Upstream host rejected."));
    }

    let mut entry = if let Some(body) = cache_get(env, cache_key).await {
        serde_json::from_str::<crate::models::AstronomyPicture>(&body).ok()
    } else {
        None
    };

    if entry.is_none() {
        let body = fetch_with_retry(url).await?;
        let parsed_entry: crate::models::AstronomyPicture = serde_json::from_str(&body)
            .map_err(|_| ApiError::new("upstream_invalid", "Upstream returned malformed data."))?;
        let _ = cache_put(env, cache_key, &body, DEFAULT_CACHE_TTL_SECS * 48).await;
        entry = Some(parsed_entry);
    }

    let mut resolved = entry
        .ok_or_else(|| ApiError::new("invalid_request", "No APOD entry found for that date."))?;
    adapt_entry(&mut resolved);
    Ok(resolved)
}

/// Fetch an APOD URL that returns an array and return the first element.
async fn fetch_apod_first(
    env: &Env,
    url: &str,
    cache_key: &str,
) -> Result<crate::models::AstronomyPicture, ApiError> {
    let entries = fetch_apod_array(env, url, cache_key).await?;
    entries
        .into_iter()
        .next()
        .ok_or_else(|| ApiError::new("invalid_request", "No APOD entry found for that date."))
}

/// Fetch an APOD URL that returns an array of entries.
async fn fetch_apod_array(
    env: &Env,
    url: &str,
    cache_key: &str,
) -> Result<Vec<crate::models::AstronomyPicture>, ApiError> {
    let parsed =
        url::Url::parse(url).map_err(|_| ApiError::new("internal", "Invalid upstream URL."))?;
    if parsed.scheme() != APOD_SCHEME || parsed.host_str() != Some(APOD_HOST) {
        return Err(ApiError::new("internal", "Upstream host rejected."));
    }

    let mut entries = if let Some(body) = cache_get(env, cache_key).await {
        serde_json::from_str::<Vec<crate::models::AstronomyPicture>>(&body).unwrap_or_default()
    } else {
        vec![]
    };

    if entries.is_empty() {
        let body = fetch_with_retry(url).await?;
        entries = serde_json::from_str(&body)
            .map_err(|_| ApiError::new("upstream_invalid", "Upstream returned malformed data."))?;
        let _ = cache_put(env, cache_key, &body, DEFAULT_CACHE_TTL_SECS).await;
    }

    for entry in &mut entries {
        adapt_entry(entry);
    }

    Ok(entries)
}

fn adapt_entry(entry: &mut crate::models::AstronomyPicture) {
    entry.explanation = strip_html(&entry.explanation);

    let extracted_media = entry
        .basic_html
        .as_deref()
        .and_then(extract_media_from_html);

    let raw_hd = entry
        .hdurl
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains("news-thumbnail.png"))
        .map(normalize_media_url);

    let raw_url = entry
        .url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains("science.nasa.gov/image-article/"))
        .map(normalize_media_url);

    if entry.media_type.eq_ignore_ascii_case("video") {
        let video_url = extracted_media.or(raw_url).or_else(|| raw_hd.clone());
        entry.url = video_url;
        if entry
            .thumbnail_url
            .as_deref()
            .unwrap_or("")
            .trim()
            .is_empty()
        {
            entry.thumbnail_url = raw_hd.clone();
        }
        if entry.thumbnail.as_deref().unwrap_or("").trim().is_empty() {
            entry.thumbnail = entry.thumbnail_url.clone();
        }
        entry.hdurl = raw_hd;
    } else {
        let best_image = raw_hd.clone().or(raw_url).or(extracted_media);
        entry.url = best_image.clone();
        entry.hdurl = raw_hd.or(best_image);
    }

    entry.basic_html = None;
}

fn extract_media_from_html(html: &str) -> Option<String> {
    for tag in ["<source", "<iframe", "<embed", "<video", "<img"] {
        let mut search_from = 0;
        while let Some(tag_pos) = html[search_from..].find(tag) {
            let start = search_from + tag_pos;
            let rest = &html[start..];
            let end = rest.find('>').unwrap_or(rest.len());
            let tag_slice = &rest[..end];
            if let Some(src) = extract_attr(tag_slice, "src") {
                let normalized = normalize_media_url(&src);
                if !normalized.is_empty() {
                    return Some(normalized);
                }
            }
            search_from = start + tag.len();
        }
    }
    None
}

fn extract_attr(tag_slice: &str, attr_name: &str) -> Option<String> {
    let pattern_double = format!("{}=\"", attr_name);
    if let Some(idx) = tag_slice.find(&pattern_double) {
        let after = &tag_slice[idx + pattern_double.len()..];
        if let Some(end_idx) = after.find('"') {
            return Some(after[..end_idx].trim().to_string());
        }
    }
    let pattern_single = format!("{}='", attr_name);
    if let Some(idx) = tag_slice.find(&pattern_single) {
        let after = &tag_slice[idx + pattern_single.len()..];
        if let Some(end_idx) = after.find('\'') {
            return Some(after[..end_idx].trim().to_string());
        }
    }
    None
}

fn normalize_media_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("//") {
        format!("https:{}", trimmed)
    } else if trimmed.starts_with('/') {
        format!("https://science.nasa.gov{}", trimmed)
    } else if let Some(stripped) = trimmed.strip_prefix("http://") {
        format!("https://{}", stripped)
    } else {
        trimmed.to_string()
    }
}

fn date_to_apod_code(date: &str) -> Result<String, ApiError> {
    let parts: Vec<&str> = date.trim().split('-').collect();
    if parts.len() != 3 || parts[0].len() != 4 || parts[1].len() != 2 || parts[2].len() != 2 {
        return Err(ApiError::new(
            "invalid_request",
            "Invalid date format. Expected YYYY-MM-DD.",
        ));
    }
    Ok(format!("{}{}{}", &parts[0][2..4], parts[1], parts[2]))
}

fn strip_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for c in input.chars() {
        if c == '<' {
            in_tag = true;
        } else if c == '>' {
            in_tag = false;
        } else if !in_tag {
            out.push(c);
        }
    }
    out.replace("&quot;", "\"")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&#8217;", "'")
        .replace("&#8220;", "\"")
        .replace("&#8221;", "\"")
        .replace("&#8211;", "-")
        .replace("&#8212;", "--")
        .replace("&nbsp;", " ")
        .replace("\r\n", "\n")
        .trim()
        .to_string()
}

// --- NeoWs client -------------------------------------------------------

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
            return Err(ApiError::new(
                "service_misconfigured",
                "Service is not configured.",
            ));
        }

        Ok(Self { env, api_key })
    }

    /// Fetch a NeoWs endpoint and deserialize as `T`.
    pub async fn get_json<T: DeserializeOwned>(
        &self,
        path: &'static str,
        query: &[(&str, String)],
        cache_ttl_secs: i64,
    ) -> Result<T, ApiError> {
        let url = self.build_url(path, query)?;
        let cache_key = format!("neows:{}", url);

        if let Some(body) = cache_get(self.env, &cache_key).await {
            if let Ok(parsed) = serde_json::from_str::<T>(&body) {
                return Ok(parsed);
            }
        }

        let body = fetch_with_retry(&url).await?;

        let parsed: T = serde_json::from_str(&body)
            .map_err(|_| ApiError::new("upstream_invalid", "Upstream returned malformed data."))?;

        let _ = cache_put(self.env, &cache_key, &body, cache_ttl_secs).await;

        Ok(parsed)
    }

    /// Build an SSRF-safe upstream URL for api.nasa.gov.
    fn build_url(&self, path: &'static str, query: &[(&str, String)]) -> Result<String, ApiError> {
        if !path.starts_with('/') || path.contains("//") {
            return Err(ApiError::new("internal", "Invalid upstream path."));
        }
        let base = format!("{NEOWS_SCHEME}://{NEOWS_HOST}{path}");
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
        if parsed.scheme() != NEOWS_SCHEME || parsed.host_str() != Some(NEOWS_HOST) {
            return Err(ApiError::new("internal", "Upstream host rejected."));
        }
        Ok(url.into())
    }
}

// --- Shared fetch logic -------------------------------------------------

/// Fetch with retry/backoff on transient failures (5xx, 429, network errors).
async fn fetch_with_retry(url: &str) -> Result<String, ApiError> {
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
                if status == 404 {
                    worker::console_warn!("NASA Upstream resource not found (404)");
                    return Err(ApiError::new(
                        "not_found",
                        "NASA upstream resource not found.",
                    ));
                } else if status == 400 || status == 422 {
                    worker::console_warn!("NASA Upstream invalid request: status={}", status);
                    return Err(ApiError::new(
                        "invalid_request",
                        "Invalid upstream request.",
                    ));
                } else {
                    worker::console_error!("NASA Upstream Fatal Error: status={}", status);
                    return Err(match status {
                        401 | 403 => ApiError::new(
                            "unauthorized",
                            "Upstream authentication failed (check NASA_API_KEY).",
                        ),
                        _ => ApiError::new(
                            "upstream_unavailable",
                            format!("Upstream returned fatal status: {status}"),
                        ),
                    });
                }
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

enum FetchOutcome {
    Ok(String),
    Retryable(u16),
    Fatal(u16),
}

async fn fetch_once(url: &str) -> Result<FetchOutcome, String> {
    let mut headers = Headers::new();
    let _ = headers.set("Accept", "application/json");
    let _ = headers.set("User-Agent", "AsteriaAPI/0.3");

    let mut init = RequestInit::new();
    init.with_method(Method::Get).with_headers(headers);

    let req = Request::new_with_init(url, &init).map_err(|e| e.to_string())?;

    let _ = UPSTREAM_TIMEOUT; // documented for future native-runtime parity

    let mut resp = Fetch::Request(req)
        .send()
        .await
        .map_err(|e| e.to_string())?;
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
    worker::Delay::from(Duration::from_millis(base_ms + jitter_ms)).await;
}

// --- D1 response cache --------------------------------------------------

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
