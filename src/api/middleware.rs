//! Request correlation, deadlines and authentication.

use std::any::Any;

use axum::{
    extract::{MatchedPath, Request, State},
    http::{HeaderValue, header},
    middleware::Next,
    response::{IntoResponse as _, Response},
};
use secrecy::{ExposeSecret as _, SecretString};

use crate::{
    api::ApiState, config::SCHEDULES_READ_SCOPE, domain::ReadScope, error::AppError,
    infrastructure::accounts::AccountsError, request_context as correlation,
};

const REQUEST_ID_HEADER: &str = "x-request-id";

pub(crate) fn panic_response(_panic: Box<dyn Any + Send + 'static>) -> Response {
    AppError::internal(
        "request_panic",
        anyhow::anyhow!("request handler panicked; details intentionally redacted"),
    )
    .into_response()
}

/// Establishes one task-local request ID and reflects it in the response.
pub async fn request_context(request: Request, next: Next) -> Response {
    let request_id = request
        .headers()
        .get(REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .filter(|value| correlation::is_valid_request_id(value))
        .map_or_else(correlation::generate_request_id, str::to_owned);
    let response = correlation::scope(request_id.clone(), next.run(request)).await;
    with_request_id(response, &request_id)
}

/// Enforces the application deadline while preserving the stable JSON error
/// envelope established by the outer request-correlation middleware.
pub async fn enforce_timeout(
    State(state): State<ApiState>,
    request: Request,
    next: Next,
) -> Response {
    match tokio::time::timeout(state.request_timeout, next.run(request)).await {
        Ok(response) => response,
        Err(_) => AppError::Timeout.into_response(),
    }
}

/// Marker attached by the outer compatibility router when a request arrived under `/api/v2`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LegacyV2Path;

/// Rejects retired `/api/v1` and conflicting `X-Remind-API-Version` headers without touching the
/// database. Requests under `/v1` need no version header.
pub async fn check_api_version(
    State(state): State<ApiState>,
    request: Request,
    next: Next,
) -> Response {
    let legacy_v2 = request.extensions().get::<LegacyV2Path>().is_some();
    let path = request.uri().path();
    if !legacy_v2 && (!path.starts_with("/api/v") || path == "/api/versions") {
        return next.run(request).await;
    }
    let path_version = if legacy_v2 {
        Some(2)
    } else {
        path.strip_prefix("/api/v")
            .and_then(|s| s.split('/').next())
            .and_then(|s| s.parse::<i32>().ok())
    };
    let headers: Vec<_> = request
        .headers()
        .get_all("x-remind-api-version")
        .iter()
        .collect();
    if path_version == Some(1) {
        return (
            http::StatusCode::GONE,
            axum::Json(serde_json::json!({
                "error": {
                    "code": "api_version_retired",
                    "message": format!(
                        "Remind API /api/v1 was retired when Remind moved to Silicon Accounts sign-in. Use /v1 with a Silicon Accounts access token; see {}",
                        state.version_policy
                    ),
                    "hint": "Call /v1 instead of /api/v1 with a Silicon Accounts Bearer token.",
                    "request_id": crate::request_context::current_request_id()
                }
            })),
        )
            .into_response();
    }
    if path_version != Some(2)
        || headers.len() > 1
        || headers
            .first()
            .is_some_and(|h| h.to_str().ok() != Some("2"))
    {
        return (
            http::StatusCode::NOT_ACCEPTABLE,
            axum::Json(serde_json::json!({
                "error": {
                    "code": "unsupported_api_version",
                    "message": "Use /v1 (or /api/v2 with X-Remind-API-Version: 2); discover supported protocols at /api/versions",
                    "hint": "Send requests to /v1 without an X-Remind-API-Version header, or use /api/v2 with X-Remind-API-Version: 2.",
                    "request_id": crate::request_context::current_request_id()
                }
            })),
        )
            .into_response();
    }
    let policy = HeaderValue::from_str(&format!("<{}>; rel=\"deprecation\"", state.version_policy));
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .insert("x-remind-api-version", HeaderValue::from_static("2"));
    if let Ok(policy) = policy {
        response.headers_mut().insert("link", policy);
    }
    response
}

/// Deletions and access changes always check the token live against Silicon Accounts instead of
/// trusting a cached introspection answer.
fn requires_live_token_check(method: &http::Method, route: &str) -> bool {
    *method == http::Method::DELETE
        || (*method == http::Method::PUT && route.ends_with("/webhook"))
        || (*method == http::Method::POST
            && (route.ends_with("/webhooks")
                || route.ends_with("/viewers")
                || route.ends_with("/allowed-accounts")
                || route.ends_with("/key-rotations")))
}

/// Routes that accept `Authorization: Proof sap_…` (GET only, scope
/// `remind.schedules.read`). Everything else needs an access token.
pub const PROOF_READ_ROUTES: &[&str] = &[
    "/v1/schedules",
    "/v1/schedules/{schedule_id}",
    "/v1/schedules/{schedule_id}/executions",
    "/v1/silicons",
    "/v1/auth/me",
];

/// The credential a request presented.
#[derive(Debug)]
pub(crate) enum Presented {
    /// `Authorization: Bearer <Silicon Accounts access token>`.
    Bearer(SecretString),
    /// `Authorization: Proof <sap_… User verification proof>`.
    Proof(SecretString),
}

/// Authenticates every API route and installs the [`Actor`].
pub async fn authenticate(
    State(state): State<ApiState>,
    mut request: Request,
    next: Next,
) -> Response {
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map_or("", MatchedPath::as_str)
        .to_owned();
    let method = request.method().clone();
    let selected = request
        .extensions_mut()
        .remove::<super::handlers::testing::SelectedEnvironment>();
    let result = async {
        let mut actor = match presented_credential(request.headers())? {
            Presented::Bearer(token) => {
                let gateway = state.identity.gateway();
                let claims = gateway
                    .verify_access_token(token.expose_secret())
                    .await
                    .map_err(map_accounts_error)?;
                state.request_budget.admit(&claims.sub).await?;
                let live = requires_live_token_check(&method, &route);
                if !gateway
                        .token_is_active(token.expose_secret(), live)
                        .await
                        .map_err(map_accounts_error)?
                {
                    return Err(AppError::unauthenticated(
                        "token_revoked",
                        "Silicon Accounts reports this access token is no longer active (signed out or access removed). Sign in again.",
                    ));
                }
                let actor = state.identity.resolve_bearer(&claims).await?;
                if actor.is_silicon() && state.ting.is_some()
                    && selected.is_none()
                    && matches!((method.as_str(), route.as_str()), ("GET", "/v1/auth/me") | ("POST", "/v1/schedules"))
                    && super::handlers::ting::enrol(&state, &actor, &token, false).await.is_err()
                {
                    tracing::warn!("Ting enrolment deferred until the next sign-in or schedule creation");
                }
                if method == http::Method::PUT && route == "/v1/ting" {
                    request.extensions_mut().insert(token);
                }
                actor
            }
            Presented::Proof(token) => {
                if method != http::Method::GET || !PROOF_READ_ROUTES.contains(&route.as_str()) {
                    return Err(AppError::unauthenticated(
                        "proof_not_accepted",
                        "Remind accepts proofs only for reading: GET /v1/schedules, /schedules/{id}, /schedules/{id}/executions, /silicons and /auth/me. Everything else needs the account's own access token.",
                    ));
                }
                if state.proof_issuers.is_empty() {
                    return Err(AppError::forbidden("proof_issuer_not_allowed", "This server has not enabled proof access from any application."));
                }
                let raw = token.expose_secret();
                if !raw.starts_with("sap_") || raw.len() > 4096 {
                    return Err(AppError::unauthenticated("proof_invalid", "The proof has an invalid format."));
                }
                let proof = state
                    .identity
                    .gateway()
                    .verify_proof(token.expose_secret())
                    .await
                    .map_err(map_accounts_error)?
                    .ok_or_else(|| {
                        AppError::unauthenticated(
                            "proof_invalid",
                            "The proof is not valid for Remind right now: it is unknown, expired, revoked, or was issued for another app.",
                        )
                    })?;
                check_proof(&state, &proof)?;
                if let Some(user) = &proof.user { state.request_budget.admit(&user.uuid).await?; }
                state
                    .identity
                    .resolve_proof(&proof, proof.scopes.clone())
                    .await?
            }
        };
        // Whoever holds a test environment's key reads everything in it.
        if selected.is_some() {
            actor.read = ReadScope::Everything;
        }
        request.extensions_mut().insert(actor);
        Ok::<Response, AppError>(match &selected {
            Some(environment) => environment.run(&state, request, next).await,
            None => next.run(request).await,
        })
    }
    .await;
    result.unwrap_or_else(axum::response::IntoResponse::into_response)
}

/// Checks a valid proof against Remind's rules: a User verification proof
/// for Remind, carrying a scope Remind honours, from an app allowed to send it.
fn check_proof(
    state: &ApiState,
    proof: &silicon_accounts_client::ValidProof,
) -> Result<(), AppError> {
    if proof.kind != silicon_accounts_client::ProofKind::UserVerification || proof.user.is_none() {
        return Err(AppError::forbidden(
            "proof_kind_not_accepted",
            "Remind accepts only User verification proofs, which act for one account.",
        ));
    }
    if proof.receiving_app.app_id != state.identity.gateway().app_id() {
        return Err(AppError::unauthenticated(
            "proof_invalid",
            "The proof was issued for another app.",
        ));
    }
    if !proof
        .scopes
        .iter()
        .any(|scope| scope == SCHEDULES_READ_SCOPE)
    {
        return Err(AppError::forbidden(
            "proof_scope_missing",
            format!("The proof does not carry the `{SCHEDULES_READ_SCOPE}` scope Remind requires."),
        ));
    }
    let issuer = &proof.issuing_app.app_id;
    if !state.proof_issuers.allows(SCHEDULES_READ_SCOPE, issuer) {
        return Err(AppError::forbidden(
            "proof_issuer_not_allowed",
            format!(
                "Remind does not accept `{SCHEDULES_READ_SCOPE}` proofs from `{issuer}`. The operator lists accepted apps in REMIND_PROOF_ISSUERS."
            ),
        ));
    }
    Ok(())
}

/// Maps a Silicon Accounts failure to the HTTP error the caller sees.
pub(crate) fn map_accounts_error(error: AccountsError) -> AppError {
    match error {
        AccountsError::Rejected { code, message } => AppError::unauthenticated(code, message),
        AccountsError::Unavailable(detail) => {
            tracing::warn!(error.detail = %detail, "Silicon Accounts unavailable");
            AppError::DependencyUnavailable {
                dependency: "accounts",
            }
        }
        AccountsError::RateLimited => AppError::RateLimited {
            retry_after_seconds: 60,
        },
        AccountsError::Uncounted(error) => error.into(),
    }
}

/// Reads the single `Authorization` header: `Bearer <token>` or `Proof <token>`.
pub(crate) fn presented_credential(headers: &http::HeaderMap) -> Result<Presented, AppError> {
    let value = unique_header(headers, header::AUTHORIZATION.as_str()).ok_or_else(|| {
        AppError::unauthenticated(
            "unauthenticated",
            "Send `Authorization: Bearer <access token>` with a Silicon Accounts access token issued to Remind (sign in with `remind login`), or `Authorization: Proof <sap_…>` from an app allowed to read for an account.",
        )
    })?;
    let (scheme, token) = value.split_once(' ').unwrap_or((value, ""));
    if token.is_empty() || token.bytes().any(|byte| byte.is_ascii_whitespace()) {
        return Err(AppError::unauthenticated(
            "unauthenticated",
            "The Authorization header must be `Bearer <token>` or `Proof <token>` with exactly one token.",
        ));
    }
    match scheme.to_ascii_lowercase().as_str() {
        "bearer" if token.starts_with("sap_") => Err(AppError::unauthenticated(
            "proof_as_bearer",
            "That is a User verification proof; send it as `Authorization: Proof sap_…`.",
        )),
        "bearer" if token.starts_with("oat_") || token.starts_with("ort_") => {
            Err(AppError::unauthenticated(
                "legacy_token_rejected",
                "Remind no longer accepts this kind of token. Sign in with Silicon Accounts (`remind login`) and send its access token.",
            ))
        }
        "bearer" => Ok(Presented::Bearer(SecretString::from(token))),
        "proof" => Ok(Presented::Proof(SecretString::from(token))),
        _ => Err(AppError::unauthenticated(
            "unauthenticated",
            "Remind accepts the Bearer and Proof authorization schemes only.",
        )),
    }
}

fn unique_header<'a>(headers: &'a http::HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    value.to_str().ok()
}

fn with_request_id(mut response: Response, request_id: &str) -> Response {
    if let Ok(value) = HeaderValue::from_str(request_id) {
        response.headers_mut().insert(REQUEST_ID_HEADER, value);
    }
    response
}

/// Let standalone browser interfaces call the bearer-authenticated API, including version selection
/// and test-environment requests. CORS must surround version negotiation to serve preflights.
pub async fn interface_cors(request: Request, next: Next) -> Response {
    use axum::http::{
        Method,
        header::{
            ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS,
            ACCESS_CONTROL_ALLOW_ORIGIN, ACCESS_CONTROL_EXPOSE_HEADERS, ACCESS_CONTROL_MAX_AGE,
            ACCESS_CONTROL_REQUEST_METHOD, ORIGIN, VARY,
        },
    };
    if !(request.uri().path().starts_with("/v1/") || request.uri().path() == "/api/versions")
        || !request.headers().contains_key(ORIGIN)
    {
        return next.run(request).await;
    }
    let mut response = if request.method() == Method::OPTIONS
        && request
            .headers()
            .contains_key(ACCESS_CONTROL_REQUEST_METHOD)
    {
        let mut response = http::StatusCode::NO_CONTENT.into_response();
        let headers = response.headers_mut();
        headers.insert(
            ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, HEAD, POST, PUT, PATCH, DELETE, OPTIONS"),
        );
        headers.insert(ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("Authorization, Content-Type, Idempotency-Key, X-Remind-API-Version, X-Remind-Test-Key, X-Request-ID"));
        headers.insert(ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("600"));
        response
    } else {
        next.run(request).await
    };
    let headers = response.headers_mut();
    headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    headers.insert(ACCESS_CONTROL_EXPOSE_HEADERS, HeaderValue::from_static("X-Request-ID, X-Remind-API-Version, Retry-After, WWW-Authenticate, Deprecation, Sunset, Link"));
    headers.append(VARY, HeaderValue::from_static("Origin"));
    response
}

#[cfg(test)]
mod tests {
    use http::{HeaderMap, HeaderValue, header};

    use super::{Presented, presented_credential};

    fn headers(values: &[&'static str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(header::AUTHORIZATION, HeaderValue::from_static(value));
        }
        headers
    }

    #[test]
    fn bearer_and_proof_schemes_are_recognised() {
        assert!(matches!(
            presented_credential(&headers(&["Bearer eyJ.a.b"])),
            Ok(Presented::Bearer(_))
        ));
        assert!(matches!(
            presented_credential(&headers(&["bearer eyJ.a.b"])),
            Ok(Presented::Bearer(_))
        ));
        assert!(matches!(
            presented_credential(&headers(&["Proof sap_abc"])),
            Ok(Presented::Proof(_))
        ));
    }

    #[test]
    fn malformed_duplicate_and_legacy_credentials_are_refused_with_reasons() {
        for (values, code) in [
            (vec![], "unauthenticated"),
            (vec!["Bearer first", "Bearer second"], "unauthenticated"),
            (vec!["Bearer"], "unauthenticated"),
            (vec!["Basic dXNlcjpwYXNz"], "unauthenticated"),
            (vec!["Bearer sap_proof"], "proof_as_bearer"),
            (vec!["Bearer oat_legacy"], "legacy_token_rejected"),
        ] {
            let error = presented_credential(&headers(&values)).err();
            assert_eq!(
                error.map(|error| error.code()),
                Some(code.into()),
                "{values:?}"
            );
        }
    }
}
