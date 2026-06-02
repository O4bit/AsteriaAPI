//! Data models for the NASA proxy API.
//!
//! `AstronomyPicture` and `NeoFeedResponse` mirror NASA's native JSON shapes
//! so existing clients can deserialize without changes. Error responses use
//! `ApiError` as the single JSON error contract.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AstronomyPicture {
    pub date: String,
    pub explanation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hdurl: Option<String>,
    pub media_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_version: Option<String>,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copyright: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail_url: Option<String>,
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
        Self { code, message: message.into(), retry_after_seconds: None }
    }
    pub fn with_retry(mut self, secs: u64) -> Self {
        self.retry_after_seconds = Some(secs);
        self
    }
}
