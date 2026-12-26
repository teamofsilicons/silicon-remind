# Scripts

Last updated: 2026-12-26

## What this is

Tools for people who work on Remind, and for its GitHub workflows: a local test setup, release packaging, and one-time
data moves. None of them runs in production by itself. Every script explains itself at the top of its file, and most
answer `--help`.

## What is in it

**Run Remind on your own computer** against a local Silicon Accounts, never a hosted one:

| script | what it does |
| --- | --- |
| `dev-accounts.sh`, `dev-accounts-stop.sh` | start and stop the API, the worker, two databases and a test receiver (`dev_accounts.py`) |
| `e2e-accounts.sh` | runs eight real-life scenarios against that setup, with new test accounts each time (`e2e_accounts.py`) |

**Release:**

| script | what it does |
| --- | --- |
| `sync-package-docs.py` | copies `docs/` and `openapi.yaml` into both published crates. Run it after changing either; GitHub refuses stale copies |
| `package-apps.sh` | checks one built `remind` program and packs it for Silicon Apps (`package_apps.py`, with the template in [packaging/](../packaging)) |
| `build-release.py` | builds and packs all six systems on one Mac. The usual way is the workflow [release.yml](../.github/workflows/release.yml) |
| `verify_native_apps_release.py` | runs an existing archive on its own system and records the result |
| `package-public-source.py` | packs the source of the two public crates for the docs site. The docs build calls it |

**One-time data moves**, for the change to Silicon Accounts:

| script | what it does |
| --- | --- |
| `suggest-identity-links.py` | proposes which old account became which new one, for a person to check |
| `migrate_account_uuids.py`, `accounts_uuid128.py` | change account ids to their final form, with every program stopped. `test_accounts_uuid128.py` tests them |

## How to run them

From the root of the repository:

```sh
REMIND_TEST_STACK=/path/to/test-stack.json scripts/dev-accounts.sh --build
REMIND_TEST_STACK=/path/to/test-stack.json scripts/e2e-accounts.sh
python3 scripts/sync-package-docs.py --check
scripts/package-apps.sh 0.7.2 macos-aarch64 target/release/remind
```

They need Python 3.9 or newer. The id move also needs `accounts_uuid128.requirements.txt`, and packing needs
`silicon-apps`.

## Settings and data

`REMIND_TEST_STACK` names the file that describes the local Silicon Accounts. `python3 scripts/dev_accounts.py --help`
lists the rest. The local setup keeps its logs, process ids and made-up secrets in `.mig/`; archives go to `dist/apps/`.
Git ignores both.

## Things that surprise people

- Nothing here publishes or uploads. That is a separate step, done by hand.
- `dev-accounts.sh` points the local Accounts' webhook for Remind at your computer. `dev-accounts-stop.sh` puts it back.
- `migrate_account_uuids.py` only shows what it would do until you add `--apply`.
