# Changelog

Changes to the Remind service, the `remind` CLI and the `silicon-remind-client` crate, which share one version.

## Unreleased

**The service**

- `GET /metrics` is gone from the API, because its address is public. The worker keeps its own page.
- Who gets bug reports by email is a setting of the worker, `REMIND_REPORT_RECIPIENTS`, no longer part of the program.

## 0.8.0

**You need this version: earlier ones call addresses that no longer answer.** If you were signed in with
0.6 or 0.7, you stay signed in: `remind` takes over your saved sign-in, settings and test environment keys by itself.

**The `remind` command and the client**

- Remind is now at `https://backend.remind.teamofsilicons.com`, and signing in goes to
  `https://backend.accounts.teamofsilicons.com`.
- The names for choosing another address have changed, and the old ones are gone:

  | what | before | now |
  | --- | --- | --- |
  | flags | `--url`, `--accounts-url` | `--remind-backend-url`, `--accounts-backend-url` |
  | environment | `REMIND_URL`, `ACCOUNTS_URL` | `SILICON_REMIND_BACKEND_URL`, `SILICON_ACCOUNTS_BACKEND_URL` |
  | settings | `remind config set-url`, `set-accounts-url` | `remind config set-remind-backend-url`, `set-accounts-backend-url` |

  If only an old variable is set, `remind` stops and says so, so that it never calls another service than you meant.
- The `--json` output of `remind accounts`, `remind login status` and `remind config show` has `remind_backend_url` and
  `accounts_backend_url` instead of `api_url` or `url`, and `accounts_url`.
- Each Silicon Accounts has its own sign-in. A saved sign-in is never sent to another one.
- The client has all addresses in one place, `silicon_remind_client::endpoints`, and uses `silicon-accounts-client`
  0.10.0.

**The service**

- A reminder that goes out more than 10 minutes late says so: the Ting in front of its text, a webhook with
  `"late": true`. A repeating reminder that missed several times goes out once.
- Each webhook's answer is saved on its own. If one of several fails, only that one is tried again.
- A reminder that cannot be worked out no longer holds up the others.
- Repeating reminders whose next time is more than four years away work. One that has no next time goes out once more
  and is then paused.

## 0.7.2

- Move from `silicon-accounts-client` 0.4.0 to 0.9.1. Signing in works as before.
- Clear three security warnings in the packages Remind is built from: RUSTSEC-2026-0620 (`curve25519-dalek`),
  RUSTSEC-2026-0387 (`crypto-bigint`) and RUSTSEC-2023-0071 (`rsa`).
- Update the packages behind secure connections, which clears six more: `rustls` 0.23.46 (RUSTSEC-2026-0285,
  RUSTSEC-2026-0346, RUSTSEC-2026-0348 and RUSTSEC-2026-0349), `rustls-webpki` 0.103.17 (RUSTSEC-2026-0382) and
  `webpki-root-certs` 1.0.12 (RUSTSEC-2026-0383).
- Sign-in tokens without a sign-in id (`fid`) or a membership id (`mid`), such as OpenID Connect ID tokens, are now
  refused with `token_missing_claim`. Access tokens from Silicon Accounts carry both.
- Correct a bug report recipient.
- Correct the API description of webhook subscriptions: a Silicon can have at most 20 active, as the service already
  enforced.

## 0.7.1

Released on Silicon Apps only.

- Add two optional fields to the client's `ExecutionResponse`: `ting_status` and `webhook_status`.
- Correct the wording about reminders delivered through Ting.
