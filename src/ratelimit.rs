//! Per-IP rate limit: 100 requests per rolling hour (D1-backed).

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
             PRIMARY KEY (ip, window_start))",
        )
        .await
    {
        worker::console_error!("Rate limiter: Failed to create table: {e}. Failing open.");
        return Outcome::Allowed;
    }

    let now = chrono::Utc::now().timestamp();
    let window_start = now - (now % WINDOW_SECONDS);
    let next_window = window_start + WINDOW_SECONDS;

    let stmt = match db
        .prepare(
            "INSERT INTO rate_limit (ip, window_start, count) VALUES (?1, ?2, 1) \
             ON CONFLICT(ip, window_start) DO UPDATE SET count = count + 1 \
             RETURNING count",
        )
        .bind(&[ip.into(), (window_start as i32).into()])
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
        Outcome::Limited { retry_after_seconds: retry_after }
    } else {
        Outcome::Allowed
    }
}
