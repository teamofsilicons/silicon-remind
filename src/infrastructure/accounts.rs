//! Silicon Accounts through the official `silicon-accounts-client`.
//!
//! Every call goes to the Silicon Accounts backend. The issuer (`iss`) is only a name to
//! compare: the settings give it, or else the backend's own discovery document does.
//!
//! Access tokens are verified locally against a cached JWKS (refetched, at most
//! every 30 seconds, when a token names an unknown key). Introspection, User
//! verification proofs, account lookups and user base reads go to Silicon
//! Accounts with Remind's app credentials. Only proofs are cached
//! briefly, and lookups and user base reads stay inside Remind's own budget,
//! below the 600 a minute Silicon Accounts allows per app.

use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};

use secrecy::{ExposeSecret as _, SecretString};
use sha2::{Digest as _, Sha256};
use silicon_accounts_client::{
    AccountSummary, AccountsClient, AppUser, Claims, Error as ClientError, Jwks, ProofVerification,
    TokenError, ValidProof, VerifyOptions,
};
use tokio::sync::{Mutex, RwLock};

use crate::config::AccountsSettings;

/// A JWKS older than this is fetched again before the next verification.
const JWKS_MAX_AGE: Duration = Duration::from_secs(3_600);
/// A token naming an unknown key refetches the JWKS at most this often.
const JWKS_REFETCH_INTERVAL: Duration = Duration::from_secs(30);
/// Proof verifications are reused for at most this long, and never past expiry.
const PROOF_TTL: Duration = Duration::from_secs(30);
/// Lookups Remind allows itself per minute (Silicon Accounts allows 600).
const LOOKUP_BUDGET_PER_MINUTE: usize = 500;
/// A failed lookup of one account is not repeated sooner than this.
const LOOKUP_FAILURE_BACKOFF: Duration = Duration::from_secs(60);
/// Upper bound on every in-memory cache.
const MAX_CACHE_ENTRIES: usize = 10_000;

/// Why a Silicon Accounts operation did not produce an answer.
#[derive(Debug, thiserror::Error)]
pub enum AccountsError {
    /// The credential is invalid; `message` says exactly why.
    #[error("{code}: {message}")]
    Rejected {
        /// Stable machine-readable code (for example `token_expired`).
        code: &'static str,
        /// What is wrong and what to do.
        message: String,
    },
    /// Silicon Accounts could not be reached or answered unexpectedly.
    #[error("Silicon Accounts is unavailable: {0}")]
    Unavailable(String),
    /// Remind's lookup budget for this minute is spent.
    #[error("the Silicon Accounts lookup budget for this minute is spent")]
    RateLimited,
}

/// Cheap-to-clone handle on Silicon Accounts for one app (Remind).
#[derive(Clone)]
pub struct AccountsGateway {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for AccountsGateway {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AccountsGateway")
            .field("app_id", &self.inner.app_id)
            .field("backend", &self.inner.backend)
            .finish_non_exhaustive()
    }
}

struct Inner {
    client: AccountsClient,
    app_id: String,
    app_secret: SecretString,
    /// The backend's origin, without a trailing slash.
    backend: String,
    /// The issuer to require; `None` reads it from the backend.
    issuer: Option<String>,
    /// Fetches keys a discovery document lists at another address than the backend's.
    http: reqwest::Client,
    trust: RwLock<Option<CachedTrust>>,
    jwks_fetch: Mutex<Option<Instant>>,
    proofs: Mutex<ProofCache>,
    lookups: Mutex<LookupState>,
    proof_budget: Mutex<VecDeque<Instant>>,
    caller_budgets: Mutex<HashMap<String, VecDeque<Instant>>>,
}

/// Proof verifications by token digest, with the instant they stop being reused.
type ProofCache = HashMap<[u8; 32], (Option<Arc<ValidProof>>, Instant)>;

/// What an access token must match: signed by one of these keys, from this issuer, for Remind.
struct Trust {
    jwks: Jwks,
    issuer: String,
    verify: VerifyOptions,
}

struct CachedTrust {
    trust: Arc<Trust>,
    fetched_at: Instant,
}

#[derive(Default)]
struct LookupState {
    window: VecDeque<Instant>,
    failures: HashMap<String, Instant>,
    missing: HashMap<String, Instant>,
}

impl AccountsGateway {
    /// Builds the gateway from validated settings.
    ///
    /// # Errors
    ///
    /// Returns an error when the HTTP client cannot be built for the configured origin.
    pub fn new(settings: &AccountsSettings) -> anyhow::Result<Self> {
        let backend = settings
            .backend_url
            .as_str()
            .trim_end_matches('/')
            .to_owned();
        let http = reqwest::Client::builder()
            .timeout(settings.request_timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let client = AccountsClient::builder()
            .base_url(&backend)
            .timeout(settings.request_timeout)
            .connect_timeout(settings.request_timeout)
            .user_agent(concat!("silicon-remind/", env!("CARGO_PKG_VERSION")))
            .max_retries(1)
            .build()
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        Ok(Self {
            inner: Arc::new(Inner {
                client,
                app_id: settings.app_id.clone(),
                app_secret: settings.app_secret.clone(),
                backend,
                issuer: settings.issuer.clone(),
                http,
                trust: RwLock::new(None),
                jwks_fetch: Mutex::new(None),
                proofs: Mutex::new(HashMap::new()),
                lookups: Mutex::new(LookupState::default()),
                proof_budget: Mutex::new(VecDeque::new()),
                caller_budgets: Mutex::new(HashMap::new()),
            }),
        })
    }

    /// Remind's app id.
    #[must_use]
    pub fn app_id(&self) -> &str {
        &self.inner.app_id
    }

    /// Verifies an access token locally: `EdDSA` signature by a published key,
    /// `exp`/`nbf`, `aud` = Remind's app id and `iss` = the issuer Remind trusts. The token
    /// must name its sign-in (`fid`) and membership (`mid`), which an OIDC ID token does not.
    ///
    /// # Errors
    ///
    /// Returns [`AccountsError::Rejected`] with a precise reason for an invalid
    /// token, or [`AccountsError::Unavailable`] when no JWKS could be fetched.
    pub async fn verify_access_token(&self, token: &str) -> Result<Claims, AccountsError> {
        let trust = self.trust(false).await?;
        match silicon_accounts_client::verify_access_token(&trust.jwks, token, &trust.verify) {
            Ok(claims) => Ok(claims),
            Err(ClientError::Token(TokenError::UnknownKey { .. })) => {
                let trust = self.trust(true).await?;
                silicon_accounts_client::verify_access_token(&trust.jwks, token, &trust.verify)
                    .map_err(|error| self.rejected(&error, &trust.issuer))
            }
            Err(error) => Err(self.rejected(&error, &trust.issuer)),
        }
    }

    /// Asks Silicon Accounts whether an access token is still active (revocation
    /// shows here at once, unlike local verification).
    ///
    /// # Errors
    ///
    /// Returns [`AccountsError::Unavailable`] when Silicon Accounts cannot answer.
    pub async fn token_is_active(&self, token: &str) -> Result<bool, AccountsError> {
        let live = self
            .app_client()
            .introspect(token)
            .await
            .map_err(|error| unavailable(&error))?;
        Ok(live.active
            && live.token_type.as_deref() == Some("access_token")
            && live.client_id.as_deref() == Some(self.app_id()))
    }

    pub(crate) fn app_client(&self) -> silicon_accounts_client::AppClient<'_> {
        self.inner
            .client
            .as_app(self.app_id(), self.inner.app_secret.expose_secret())
    }

    /// Verifies a proof sent to Remind (`POST /v1/proofs/verify`). `None` means
    /// the proof is not valid for Remind right now.
    ///
    /// # Errors
    ///
    /// Returns [`AccountsError::Unavailable`] when Silicon Accounts cannot answer.
    pub async fn verify_proof(
        &self,
        token: &str,
    ) -> Result<Option<Arc<ValidProof>>, AccountsError> {
        let key = digest(token);
        if let Some((proof, until)) = self.inner.proofs.lock().await.get(&key)
            && Instant::now() < *until
        {
            return Ok(proof.clone());
        }
        admit_window(&mut *self.inner.proof_budget.lock().await, 200)?;
        let app = self
            .inner
            .client
            .as_app(&self.inner.app_id, self.inner.app_secret.expose_secret());
        let verification = app
            .verify_proof(token)
            .await
            .map_err(|error| unavailable(&error))?;
        let (proof, until) = match verification {
            ProofVerification::Valid(proof) => {
                let remaining = proof.expires_at.unix_timestamp() - unix_now();
                let ttl = Duration::from_secs(u64::try_from(remaining.max(0)).unwrap_or(0))
                    .min(PROOF_TTL);
                (Some(Arc::new(*proof)), Instant::now() + ttl)
            }
            _ => (None, Instant::now() + PROOF_TTL),
        };
        let mut cache = self.inner.proofs.lock().await;
        bound(&mut cache, |(_, until)| Instant::now() < *until);
        cache.insert(key, (proof.clone(), until));
        Ok(proof)
    }

    /// Looks an account up by uuid (`GET /v1/accounts/{uuid}`). `None` for 404.
    ///
    /// # Errors
    ///
    /// Returns [`AccountsError::RateLimited`] when Remind's budget is spent or
    /// [`AccountsError::Unavailable`] when Silicon Accounts cannot answer.
    pub async fn lookup(&self, uuid: &str) -> Result<Option<AccountSummary>, AccountsError> {
        self.lookup_with(uuid, false).await
    }

    /// Looks an account up by its current public id (`GET /v1/accounts/by-id/{id}`).
    /// `None` when no account has that id now.
    ///
    /// # Errors
    ///
    /// Returns [`AccountsError::RateLimited`] or [`AccountsError::Unavailable`].
    pub async fn lookup_by_id(&self, id: &str) -> Result<Option<AccountSummary>, AccountsError> {
        self.lookup_with(id, true).await
    }

    async fn lookup_with(
        &self,
        key: &str,
        by_id: bool,
    ) -> Result<Option<AccountSummary>, AccountsError> {
        let budget_key = if by_id {
            format!("id:{key}")
        } else {
            format!("uuid:{key}")
        };
        if self
            .inner
            .lookups
            .lock()
            .await
            .missing
            .get(&budget_key)
            .is_some_and(|at| at.elapsed() < LOOKUP_FAILURE_BACKOFF)
        {
            return Ok(None);
        }
        self.admit(&budget_key).await?;
        let app = self
            .inner
            .client
            .as_app(&self.inner.app_id, self.inner.app_secret.expose_secret());
        let result = if by_id {
            app.lookup_by_id(key).await
        } else {
            app.lookup(key).await
        };
        match result {
            Ok(summary) => Ok(Some(summary)),
            Err(error) if error.is_not_found() => {
                let mut state = self.inner.lookups.lock().await;
                bound(&mut state.missing, |at| {
                    at.elapsed() < LOOKUP_FAILURE_BACKOFF
                });
                state.missing.insert(budget_key, Instant::now());
                Ok(None)
            }
            Err(error) => Err(self.failed(budget_key, &error).await),
        }
    }

    /// Reads one account of Remind's user base (`GET /v1/apps/remind/users/{uuid}`):
    /// what the account shares with Remind by signing in to it, such as its
    /// display name and photo, which a lookup never shows. `None` when the
    /// account never signed in to Remind.
    ///
    /// # Errors
    ///
    /// Returns [`AccountsError::RateLimited`] or [`AccountsError::Unavailable`].
    pub async fn member(&self, uuid: &str) -> Result<Option<AppUser>, AccountsError> {
        let budget_key = format!("member:{uuid}");
        self.admit(&budget_key).await?;
        let app = self
            .inner
            .client
            .as_app(&self.inner.app_id, self.inner.app_secret.expose_secret());
        match app.user(uuid).await {
            Ok(user) => Ok(Some(user)),
            Err(error) if error.is_not_found() => Ok(None),
            Err(error) => Err(self.failed(budget_key, &error).await),
        }
    }

    /// Limits user-selected directory resolutions independently of background refreshes.
    ///
    /// # Errors
    /// Returns rate-limited after 30 resolutions per caller per minute.
    pub async fn admit_caller_lookup(&self, uuid: &str) -> Result<(), AccountsError> {
        let mut budgets = self.inner.caller_budgets.lock().await;
        budgets.retain(|_, window| {
            window
                .back()
                .is_some_and(|at| at.elapsed() < Duration::from_secs(60))
        });
        if budgets.len() >= MAX_CACHE_ENTRIES && !budgets.contains_key(uuid) {
            return Err(AccountsError::RateLimited);
        }
        admit_window(budgets.entry(uuid.to_owned()).or_default(), 30)
    }

    /// Admits one read under Remind's per-minute budget, unless the same read
    /// failed less than a minute ago.
    async fn admit(&self, key: &str) -> Result<(), AccountsError> {
        let mut state = self.inner.lookups.lock().await;
        let now = Instant::now();
        if state
            .failures
            .get(key)
            .is_some_and(|failed_at| now.duration_since(*failed_at) < LOOKUP_FAILURE_BACKOFF)
        {
            return Err(AccountsError::Unavailable(format!(
                "the last read of {key} failed less than a minute ago"
            )));
        }
        while state
            .window
            .front()
            .is_some_and(|at| now.duration_since(*at) >= Duration::from_secs(60))
        {
            state.window.pop_front();
        }
        if state.window.len() >= LOOKUP_BUDGET_PER_MINUTE {
            return Err(AccountsError::RateLimited);
        }
        state.window.push_back(now);
        Ok(())
    }

    async fn failed(&self, key: String, error: &ClientError) -> AccountsError {
        let mut state = self.inner.lookups.lock().await;
        bound(&mut state.failures, |failed_at| {
            failed_at.elapsed() < LOOKUP_FAILURE_BACKOFF
        });
        state.failures.insert(key, Instant::now());
        unavailable(error)
    }

    /// The keys and the issuer, fresh from the backend. With an issuer in the settings only
    /// the keys are fetched; without one, the backend's discovery document gives both.
    async fn fetch_trust(&self) -> Result<Trust, AccountsError> {
        let inner = &self.inner;
        let (issuer, jwks) = if let Some(issuer) = &inner.issuer {
            let jwks = inner.client.jwks().await;
            (issuer.clone(), jwks.map_err(|error| unavailable(&error))?)
        } else {
            let discovery = inner
                .client
                .oidc_discovery()
                .await
                .map_err(|error| unavailable(&error))?;
            let issuer = discovery.issuer.trim_end_matches('/').to_owned();
            if issuer.is_empty() {
                return Err(AccountsError::Unavailable(
                    "its openid-configuration names no issuer".to_owned(),
                ));
            }
            (issuer, self.discovered_keys(&discovery.jwks_uri).await?)
        };
        let mut verify = VerifyOptions::for_app(&inner.app_id).with_issuer(issuer.clone());
        verify.leeway_seconds = 0;
        Ok(Trust {
            jwks,
            issuer,
            verify,
        })
    }

    /// The keys a discovery document points at: https, or this machine.
    async fn discovered_keys(&self, jwks_uri: &str) -> Result<Jwks, AccountsError> {
        if jwks_uri == format!("{}/.well-known/jwks.json", self.inner.backend) {
            let jwks = self.inner.client.jwks().await;
            return jwks.map_err(|error| unavailable(&error));
        }
        let failed = |reason: String| {
            AccountsError::Unavailable(format!("its keys at {jwks_uri} cannot be used: {reason}"))
        };
        let url = url::Url::parse(jwks_uri).map_err(|_| failed("not a URL".to_owned()))?;
        if url.scheme() != "https" && !(url.scheme() == "http" && crate::config::is_loopback(&url))
        {
            return Err(failed("only https is accepted".to_owned()));
        }
        let answer = self.inner.http.get(url).send().await;
        answer
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| failed(error.without_url().to_string()))?
            .json()
            .await
            .map_err(|error| failed(error.without_url().to_string()))
    }

    /// The cached keys and issuer. `unknown_key` forces a refetch, at most once every 30
    /// seconds (the cold fetch and hourly refreshes do not count), so a flood of
    /// tokens with made-up key ids cannot hammer Silicon Accounts.
    async fn trust(&self, unknown_key: bool) -> Result<Arc<Trust>, AccountsError> {
        if !unknown_key
            && let Some(cached) = self.inner.trust.read().await.as_ref()
            && cached.fetched_at.elapsed() < JWKS_MAX_AGE
        {
            return Ok(cached.trust.clone());
        }
        let mut last_forced = self.inner.jwks_fetch.lock().await;
        if let Some(cached) = self.inner.trust.read().await.as_ref() {
            let forced_recently =
                last_forced.is_some_and(|at| at.elapsed() < JWKS_REFETCH_INTERVAL);
            let fresh = cached.fetched_at.elapsed() < JWKS_MAX_AGE;
            if (unknown_key && forced_recently) || (!unknown_key && fresh) {
                return Ok(cached.trust.clone());
            }
        }
        if unknown_key {
            *last_forced = Some(Instant::now());
        }
        match self.fetch_trust().await {
            Ok(trust) => {
                let trust = Arc::new(trust);
                *self.inner.trust.write().await = Some(CachedTrust {
                    trust: trust.clone(),
                    fetched_at: Instant::now(),
                });
                Ok(trust)
            }
            Err(error) => {
                if let Some(cached) = self.inner.trust.read().await.as_ref() {
                    tracing::warn!(
                        %error,
                        "Silicon Accounts JWKS refresh failed; keeping the keys already fetched"
                    );
                    return Ok(cached.trust.clone());
                }
                Err(error)
            }
        }
    }

    fn rejected(&self, error: &ClientError, issuer: &str) -> AccountsError {
        let ClientError::Token(token) = error else {
            return AccountsError::Rejected {
                code: "token_invalid",
                message: format!(
                    "The access token could not be verified: {}",
                    error.message()
                ),
            };
        };
        let message = match token {
            TokenError::UnknownKey { .. } => "The access token was signed with a key Silicon Accounts does not publish. Sign in again to get a new token.".to_owned(),
            TokenError::Expired { .. } => "The access token expired; access tokens live 30 minutes. Refresh it with the refresh token and retry.".to_owned(),
            TokenError::WrongAudience { .. } => format!(
                "The access token was issued to a different app; Remind accepts only access tokens issued to `{}`. An app acting for an account must send a User verification proof instead.",
                self.inner.app_id
            ),
            TokenError::WrongIssuer { .. } => format!(
                "The access token was not issued by {issuer}, the Silicon Accounts instance Remind trusts."
            ),
            other => other.message(),
        };
        AccountsError::Rejected {
            code: token.code(),
            message,
        }
    }
}

fn unavailable(error: &ClientError) -> AccountsError {
    AccountsError::Unavailable(format!("{} ({})", error.message(), error.code()))
}

fn admit_window(window: &mut VecDeque<Instant>, limit: usize) -> Result<(), AccountsError> {
    let now = Instant::now();
    while window
        .front()
        .is_some_and(|at| now.duration_since(*at) >= Duration::from_secs(60))
    {
        window.pop_front();
    }
    if window.len() >= limit {
        return Err(AccountsError::RateLimited);
    }
    window.push_back(now);
    Ok(())
}

fn digest(token: &str) -> [u8; 32] {
    Sha256::digest(token.trim().as_bytes()).into()
}

fn unix_now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Keeps a cache below its bound: drops stale entries first, then everything.
fn bound<K, V>(cache: &mut HashMap<K, V>, keep: impl Fn(&V) -> bool) {
    if cache.len() >= MAX_CACHE_ENTRIES {
        cache.retain(|_, value| keep(value));
        if cache.len() >= MAX_CACHE_ENTRIES {
            cache.clear();
        }
    }
}

#[cfg(test)]
mod budget_tests {
    use super::*;
    #[tokio::test]
    async fn lookup_limits_are_isolated_per_caller_and_missing_accounts_are_cached()
    -> anyhow::Result<()> {
        use wiremock::{
            Mock, MockServer, ResponseTemplate,
            matchers::{method, path},
        };
        let server = MockServer::start().await;
        let settings =
            crate::config::Settings::for_tests(&server.uri(), "postgres://localhost/test")?;
        let gateway = AccountsGateway::new(&settings.accounts)?;
        for _ in 0..30 {
            gateway.admit_caller_lookup("Ada").await?;
        }
        assert!(matches!(
            gateway.admit_caller_lookup("Ada").await,
            Err(AccountsError::RateLimited)
        ));
        gateway.admit_caller_lookup("Ian").await?;
        Mock::given(method("GET"))
            .and(path("/v1/accounts/by-id/si:missing"))
            .respond_with(ResponseTemplate::new(404).set_body_json(
                serde_json::json!({"error":{"code":"not_found","message":"Missing"}}),
            ))
            .expect(1)
            .mount(&server)
            .await;
        assert!(gateway.lookup_by_id("si:missing").await?.is_none());
        assert!(gateway.lookup_by_id("si:missing").await?.is_none());
        server.verify().await;
        Ok(())
    }
    #[test]
    fn windows_reject_at_the_limit_and_recover_after_expiry() -> anyhow::Result<()> {
        let mut window = VecDeque::new();
        for _ in 0..200 {
            admit_window(&mut window, 200)?;
        }
        assert!(matches!(
            admit_window(&mut window, 200),
            Err(AccountsError::RateLimited)
        ));
        window.clear();
        window.push_back(
            Instant::now()
                .checked_sub(Duration::from_secs(61))
                .ok_or_else(|| anyhow::anyhow!("clock too young"))?,
        );
        assert!(admit_window(&mut window, 200).is_ok());
        assert_eq!(window.len(), 1);
        Ok(())
    }
}
