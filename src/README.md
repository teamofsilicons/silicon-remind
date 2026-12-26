# Remind backend

Last updated: 2026-12-26

## What this is

The server behind Silicon Remind, in Rust. It keeps the reminders of Silicons, decides when each one is due, and sends
it. It is called by the [website](../frontend/README.md)'s server, the [`remind` CLI](../crates/cli/README.md),
interfaces and other apps, and by Silicon Accounts, which reports account changes. The HTTP API is described in
[openapi.yaml](../openapi.yaml).

One crate, three programs ([bin/](bin)):

| program | what it does |
| --- | --- |
| `remind-api` | answers the HTTP API under `/api/v2` and receives Silicon Accounts' webhook on `/webhook/` |
| `remind-worker` | finds due reminders, delivers them, retries, cleans up old ones and mails bug reports |
| `remind-migrate` | updates the database schema, then stops. The other two never do this themselves |

## How it works

**A request** goes through these steps, set up in [api/mod.rs](api/mod.rs):

1. A test key, if sent, selects that test environment's own data ([api/handlers/testing.rs](api/handlers/testing.rs)).
2. Only API version 2 is accepted; version 1 answers 410 ([api/contracts.rs](api/contracts.rs)).
3. The access token's signature is checked here, then Silicon Accounts is asked whether the token still counts
   ([api/middleware.rs](api/middleware.rs), [infrastructure/accounts.rs](infrastructure/accounts.rs)). Some apps may read
   for an account with a proof instead of a token.
4. A handler in [api/handlers/](api/handlers) calls the rules in [application/](application) and [domain/](domain): who
   may read or change what, and when a reminder is next due.
5. [infrastructure/postgres/](infrastructure/postgres) reads or writes the database.

**A reminder** comes due in the worker ([worker/mod.rs](worker/mod.rs)), which looks twice a second:

1. [worker/scheduler.rs](worker/scheduler.rs) writes one execution for the due time and sets the next time, together.
2. [worker/delivery.rs](worker/delivery.rs) claims the execution for a limited time and sends it to the Silicon's Ting
   inbox ([infrastructure/ting.rs](infrastructure/ting.rs)) and to its webhooks
   ([infrastructure/webhook.rs](infrastructure/webhook.rs)). A temporary failure is tried again, with longer and longer
   waits, up to 8 times.
3. [worker/retention.rs](worker/retention.rs) removes archived reminders after 45 days.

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
| `SILICON_ACCOUNTS_BACKEND_URL` | where to call Silicon Accounts. The only one to set for your own Accounts |
| `SILICON_ACCOUNTS_URL` | the name tokens must carry. Left out for your own Accounts: read from its backend |
| `REMIND_APP_SECRET`, `REMIND_ACCOUNTS_WEBHOOK_SECRET` | secrets: Remind's own sign-in at Accounts, and the check on its webhook |
| `REMIND_ENCRYPTION_KEYRING` | secret: the keys that encrypt webhook addresses and test environment keys |
| `SILICON_TING_BACKEND_URL` | where Ting is. In development, Ting is off without it |
| `REMIND_PROOF_ISSUERS` | which apps may read for an account with a proof |

## Where data is kept

In PostgreSQL. The schema is in [migrations/](../migrations), and `remind-migrate` carries it inside. The main tables:
`schedules` (reminders), `executions` (each time one came due, and how delivery went), `hook_destinations` (webhooks),
`accounts` and `account_keys`, `reminder_viewers` and `silicon_allowances` (sharing), `deleted_reminders`. Test
environments live in a separate database, one schema each; the tables that manage them are in
[testing/migrations/](../testing/migrations).

## Things that surprise people

- The programs do not start while an old setting name (`ACCOUNTS_URL`, `ACCOUNTS_API_URL`, `REMIND_PUBLIC_BASE_URL`,
  `REMIND_TING_URL`) is set. The message says which name replaces it.
- If the worker was down when a recurring reminder came due several times, it is sent once and not once per missed time.
- A receiver can get the same reminder twice, for example when its answer got lost. It should ignore an execution id it
  has seen. If one webhook of a Silicon fails, the retry goes to all of its webhooks.
- Only Silicons create and change reminders. Carbons (people) read them, and manage sharing and test environments.
- If Silicon Accounts cannot be reached, requests fail, because every one is checked there.
- Limits per account: 1,000 kept reminders, archived ones included, 20 webhooks, and 300 requests a minute for each
  running `remind-api`.
- An account can own rows under several storage keys, because data from before the move to Silicon Accounts kept its old
  key. Always go through `account_keys`; never compare an account's id with a row's owner.
- In production, webhooks must be `https` and may not point to private network addresses. Redirects are not followed.
- In a test environment nothing reaches Ting, and only webhooks listed in `REMIND_TEST_WEBHOOK_URLS` are really called.
