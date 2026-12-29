//! Account-addressed reminder notifications and delegated recipient registration.
use std::{
    borrow::Cow,
    sync::Arc,
    time::{Duration, Instant},
};

use chrono_tz::Tz;
use secrecy::{ExposeSecret as _, SecretString};
use serde_json::{Value, json};
use silicon_accounts_client::{IssueAppVerification, IssueUserVerification};
use tokio::sync::Mutex;
use url::Url;

use super::{
    accounts::AccountsGateway,
    webhook::{ReminderEvent, WebhookDeliveryError},
};
use crate::{config::Settings, domain::MAX_TEXT_BYTES, error::AppError};

/// Maximum number of tings accepted by one `POST /v1/tings/batch` call.
const MAX_BATCH_ENTRIES: usize = 100;
/// Safe byte budget under Ting's 1 MiB batch request limit.
const MAX_BATCH_BYTES: usize = 1_000_000;

#[derive(Clone, Debug)]
pub(crate) struct Ting {
    url: Url,
    http: reqwest::Client,
    accounts: AccountsGateway,
    send_proof: Arc<Mutex<Option<(SecretString, Instant)>>>,
}

impl Ting {
    pub(crate) fn configured(
        settings: &Settings,
        accounts: AccountsGateway,
    ) -> anyhow::Result<Option<Self>> {
        let Some(url) = settings.ting_url.clone() else {
            return Ok(None);
        };
        Ok(Some(Self {
            url,
            accounts,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(10))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            send_proof: Arc::default(),
        }))
    }

    fn endpoint(&self, path: &str) -> Url {
        let mut url = self.url.clone();
        url.set_path(path);
        url
    }

    fn kind(&self) -> String {
        format!("{}.reminderDue", self.accounts.app_id())
    }

    async fn proof(&self, scope: &str) -> Result<SecretString, AppError> {
        let issued = self
            .accounts
            .app_client()
            .issue_app_verification(
                &IssueAppVerification {
                    receiving_app: "ting".into(),
                    scopes: vec![scope.into()],
                    access_ttl_seconds: Some(300),
                },
                None,
            )
            .await
            .map_err(|_| unavailable())?;
        Ok(SecretString::from(issued.proof_token.expose()))
    }

    /// An explicit release operation. An incompatible existing definition is an error.
    pub(crate) async fn register_type(&self) -> anyhow::Result<()> {
        let kind = self.kind();
        let body = json!({
            "type": kind,
            "description": "A scheduled Silicon Remind reminder is due.",
            "schema": {
                "type":"object","additionalProperties":false,
                "required":["execution_id","schedule_id","text","scheduled_for","timezone"],
                "properties":{
                    "execution_id":{"type":"string"},"schedule_id":{"type":"string"},
                    "text":{"type":"string"},"scheduled_for":{"type":"string"},"timezone":{"type":"string"}
                }
            }
        });
        let proof = self.proof("types.manage").await?;
        let response = self
            .http
            .post(self.endpoint(&format!("/v1/apps/{}/types", self.accounts.app_id())))
            .bearer_auth(proof.expose_secret())
            .json(&body)
            .send()
            .await?;
        anyhow::ensure!(
            response.status().is_success(),
            "Ting type registration returned {}",
            response.status()
        );
        let receipt: Value = response.json().await?;
        anyhow::ensure!(
            receipt["type"] == kind && receipt["schema"] == body["schema"],
            "unexpected Ting type receipt"
        );
        Ok(())
    }

    pub(crate) async fn enrol(
        &self,
        recipient: &str,
        token: &SecretString,
    ) -> Result<(), AppError> {
        let issued = self
            .accounts
            .app_client()
            .issue_user_verification(
                &IssueUserVerification {
                    receiving_app: "ting".into(),
                    scopes: vec!["subscriptions.register".into()],
                    subject_token: token.expose_secret().to_owned(),
                    access_ttl_seconds: Some(120),
                },
                None,
            )
            .await
            .map_err(|_| unavailable())?;
        let response = self
            .http
            .post(self.endpoint("/v1/subscriptions"))
            .bearer_auth(issued.proof_token.expose())
            .json(&json!({"app_id":self.accounts.app_id(),"for":recipient}))
            .send()
            .await
            .map_err(|_| unavailable())?;
        if !response.status().is_success() {
            return Err(unavailable());
        }
        let receipt: Value = response.json().await.map_err(|_| unavailable())?;
        if receipt["active"] != true
            || receipt["for"] != recipient
            || receipt["app_id"] != self.accounts.app_id()
        {
            return Err(unavailable());
        }
        Ok(())
    }

    async fn sender(&self) -> Result<SecretString, WebhookDeliveryError> {
        let mut proof = self.send_proof.lock().await;
        if let Some((secret, created)) = &*proof
            && created.elapsed() < Duration::from_secs(240)
        {
            return Ok(secret.clone());
        }
        let secret = self
            .proof("tings.send")
            .await
            .map_err(|_| retry("Ting sender proof unavailable"))?;
        *proof = Some((secret.clone(), Instant::now()));
        Ok(secret)
    }

    fn entry_payload(&self, recipient: &str, event: &ReminderEvent) -> Value {
        json!({
            "type": self.kind(),
            "for": recipient,
            "key": event.execution_id,
            "metadata": {},
            "data": {
                "execution_id": event.execution_id,
                "schedule_id": event.schedule_id,
                "text": text(event),
                "scheduled_for": event.scheduled_for,
                "timezone": event.timezone
            }
        })
    }

    async fn invalidate_proof(&self, used: &SecretString) {
        let mut cached = self.send_proof.lock().await;
        if cached
            .as_ref()
            .is_some_and(|(secret, _)| secret.expose_secret() == used.expose_secret())
        {
            *cached = None;
        }
    }

    pub(crate) async fn send(
        &self,
        recipient: &str,
        event: &ReminderEvent,
    ) -> Result<&'static str, WebhookDeliveryError> {
        let proof = self.sender().await?;
        let response = self
            .http
            .post(self.endpoint("/v1/tings"))
            .bearer_auth(proof.expose_secret())
            .json(&self.entry_payload(recipient, event))
            .send()
            .await
            .map_err(|_| retry("Ting did not confirm delivery"))?;
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            self.invalidate_proof(&proof).await;
            return Err(retry("Ting rejected the sender proof"));
        }
        if status.is_server_error() || status.as_u16() == 429 || status.as_u16() == 408 {
            return Err(retry("Ting is temporarily unavailable"));
        }
        let receipt: Value = response
            .json()
            .await
            .map_err(|_| retry("Ting returned an unreadable receipt"))?;
        parse_single_receipt(status.as_u16(), &receipt)
    }

    /// Sends a batch of reminders to Ting, splitting by Ting's entry-count and body-size limits.
    /// Returns one result per input item, in the same order.
    pub(crate) async fn send_many(
        &self,
        items: &[(&str, &ReminderEvent)],
    ) -> Vec<Result<&'static str, WebhookDeliveryError>> {
        if items.is_empty() {
            return Vec::new();
        }
        if items.len() == 1 {
            let (recipient, event) = items[0];
            return vec![self.send(recipient, event).await];
        }
        let serialized: Vec<String> = items
            .iter()
            .map(|(recipient, event)| self.entry_payload(recipient, event).to_string())
            .collect();
        let chunks = pack_batch_chunks(&serialized, MAX_BATCH_ENTRIES, MAX_BATCH_BYTES);
        let mut results = Vec::with_capacity(items.len());
        let mut offset = 0;
        for body in chunks {
            let count = body.count;
            let slice = &items[offset..offset + count];
            offset += count;
            if count == 1 {
                let (recipient, event) = slice[0];
                results.push(self.send(recipient, event).await);
            } else {
                results.extend(self.send_batch_chunk(slice, body.json).await);
            }
        }
        results
    }

    async fn send_batch_chunk(
        &self,
        slice: &[(&str, &ReminderEvent)],
        body: String,
    ) -> Vec<Result<&'static str, WebhookDeliveryError>> {
        let proof = match self.sender().await {
            Ok(proof) => proof,
            Err(error) => return vec![Err(error); slice.len()],
        };
        let Ok(response) = self
            .http
            .post(self.endpoint("/v1/tings/batch"))
            .bearer_auth(proof.expose_secret())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
        else {
            return vec![Err(retry("Ting did not confirm delivery")); slice.len()];
        };
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            self.invalidate_proof(&proof).await;
            return vec![Err(retry("Ting rejected the sender proof")); slice.len()];
        }
        if matches!(
            status,
            reqwest::StatusCode::NOT_FOUND | reqwest::StatusCode::METHOD_NOT_ALLOWED
        ) {
            // An older Ting server without `/v1/tings/batch`: fall back to single sends.
            let mut single = Vec::with_capacity(slice.len());
            for (recipient, event) in slice {
                single.push(self.send(recipient, event).await);
            }
            return single;
        }
        if status.is_server_error() || status.as_u16() == 429 || status.as_u16() == 408 {
            return vec![Err(retry("Ting is temporarily unavailable")); slice.len()];
        }
        if !status.is_success() {
            return vec![
                Err(WebhookDeliveryError::Terminal {
                    reason: format!("Ting rejected batch delivery (HTTP {})", status.as_u16()),
                });
                slice.len()
            ];
        }
        let Ok(receipt): Result<Value, _> = response.json().await else {
            return vec![Err(retry("Ting returned an unreadable receipt")); slice.len()];
        };
        let Some(entries) = receipt["results"].as_array() else {
            return vec![Err(retry("Ting returned an unrecognized receipt")); slice.len()];
        };
        if entries.len() != slice.len() {
            return vec![Err(retry("Ting returned an unrecognized receipt")); slice.len()];
        }
        entries.iter().map(parse_batch_entry).collect()
    }
}

struct BatchChunk {
    count: usize,
    json: String,
}

fn pack_batch_chunks(entries: &[String], max_entries: usize, max_bytes: usize) -> Vec<BatchChunk> {
    const WRAPPER_OPEN: &str = "{\"tings\":[";
    const WRAPPER_CLOSE: &str = "]}";
    let mut chunks = Vec::new();
    let mut json = String::new();
    let mut count = 0;

    for entry in entries {
        let extra = entry.len() + usize::from(count > 0);
        if count > 0
            && (count >= max_entries || json.len() + extra + WRAPPER_CLOSE.len() > max_bytes)
        {
            json.push_str(WRAPPER_CLOSE);
            chunks.push(BatchChunk { count, json });
            json = String::new();
            count = 0;
        }
        if count == 0 {
            json.push_str(WRAPPER_OPEN);
        } else {
            json.push(',');
        }
        json.push_str(entry);
        count += 1;
    }
    if count > 0 {
        json.push_str(WRAPPER_CLOSE);
        chunks.push(BatchChunk { count, json });
    }
    chunks
}

fn parse_single_receipt(
    status: u16,
    receipt: &Value,
) -> Result<&'static str, WebhookDeliveryError> {
    if !(200..300).contains(&status) {
        if receipt["error"]["code"] == "recipient_not_registered"
            || receipt["code"] == "recipient_not_registered"
        {
            return Ok("unsubscribed");
        }
        return Err(WebhookDeliveryError::Terminal {
            reason: format!("Ting rejected delivery (HTTP {status})"),
        });
    }
    match receipt["status"].as_str() {
        Some("accepted") if receipt["id"].as_str().is_some_and(|id| !id.is_empty()) => {
            Ok("accepted")
        }
        Some("blocked") => Ok("blocked"),
        _ => Err(retry("Ting returned an unrecognized receipt")),
    }
}

fn parse_batch_entry(entry: &Value) -> Result<&'static str, WebhookDeliveryError> {
    let Some(status) = entry["status"]
        .as_u64()
        .and_then(|code| u16::try_from(code).ok())
    else {
        return Err(retry("Ting returned an unrecognized receipt"));
    };
    if (200..300).contains(&status) {
        return parse_single_receipt(status, &entry["ting"]);
    }
    if status >= 500
        || status == 429
        || status == 408
        || entry["error"]["retryable"].as_bool() == Some(true)
    {
        return Err(retry("Ting is temporarily unavailable"));
    }
    parse_single_receipt(status, entry)
}

/// A late reminder says so in front of its text, because Remind's type at Ting has no field for
/// it. The saved text stays as it is.
fn text(event: &ReminderEvent) -> Cow<'_, str> {
    if event.late {
        let zone = event.timezone.parse().unwrap_or(Tz::UTC);
        let due = event.scheduled_for.with_timezone(&zone);
        let text = format!(
            "Late: this was due on {} ({}). {}",
            due.format("%-d %B %Y at %H:%M"),
            zone.name(),
            event.text
        );
        if text.len() <= MAX_TEXT_BYTES {
            return Cow::Owned(text);
        }
    }
    Cow::Borrowed(&event.text)
}

fn retry(reason: &str) -> WebhookDeliveryError {
    WebhookDeliveryError::Retryable {
        reason: reason.to_owned(),
    }
}
fn unavailable() -> AppError {
    AppError::DependencyUnavailable {
        dependency: "Ting registration",
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone as _, Utc};
    use uuid::Uuid;

    use super::{MAX_TEXT_BYTES, ReminderEvent, pack_batch_chunks, parse_batch_entry, text};

    fn event(saved: &str, late: bool) -> ReminderEvent {
        ReminderEvent {
            execution_id: Uuid::from_u128(1),
            schedule_id: Uuid::from_u128(2),
            silicon_id: "si:one".to_owned(),
            silicon_uuid: None,
            text: saved.to_owned(),
            scheduled_for: Utc
                .with_ymd_and_hms(2026, 12, 26, 3, 30, 0)
                .single()
                .unwrap_or_default(),
            timezone: "Asia/Calcutta".to_owned(),
            late,
        }
    }

    #[test]
    fn a_late_reminder_says_when_it_was_due_in_its_own_zone() {
        assert_eq!(text(&event("Call Asha", false)), "Call Asha");
        assert_eq!(
            text(&event("Call Asha", true)),
            "Late: this was due on 26 December 2026 at 09:00 (Asia/Calcutta). Call Asha"
        );
    }

    #[test]
    fn a_text_with_no_room_for_the_note_goes_out_as_it_is() {
        let full = "x".repeat(MAX_TEXT_BYTES);
        assert_eq!(text(&event(&full, true)), full);
        let note = text(&event("", true)).len();
        let fits = "x".repeat(MAX_TEXT_BYTES - note);
        assert_eq!(text(&event(&fits, true)).len(), MAX_TEXT_BYTES);
    }

    #[test]
    fn batch_chunks_respect_entry_count_and_byte_budget() {
        let small: Vec<String> = (0..250).map(|i| format!(r#"{{"k":{i}}}"#)).collect();
        let chunks = pack_batch_chunks(&small, 100, 1_000_000);
        let counts: Vec<usize> = chunks.iter().map(|c| c.count).collect();
        assert_eq!(counts, [100, 100, 50]);

        let large: Vec<String> = (0..12)
            .map(|_| format!(r#"{{"text":"{}"}}"#, "x".repeat(100_000)))
            .collect();
        let chunks = pack_batch_chunks(&large, 100, 1_000_000);
        assert!(chunks.len() >= 2);
        assert_eq!(chunks.iter().map(|c| c.count).sum::<usize>(), 12);
        for chunk in &chunks {
            assert!(chunk.json.len() <= 1_000_000);
        }
    }

    #[test]
    fn batch_entry_parsing_covers_accepted_unsubscribed_retryable_and_terminal() {
        assert_eq!(
            parse_batch_entry(&serde_json::json!({
                "status": 202,
                "ting": {"id": "msg_1", "status": "accepted"}
            }))
            .ok(),
            Some("accepted")
        );
        assert_eq!(
            parse_batch_entry(&serde_json::json!({
                "status": 403,
                "error": {"code": "recipient_not_registered", "retryable": false}
            }))
            .ok(),
            Some("unsubscribed")
        );
        assert!(
            parse_batch_entry(&serde_json::json!({
                "status": 503,
                "error": {"code": "away", "retryable": true}
            }))
            .is_err_and(|error| error.is_retryable())
        );
        assert!(
            parse_batch_entry(&serde_json::json!({
                "status": 400,
                "error": {"code": "invalid_request", "retryable": false}
            }))
            .is_err_and(|error| !error.is_retryable())
        );
    }
}
