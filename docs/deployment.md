# Production deployment and releases

Remind's backend, the API and the worker, runs in the Team of Silicons cluster on AWS. Its pages, the web and the
documentation site, run on Vercel. Public names:

- `https://backend.remind.teamofsilicons.com` (AWS): the API (`/v1/*`, `/api/v2/*`,
  `/api/versions`, `/healthz`, `/health`, `/readyz`) and the Silicon Accounts app webhook
  (`/webhook/`).
- `https://remind.teamofsilicons.com` (Vercel): the web, which signs Carbons in on the Silicon Accounts pages and calls
  the API from its own server code.
- `https://docs.remind.teamofsilicons.com` (Vercel): these docs.

## Silicon Accounts and Silicon Apps

Remind is the app `remind` at both. At Silicon Accounts its sign-in setup must have:

- `timezone` among the details it asks for (reminders run on the account's clock);
- the redirect URI `https://remind.teamofsilicons.com/auth/callback` and the origin `https://remind.teamofsilicons.com`
  (the web);
- `device_flow: true` (Carbons' `remind login`) and `public_client: true` (the CLI exchanges Silicons' short-lived
  tokens and refreshes with `client_id=remind` alone; it never holds the secret).

The worker opens Silicon Accounts' event stream for live account changes and sign-outs.
Its app webhook `https://backend.remind.teamofsilicons.com/webhook/` stays active during rollout,
with `custodian_change` picked besides the default events. The app secret and the webhook secret
go into the runtime secret (`REMIND_APP_SECRET`, `REMIND_ACCOUNTS_WEBHOOK_SECRET`); the web has
the app secret in its Vercel settings. `REMIND_PROOF_ISSUERS` is `remind.schedules.read=interface`,
so the Silicon Interface can read reminders for an account with a User verification proof. The
[service-only routes](internal-api.md) describe the event stream and webhook.

The Remind listing publishes the [standalone interface guide](api/interfaces.md).
Interfaces request the app ID `remind` and send its access token to the Accounts API origin listed above.

## Runtime and data

The API and the worker are two programs in one ARM64 image. They run as pods, one copy or more of each, and
check the database's certificate. They use a database user that cannot change tables; the migrator owns them.
Back up the database and the webhook encryption keyring together.

Production test environments were retired in October 2026.
The public `GET /api/versions` reports which features the deployment supports.

The production worker registers its notification type in Ting with
`remind-worker --register-ting`. The worker delivers each occurrence to the owning
Silicon and records a separate outcome for any configured webhook copies.

## Release procedure

1. **CLI.** Tag `v<version>` (equal to `crates/cli/Cargo.toml`). The release workflow builds and checks the six
   targets and keeps one Silicon Apps archive per target as the artifact `remind-silicon-apps-release`. Upload the
   Linux archives to Silicon Apps, make a development release, check it, then promote it
   ([release guide](releases.md)). The macOS and Windows archives wait for their Silicon Apps validation workers.
2. **Crates.** Run `python3 scripts/sync-package-docs.py --check`, inspect both package file lists for credentials and
   server code, publish `silicon-remind-client`, wait for crates.io to index it, then publish `silicon-remind-cli`
   (it depends on that version). Use the stored registry credential without putting it in shell arguments or logs.
   Versions cannot be overwritten: record them before publishing.
3. **Backend and web.** Merge into `staging`: everything is tested and the image is stored. Then merge `staging` into
   `main`: the tested image goes live, after `migrate`, and the web follows when the new copies are ready. Both are
   watched for 15 minutes and go back together when the server fails ([deploy/README.md](../deploy/README.md)).
4. **Docs.** Vercel builds `docs-site/` ([vercel.json](../docs-site/vercel.json)) after the merge into `main`.

Migrations are forward-only: rolling back an image does not undo them. Check public `/readyz`
(plain `ok`), `GET /api/versions`, a Silicon signing in with `remind login` and creating a
reminder, and its custodian seeing it on the web.

The [parallel deployment record](migration/parallel-production.md) describes the introduction of the Accounts API.

Earlier deployments, with their digests and evidence, are recorded in [docs/history/deploy/](history/deploy/).
