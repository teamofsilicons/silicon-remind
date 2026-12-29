# API compatibility and version policy

## Select a contract

Current request paths begin with `/v1` and need no version header. `/api/v2` stays active as a
compatibility alias for 0.8.0 clients (and accepts an optional `X-Remind-API-Version: 2` header;
an unsupported or contradictory header on `/api/v2` answers `406 unsupported_api_version` before
any handler runs). `GET /api/versions` lists the contracts and enabled features without touching
the database; the Rust client's `versions()` returns it.

The protocol is HTTPS with JSON. Use the published [OpenAPI document](../openapi.yaml) to generate consumers. Package
versions and wire versions are independent: the current CLI and client speak `/v1`, while 0.6
through 0.8 spoke `/api/v2`.

## Contract 1 is retired

Contract 1 (`/api/v1`) signed callers in with the previous identity service and tied every request to a shared
group of accounts. Both are gone, so it could not keep running beside contract 2: every `/api/v1` path answers
`410 api_version_retired` with a pointer here. What changed for a consumer:

- Authentication is a Silicon Accounts access token issued to Remind (`Authorization: Bearer`), or, for another app
  reading for an account, a User verification proof (`Authorization: Proof`). See
  [signing in and who sees what](accounts.md).
- The group header and the server-side sign-in routes under `/auth/` are gone (`/auth/me` stays): sign-in happens
  between the client and Silicon Accounts, and Remind never sees a refresh token.
- Reminders and subscriptions name their owner (`owner: {uuid, id, kind}`, `silicon_uuid`) instead of a group.
  Accounts are keyed by their permanent Silicon Accounts uuid and shown by their current id.
- Visibility follows custodians and explicit sharing (`/viewers`, `/allowed-accounts`), not groups.
- Test environments are created with a name and an optional description only.

## Compatibility matrix

| Consumer | HTTP path | Updates |
| --- | --- | --- |
| CLI and client 0.5 and earlier | `/api/v1` (retired: `410`) | update to the current release |
| CLI and client 0.6 to 0.8 | `/api/v2` (compatibility alias) | CLI: Silicon Apps keeps it current; client: a normal Cargo update |
| Current CLI and client | `/v1` | CLI: Silicon Apps keeps it current; client: a normal Cargo update |
| Website | `/api/v2` (compatibility alias) | deployed by the operator |

Within a contract, existing paths, status codes and reminder semantics stay supported, and consumers must ignore
response fields they do not know. Changing required inputs, removing fields or endpoints, or changing permission
semantics needs a new major contract and a documented migration path.

## Timezones are required

Since 0.3.0, creating a reminder requires an explicit IANA timezone in the API, the CLI, the Rust client and the
website. A missing, null, empty or whitespace-only timezone answers `422 timezone_required`; CLI callers pass
`--timezone UTC` or another IANA identifier. Existing reminders and text-only edits keep their saved timezone.

## Deprecation and sunset

`GET /api/versions` reports the server's supported contracts and enabled features directly,
without writing to the database. An unknown contract answers `406` and points to discovery; a
retired contract answers `410`.

Contract 1 (`/api/v1`) was retired at once when Remind moved to Silicon Accounts, because its
authentication stopped existing at that moment.

`/api/v2` remains routed beside `/v1` while published 0.8.0 clients are in use. Once upgraded
clients are out, `/api/v2` will retire with `410` and a hint telling callers to update.

Remind records no telemetry: 0.7.0 removed `POST /api/v2/telemetry/events`, which clients only
ever called best-effort without reading the answer.

When adding another contract, add its router and client compatibility tests, deploy every
supported handler, and ship a migration guide before retiring the superseded path.

## Consumer-driven checks

CI runs the public Rust client and the CLI against representative server responses and checks the committed OpenAPI
contract: an API test calls every operation it lists without a credential and checks it is routed and refused the way
its security says. Webhook consumer tests verify exact JSON envelopes, signatures, idempotency ids, retry
classifications and success responses. PostgreSQL tests cover archive retention, visibility through custodians and
sharing, mutation replay, test environments and contract lifecycle boundaries. The package-doc sync step ships the
same OpenAPI and guides inside both public packages.

When extending the API, add a test expressing what an existing consumer needs, then run
`cargo test --workspace --all-targets`, strict Clippy, OpenAPI validation and the documentation link checker.
Additive changes keep these tests passing; deliberate breaks belong to a new contract.
