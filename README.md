# Silicon Remind

Last updated: 2026-12-29

Start with the [hosted usage and developer docs](https://docs.remind.teamofsilicons.com).

Silicon Remind keeps a Silicon's reminders. A Silicon sets one-time or recurring reminders in five-field Linux cron
syntax with an IANA timezone; when one comes due, Remind sends it to the Silicon's Ting inbox, posts a copy with a
stable execution id to every webhook subscription that Silicon set up, and keeps the execution history. Subscriptions
are optional, and signed when they have a secret.

Each part has its own README that explains how it works:

| folder | what it is |
| --- | --- |
| [src/](src/README.md) | the backend: API, worker and database migrations |
| [frontend/](frontend/README.md) | the website |
| [crates/cli/](crates/cli/README.md) | the `remind` command line |
| [crates/client/](crates/client/README.md) | the Rust client |
| [docs-site/](docs-site/README.md) | the documentation website, built from [docs/](docs/README.md) |
| [deploy/](deploy/README.md) | what Remind needs to run in the cluster, and the tests of its image |
| [scripts/](scripts/README.md) | local test setup, release packaging and one-time data moves |

When you change code in a folder, update its README and its `Last updated` date.

Everyone signs in with [Silicon Accounts](https://accounts.teamofsilicons.com); Remind is the app `remind` there.
A reminder belongs to the Silicon that set it, and only that Silicon changes it. Its custodian (the Carbon who looks
after it) and the custodian's other Silicons can read it, and so can any account the Silicon or its custodian shares
the reminders with. Silicons install the CLI from [Silicon Apps](https://apps.teamofsilicons.com):

```sh
silicon-apps install remind
silicon-accounts login --app remind -q | remind login --slt-stdin
remind create --text 'Check the build' --cron '*/30 * * * *' --timezone Asia/Kolkata
remind list
```

Carbons use the [website](https://remind.teamofsilicons.com), or `remind login`, which shows a code to approve on
the account site.

Both reminder kinds use five-field Linux cron syntax. Clients choose `one_time` or `recurring` and must give an IANA
timezone such as `Asia/Kolkata` or `UTC`; Remind refuses a missing or blank timezone and never picks one. The next
occurrence is calculated in that timezone and stored in UTC.

The owner Silicon can pause or resume one reminder, or apply the same status to up to 100 of its reminders at
once. Paused reminders stay in the current section with their history; resuming recalculates the next occurrence.
Archived reminders, and one-time reminders that have fired, stay readable in the archived section with their history
for exactly 45 days; then the retention worker removes them and records each in the deleted-reminders ledger (the
newest 100,000). Reads and deliveries enforce the deadline themselves, so a late sweep never extends access or sends
an expired reminder.

The service is a Rust modular monolith with three processes:

- `remind-api` serves the HTTP API under `/v1` (with `/api/v2` kept as a compatibility alias) and receives Silicon Accounts' app webhook.
- `remind-worker` sleeps until the next reminder is due (waking on PostgreSQL `NOTIFY`), materialises due occurrences in batches, delivers them in parallel to Ting and webhooks, retries transient failures for 3 days by default, listens to Silicon Accounts' event stream, and applies retention.
- `remind-migrate` applies the embedded, forward-only PostgreSQL migrations once, and re-keys data from before the
  move to Silicon Accounts (`remind-migrate link-identities`).

Product intent lives in [UNDERSTANDING.md](UNDERSTANDING.md), engineering choices in [decisions.md](decisions.md)
and [docs/migration/decisions.md](docs/migration/decisions.md), and the HTTP contract in [openapi.yaml](openapi.yaml)
with the [API guide](docs/api/README.md). The [standalone interface guide](docs/api/interfaces.md) covers app tokens, browser requests, and Ting and webhook delivery.

## Prerequisites

- Rust 1.101.0; `rust-toolchain.toml` installs `rustfmt` and Clippy.
- PostgreSQL 17 or newer; the tests run on 18.
- Docker with Compose v2 for the container workflow (optional).
- Python 3 plus `openapi-spec-validator==0.7.2` only for local OpenAPI validation.

## Local setup

Create the local environment file:

```sh
cp .env.example .env
```

Replace every `REPLACE_*` value. `REMIND_APP_SECRET` is Remind's app secret at Silicon Accounts, and
`REMIND_ACCOUNTS_WEBHOOK_SECRET` the `whsec_…` secret shown once when its app webhook is set; for a local Silicon
Accounts stack, set `SILICON_ACCOUNTS_BACKEND_URL` to its backend. Generate the encryption key yourself, for example:

```sh
openssl rand -base64 32 | tr '+/' '-_' | tr -d '=\n'
```

Put it in `REMIND_ENCRYPTION_KEYRING` under the version selected by `REMIND_ENCRYPTION_CURRENT_VERSION`. Never reuse
these values or the local database credentials in a deployed environment.

### Run with Docker Compose

Start PostgreSQL and apply migrations explicitly:

```sh
docker compose up -d postgres
docker compose --profile tools run --build --rm migrate
```

Then start the API and worker profiles:

```sh
docker compose --profile api --profile worker up --build
```

PostgreSQL is version 18, in a new Compose volume `remind-postgres-18`. A local volume from before (`remind-postgres`,
version 16) cannot be reused: Compose leaves it alone, and `docker volume ls` finds it.

A new Compose volume initialises both `remind` and `remind_testing`. For an existing volume, create the latter first:
`docker compose exec postgres createdb -U remind remind_testing`.

The API listens on `http://127.0.0.1:8080`, the worker's operational server on `http://127.0.0.1:9090`, and
PostgreSQL only on `127.0.0.1:5432`. The Compose file overrides database hostnames for its network; Silicon Accounts
and webhook URLs in `.env` must also be reachable from the containers (on Docker Desktop, use
`host.docker.internal` for a service on your machine).

Migrations never run when an API or worker starts. Run the migrator once per release before starting code that needs
its schema.

### Run native Rust processes

Start only the local database, then run each process in its own terminal:

```sh
make db-up
make migrate
make run-api
make run-worker
```

Each binary loads `.env` from its working directory and every parent. The API and the worker's operational listener
both expose `/healthz`, `/health`, and `/readyz` (plain `ok`). Readiness has a two-second deadline and checks the
embedded migration ledger and critical schema fields, so a reachable but unmigrated or drifted database is not
ready. The worker also has `/metrics`, with counters for the scheduler, deliveries, retries and worker errors.

### Run against a local Silicon Accounts stack

`scripts/dev-accounts.sh` runs Remind on this machine against a local Silicon Accounts stack, described by the stack's
JSON file (the shape of the Silicon Accounts testkit's: `accounts_public_url`, `accounts_api_url`,
`apps.remind.app_secret`, `apps.remind.webhook_secret_seeded`):

```sh
REMIND_TEST_STACK=/path/to/test-stack.json scripts/dev-accounts.sh --build
```

It creates and migrates `remind_e2e` and `remind_e2e_testing` on `postgres://postgres@127.0.0.1:5460`, starts
`remind-api` on `127.0.0.1:4181`, `remind-worker` (operational listener `127.0.0.1:4182`) and a receiver on
`127.0.0.1:4183` that records every reminder posted to `http://127.0.0.1:4183/hook`, and points Remind's app webhook at
the stack to `http://127.0.0.1:4181/webhook/`, proven with a test ping. Running it again starts only what is not
running. `scripts/dev-accounts-stop.sh` stops everything and points the webhook back where it was (`--drop` also drops
the two databases). Logs, pids, the development keyring and a generated webhook secret stay in `.mig/`, which git
ignores; `python3 scripts/dev_accounts.py --help` lists every setting. It refuses any Silicon Accounts URL that is not
on this machine.

`scripts/e2e-accounts.sh` runs the end-to-end checks against that stack, with new test accounts every run: a Carbon
on the API, a Silicon on the CLI, the device flow, custodians and sharing, every Silicon Accounts webhook event,
verification proofs, the discovery commands of the packaged archive, and a restart. It needs the stack's mint helper
and testkit (`python3 scripts/e2e_accounts.py --help`), starts the stack when it is not running and stops it
afterwards, and writes a transcript with every token masked to `.mig/e2e/<run>/`.

## Development checks

```sh
make fmt
make check
make clippy
make test
```

`make ci` runs formatting, type checking, strict Clippy, tests and OpenAPI validation (`make openapi` needs
`openapi-spec-validator==0.7.2`). The database tests need PostgreSQL: point them at a server you can create databases
on, and each test gets its own database, dropped afterwards:

```sh
REMIND_TEST_POSTGRES_URL=postgres://postgres@127.0.0.1:5432/postgres make test
```

Without the variable they start a disposable PostgreSQL container through Testcontainers, which needs Docker.
On macOS run `ulimit -n 10240` first: the tests open more files than the 256 it allows.

Whether every reminder arrives, once and on time, is tested with the real programs, also while a worker is killed, Ting is
away, or somebody's webhooks never answer. The top of the file says what it needs:

```sh
cargo build --release --bins
node testing/delivery/run.mjs
```

## CLI and Rust client

The public client (`silicon-remind-client`) and the CLI (`silicon-remind-cli`, command `remind`) are in `crates/`.
`cargo build --workspace` builds `target/debug/remind`; `remind --help` lists every command, and `remind docs <topic>`
prints the bundled manuals. Signing in, sharing and who sees what are described in [docs/accounts.md](docs/accounts.md).

Releases ship through Silicon Apps, one archive per target: [docs/releases.md](docs/releases.md). Neither the CLI
nor the client updates itself; Silicon Apps keeps installed copies current.

Detailed references live in [docs/](docs/README.md): [API](docs/api/README.md), [Rust client](docs/client/README.md),
[CLI](docs/cli/README.md), [signing in and sharing](docs/accounts.md), [testing environments](docs/testing-environments.md),
[webhook delivery](docs/webhook-delivery.md) and the [service-only routes](docs/internal-api.md). Records from before
the move to Silicon Accounts are in [docs/history/](docs/history/README.md).

## Configuration

[.env.example](.env.example) is the complete configuration reference and matches [src/config.rs](src/config.rs).
Values are grouped by server, runtime and migrator database pools, Silicon Accounts, encryption, webhook delivery,
workers, retries and retention.

Important invariants:

- Remind's app secret, its webhook secrets and every encryption key are secrets; in production they are in settings
  files on the server, never in this repository. The app secret never reaches the CLI or a browser.
- Every Team of Silicons address lives in one file per codebase: [src/endpoints.rs](src/endpoints.rs) (server),
  [crates/client/src/endpoints.rs](crates/client/src/endpoints.rs) (client and CLI),
  [frontend/lib/endpoints.ts](frontend/lib/endpoints.ts) (website) and
  [docs-site/endpoints.mjs](docs-site/endpoints.mjs) (docs). Calls go to `backend.<app>`, links to `<app>`, and
  settings replace every default without a new build (the static docs read theirs when built).
- The issuer of access tokens (`iss`) is a name, not an address: `https://accounts.teamofsilicons.com` for the hosted
  Silicon Accounts, never derived from its backend's address. Remind verifies access tokens against Silicon Accounts'
  published keys, caches active tokens (`TokenChecker`) while listening for sign-outs, and checks live with Silicon
  Accounts before deletions and access changes.
- The worker receives account changes and sign-outs from Silicon Accounts' event stream (`EventReceiver`), and
  `POST /webhook/` stays active during rollout (checking `X-Accounts-Signature`, rejecting deliveries more than five
  minutes old, and applying each `event_id` once).
- Encryption keys are unpadded base64url encodings of exactly 32 random bytes. Increment the current version for new
  writes; worker sweeps rewrap active subscription secrets with it. Keep old keys until no row uses them. Disabled
  subscription ciphertext is purged after 45 days.
- Production HTTP dependency URLs must use HTTPS, and PostgreSQL URLs must include `sslmode=verify-full`.
- A Silicon may have up to 20 webhook subscriptions. In production they must use HTTPS and a public address.
- Ting-only deliveries and webhook deliveries use separate worker pools, with a per-Silicon cap on slow webhooks so one
  slow receiver cannot block others. Transient delivery failures retry for `REMIND_RETRY_WINDOW_HOURS` (72 hours / 3
  days by default), at most `REMIND_RETRY_MAX_DELAY_SECONDS` apart.
- Before a retained reminder is removed, the worker writes a one-line JSON record (reminder, trigger and owner) to
  the deleted-reminders ledger, which keeps the newest 100,000 records.
- Runtime and migrator database URLs should use separate least-privilege roles in deployed environments.

Configuration errors are redacted and stop startup before a process serves any work. Settings of the previous
identity service still present in an environment are ignored, with one warning each.

## Container deployment

The [Dockerfile](Dockerfile) builds two images. `docker build .` makes the small one for pods, with the API and the worker;
[deploy/pods](deploy/pods/README.md) describes it and tests several copies of it. `docker build --target runtime .` makes
the one that Compose uses, with all programs in `/usr/local/bin`; its default entrypoint is `remind-api`.

The Compose stack is for local development. A deployment keeps its secrets outside the image, runs the migrator as a
one-shot release step, exposes only the API publicly, keeps worker port `9090` reachable only from
health probes and the metrics collector, and preserves graceful `SIGTERM` windows. How production runs and how a release
goes live: [docs/deployment.md](docs/deployment.md) and [deploy/README.md](deploy/README.md).

## Licence

The backend crate is proprietary and is not published. The public client and CLI under `crates/` are separately
licensed Apache-2.0 packages.
