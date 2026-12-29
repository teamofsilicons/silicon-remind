//! Silicon Accounts through the official `silicon-accounts-client`.
//!
//! Every call goes to the Silicon Accounts backend. The client reads the issuer (`iss`), which
//! is only a name to compare, from that backend's own discovery document.
//!
//! Access tokens are verified locally against a cached JWKS (refetched, at most
//! every 30 seconds, when a token names an unknown key). Introspection, User
//! verification proofs, account lookups and user base reads go to Silicon
//! Accounts with Remind's app credentials. Only proofs are cached
//! briefly, and lookups and user base reads stay inside Remind's own budget,
//! below the 600 a minute Silicon Accounts allows per app.
//!
//! The budgets count for all copies of Remind together ([`SharedLimits`]). What stays in one
//! copy's memory needs no sharing:
//!
//! - the public keys: a copy of what Silicon Accounts publishes;
//! - a proof that was just valid: reused for 30 seconds from this copy's own check, so another
//!   copy never keeps an ended proof longer than one copy does. Removed access is found in the
//!   database on every request, and access tokens are asked about on every request;
//! - "this failed a moment ago": only keeps a copy from asking again at once. At worst every
//!   copy asks once, and each question is counted in the shared budget.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use secrecy::{ExposeSecret as _, SecretString};
use sha2::{Digest as _, Sha256};
use silicon_accounts_client::{
    AccountSummary, AccountsClient, AppUser, Claims, Error as ClientError, EventFeed,
    EventReceiver, Jwks, ProofVerification, TokenChecker, TokenError, ValidProof, VerifyOptions,
};
use tokio::sync::{Mutex, RwLock};

use super::limits::SharedLimits;
use crate::config::AccountsSettings;

/// A JWKS older than this is fetched again before the next verification.
const JWKS_MAX_AGE: Duration = Duration::from_secs(3_600);
/// A token naming an unknown key refetches the JWKS at most this often.
const JWKS_REFETCH_INTERVAL: Duration = Duration::from_secs(30);
/// Proof verifications are reused for at most this long, and never past expiry.
const PROOF_TTL: Duration = Duration::from_secs(30);
/// Lookups Remind allows itself per minute (Silicon Accounts allows 600).
const LOOKUP_BUDGET_PER_MINUTE: u32 = 500;
/// Proof verifications Remind allows itself per minute.
const PROOF_BUDGET_PER_MINUTE: u32 = 200;
/// Directory lookups one caller may cause per minute.
const CALLER_LOOKUPS_PER_MINUTE: u32 = 30;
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
    /// The budget could not be counted, so nothing was asked.
    #[error("the Silicon Accounts lookup budget could not be counted")]
    Uncounted(#[from] sqlx::Error),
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
    checker: TokenChecker,
    app_id: String,
    app_secret: SecretString,
    /// The backend's origin, without a trailing slash.
    backend: String,
    trust: RwLock<Option<CachedTrust>>,
    jwks_fetch: Mutex<Option<Instant>>,
    last_rotation: Mutex<Option<Instant>>,
    proofs: Mutex<ProofCache>,
    lookups: Mutex<LookupState>,
    limits: SharedLimits,
}

/// Proof verifications by token digest, with the instant they stop being reused.
type ProofCache = HashMap<[u8; 32], (Option<Arc<ValidProof>>, Instant)>;

/// What an access token must match: signed by one of these keys, from their issuer, for Remind.
struct Trust {
    jwks: Jwks,
    verify: VerifyOptions,
}

struct CachedTrust {
    trust: Arc<Trust>,
    fetched_at: Instant,
}

#[derive(Default)]
struct LookupState {
    failures: HashMap<String, Instant>,
    missing: HashMap<String, Instant>,
}

impl AccountsGateway {
    /// Builds the gateway from validated settings.
    ///
    /// # Errors
    ///
    /// Returns an error when the HTTP client cannot be built for the configured origin.
    pub fn new(settings: &AccountsSettings, limits: SharedLimits) -> anyhow::Result<Self> {
        let backend = settings
            .backend_url
            .as_str()
            .trim_end_matches('/')
            .to_owned();
        let client = AccountsClient::builder()
            .base_url(&backend)
            .timeout(settings.request_timeout)
            .connect_timeout(settings.request_timeout)
            .user_agent(concat!("silicon-remind/", env!("CARGO_PKG_VERSION")))
            .max_retries(1)
            .build()
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        let checker = TokenChecker::new(
            client.clone(),
            &settings.app_id,
            settings.app_secret.expose_secret(),
        );
        Ok(Self {
            inner: Arc::new(Inner {
                client,
                checker,
                app_id: settings.app_id.clone(),
                app_secret: settings.app_secret.clone(),
                backend,
                trust: RwLock::new(None),
                jwks_fetch: Mutex::new(None),
                last_rotation: Mutex::new(None),
                proofs: Mutex::new(HashMap::new()),
                lookups: Mutex::new(LookupState::default()),
                limits,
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
                let claims =
                    silicon_accounts_client::verify_access_token(&trust.jwks, token, &trust.verify)
                        .map_err(|error| self.rejected(&error, &trust.jwks))?;
                *self.inner.last_rotation.lock().await = Some(Instant::now());
                Ok(claims)
            }
            Err(error) => Err(self.rejected(&error, &trust.jwks)),
        }
    }

    /// Whether an access token is still active. Normal requests use [`TokenChecker::check`]
    /// (remembered until sign-out arrives over the `sign_outs` feed); deletions and access changes
    /// pass `live = true` to ask Silicon Accounts right now via [`TokenChecker::check_live`].
    ///
    /// # Errors
    ///
    /// Returns [`AccountsError::Unavailable`] when Silicon Accounts cannot answer.
    pub async fn token_is_active(&self, token: &str, live: bool) -> Result<bool, AccountsError> {
        let mut checked = if live {
            self.inner.checker.check_live(token).await
        } else {
            self.inner.checker.check(token).await
        }
        .map_err(|error| unavailable(&error))?;
        // TokenChecker throttles JWKS refetches for 30 s even after its cold fetch; if we just
        // verified a newly rotated signing key, confirm directly with introspection until its
        // own JWKS window passes.
        if !checked.active
            && self
                .inner
                .last_rotation
                .lock()
                .await
                .is_some_and(|at| at.elapsed() < Duration::from_secs(35))
        {
            checked = self
                .app_client()
                .introspect(token)
                .await
                .map_err(|error| unavailable(&error))?;
        }
        Ok(checked.active
            && checked.token_type.as_deref() == Some("access_token")
            && checked.client_id.as_deref() == Some(self.app_id()))
    }

    /// Builds an [`EventReceiver`] for `feed` under `receiver_name`.
    #[must_use]
    pub(crate) fn event_receiver(&self, feed: EventFeed, receiver_name: &str) -> EventReceiver {
        EventReceiver::new(
            self.inner.client.clone(),
            &self.inner.app_id,
            self.inner.app_secret.expose_secret(),
            feed,
            receiver_name,
        )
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
        self.count("proofs", PROOF_BUDGET_PER_MINUTE).await?;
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
        self.count(&format!("caller:{uuid}"), CALLER_LOOKUPS_PER_MINUTE)
            .await
    }

    async fn count(&self, bucket: &str, limit: u32) -> Result<(), AccountsError> {
        if self.inner.limits.admit(bucket, limit).await? {
            Ok(())
        } else {
            Err(AccountsError::RateLimited)
        }
    }

    /// Admits one read under Remind's per-minute budget, unless the same read
    /// failed less than a minute ago.
    async fn admit(&self, key: &str) -> Result<(), AccountsError> {
        let failed_recently = self
            .inner
            .lookups
            .lock()
            .await
            .failures
            .get(key)
            .is_some_and(|failed_at| failed_at.elapsed() < LOOKUP_FAILURE_BACKOFF);
        if failed_recently {
            return Err(AccountsError::Unavailable(format!(
                "the last read of {key} failed less than a minute ago"
            )));
        }
        self.count("lookups", LOOKUP_BUDGET_PER_MINUTE).await
    }

    async fn failed(&self, key: String, error: &ClientError) -> AccountsError {
        let mut state = self.inner.lookups.lock().await;
        bound(&mut state.failures, |failed_at| {
            failed_at.elapsed() < LOOKUP_FAILURE_BACKOFF
        });
        state.failures.insert(key, Instant::now());
        unavailable(error)
    }

    /// The keys, fresh from the backend, with the issuer they belong to.
    async fn fetch_trust(&self) -> Result<Trust, AccountsError> {
        let jwks = self.inner.client.jwks().await;
        let mut verify = VerifyOptions::for_app(&self.inner.app_id);
        verify.leeway_seconds = 0;
        Ok(Trust {
            jwks: jwks.map_err(|error| unavailable(&error))?,
            verify,
        })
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

    fn rejected(&self, error: &ClientError, jwks: &Jwks) -> AccountsError {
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
                "The access token was not issued by {}, the Silicon Accounts instance Remind trusts.",
                jwks.issuer.as_deref().unwrap_or("this issuer")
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
        let database = crate::test_support::TestPostgres::start().await?;
        let pool = database.pool(2).await?;
        crate::infrastructure::postgres::migrate(&pool).await?;
        let settings = crate::test_support::accounts_settings(&server.uri())?;
        let gateway = AccountsGateway::new(&settings, SharedLimits::new(pool.clone()))?;
        for _ in 0..30 {
            gateway.admit_caller_lookup("Ada").await?;
        }
        assert!(matches!(
            gateway.admit_caller_lookup("Ada").await,
            Err(AccountsError::RateLimited)
        ));
        let other_copy = AccountsGateway::new(&settings, SharedLimits::new(pool))?;
        assert!(matches!(
            other_copy.admit_caller_lookup("Ada").await,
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
}
