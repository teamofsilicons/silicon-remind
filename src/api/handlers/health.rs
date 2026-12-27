//! Unauthenticated operational health endpoints.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

use axum::{
    Json,
    extract::{MatchedPath, Request, State},
    middleware::Next,
    response::Response,
};
use serde::Serialize;
use serde_json::{Value, json};

use crate::{api::ApiState, error::AppError, infrastructure::postgres};

/// Process-local counters used by the unauthenticated `/health` snapshot.
#[derive(Debug)]
pub struct HealthMetrics {
    started: Instant,
    requests_total: AtomicU64,
    requests_by_endpoint: Mutex<HashMap<String, u64>>,
}

impl HealthMetrics {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            started: Instant::now(),
            requests_total: AtomicU64::new(0),
            requests_by_endpoint: Mutex::new(HashMap::new()),
        })
    }

    pub fn record(&self, endpoint: &str) {
        self.requests_total.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut counts) = self.requests_by_endpoint.lock() {
            *counts.entry(endpoint.to_owned()).or_default() += 1;
        }
    }

    pub fn snapshot(&self) -> Value {
        let (memory_used, memory_total) =
            (proc_kb("VmRSS"), proc_kb_from("/proc/meminfo", "MemTotal"));
        let (storage_used, storage_total) = std::process::Command::new("df")
            .args(["-Pk", "."])
            .output()
            .ok()
            .and_then(|output| String::from_utf8(output.stdout).ok())
            .and_then(|text| text.lines().last().map(str::to_owned))
            .and_then(|line| {
                let fields: Vec<_> = line.split_whitespace().collect();
                Some((
                    fields.get(2)?.parse::<u64>().ok()? * 1024,
                    fields.get(1)?.parse::<u64>().ok()? * 1024,
                ))
            })
            .map(|(used, total)| (Some(used), Some(total)))
            .unwrap_or((None, None));
        let requests_by_endpoint = self
            .requests_by_endpoint
            .lock()
            .map(|counts| counts.clone())
            .unwrap_or_default();
        json!({
            "status": "ok",
            "service": "silicon-remind",
            "uptime_seconds": self.started.elapsed().as_secs(),
            "memory": { "used_bytes": memory_used.map(|value| value * 1024), "total_bytes": memory_total.map(|value| value * 1024) },
            "storage": { "used_bytes": storage_used, "total_bytes": storage_total },
            "requests_total": self.requests_total.load(Ordering::Relaxed),
            "requests_by_endpoint": requests_by_endpoint,
            "process": { "pid": std::process::id() },
        })
    }
}

fn proc_kb(key: &str) -> Option<u64> {
    proc_kb_from("/proc/self/status", key)
}

fn proc_kb_from(path: &str, key: &str) -> Option<u64> {
    std::fs::read_to_string(path)
        .ok()?
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            (name == key)
                .then(|| value.split_whitespace().next()?.parse::<u64>().ok())
                .flatten()
        })
}

/// Process liveness; does not contact dependencies.
pub async fn live() -> Json<HealthResponse> {
    Json(HealthResponse {
        service: "silicon-remind",
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
    })
}

/// Unauthenticated process health and request counters. It does not contact dependencies.
pub async fn health(State(state): State<ApiState>) -> Json<Value> {
    Json(state.health.snapshot())
}

pub async fn count_requests(State(state): State<ApiState>, req: Request, next: Next) -> Response {
    let raw_path = req.uri().path().to_owned();
    let path = req
        .extensions()
        .get::<MatchedPath>()
        .map(|route| route.as_str().to_owned())
        .unwrap_or_else(|| "<unmatched>".to_owned());
    let response = next.run(req).await;
    if !matches!(
        raw_path.as_str(),
        "/health" | "/healthz" | "/readyz" | "/health/live" | "/health/ready"
    ) {
        state.health.record(&path);
    }
    response
}

/// For a pod: asks only Remind's own database, so that a slow neighbour or a missing test
/// database never takes every copy out, and says no as soon as this copy is stopping.
///
/// # Errors
///
/// Returns dependency unavailable while stopping or when PostgreSQL does not answer.
pub async fn can_serve(State(state): State<ApiState>) -> Result<Json<HealthResponse>, AppError> {
    if state.stopping.is_stopping() {
        return Err(AppError::DependencyUnavailable {
            dependency: "stopping",
        });
    }
    main_database(&state).await?;
    Ok(live().await)
}

async fn main_database(state: &ApiState) -> Result<(), AppError> {
    postgres::health_check(state.repository.pool())
        .await
        .map_err(|_| AppError::DependencyUnavailable {
            dependency: "postgresql",
        })
}

/// Dependency readiness backed by PostgreSQL migration and schema validation.
///
/// # Errors
///
/// Returns dependency unavailable when PostgreSQL does not answer or its schema
/// does not satisfy the migrations embedded in this binary.
pub async fn ready(State(state): State<ApiState>) -> Result<Json<HealthResponse>, AppError> {
    main_database(&state).await?;
    if let Some(tests) = &state.tests {
        tests.health_check().await?;
    }
    Ok(live().await)
}

/// Lightweight liveness/readiness payload.
#[derive(Debug, Serialize)]
pub struct HealthResponse {
    service: &'static str,
    status: &'static str,
    version: &'static str,
}

#[cfg(test)]
mod tests {
    use super::HealthMetrics;

    #[test]
    fn snapshot_counts_endpoints() {
        let metrics = HealthMetrics::new();
        metrics.record("/api/schedules");
        let snapshot = metrics.snapshot();
        assert_eq!(snapshot["status"], "ok");
        assert_eq!(snapshot["requests_total"], 1);
        assert_eq!(snapshot["requests_by_endpoint"]["/api/schedules"], 1);
    }
}
