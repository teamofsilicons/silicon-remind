# Changelog

Changes to the Remind service, the `remind` CLI and the `silicon-remind-client` crate, which share one version.

## 0.7.1

- Move from `silicon-accounts-client` 0.4.0 to 0.9.1. Signing in works as before.
- Clear three security warnings in the packages Remind is built from: RUSTSEC-2026-0620 (`curve25519-dalek`),
  RUSTSEC-2026-0387 (`crypto-bigint`) and RUSTSEC-2023-0071 (`rsa`).
- Sign-in tokens without a sign-in id (`fid`) or a membership id (`mid`), such as OpenID Connect ID tokens, are now
  refused with `token_missing_claim`. Access tokens from Silicon Accounts carry both.
- Correct the wording about reminders delivered through Ting.
