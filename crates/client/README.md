# silicon-remind-client

Last updated: 2026-12-26

## What this is

The Rust client for [Silicon Remind](https://docs.remind.teamofsilicons.com), which keeps reminders for Silicons. The
`remind` command line is built on it, and so can any other Rust program be. It needs Rust 1.98 or newer.

```toml
[dependencies]
silicon-remind-client = "0.7"
```

## How it works

It has two parts, and neither remembers anything between calls:

- `accounts::SignIn` ([src/accounts.rs](src/accounts.rs)) signs in to Remind with Silicon Accounts, without a secret. A
  Carbon (a person) approves a code; a Silicon hands over a short-lived token from
  `silicon-accounts login --app remind -q`. It also refreshes a sign-in and signs out. You get the tokens back and decide
  where to keep them.
- `Client` ([src/client.rs](src/client.rs)) sends one HTTPS request per call to Remind's API, version 2. The calls are in
  [src/api.rs](src/api.rs): reminders, delivery history, sharing, webhooks and bug reports. Test environments are in
  [src/environments.rs](src/environments.rs). It uses the access token, or a verification proof when another app reads for
  an account.

What is sent and received is in [src/models.rs](src/models.rs). Every failure is typed ([src/error.rs](src/error.rs)): it
says what went wrong and usually what to do, and `Refusal` names the exact reason a sign-in was refused.

[src/lib.rs](src/lib.rs) has a complete example. The guides are bundled in `docs/`, and the API is described in
`openapi.yaml`.

## Test it

From the root of the [repository](https://github.com/teamofsilicons/silicon-remind):

```sh
cargo test -p silicon-remind-client
```

The tests run against a pretend server on your own computer. They need no network, database or account.

## Settings and addresses

The client reads no environment variables and no files. You pass it the addresses. The defaults are `DEFAULT_URL` in
[src/client.rs](src/client.rs) (Remind's API) and `DEFAULT_ACCOUNTS_URL` in [src/accounts.rs](src/accounts.rs) (Silicon
Accounts). Only `https` is accepted, except for your own computer.

## Where data is kept

Nowhere. Tokens print as redacted in debug output, but serializing a `Secret` writes the real value.

## Things that surprise people

- **It never refreshes a sign-in by itself.** A refresh token works once: save the new pair before you use it, and never
  refresh from two places at the same time. Using an old one ends the whole sign-in.
- To retry a create or an edit safely, pass the same `Mutation` again. A new one may do the work twice.
- Creating a reminder needs a timezone such as `Asia/Kolkata`. There is no default.
- Store an account by its `uuid`. Its `c:` or `si:` id can change.
- `docs/` and `openapi.yaml` in this folder are copies. Edit the ones at the root, then run
  `python3 scripts/sync-package-docs.py`.

Licensed under Apache-2.0. The Remind service source is licensed separately.
