# Changelog

Changes to the Remind service, the `remind` CLI and the `silicon-remind-client` crate, which share one version.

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
