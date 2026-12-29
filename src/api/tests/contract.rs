//! `openapi.yaml` and the router agree: every documented operation is routed
//! and answers an unauthenticated call the way its security says.

use http::StatusCode;
use serde_json::Value;

use super::{Harness, code};

const API_PREFIX: &str = "/v1";
const LEGACY_PREFIX: &str = "/api/v2";
const METHODS: [&str; 5] = ["get", "put", "post", "patch", "delete"];

struct Documented {
    method: String,
    uri: String,
    at_root: bool,
    security: Option<Value>,
}

fn documented() -> anyhow::Result<Vec<Documented>> {
    let source = include_str!("../../../openapi.yaml");
    let document: Value = serde_yml::from_str(source)?;
    let paths = document["paths"]
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("openapi.yaml has no paths"))?;
    let mut operations = Vec::new();
    for (path, item) in paths {
        // Path-level servers move an operation off /api/v2 to the service root.
        let at_root = item["servers"].as_array().is_some_and(|servers| {
            servers.iter().any(|server| {
                server["url"]
                    .as_str()
                    .is_some_and(|url| !url.ends_with(API_PREFIX))
            })
        });
        let concrete = path
            .replace("{schedule_id}", "0199d8d5-2f62-7eb7-81c5-1e456778f8de")
            .replace("{subscription_id}", "0199d8d5-2f62-7eb7-81c5-1e456778f8de")
            .replace("{id}", "0199d8d5-2f62-7eb7-81c5-1e456778f8de")
            .replace("{viewer}", "c:ada")
            .replace("{account}", "c:ada");
        for method in METHODS {
            let Some(operation) = item.get(method) else {
                continue;
            };
            operations.push(Documented {
                method: method.to_ascii_uppercase(),
                uri: if at_root {
                    concrete.clone()
                } else {
                    format!("{API_PREFIX}{concrete}")
                },
                at_root,
                security: operation.get("security").cloned(),
            });
        }
    }
    Ok(operations)
}

/// The counters belong to the worker, which no load balancer reaches. This address is public.
#[tokio::test]
async fn nobody_reads_counters_at_the_public_address() -> anyhow::Result<()> {
    let harness = Harness::new().await?;
    let (status, body) = harness.send("GET", "/metrics", None, None, &[]).await?;
    assert_eq!((status, code(&body)), (StatusCode::NOT_FOUND, "not_found"));
    Ok(())
}

#[tokio::test]
async fn every_documented_operation_is_routed_and_guarded() -> anyhow::Result<()> {
    let harness = Harness::new().await?;
    let operations = documented()?;
    assert!(
        operations.len() >= 30,
        "found {} operations",
        operations.len()
    );
    for operation in operations {
        let (status, body) = harness
            .send(&operation.method, &operation.uri, None, None, &[])
            .await?;
        let label = format!("{} {}", operation.method, operation.uri);
        assert!(
            !matches!(code(&body), "not_found" | "method_not_allowed"),
            "{label} is documented but not routed: {status} {body}"
        );
        let public = operation
            .security
            .as_ref()
            .is_some_and(|security| security.as_array().is_some_and(Vec::is_empty));
        let test_key_only = operation
            .security
            .as_ref()
            .is_some_and(|security| security.to_string().contains("testKeyAuth"));
        if test_key_only {
            assert_eq!(
                (status, code(&body)),
                (StatusCode::BAD_REQUEST, "test_environment_required"),
                "{label}"
            );
            assert!(
                body["error"]["hint"]
                    .as_str()
                    .is_some_and(|h| !h.is_empty()),
                "{label}"
            );
        } else if !public {
            assert_eq!(
                (status, code(&body)),
                (StatusCode::UNAUTHORIZED, "unauthenticated"),
                "{label} must require a credential"
            );
            assert!(
                body["error"]["hint"]
                    .as_str()
                    .is_some_and(|h| !h.is_empty()),
                "{label}"
            );
        }
        // Every /v1 operation also answers identically under /api/v2 for published 0.8.0 clients.
        if !operation.at_root
            && let Some(suffix) = operation.uri.strip_prefix(API_PREFIX)
        {
            let legacy_uri = format!("{LEGACY_PREFIX}{suffix}");
            let (legacy_status, legacy_body) = harness
                .send(&operation.method, &legacy_uri, None, None, &[])
                .await?;
            assert_eq!(
                (legacy_status, code(&legacy_body)),
                (status, code(&body)),
                "{} {legacy_uri} must match {label}",
                operation.method
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn health_routes_return_plain_ok_and_legacy_health_paths_are_gone() -> anyhow::Result<()> {
    use axum::body::Body;
    use http::Request;
    use http_body_util::BodyExt as _;
    use tower::ServiceExt as _;

    let harness = Harness::new().await?;
    for path in ["/healthz", "/health", "/readyz"] {
        let response = harness
            .app
            .clone()
            .oneshot(Request::builder().uri(path).body(Body::empty())?)
            .await?;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        let body = String::from_utf8(response.into_body().collect().await?.to_bytes().to_vec())?;
        assert_eq!(body, "ok", "{path} must answer plain ok without metadata");
    }
    for gone in ["/health/live", "/health/ready"] {
        let (status, _) = harness.send("GET", gone, None, None, &[]).await?;
        assert_eq!(status, StatusCode::NOT_FOUND, "{gone} must be removed");
    }
    Ok(())
}
