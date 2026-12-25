
# This file is only meant to be changed by carbons (humans), if you are an agent DONT EDIT THIS FILE.  


# UNDERSTANDING.md - Remind

This is understanding.md for silicon remind. Silicon remind is our reminder system that manages all the cron's for a given silicon and notifies.

# Glossary

`Carbon` - The human in the system. Every human account is called a carbon.
`Silicon` - Our AI Agent (silicon) account is refered to as a Silicon.
`Org` - This is our organisation, this is where all the silicons and carbons would stay for a single organisation and defines the scope.



# How login works

Logging in and signing up are handled entirely by Silicon IAm (this is our access and authorization management layer). You would have an app_id and app_secret stored in your env that you can use to request the login and signup from Silicon IAm (read [(https://github.com/teamofsilicons/silicon-iam/tree/main/docs/client)]) you would realise how you would need to login and singup using silicon IAm. For both signing in and signing up into the system would need Silicon IAm authorization, once you have the access token from SIlicon IAm for the user logged in, render the application accordingly.

Use the oficial and latest silicon client for using IAm at all times and across everywhere. (https://crates.io/crates/silicon-iam-client/)

The webhook endpoint ([backend.remind.teamofsilicons.com/webhook/]) you have would give you information whenever someone logs out, kicked from org, anything changes you would know.


# How it works

For each silicon reminders can be set, it can be set for one time or recurring.

The systax for setting a reminder would be the same as how cron syntax is in linux.
`* * * * *` - `minute, hour, day of month, month, day of week`.

For each silicon that is registered into the system they need to have logged in via IAM. Webhook subscriptions are optional; a Silicon may configure zero, one, or multiple webhook URLs, and each subscribed URL receives reminder events.

Past creation it should be possible to turn off any single or a set of reminders at any time and still keep it active, and can turn it back on anytime needed.

For carbons that log in should see all the silicons they have access to and inside each silicon see all the reminders that silicon set, they wont be able to remove the reminder or perform any action just view.

Each reminder would have an ID attached to it. And each reminder would have a text assigned to it. This text must be sent at the time when reminder time is actually reached and the message should go to every configured webhook subscription.

If no webhook endpoint is configured, reminders can still be created and retained; they simply have no outbound webhook deliveries until subscriptions are added.

### Timezone

For each reminder it should also be possible to specify the timezone in the `tz identifier` format. This is the Timezone that can be used to send the remind at the correct time, this is optional and would by default use the UTC.

Everytime the trigger occurs recalculate the next trigger time in utc for the specific reminder based on the set timezone. And store the said trigger time so it's triggered when the time comes.

---

The request for setting a reminder would always come from a silicon, and any carbon in the organisation should be able to view reminders of any silicon in their organisation.

Any silicon should also be able to list their reminders and other silicons reminders in their org.

It should also be possible for a silicon to archive their reminder. These archived reminders would go in the archived section for 45 days before completely deleting them. Which should also be stored in a list of deleted_reminders log that stores every single reminder that has been deleted past the 45 days window in text format, keep it rolling past 100,000 lines - so store the latest 100,000 deleted reminders.

For each deleted reminder also store what the reminder was when the trigger was, and who set it.


For one time tasks, it should be possible to set the time using the same cron syntax but only one time. And this would automatically archite it after that.



# Backend Versioning

For versioning we have Contract Governance/API/service contract lifecycle management. We will have:

1) Contract versioning / API versioning
2) Protocol Negotiation
3) Backward compatibility
4) Consumer-driven contract testing
5) Deprecation and sunset management - if 0 requests for 7 days, sunset that version
6) Compatibility matrix
7) Version policy

# Email

We use postmark as our mail provider. You have an email at [remind@teamofsilicons.com] currently this email is only used for sending bug reports, nothing else. 


# Testing Environment

We will have a test environment for remind itself. This would work exactly like the main application, with the same functions, APIs, permission checks, and workflows, but with completely isolated data.

When a test environment is created, it would start empty.

Honeycomb manages environment creation and lifecycle. Remind prepares its own isolated data when instructed, while IAM still handles test identities, authentication and webhooks.

A test environment is basically the same remind where I can test creating reminders, connecting webhook, etc. It uses test IAM and test remind together, so the entire flow can be tested inside one sandbox.

### Environment Lifecycle

Remind would accept authenticated instructions from Honeycomb to prepare, update the key version, clean, disable, restore and permanently remove its test data. Use the shared environment_id, make operations safe to retry and report pending, completed or failed. These instructions must work even when test sessions are disabled.

Cleaning clears the environment's reminders, schedules, subscriptions, delivery attempts and history and other test records. Keep Remind linked to the environment so later deletion, restoration and permanent removal still reach it. Check the environment revision and cleaning generation so old scheduler runs or webhook retries cannot send reminders or recreate cleared records. Report completion only after Remind's cleanup finishes.

Only allow test access once shared readiness is confirmed, using IAM's current environment state where it enforces this. Disabling blocks access and deliveries immediately; restoring allows access again once ready and does not undo a clean. Report activity for retention decisions instead of independently retiring the environment.

### Using a Test Environment

In the client app, website, CLI, or API, passing the test environment’s `app_secret` would select that application’s test environment. No manual pairing or separately entering the environment root key should be needed. Remind should validate the secret with IAM and identify the correct environment automatically.

For logging in, it would ask for an SLT. In a test environment, this can either be an IAM-issued test SLT or the public ID of an existing Carbon/Silicon in the test sandbox. Entering the ID would sign me in as that test user. Unknown or inactive identities should be rejected. This shortcut must never work in production.

The environment root key gives administrative control over the test world. The application’s `app_secret` selects its sandbox. Once signed in as a particular user, actions must follow that user’s actual permissions. Possessing the secret must not make every signed-in user bypass permission checks.

If an administrative or god view is provided, it should be separate and clearly labelled so it cannot be confused with testing what a normal user is allowed to do.

### Website and CLI

On the website, I should be able to enter the `app_secret` from settings or the sign-in screen. Without a selected test environment, the application would use production.

When in a test environment, always show a banner at the top saying that I am currently in a test environment, along with its name, the signed-in test identity, and a button to exit testing mode.

Production and testing sessions should remain separate. Exiting testing mode should return me to the production session or ask me to sign in.

In the CLI, always display the selected test environment at the end, including when a command fails. This message should go to stderr so it does not interfere with JSON output, downloaded files, or commands used in scripts.

### Isolation

Everything belonging to a test environment must stay inside that environment, including files, permissions, versions, deleted items, search results, caches, notifications, background jobs, and audit logs.

Production credentials must not work in testing, and credentials from one test environment must not work in another.

If a supplied test secret is invalid, revoked, or belongs to an unavailable environment, return an error. Never silently continue in production.

Test reminder deliveries must use subscriptions belonging to that environment and test destinations. Check the current environment state and generation before dispatching, including retries.


### Webhooks and External Actions

Test webhooks should follow IAM’s documented format. Verify the signature over the complete raw body, identify the correct test environment, and apply the event only there. Duplicate or out-of-order events must not corrupt the current state.

Test actions should not send real emails, SMS messages, payments, or other production effects. These should use test destinations or simulated delivery.

Secrets must not appear in URLs, logs, audit records, or stored webhook payloads.


---
---
---
---
---
---
---
---
---
---
---
---
---

Only above this line is what the remind backend would hold, below this would be the users of the backend, the client, the frontend, the cli, etc.

# Rust Package & CLI

The Rust package & cli using that rust package are first hand client with an always running deamon if needed in the background. the UI will be a subset of the cli. make sure everything works via the CLI first, and then we'll make the UI. Everyone should be able to use the CLI/Rust Package (carbons, silicons, org, access keys, api keys, read, write, patch, delete, everything).

The rust package would be stateless whereas the cli would be statefull. CLI built on top of the rust package.

For how this CLI is built, rust as the programming language, but can use anything under the hood that is needed. Maybe rust, or node, or shell, as and when the work comes. That is decided by the implementor based on the work. If something requirs a UI (like graph, live, video, images etc). for that the UI has an endpoint that can be viewed/used/downloaded and the cli gives the link to that.

The primary Interface is the Rust Package. CLI is built using the Rust Package only and doesn't have any feature that the Rust package does not.

if you need a local store for auth or something else, use `{home_dir}/.{appname}/dir`.

The default home dir is `~`. If `SILICON_HOME` is present in the enviorment variables, use that as the home directory by default. 

For both package and the cli write detailed docs on how to use the package and how to use the cli, and also another doc on how to use the package.

Package and CLI must only expose the client side actions, and not the internal actions performed by the backend. For the CLI follow the standard command line grammar rules, and also include a -h command that shows all the possible commands.

Testing in the test enviorment should also be possible via both cli, and the package.

Testing enviorment in cli, for testing enviorment in cli i should just be able to `remind --test <test_id> <command>` infront of the same command and it should treat that as a test command. Same for test only commands even they would have the same style just without specifying --test for them would return this action is only possible for test enviorment.

--- logging in via cli ---

For logging in via the cli or the package for any carbon/silicon you don't ask for their credentials or redirect them anywhere, instead you just request for their short lived token. This short lived token would then be used for the same login logic, the short lived token would be compared and you will get the refresh and auth token.

For CLI login there should be this exact command: `remind login <slt>`.
And there should be an command to configure the home directory where the information is stored:  `{home_dir}/.{appname}/dir`. This can be confitgure via `remind config home {location}`. If it's not a directory give an error not a directory.

The Rust client package remains a normal project dependency and does not update itself at runtime. CLI releases and updates follow the Updates section below.

It should also expose these specific commands:
1) `--help` which would give all the help documentation on how to use waveform. So the user should be able to run `remind --help` and get the help docs.
2) `iam --json` the user should be able to run  `remind iam --json` which returns `app_id` alongside other information.
3) `login status --json` the user should be able to run `remind login status --json`, reports successful authentication reports `authenticated: true`, alongside which carbon or silicon is it authenticated as.



# Cli experience

CLI is the primary way to interact with IAM Apps. It should be built for both Carbons & Silicons. Any other interface (like website) will be a subset of the CLI.

The cli should never ask for credentials from either silicon or carbon. it should just ask for short lived tokens that the user can generate from the official iam cli, or from the web where the the user is sent to auth concent screen.

CLIs get SILICON_HOME env variable where it should store all the details. Its home, so you should use that as base, and make their own hidden folders to keep their information.

Specific apps that could benefit from using ISI env variable should do that. eg: dm.

ISI are internal silicons. If silicon is a brain, then isi are parts of the brain. store this inside metadata, or main data if its super useful. ISI may or may not be present. make sure to not rely on it in such a way that things break. consider ISI as useful additional information.

every app cli must support the following commands:

`app iam --json` gives {app_id: "...", ...}

`app login "..."` takes in a short lived auth token generated by silicon interpretter.

`app login status --json` tells if its {authenticated: true, ...}


App Internals:
All apps are suggested to make a rust library which is stateless. then 2 things that uses the rust library: always running daemon, and a cli interface that talks to the daemon.

On the docs page, show `honeycomb install 'tos>remind'` to install the CLI, followed by how to log in.

CLI design should be focused on giving details and helping finding the right command to use. CLI will often have lots of commands and it should be like a tree that can be traversed using --help.

CLI documentation should be bundled inside the cli itself. On each print of the cli documentation using --help or otherwise, it should show what this command is for, how its often used (perhaps in conjunction with other commands if applicable) and then a list of flags etc it takes in.

Follow the CLI grammar. These CLIs can be used by humans, but more often than not, it'll be used by an agent who prefers to know why something broke and so it can figure out ways to fix it. Don't just say something went wrong... tell it exactly what & why.

A good rule of thumb is: these CLIs are being made for someone who understands ins-and-outs of technology. Make like a programming language that gives very specific and helpful errors and outputs compared to a web interface where all errors are hidden until absolutely critical.

All CLIs must have a report bug feature that also optionally takes in a PR ref if the agent did not just find a bug but also patched it. 

remind report `<report-message>` --pr `<pr-link>` and if someone just reports the bug, without the pr, show them a message, you can also put a pr in the repo (`repo-link`). 

Everytime a bug is reported use postmark to mail [saketdev12@gmail.com, shubhastro2@gmails.com, bugs@teamofsilicons.com]

Since all TOS applications are open sourced, any bug can be discovered, replicated, patched and a pr can be raised. Allow all such edge cases be figured out by the agent instead of fixing it ourselves based on a bug report.

Only a bug report submitting is possible, but its encouraged to give a lot more details and also attach a PR if possible.

Give the information of the github repo, online docs, rust package, etc inside the cli itself.

The CLI as i told before is a tree of documentation. Show possible paths, and then let someone go deeper along with documentation.


# Docs

There are two kinds of documentations: informative & instructive.

Always keep instructive documentation up front, easy to use, direct with clear instructions & link to informative documents to know why its done this way. Instructive documents should be the landing point of the product for both carbons & silicons.

It can give carbon the instructions on how to install & use it, or how to ask their silicon to use it.

For silicons, it can be that, but also how to do a lot more with it. Esp. things like building on top of it. Make it very clear what is expected, what is mandatory and how does the system work.

Then the silicon can dig deeper into the informative documentation to know all the possible ways to do it, & why its done the way its done.

While both carbons and silicons can read the documentation, it'll likely be more silicon. So design it for silicons. The more reasons you give, the better a silicon would be at making a judgement call of how to do something.

Since all IAM apps can both be used as is, and also built on top of... its imp to write documentation for both. Usage docs & Development docs.

# Telemetry

All IAM apps use Space Station for telemetry [https://spacestation.teamofsilicons.com/docs]. Telemetry is opted-in by default but can be opted out from settings if the user wants.

Space Station is also a rust package which can be used from within the backend, or daemon, or cli to send telemetry.

Record as many things as you think might be useful to diagnose or follow traces later.

Since space station is just an event store, make sure to include all the source, step, progress, etc information inside each event. some of the system information is automatically added to the metadata so you need not add that.

push context-rich, self-contained events.

Space Station also support web, for web it has 2 possible pathways: analytics & events. Most of the Analytics is self captured and you can define a seperate event store from the web.


# Configurability

We ship highly configurable apps with sensible defaults. Very much like VS Code. flags to toggle / customize behaviors.


# Updates

For each Remind app release, provide one .tar.gz with honeycomb.yaml at the archive root and the prebuilt remind CLI for Linux, Windows and macOS on x86_64 and aarch64. The manifest maps the remind command to each target's executable and uses the app release version. Run `honeycomb validate` and then `honeycomb pack`. Refer to [Honeycomb docs](https://docs.honeycomb.teamofsilicons.com/) for the package format. Honeycomb handles installation and updates; Remind must not independently replace a Honeycomb-managed CLI.