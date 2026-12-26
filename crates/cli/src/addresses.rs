//! Which backends this command calls. For each one the order is: the flag, the environment,
//! the saved setting, the default in `silicon_remind_client::endpoints`.
use crate::output::CliError;
use silicon_remind_client::endpoints::{ACCOUNTS_BACKEND, REMIND_BACKEND};

const REMIND_VARIABLE: &str = "SILICON_REMIND_BACKEND_URL";
const ACCOUNTS_VARIABLE: &str = "SILICON_ACCOUNTS_BACKEND_URL";
/// Where Remind's address can be set, for error messages.
pub const REMIND_SOURCE: &str = "--remind-backend-url / SILICON_REMIND_BACKEND_URL";
/// Where the address of Silicon Accounts can be set, for error messages.
pub const ACCOUNTS_SOURCE: &str = "--accounts-backend-url / SILICON_ACCOUNTS_BACKEND_URL";

/// The Remind backend for this command, without a trailing slash.
pub fn remind(flag: Option<&str>, saved: Option<&str>) -> String {
    resolve(flag, variable(REMIND_VARIABLE), saved, REMIND_BACKEND)
}

/// The Silicon Accounts backend for this command, without a trailing slash.
pub fn accounts(flag: Option<&str>, saved: Option<&str>) -> String {
    resolve(flag, variable(ACCOUNTS_VARIABLE), saved, ACCOUNTS_BACKEND)
}

/// Stops when an address is set only under the name `remind` 0.7 read. Ignoring it would send
/// this command, and its sign-in, to another service than the person chose.
pub fn refuse_former_variables(remind: Option<&str>, accounts: Option<&str>) -> anyhow::Result<()> {
    for (flag, former, name) in [
        (remind, "REMIND_URL", REMIND_VARIABLE),
        (accounts, "ACCOUNTS_URL", ACCOUNTS_VARIABLE),
    ] {
        if flag.is_none() && variable(former).is_some() && variable(name).is_none() {
            return Err(CliError::usage(
                format!("remind no longer reads {former}."),
                format!("Set {name} to the backend's address instead, or unset {former}."),
            )
            .into());
        }
    }
    Ok(())
}

fn variable(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
}

fn resolve(
    flag: Option<&str>,
    environment: Option<String>,
    saved: Option<&str>,
    default: &str,
) -> String {
    let address = flag
        .map(str::to_owned)
        .or(environment)
        .or_else(|| saved.map(str::to_owned))
        .unwrap_or_else(|| default.to_owned());
    address.trim().trim_end_matches('/').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flag_beats_the_environment_which_beats_a_saved_setting() {
        let environment = || Some(" https://environment.example/ ".to_owned());
        let saved = Some("https://saved.example");
        assert_eq!(
            resolve(
                Some("https://flag.example/"),
                environment(),
                saved,
                REMIND_BACKEND
            ),
            "https://flag.example"
        );
        assert_eq!(
            resolve(None, environment(), saved, REMIND_BACKEND),
            "https://environment.example"
        );
        assert_eq!(
            resolve(None, None, saved, REMIND_BACKEND),
            "https://saved.example"
        );
        assert_eq!(resolve(None, None, None, REMIND_BACKEND), REMIND_BACKEND);
    }
}
