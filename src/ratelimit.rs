use crate::models::ApiError;
use worker::Env;

const LIMIT_PER_HOUR: u32 = 100;
const WINDOW_SECONDS: i64 = 3600;

pub enum Outcome {
    Allowed,
    Limited { retry_after_seconds: u64 },
    Unavailable,
}

pub async fn check(env: &Env, ip: &str) -> Outcome {
    let db = match env.d1("nasa_mirror_db") {
        Ok(db) => db,
        Err(_) => {
            worker::console_warn!("Rate limiter: nasa_mirror_db binding not found. Failing open.");
            return Outcome::Allowed;
        }
    };

    if let Err(e) = db
        .exec(
            "CREATE TABLE IF NOT EXISTS rate_limit (\
             ip TEXT NOT NULL, \
             window_start INTEGER NOT NULL, \
             count INTEGER NOT NULL, \
             last_seen INTEGER DEFAULT 0, \
             PRIMARY KEY (ip, window_start))",
        )
        .await
    {
        worker::console_error!("Rate limiter: Failed to create table: {e}. Failing open.");
        return Outcome::Allowed;
    }

    // Upgrade databases created before last_seen was added to the rate-limit table.
    // SQLite reports a duplicate-column error on subsequent requests; the column is then ready.
    let _ = db
        .exec("ALTER TABLE rate_limit ADD COLUMN last_seen INTEGER NOT NULL DEFAULT 0")
        .await;

    let now = chrono::Utc::now().timestamp();
    let window_start = now - (now % WINDOW_SECONDS);
    let next_window = window_start + WINDOW_SECONDS;

    let stmt = match db
        .prepare(
            "INSERT INTO rate_limit (ip, window_start, count, last_seen) VALUES (?1, ?2, 1, ?3) \
             ON CONFLICT(ip, window_start) DO UPDATE SET count = count + 1, last_seen = ?3 \
             RETURNING count",
        )
        .bind(&[ip.into(), (window_start as i32).into(), (now as i32).into()])
    {
        Ok(s) => s,
        Err(e) => {
            worker::console_error!("Rate limiter: Failed to prepare statement: {e}. Failing open.");
            return Outcome::Allowed;
        }
    };

    let row: Option<serde_json::Value> = match stmt.first(None).await {
        Ok(r) => r,
        Err(e) => {
            worker::console_error!("Rate limiter: Failed to execute statement: {e}. Failing open.");
            return Outcome::Allowed;
        }
    };

    let count = row
        .as_ref()
        .and_then(|v| v.get("count"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0);

    if count > LIMIT_PER_HOUR as i64 {
        let retry_after = (next_window - now).max(1) as u64;
        Outcome::Limited {
            retry_after_seconds: retry_after,
        }
    } else {
        Outcome::Allowed
    }
}

pub async fn stats(env: &Env) -> Result<serde_json::Value, ApiError> {
    let db = env
        .d1("nasa_mirror_db")
        .map_err(|_| ApiError::new("service_unavailable", "nasa_mirror_db binding not found"))?;

    let now = chrono::Utc::now().timestamp();
    let t_5m = now - 300;
    let t_15m = now - 900;
    let t_1h = now - 3600;
    let t_24h = now - 86400;

    let query = "SELECT \
        (SELECT COUNT(DISTINCT ip) FROM rate_limit WHERE last_seen >= ?1) as active_5m, \
        (SELECT COUNT(DISTINCT ip) FROM rate_limit WHERE last_seen >= ?2) as active_15m, \
        (SELECT COUNT(DISTINCT ip) FROM rate_limit WHERE last_seen >= ?3) as active_1h, \
        (SELECT COUNT(DISTINCT ip) FROM rate_limit WHERE last_seen >= ?4) as active_24h, \
        (SELECT COUNT(DISTINCT ip) FROM rate_limit) as total_unique_ips, \
        (SELECT COALESCE(SUM(count), 0) FROM rate_limit WHERE window_start >= ?3) as reqs_1h, \
        (SELECT COALESCE(SUM(count), 0) FROM rate_limit WHERE window_start >= ?4) as reqs_24h, \
        (SELECT COALESCE(SUM(count), 0) FROM rate_limit) as total_reqs, \
        (SELECT COUNT(*) FROM response_cache) as cache_entries";

    let stmt = db
        .prepare(query)
        .bind(&[
            (t_5m as i32).into(),
            (t_15m as i32).into(),
            (t_1h as i32).into(),
            (t_24h as i32).into(),
        ])
        .map_err(|e| {
            ApiError::new(
                "internal_error",
                format!("Failed to prepare stats query: {e}"),
            )
        })?;

    let row = stmt
        .first(None)
        .await
        .map_err(|e| {
            ApiError::new(
                "internal_error",
                format!("Failed to execute stats query: {e}"),
            )
        })?
        .unwrap_or(serde_json::Value::Null);

    let active_5m = row.get("active_5m").and_then(|v| v.as_i64()).unwrap_or(0);
    let active_15m = row.get("active_15m").and_then(|v| v.as_i64()).unwrap_or(0);
    let active_1h = row.get("active_1h").and_then(|v| v.as_i64()).unwrap_or(0);
    let active_24h = row.get("active_24h").and_then(|v| v.as_i64()).unwrap_or(0);
    let total_unique = row
        .get("total_unique_ips")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);

    let reqs_1h = row.get("reqs_1h").and_then(|v| v.as_i64()).unwrap_or(0);
    let reqs_24h = row.get("reqs_24h").and_then(|v| v.as_i64()).unwrap_or(0);
    let total_reqs = row.get("total_reqs").and_then(|v| v.as_i64()).unwrap_or(0);
    let cache_entries = row
        .get("cache_entries")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);

    Ok(serde_json::json!({
        "status": "ok",
        "service": "AsteriaAPI",
        "version": "v2",
        "timestamp": chrono::Utc::now().to_rfc3339(),
        "active_users": {
            "live_5m": active_5m,
            "live_15m": active_15m,
            "hourly_1h": active_1h,
            "daily_24h": active_24h,
            "total_unique": total_unique
        },
        "requests": {
            "hourly_1h": reqs_1h,
            "daily_24h": reqs_24h,
            "total_tracked": total_reqs
        },
        "cache": {
            "entries": cache_entries
        }
    }))
}
