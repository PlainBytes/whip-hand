//! Release lookups and self-update (#183): the CLI's only outgoing network
//! calls.

use std::path::Path;

use semver::Version;

use crate::io::{err_line, out_line};

use self::http::{Profile, agent};
use self::install_kind::{DPKG_INFO_DIR, InstallKind, classify};
use self::release::{current_asset, latest_version, releases_base};
use self::replace::install;

pub(crate) mod check;
pub(crate) mod http;
pub(crate) mod install_kind;
pub(crate) mod release;
pub(crate) mod replace;
#[cfg(test)]
pub(crate) mod test_server;

/// This build's version, as `--version` prints it, which a release must
/// beat to be installed.
const CURRENT: &str = whiphand_core::engine::runner::CORE_VERSION;

/// `whiphand update [--check]`; returns the exit code.
///
/// A copy that is not [`InstallKind::Standalone`] gets its kind's hint and
/// no network call: `update` exits 1, `update --check` exits 0. A standalone
/// copy looks up the latest release; `--check` only reports it, `update`
/// installs it when it is newer than this build. Any failure is one line on
/// stderr and exit 1.
pub(crate) fn command(check: bool) -> i32 {
    match update(check) {
        Ok(code) => code,
        Err(message) => {
            err_line(&format!("Error: {message}"));
            1
        }
    }
}

fn update(check: bool) -> Result<i32, String> {
    let exe =
        std::env::current_exe().map_err(|e| format!("could not find this whiphand binary: {e}"))?;
    let kind = classify(
        &exe,
        &|name| std::env::var(name).ok(),
        Path::new(DPKG_INFO_DIR),
        &|path| path.is_file(),
    );
    if kind != InstallKind::Standalone {
        let line = format!(
            "{} was not installed by the Whiphand install scripts, so `whiphand update` \
             leaves it alone.\n{}",
            exe.display(),
            kind.hint()
        );
        if check {
            out_line(&line);
            return Ok(0);
        }
        err_line(&line);
        return Ok(1);
    }

    let current = Version::parse(CURRENT).expect("the crate version is semver");
    let base = releases_base();
    let latest = latest_version(&agent(Profile::Check, &base), &base)?;
    if latest <= current {
        out_line(&format!(
            "whiphand {current} is up to date (latest release: {latest})"
        ));
        return Ok(0);
    }
    if check {
        let next = if current_asset().is_some() {
            "run `whiphand update`"
        } else {
            "no release build exists for this platform, so build it from source"
        };
        out_line(&format!(
            "a newer release {latest} is available (this is {current}); {next}"
        ));
        return Ok(0);
    }

    let outcome = install(&agent(Profile::Download, &base), &base, &latest, &exe)?;
    let via = outcome
        .via_link
        .map(|link| format!(" (through the link {})", link.display()))
        .unwrap_or_default();
    out_line(&format!(
        "updated whiphand {current} -> {}: replaced {}{via}",
        outcome.version,
        outcome.replaced.display(),
    ));
    Ok(0)
}
