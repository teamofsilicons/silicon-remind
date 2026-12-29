//! The Remind API client: immutable configuration, one request per call, no stored session.
use crate::{Error, Mutation, Result, Secret, is_test_environment_key};
use reqwest::{Method, RequestBuilder};
use serde::de::DeserializeOwned;
use std::time::Duration;
use url::Url;

/// The production Remind backend ([`crate::endpoints::REMIND_BACKEND`]).
pub const DEFAULT_URL: &str = crate::endpoints::REMIND_BACKEND;
/// The API version this client speaks (`/v1`).
pub const API_VERSION: u32 = 1;
const PREFIX: &str = "/v1";
const MAX_BODY: usize = 16 * 1024 * 1024;

/// How a request proves who is calling.
#[derive(Clone, Debug)]
pub(crate) enum Credential {
    /// `Authorization: Bearer <Silicon Accounts access token issued to Remind>`.
    Bearer(Secret),
    /// `Authorization: Proof <sap_… User verification proof for Remind>`.
    Proof(Secret),
}

/// Immutable credentials and transport configuration; no cached session, no refresh loop.
///
/// `with_*` methods return a new client, so one base client can serve many accounts.
#[derive(Clone, Debug)]
pub struct Client {
    http: reqwest::Client,
    base: Url,
    credential: Option<Credential>,
    test_key: Option<Secret>,
}

impl Client {
    /// A client for the Remind API at `base_url`, a pathless origin. HTTPS is required; plain
    /// HTTP is accepted only for this machine (localhost, 127.0.0.1, ::1). No network call.
    pub fn new(base_url: &str) -> Result<Self> {
        let base = parse_origin(base_url)?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("silicon-remind-client/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(Error::Transport)?;
        Ok(Self {
            http,
            base,
            credential: None,
            test_key: None,
        })
    }

    /// The API origin this client calls.
    pub fn base_url(&self) -> &str {
        self.base.as_str().trim_end_matches('/')
    }

    /// Signs requests with a Silicon Accounts access token issued to Remind
    /// (`Authorization: Bearer`). Get one with [`crate::accounts::SignIn`].
    pub fn with_session(&self, access_token: Secret) -> Result<Self> {
        let token = access_token.expose().trim();
        if token.is_empty() {
            return Err(Error::Invalid("the access token is empty".into()));
        }
        if token.starts_with("sap_") {
            return Err(Error::Invalid(
                "this is a verification proof, not an access token; use Client::with_proof".into(),
            ));
        }
        let mut next = self.clone();
        next.credential = Some(Credential::Bearer(Secret::new(token)));
        Ok(next)
    }

    /// Signs requests with a User verification proof another app obtained from Silicon
    /// Accounts for Remind (`Authorization: Proof sap_…`). Remind accepts proofs only on the
    /// read routes (`reminders`, `reminder`, `executions`, `silicons`, `me`) with the
    /// `remind.schedules.read` scope, from apps its deployment trusts.
    pub fn with_proof(&self, proof: Secret) -> Result<Self> {
        let proof = proof.expose().trim();
        if !proof.starts_with("sap_") {
            return Err(Error::Invalid(
                "a verification proof starts with sap_; send access tokens with Client::with_session"
                    .into(),
            ));
        }
        let mut next = self.clone();
        next.credential = Some(Credential::Proof(Secret::new(proof)));
        Ok(next)
    }

    /// Selects a test environment by its 32-character key (`X-Remind-Test-Key`). The
    /// credential stays: inside a test environment you are still the account you signed in as.
    pub fn with_test_environment(&self, key: Secret) -> Result<Self> {
        if !is_test_environment_key(key.expose()) {
            return Err(Error::Invalid(
                "a test environment key is 32 letters and digits; get it with `remind env key <id>` or from whoever shared the environment".into(),
            ));
        }
        let mut next = self.clone();
        next.test_key = Some(key);
        Ok(next)
    }

    /// Does nothing and returns an unchanged copy: Remind records no telemetry.
    #[deprecated(
        since = "0.7.0",
        note = "Remind records no telemetry; remove this call"
    )]
    #[must_use]
    pub fn with_telemetry(&self, _enabled: bool) -> Self {
        self.clone()
    }

    /// Whether a test environment is selected.
    pub fn is_testing(&self) -> bool {
        self.test_key.is_some()
    }

    /// Whether a credential is attached.
    pub fn has_credential(&self) -> bool {
        self.credential.is_some()
    }

    pub(crate) fn require_test(&self) -> Result<()> {
        if self.is_testing() {
            Ok(())
        } else {
            Err(Error::Invalid(
                "this action is only possible for a test environment; use remind --test <test_id> <command>".into(),
            ))
        }
    }

    pub(crate) fn require_production(&self) -> Result<()> {
        if self.is_testing() {
            Err(Error::Invalid(
                "test environments are managed from production; run this without --test".into(),
            ))
        } else {
            Ok(())
        }
    }

    /// A request to `/v1{path}` (or exactly `path` when it is a root probe or `/api/versions`).
    pub(crate) fn request(&self, method: Method, path: &str) -> Result<RequestBuilder> {
        let is_probe =
            matches!(path, "/healthz" | "/health" | "/readyz") || path.starts_with("/health/");
        let full = if is_probe || path == "/api/versions" {
            path.to_owned()
        } else {
            format!("{PREFIX}{path}")
        };
        let url = self
            .base
            .join(&full)
            .map_err(|_| Error::Invalid("invalid API path".into()))?;
        let mut request = self.http.request(method, url);
        match &self.credential {
            Some(Credential::Bearer(token)) => request = request.bearer_auth(token.expose()),
            Some(Credential::Proof(proof)) => {
                request = request.header("authorization", format!("Proof {}", proof.expose()));
            }
            None => {}
        }
        if let Some(key) = &self.test_key
            && !is_probe
        {
            request = request.header("x-remind-test-key", key.expose());
        }
        Ok(request)
    }

    pub(crate) async fn raw(&self, request: RequestBuilder) -> Result<Vec<u8>> {
        self.send(request).await
    }

    pub(crate) fn mutation(
        &self,
        method: Method,
        path: &str,
        mutation: &Mutation,
    ) -> Result<RequestBuilder> {
        Ok(self
            .request(method, path)?
            .header("idempotency-key", mutation.key()))
    }

    pub(crate) async fn json<T: DeserializeOwned>(&self, request: RequestBuilder) -> Result<T> {
        self.send(request)
            .await
            .and_then(|bytes| serde_json::from_slice(&bytes).map_err(|_| Error::Decode))
    }

    pub(crate) async fn empty(&self, request: RequestBuilder) -> Result<()> {
        self.send(request).await.map(|_| ())
    }

    async fn send(&self, request: RequestBuilder) -> Result<Vec<u8>> {
        let mut response = request.send().await.map_err(Error::Transport)?;
        let status = response.status();
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse().ok());
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(Error::Transport)? {
            if bytes.len() + chunk.len() > MAX_BODY {
                return Err(Error::ResponseTooLarge);
            }
            bytes.extend_from_slice(&chunk);
        }
        if status.is_success() {
            return Ok(bytes);
        }
        Err(api_error(status.as_u16(), &bytes, retry_after))
    }
}

/// Builds [`Error::Api`] from Remind's error body; a body that is not one still gives a
/// precise error with the HTTP status.
fn api_error(status: u16, body: &[u8], retry_after: Option<u64>) -> Error {
    let envelope: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
    let error = &envelope["error"];
    let text = |key: &str| error[key].as_str().map(str::to_owned);
    Error::Api {
        status,
        code: text("code").unwrap_or_else(|| "unexpected_response".into()),
        message: text("message").unwrap_or_else(|| {
            format!("Silicon Remind answered HTTP {status} without its error body")
        }),
        hint: text("hint"),
        request_id: text("request_id"),
        retry_after,
    }
}

/// Parses a pathless origin: https anywhere, http only for this machine.
pub(crate) fn parse_origin(raw: &str) -> Result<Url> {
    let base = Url::parse(raw.trim())
        .map_err(|_| Error::Invalid(format!("`{raw}` is not a valid URL")))?;
    if base.host_str().is_none()
        || !base.username().is_empty()
        || base.password().is_some()
        || base.query().is_some()
        || base.fragment().is_some()
        || base.port() == Some(0)
        || !(base.scheme() == "https" || base.scheme() == "http" && is_loopback(&base))
        || !matches!(base.path(), "" | "/")
    {
        return Err(Error::Invalid(format!(
            "`{raw}` must be an https origin (plain http only for localhost, 127.0.0.1 or ::1), without credentials, a path, query or fragment"
        )));
    }
    Ok(base)
}

pub(crate) fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(domain)) => domain == "localhost",
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}
