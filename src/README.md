# Remind backend

Last updated: 2026-12-29

## What this is

The server behind Silicon Remind, in Rust. It keeps the reminders of Silicons, decides when each one is due, and sends
it. It is called by the [website](../frontend/README.md)'s server, the [`remind` CLI](../crates/cli/README.md),
interfaces and other apps, and by Silicon Accounts, which reports account changes. The HTTP API is described in
[openapi.yaml](../openapi.yaml).

One crate, four programs ([bin/](bin)):

| program | what it does |
| --- | --- |
| `remind-server` | for pods: `serve` is the API and `migrate` updates the database. [deploy/pods](../deploy/pods/README.md) has the image |
| `remind-worker` | finds due reminders, delivers them, retries, cleans up old ones and mails bug reports |
| `remind-api` | the same API, as today's server starts it: under `/v1` (with `/api/v2` alias), `/healthz`, `/health`, `/readyz`, and Silicon Accounts' webhook on `/webhook/` |
| `remind-migrate` | updates the database schema, then stops. The API and the worker never do this themselves |

Any number of copies of the API and the worker can run side by side. What they share is in the database.

## How it works

**A request** goes through these steps, set up in [api/mod.rs](api/mod.rs):

1. A test key, if sent, must belong to a test environment. Once the caller is signed in too, the request uses that
   environment's own data ([api/handlers/testing.rs](api/handlers/testing.rs)).
2. Requests go to `/v1`; an outer router rewrites `/api/v2` to `/v1` for 0.8.0 clients, and `/api/v1` answers 410
   ([api/mod.rs](api/mod.rs), [api/middleware.rs](api/middleware.rs)).
3. `TokenChecker` verifies the access token's signature against Silicon Accounts' keys and caches active tokens while
   listening for sign-outs; deletions and access changes check live with Accounts, and unreachable Accounts answers 503
   ([api/middleware.rs](api/middleware.rs), [infrastructure/accounts.rs](infrastructure/accounts.rs)). Some apps may read
   for an account with a proof instead of a token.
4. A handler in [api/handlers/](api/handlers) calls the rules in [application/](application) and [domain/](domain): who
   may read or change what, and when a reminder is next due.
5. [infrastructure/postgres/](infrastructure/postgres) reads or writes the database.

**A reminder** comes due in the worker ([worker/mod.rs](worker/mod.rs)), which sleeps until the earliest due time,
wakes on PostgreSQL `NOTIFY` (`remind_due`), and checks once a minute for safety:

1. [worker/scheduler.rs](worker/scheduler.rs) materialises due occurrences in batches and sets each next time together.
2. [worker/delivery.rs](worker/delivery.rs) claims Ting-only deliveries and webhook deliveries in separate pools (capped
   per Silicon so slow webhooks never block other Silicons), sends up to 100 Ting notifications in one batch
   ([infrastructure/ting.rs](infrastructure/ting.rs)), and fans out each reminder's webhooks in parallel
   ([infrastructure/webhook.rs](infrastructure/webhook.rs)). Each answer is saved at once, so a retry goes only to who
   has not answered. Transient failures retry for 3 days by default (`REMIND_RETRY_WINDOW_HOURS=72`), at most an hour
   apart.
3. [worker/mod.rs](worker/mod.rs) also listens to Silicon Accounts' event stream (`EventReceiver`) so profile changes,
   custodian changes, sign-outs, access removal and deletions arrive live and catch up after a break.
4. [worker/retention.rs](worker/retention.rs) removes archived reminders after 45 days.

## Run and test

From the root of the repository; the [main README](../README.md#local-setup) explains the first setup.

```sh
make db-up && make migrate      # PostgreSQL in Docker, then the schema
make run-api                    # http://127.0.0.1:8080
make run-worker                 # health and metrics on http://127.0.0.1:9090
make fmt check clippy           # the checks GitHub runs
REMIND_TEST_POSTGRES_URL=postgres://postgres@127.0.0.1:5432/postgres make test
```

Each database test makes its own database and drops it. Without that variable the tests start PostgreSQL in Docker.

## Settings and addresses

Settings are environment variables. [.env.example](../.env.example) lists them all and [config.rs](config.rs) reads and
checks them; a wrong one stops the program before it does any work. The default addresses are in
[endpoints.rs](endpoints.rs), and nowhere else. The main settings:

| setting | what it does |
| --- | --- |
| `REMIND_DATABASE_URL`, `REMIND_MIGRATOR_DATABASE_URL` | the database, for the programs and for `remind-migrate` |
| `REMIND_TEST_DATABASE_URL` | a second database that turns test environments on |
| `SILICON_REMIND_BACKEND_URL` | this backend's own public address |
| `SILICON_ACCOUNTS_BACKEND_URL` | where to call Silicon Accounts. The name its tokens must carry is read from there |
| `REMIND_APP_SECRET`, `REMIND_ACCOUNTS_WEBHOOK_SECRET` | secrets: Remind's own sign-in at Accounts, and the check on its webhook |
| `REMIND_ENCRYPTION_KEYRING` | secret: the keys that encrypt webhook addresses and test environment keys |
| `SILICON_TING_BACKEND_URL` | where Ting is. In development, Ting is off without it |
| `REMIND_PROOF_ISSUERS` | which apps may read for an account with a proof |
| `REMIND_REPORT_RECIPIENTS` | private: who gets bug reports by email, separated by commas. Empty: they are saved and wait |

## Where data is kept

In PostgreSQL. The schema is in [migrations/](../migrations), and `remind-migrate` carries it inside. The main tables:
`schedules` (reminders), `executions` (each time one came due, and how delivery went), `hook_destinations` (webhooks),
`execution_webhook_deliveries` (what each webhook answered), `accounts` and `account_keys`, `reminder_viewers` and
`silicon_allowances` (sharing), `deleted_reminders`, `request_counts` (limits, for all copies together). Test
environments live in a separate database, one schema each; the tables that manage them are in
[testing/migrations/](../testing/migrations).

## Things that surprise people

- The programs do not start while an old setting name (`ACCOUNTS_URL`, `ACCOUNTS_API_URL`, `REMIND_PUBLIC_BASE_URL`,
  `REMIND_TING_URL`) is set. The message says which name replaces it.
- If the worker was down when a recurring reminder came due several times, it is sent once and not once per missed time.
- A receiver can get the same reminder twice when its answer got lost: on the way, or because the worker died before it
  could save it. It should ignore an execution id it has seen.
- Only Silicons create and change reminders. Carbons (people) read them, and manage sharing and test environments.
- If Silicon Accounts cannot be reached, unknown tokens and live-checked deletions or access changes answer `503`.
  Remind never guesses an identity.
- Limits per account: 1,000 kept reminders, archived ones included, 20 webhooks, and 300 requests a minute at all copies
  of the API together ([infrastructure/limits.rs](infrastructure/limits.rs)).
- Each program opens at most 5 connections to the main database (`REMIND_DATABASE_MAX_CONNECTIONS`) and at most 9 to the
  one with the test environments.
- When a program is told to stop, `/readyz` says no at once. The API finishes its requests; the worker finishes the sends
  that are running and gives the rest back, so that another worker goes on without waiting.
- An account can own rows under several storage keys, because data from before the move to Silicon Accounts kept its old
  key. Always go through `account_keys`; never compare an account's id with a row's owner.
- In production, webhooks must be `https` and may not point to private network addresses. Redirects are not followed.
- In a test environment nothing reaches Ting, and only webhooks listed in `REMIND_TEST_WEBHOOK_URLS` are really called.
