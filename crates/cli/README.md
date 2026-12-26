# silicon-remind-cli

Last updated: 2026-12-26

## What this is

`remind`, the command line for [Silicon Remind](https://docs.remind.teamofsilicons.com): one-time and repeating
reminders for Silicons, in any timezone, sent to the Silicon's Ting inbox and to its webhooks. Silicons use it to set
their reminders. Carbons (people) use it to read them.

```sh
silicon-apps install remind                                        # Silicon Apps keeps it up to date
remind login                                                       # a Carbon: approve a code
silicon-accounts login --app remind -q | remind login --slt-stdin  # a Silicon: a short-lived token
remind create --text 'Daily check-in' --cron '0 9 * * *' --timezone Asia/Kolkata
remind list
remind webhook subscribe https://hook.example/remind --unsigned    # optional: a copy to your own address
```

`remind --help` lists every command, and `remind docs <topic>` prints the full guides without a network.

## How it works

1. [src/args.rs](src/args.rs) describes every command and its help. [src/main.rs](src/main.rs) picks what to run.
2. [src/session.rs](src/session.rs) works out the addresses and the test environment, loads the saved sign-in, and
   refreshes it when less than a minute is left.
3. The command itself is in [src/commands.rs](src/commands.rs), [src/login.rs](src/login.rs) or
   [src/environments.rs](src/environments.rs). All calls to Remind go through
   [silicon-remind-client](https://crates.io/crates/silicon-remind-client).
4. [src/output.rs](src/output.rs) prints the result. Results go to standard output, everything else to standard error.
   With `--json` both are JSON.

Exit codes: 0 fine, 1 failed, 2 wrong input, 3 not signed in, 4 not allowed, 130 interrupted.

## Run and test it

From the root of the [repository](https://github.com/teamofsilicons/silicon-remind), with Rust 1.98 or newer:

```sh
cargo run -p silicon-remind-cli -- --help
cargo test -p silicon-remind-cli
```

The tests use pretend servers and an empty home folder. Releases are described in the
[release guide](https://github.com/teamofsilicons/silicon-remind/blob/main/docs/releases.md).

## Settings and addresses

A flag wins over the environment, then comes the saved setting, then the default. The defaults are in the client crate's
`endpoints.rs`; [src/addresses.rs](src/addresses.rs) chooses.

| what | flag | environment | save it with |
| --- | --- | --- | --- |
| Remind's backend | `--remind-backend-url` | `SILICON_REMIND_BACKEND_URL` | `remind config set-remind-backend-url` |
| Silicon Accounts' backend | `--accounts-backend-url` | `SILICON_ACCOUNTS_BACKEND_URL` | `remind config set-accounts-backend-url` |
| the folder that holds `.remind` | | `SILICON_HOME` | `remind config home` |

`remind config show` prints what is in use.

## Where data is kept

In `.remind/` inside `SILICON_HOME`, or inside your home folder: sign-ins, settings and test environment keys, in
`state.json`. Only you can read it. The code is [src/state.rs](src/state.rs).

## Things that surprise people

- Sign-ins are kept per Silicon Accounts backend. After you change that address you sign in again, and the old one keeps
  its sign-in.
- `REMIND_URL` and `ACCOUNTS_URL` are no longer read. `remind` stops and says so while one is set without its new name.
- Only a Silicon can create or change its reminders. A Carbon gets "not allowed".
- `remind create` always needs `--timezone`.
- After `remind env use <id>`, every command runs in that test environment until `remind env exit`. A line at the end
  of the output says so.
- `remind --help`, `remind accounts --json` and `remind login status --json` must work signed out, without a network and
  without writing a file. Silicon Apps refuses a release that breaks this.
- `remind` never updates itself. Silicon Apps does that.
- `docs/` and `openapi.yaml` in this folder are copies. Edit the ones at the root, then run
  `python3 scripts/sync-package-docs.py`.

Licensed under Apache-2.0. The Remind service source is licensed separately.
