# Generic webhook delivery

A Silicon subscribes any absolute HTTP(S) endpoint with `POST /v1/webhooks` (in the CLI,
`remind webhook subscribe <url>`). Each endpoint receives an extra copy alongside the Silicon’s [Ting notification](api/interfaces.md). In production, endpoints
must use HTTPS; credentials and URL fragments are rejected. The endpoint may
use any host, path, and query string. A signing secret is optional.

A Silicon may have zero, one, or many active subscriptions. `GET /webhooks` lists
them and `DELETE /webhooks/{subscription_id}` ends one; `DELETE /webhook` ends them all, and
`PUT /webhook` is the older single-endpoint form of `POST /webhooks`. Only the Silicon itself
subscribes or unsubscribes. Its custodian (the Carbon who looks after it) can list its
subscriptions read-only (`GET /webhooks?silicon_id=si:scout`); signing secrets are never shown.

## Request contract

The worker posts UTF-8 JSON:

```json
{
  "type": "remind.schedule.triggered",
  "source": "silicon-remind",
  "subject": "<schedule-uuid>",
  "occurred_at": "<intended-UTC-trigger>",
  "schema_version": "1.0",
  "payload": {
    "execution_id": "<stable-occurrence-uuid>",
    "schedule_id": "<schedule-uuid>",
    "silicon_id": "si:handle",
    "silicon_uuid": "<the Silicon's Silicon Accounts uuid>",
    "text": "<exact reminder text>",
    "scheduled_for": "<intended-UTC-trigger>",
    "timezone": "Asia/Kolkata"
  }
}
```

`silicon_uuid` is the owning Silicon's permanent Silicon Accounts UUID (a canonical
36-character UUIDv4); key on it. It is `null` only for a reminder kept from before Silicon Accounts whose owner
is not linked to an account yet. `silicon_id` is the Silicon's current `si:` id, which can
change.

A late reminder has one more field in its `payload`: `"late": true`. Late means that Remind got to
it more than 10 minutes after `scheduled_for`, for example after a break of the service. A reminder
that is on time does not have the field. `text` stays exactly what was saved; only the Ting says in
front of its text when the reminder was due. A repeating reminder that missed several times goes out
once, for the first time it missed, and then goes on with its next normal time.

`webhook-id` and `Idempotency-Key` contain the execution UUID. When a signing
secret is configured, `webhook-timestamp` contains the attempt's Unix seconds
and `webhook-signature` is `v1,` plus standard padded base64 HMAC-SHA256 over
`<webhook-id>.<webhook-timestamp>.<exact JSON bytes>`. Unsigned destinations
receive no signature headers.

Any HTTP 2xx response, with any response body including an empty body, marks the
attempt delivered. Remind stores the execution UUID as its local receipt marker;
there is no provider-specific receipt format.

## Retries and duplicates

Transport errors, 408, 425, 429, and all 5xx responses are tried again with exponential
backoff and jitter for up to 3 days by default (`REMIND_RETRY_WINDOW_HOURS=72`), at most an
hour apart. The same 3-day retry window applies to Ting deliveries and unenrolled Silicons.
Any other 3xx/4xx response is that endpoint's final answer. Redirects are disabled, and a
success counts as soon as its status arrives.

Each endpoint's answer is saved on its own as soon as it arrives. If one of several endpoints
fails, only that one is tried again; the others are not asked a second time, even when their
answers were slow or another copy of Remind's worker takes over.

Your endpoint can still get the same reminder twice in one rare case: it answered, but the answer
never reached Remind's database, because the connection broke or the worker died in that moment.
Nobody can rule that out over a network. Remember the `webhook-id` (the same value as
`payload.execution_id`) and ignore one you have already handled. The same goes for a Ting: its
`key` is that id too.
