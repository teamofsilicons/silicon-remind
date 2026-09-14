# Test a complete reminder workflow

Create or import the `tos>remind` application in an [IAM test environment](https://docs.iam.teamofsilicons.com/api/testing-environments/), then use that application's `app_secret`. Remind discovers the sandbox and starts with empty data. You do not enter an IAM root key or manually pair environments.

## CLI

## Imported IAM application discovery

For an IAM-managed test world, import `tos>remind` and send its returned
`ask_…` application secret (47 characters) in `X-Remind-Test-Key` to
`GET /api/v1/testing-environment`. Remind discovers and validates the world
through IAM, creates its isolated reminder schema and returns metadata whose
`id` and `iam_environment_id` match the IAM world UUID. The imported credential
selects the world; ordinary reminder operations still require a test actor's
Remind access token and the intended `X-Org-ID`.

Every IAM request in this context uses the imported credential for both HTTP
application authentication and the `X-Testing-Application` selector. The
production application credential is not reused. Requests and worker admission
recheck IAM discovery; revoked imports, unavailable IAM or stale lifecycle
revisions block access. An IAM cleaning clears the isolated reminder data before
new requests proceed. Imported-secret selection grants no local root cleaning,
rotation or reconfiguration rights: manage these worlds through IAM. Legacy
local inactivity and purge deadlines do not apply to IAM-owned replicas; admission
follows current IAM authority. Local replica records remain until cleanup
reconciliation or operator removal. IAM controls imported-world names, so a
deleted world does not reserve that name in Remind.

The Rust client's `with_test_environment` accepts either an imported application
secret or a legacy Remind root, and clears any previously attached actor session.
This backend integration requires IAM client 1.8.0. The discovery response's
`creator_id` is an IAM public identifier; legacy UUID creators remain strings.

## Legacy pairing: two roots and two identities

There are two independent services and root keys:

| Value | Role |
| --- | --- |
| IAM test-environment key | Selects the IAM sandbox on every request Remind makes to IAM |
| Remind test-environment key | Selects and administers the Remind sandbox |
| IAM test Application secret | Authenticates `tos>remind` inside that IAM sandbox |
| Test IAM SLT/access token | Authenticates the Carbon or Silicon performing an ordinary reminder action |
| Remind environment UUID | Public selector for saved local context; it is not a credential |

A production IAM Application secret cannot be substituted for a test-only
Application secret. The backend verifies the supplied IAM root key through the
official client's `environments().current()`, obtains its authoritative ID, then
verifies a supplied test Application credential. Every sandbox login, refresh,
introspection and revocation uses that environment key. Production fallback is
never attempted.

The Remind key is 32 random alphanumeric characters and grants sandbox access
and root-only cleaning. An ordinary reminder operation still runs as its signed-in
IAM test actor: a test Carbon remains read-only, a test Silicon can mutate only
its own reminders, and org boundaries still apply. This is necessary for the
sandbox to prove production permission behavior.

## Prepare IAM

Follow the official [IAM testing-environment guide](https://github.com/teamofsilicons/silicon-iam/blob/main/docs/client/testing-environments.html).
Create an IAM sandbox, bootstrap the test identities, and create or import
`tos>remind` into it. Import preserves the canonical Application ID and normally
inherits the production webhook signing secret, while returning a fresh test-only
Application secret. Keep that returned secret; it is separate from the root key.

For a test-only application with a different webhook signing secret, the Remind
receiver's retained signing-key configuration must match the secret/version IAM
will use. The current receiver uses its configured shared IAM keyring; importing
the production Remind app with the inherited signing key is the supported setup.
Never point a test Silicon at another party's production delivery endpoint.

## Create a legacy Remind environment

Any production Carbon or Silicon member can create an environment for their
current organization. That org owns it, and the principal is recorded as creator.
Creation requires a name and IAM test root key, with optional description and
test Application secret. If the app secret is omitted, the empty environment
is created immediately; ordinary authenticated actions wait for root configuration. No reminder, endpoint, session or audit data is copied
from production.

API:

```http
POST /api/v1/test-environments
Authorization: Bearer <production-Remind-application-access-token>
X-Org-ID: tos
Content-Type: application/json

{
  "name": "release-qa",
  "description": "Manual integration checks",
  "iam_test_key": "<32-character IAM root key>",
  "iam_app_secret": "<test-only tos>remind Application secret>"
}
```

The `201` response contains `environment` metadata and `key`. It uses
`Cache-Control: no-store`. Active names are unique within an org. A failed IAM
binding or schema initialization does not publish a usable partial environment.

CLI:

```sh
remind env use --secret-stdin < /private/remind-app-secret
remind login '<existing-test-public-id-or-test-SLT>'
remind login status --json
remind create --text 'Sandbox check' --cron '*/5 * * * *'
remind list --json
remind env exit
```

The secret is prompted securely when `--secret-stdin` is omitted. `env use` persists the selected environment per server. Its name and ID appear on stderr at the end of every command, including failures, without contaminating JSON stdout. `--test <id>` overrides the selection for one invocation; `--production` runs one command with the separately saved production session. `env exit` restores production selection. Invalid secrets return an error and never cause production fallback.

## Website

Choose **Use a test environment** on the sign-in screen or in settings. Enter the application's `app_secret`. The banner shows the environment name, signed-in identity, and **Exit testing mode**. Sign in with an IAM test SLT or an existing active test Carbon/Silicon public ID. Exiting restores the production session, or asks you to sign in if it expired. Sessions and secrets are encrypted on the gateway and never returned to browser JavaScript.

## HTTP API

Send `X-Remind-Test-Key: <app_secret>` on every sandbox API request, including login and refresh. The header name is retained for backward compatibility; the new value is an IAM `ask_...` application secret. Keep the secret out of URLs and command history. This example reads it from a protected curl configuration file:

```sh
curl --config /private/remind-test.curl \
  https://backend.remind.teamofsilicons.com/api/v1/testing-environment
```

The configuration file contains `header = "X-Remind-Test-Key: ask_..."` and has mode 0600. Ordinary endpoints additionally require the sandbox user's bearer token and `X-Org-ID`. Login accepts `{"slt":"<test-SLT-or-public-ID>"}` at `/api/v1/auth/login`. Production login accepts only IAM SLTs; unknown/inactive test identities are rejected by IAM.

## Rust client

```rust,no_run
use silicon_remind_client::{Client, Mutation, Secret};
# async fn example() -> Result<(), Box<dyn std::error::Error>> {
let app_secret = Secret::new(std::env::var("REMIND_TEST_APP_SECRET")?);
let sandbox = Client::new("https://backend.remind.teamofsilicons.com")?
    .auto_update(false).with_test_environment(app_secret)?;
let environment = sandbox.current_environment().await?;
let session = sandbox.login(&Secret::new("existing-test-user"), &Mutation::new()).await?;
let signed_in = sandbox.with_session(session.access_token, "test-org")?;
let identity = signed_in.me().await?;
# Ok(()) }
```

Selecting an environment clears any bearer on the cloned client. Preserve separate session stores per origin/environment; never attach a production session to a sandbox client.

## Legacy permissions and lifecycle

The application secret selects a world, not a god identity. Carbons can read organization reminders. Silicons can change only their own reminders. Every request revalidates the sandbox application with IAM and ordinary operations use live user authorization. Tokens from another sandbox or production fail the environment check.

IAM owns creation, cleanup, key rotation, retirement, and recovery of discovered worlds. Remind compares IAM's monotonic control revision and cleanup time under a database lifecycle lock, atomically clears old data after an IAM cleanup, and rejects stale state. Background workers revalidate IAM before admission; revoked secrets and unavailable worlds stop work. There is no 100-reminder quota for IAM-discovered worlds.

All reminders, subscriptions, execution history, deleted-reminder records, permissions, idempotency records, webhook receipts, contract usage and audit records use a separate schema in a dedicated testing database. Pool caches hold connections only, not authorization. Cleaning resets environment data; production data is untouched.

## Webhooks and effects

IAM webhook signatures are verified over the complete raw envelope before reading its routing hint. The test root key carried by IAM is never persisted or logged. Routing compares its digest against live IAM metadata, then applies the normalized event only in that sandbox. Event receipts and aggregate revisions make duplicates and stale events safe.

Outbound reminder deliveries are **simulated by default in testing**: the execution completes without contacting the configured URL. To exercise a real test receiver, operators set `REMIND_TEST_WEBHOOK_URLS` to a comma-separated list of exact, canonical receiver URLs. Only those URLs receive sandbox requests. Use receivers dedicated to testing, never production email, SMS, payment, or notification endpoints. Production delivery is unchanged. Inspect execution history to verify processing; receipt semantics are explained in the [webhook guide](webhook-delivery.md).

## Legacy manually paired sandboxes

Existing 32-character Remind keys remain accepted. Legacy environments retain their old 100-reminder quota, 15-day inactivity retirement, and 30-day recovery window. `env create/import/key/rotate/restore`, `configure-iam`, and `clean` are legacy administrative commands. They are not needed for `app_secret` selection and cannot administer IAM-discovered worlds. Prefer IAM lifecycle administration for new sandboxes.

## IAM webhook routing

IAM test webhooks contain `test.testing_key`, `test.metadata`, and `test.data`.
The receiver verifies the signature over the exact raw outer body through the
official SDK before reading the routing key. It finds active Remind replicas
bound to that IAM root key. Legacy replicas verify the expected key through the
SDK; imported replicas compare its digest against fresh IAM discovery metadata
using a constant-time comparison. The receiver normalizes the event and writes
it only inside the admitted replica. Root keys are excluded from
stored event payloads and logs. Production events use production storage.
Receipt IDs deduplicate retries, and lifecycle revocations share a transaction
with their receipt. Multiple replicas bound to the same IAM sandbox each receive
the projection independently.

## Deployment storage

Configure a dedicated PostgreSQL database through `REMIND_TEST_DATABASE_URL` and
its migration credential through `REMIND_TEST_MIGRATOR_DATABASE_URL`. Database
names must differ from production. The shared database has one control table and
one generated schema per environment, containing the same data migrations as
production. The runtime never accepts a caller-supplied schema name.

Run `remind-migrate` before starting the new version. It applies production and
test control migrations and brings existing sandbox schemas up to the same data
migration version. New environment DDL and metadata publish atomically. The test
database runtime role needs schema creation/removal privileges for disposable
environments; isolate that authority from production's database role. Credential
bundles are encrypted using Remind's versioned data-encryption keyring.

## Manual acceptance expectations

The acceptance run must use real API calls and CLI/client operations through
these sandboxes. Cover at least: empty startup; both actor types; another org;
wrong/no/rotated keys; login/refresh/logout; all reminder CRUD and batch commands;
cron/timezones including DST boundaries; one-time and recurring delivery; endpoint
failures/retries; immutable occurrence text; pagination; 100th/101st creation;
archive/retention; cleaning; delete/restore; inactivity expiry; duplicate/tampered
IAM events; API/worker restart with pending work. Record observed results and
fixes, not just planned cases, in [the manual run log](MANUAL_ACCEPTANCE.md).
