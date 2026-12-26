# Production deployment and releases

Remind's backend, the API and the worker, runs behind Caddy on one ARM64 EC2 host, which it shares with other apps. Its
pages, the web and the documentation site, run on Vercel, and AWS serves no pages. The
[move to these addresses](migration/backend-address.md) lists what has to happen before that is live.

The [live server record](../deploy/aws/live/README.md) lists the services, ports and files of the host. The
[standalone guide](../deploy/aws/README-standalone.md) describes the host used until 2026-12-25; do not release with its
commands. The AWS profile is `silicon-deployment`, region `us-east-1`. Public names:

- `https://backend.remind.teamofsilicons.com` (AWS): the API (`/api/*`, `/health/*`) and the Silicon Accounts app
  webhook (`/webhook/`).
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

Its app webhook is `https://backend.remind.teamofsilicons.com/webhook/`, with `custodian_change` picked besides the
default events. The app secret and the webhook secret go into the runtime secret (`REMIND_APP_SECRET`,
`REMIND_ACCOUNTS_WEBHOOK_SECRET`); the web has the app secret in its Vercel settings. `REMIND_PROOF_ISSUERS` is
`remind.schedules.read=interface`, so the Silicon Interface can read reminders for an account with a User
verification proof. The [service-only routes](internal-api.md) describe the webhook.

The Remind listing publishes the [standalone interface guide](api/interfaces.md).
Interfaces request the app ID `remind` and send its access token to the Accounts API origin listed above.

## Runtime and data

The API and worker binaries come from the same ARM64 build and use the AWS RDS CA bundle. They run as systemd
services on the host, not in containers.
The Accounts runtime role `remind_accounts_runtime` reads and writes reminders in
`silicon_remind_accounts`. Schema changes use the migration owner. Back up the
database and the webhook encryption keyring together.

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
3. **Backend.** Build the ARM64 image from reviewed source with `.github/workflows/deployment-builds.yml`; the host runs
   the `remind-api` and `remind-worker` binaries from that image. Stop writers if the migration needs it, take database
   backups, run `remind-migrate` with the migration owner's credentials, and re-apply
   [runtime-grants.sql](../deploy/runtime-grants.sql) before replacing the binaries.
4. **Web.** Vercel builds `frontend/` ([vercel.json](../frontend/vercel.json)). To host it yourself, build the
   standalone server with the [Dockerfile](../frontend/Dockerfile).
5. **Docs.** Vercel builds `docs-site/` ([vercel.json](../docs-site/vercel.json)): `npm run build && npm run check`.

The commands that install step 3 on the current host are not in this repository yet. `deploy/aws/deploy-web.py` and
`deploy/aws/deploy-standalone.sh` were written for the previous host.

Migrations are forward-only: rolling back an image does not undo them. Check public `/health/ready`,
`GET /api/versions` (`"current": 2`), a Silicon signing in with `remind login` and creating a reminder, and its
custodian seeing it on the web.

The [parallel deployment record](migration/parallel-production.md) describes the introduction of the Accounts API.

## Alternative: Fargate

[`deploy/aws/production.yaml`](../deploy/aws/production.yaml) is an alternative, not live, deployment: private ARM64
Fargate API and worker tasks behind a load balancer and a rate-limiting WAF, with separate encrypted RDS instances for
production and test data. The load balancer forwards only `/api/*`, `/webhook`, `/webhook/` and `/health/*`; metrics
stay private. Its one-off bootstrap task (`deploy/aws/bootstrap-task.py`) creates the restricted roles, runs the
migrations and publishes the runtime secret from the app secret (`REMIND_APP_SECRET`,
`REMIND_ACCOUNTS_WEBHOOK_SECRET`, `REMIND_ENCRYPTION_KEYRING` and two database passwords); it refuses to change
database URLs or the keyring on a rerun. Start with `RuntimeDesiredCount=0`, run the bootstrap task once, then set it
to 1. For updates, keep every existing stack parameter unless you mean to change it and inspect proposed replacements.

## DNS

Namecheap manages `teamofsilicons.com`. `backend.remind` is an A record to the host's public IP.
`remind` and `docs.remind` point to Vercel. Until the move they are CNAMEs of `backend.remind`, so keep that record.
Change only these records; never replace unrelated records from a stale zone snapshot.

Earlier deployments, with their digests and evidence, are recorded in [docs/history/deploy/](history/deploy/).
