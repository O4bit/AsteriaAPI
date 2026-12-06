//! Data models for the AsteriaAPI NASA proxy.
//!
//! `AstronomyPicture` mirrors NASA's new WordPress-based APOD API shape
//! (`science.nasa.gov/wp-json/wp/v2/apod-basic`). `NeoFeedResponse` mirrors
//! `api.nasa.gov/neo/rest/v1/feed`. Error responses use `ApiError` as the
//! single JSON error contract.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Mirrors the NASA WordPress APOD API response shape.
/// Note: `url` is a permalink, not a direct image URL. Use `hdurl` for the image.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AstronomyPicture {
    pub date: String,
    pub title: String,
    /// HTML explanation text.
    pub explanation: String,
    pub media_type: String,
    /// Direct HD image URL (from assets.science.nasa.gov).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hdurl: Option<String>,
    /// Permalink to the APOD article page or resolved media URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copyright: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permalink: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<String>,
    #[serde(default, skip_serializing)]
    pub basic_html: Option<String>,
}

/// NeoWs payloads are deeply nested; we keep `near_earth_objects` as `Value`
/// to avoid deserialization failures when NASA adds fields.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NeoFeedResponse {
    pub element_count: u32,
    pub near_earth_objects: BTreeMap<String, Value>,
}

/// Single JSON error contract for every endpoint.
#[derive(Debug, Clone, Serialize)]
pub struct ApiError {
    pub code: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_seconds: Option<u64>,
}

impl ApiError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retry_after_seconds: None,
        }
    }
    pub fn with_retry(mut self, secs: u64) -> Self {
        self.retry_after_seconds = Some(secs);
        self
    }
}
