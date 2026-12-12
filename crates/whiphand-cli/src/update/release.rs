//! Where releases are and what they hold: the latest version, read from the
//! `releases/latest` redirect (no API, no token, no rate limit), the asset
//! for this platform, and the release's `SHA256SUMS`.

use std::collections::BTreeMap;

use semver::Version;
use ureq::Agent;

/// Where releases live unless `WHIPHAND_RELEASES_URL` says otherwise.
pub(crate) const DEFAULT_RELEASES_URL: &str = "https://github.com/PlainBytes/whip-hand/releases";

/// The checksums asset every release carries (`.github/workflows/release.yml`).
pub(crate) const SUMS_ASSET: &str = "SHA256SUMS";

/// The release asset per Rust `(OS, ARCH)`, as `scripts/package/targets.mjs`
/// lists them (a test holds the two equal).
const ASSETS: &[(&str, &str, &str)] = &[
    ("linux", "x86_64", "whiphand-linux-x86_64"),
    ("linux", "aarch64", "whiphand-linux-aarch64"),
    ("macos", "aarch64", "whiphand-macos-aarch64"),
    ("windows", "x86_64", "whiphand-windows-x86_64.exe"),
];

/// The releases URL: `WHIPHAND_RELEASES_URL` when set and not blank (tests,
/// air-gapped mirrors), else GitHub's. No trailing slash.
pub(crate) fn releases_base() -> String {
    base_from(std::env::var("WHIPHAND_RELEASES_URL").ok())
}

fn base_from(env: Option<String>) -> String {
    let base = env.as_deref().map(str::trim).unwrap_or_default();
    let base = if base.is_empty() {
        DEFAULT_RELEASES_URL
    } else {
        base
    };
    base.trim_end_matches('/').to_owned()
}

/// The latest release's version: `<base>/latest` redirects to
/// `.../releases/tag/v<version>`, and the agent (the `Check` profile) does
/// not follow it, so the answer is the redirect's own `Location`.
pub(crate) fn latest_version(agent: &Agent, base: &str) -> Result<Version, String> {
    let url = format!("{}/latest", base.trim_end_matches('/'));
    let res = agent
        .get(&url)
        .call()
        .map_err(|e| format!("could not reach {url}: {e}"))?;
    match res.status().as_u16() {
        301 | 302 | 303 | 307 | 308 => {}
        200 => {
            return Err(format!(
                "{url} answered 200 instead of redirecting to the latest release's tag"
            ));
        }
        404 => {
            return Err(format!(
                "{url} was not found (HTTP 404); check WHIPHAND_RELEASES_URL"
            ));
        }
        status => {
            return Err(format!(
                "{url} answered HTTP {status} instead of redirecting to the latest release's tag"
            ));
        }
    }
    let location = res
        .headers()
        .get("location")
        .ok_or_else(|| format!("{url} redirected without a Location"))?
        .to_str()
        .map_err(|_| format!("{url} redirected to a Location that is not text"))?;
    version_from_location(location).map_err(|e| format!("{url} redirected to {location}: {e}"))
}

/// The version in a release tag URL, absolute or relative:
/// `.../releases/tag/v0.22.0` (or `.../tag/0.22.0`) gives 0.22.0.
fn version_from_location(location: &str) -> Result<Version, String> {
    let path = location.split(['?', '#']).next().unwrap_or_default();
    let tag = match path.trim_end_matches('/').rsplit_once('/') {
        Some((parent, tag)) if parent.ends_with("/tag") && !tag.is_empty() => tag,
        _ => return Err("not a release tag (no releases yet?)".to_owned()),
    };
    let bare = tag.strip_prefix('v').unwrap_or(tag);
    Version::parse(bare).map_err(|e| format!("tag {tag} is not a version: {e}"))
}

/// The release asset for Rust's `os` and `arch` (`std::env::consts`), or
/// `None` where no build is published.
pub(crate) fn asset_name(os: &str, arch: &str) -> Option<&'static str> {
    ASSETS
        .iter()
        .find(|(o, a, _)| *o == os && *a == arch)
        .map(|(_, _, asset)| *asset)
}

/// The release asset for the running binary's platform.
pub(crate) fn current_asset() -> Option<&'static str> {
    asset_name(std::env::consts::OS, std::env::consts::ARCH)
}

/// `<base>/download/v<version>/<asset>`.
pub(crate) fn asset_url(base: &str, version: &Version, asset: &str) -> String {
    format!("{}/download/v{version}/{asset}", base.trim_end_matches('/'))
}

/// `<base>/download/v<version>/SHA256SUMS`.
pub(crate) fn sums_url(base: &str, version: &Version) -> String {
    asset_url(base, version, SUMS_ASSET)
}

/// A `sha256sum` listing as asset name → lowercase hex digest. A line is a
/// 64-digit hex digest, a space, then a space (text) or `*` (binary), then
/// the name. Lines that are not (blank, a comment, an odd name) are skipped
/// rather than failing the file: a release that adds an asset this version
/// can't read must not break every update. A name listed twice keeps its
/// first digest; [`asset_digest`] is what refuses an ambiguous line for the
/// asset actually being installed.
pub(crate) fn parse_sums(text: &str) -> BTreeMap<String, String> {
    let mut sums = BTreeMap::new();
    for line in text.lines() {
        if let Some((digest, name)) = parse_sums_line(line) {
            sums.entry(name.to_owned())
                .or_insert_with(|| digest.to_ascii_lowercase());
        }
    }
    sums
}

/// The lowercase hex digest `SHA256SUMS` lists for `asset`. Other lines may
/// be anything; the asset's own line must be there, once, and well formed
/// (64 hex digits, then `  ` or ` *`, then the name), so a garbled or doubled
/// line for it is an error naming the line, not a silent miss.
pub(crate) fn asset_digest(text: &str, asset: &str) -> Result<String, String> {
    let mut found: Option<(usize, String)> = None;
    for (i, line) in text.lines().enumerate() {
        let n = i + 1;
        let digest = match parse_sums_line(line) {
            Some((digest, name)) if name == asset => digest.to_ascii_lowercase(),
            Some(_) => continue,
            // Not a sum line, but it names the asset where a name would
            // end one (as the install script's `grep " $ASSET$"` reads it).
            None if mentions(line, asset) => {
                let line = line.strip_suffix('\r').unwrap_or(line);
                return Err(format!(
                    "SHA256SUMS line {n} for {asset} is malformed: {line:?}"
                ));
            }
            None => continue,
        };
        if let Some((first, _)) = found {
            return Err(format!(
                "SHA256SUMS lists {asset} twice (lines {first} and {n})"
            ));
        }
        found = Some((n, digest));
    }
    found
        .map(|(_, digest)| digest)
        .ok_or_else(|| format!("SHA256SUMS lists no {asset}"))
}

/// One `sha256sum` line as (digest, name), or `None` if it is not one.
fn parse_sums_line(line: &str) -> Option<(&str, &str)> {
    let line = line.strip_suffix('\r').unwrap_or(line);
    let (digest, rest) = line.split_at_checked(64)?;
    if !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    rest.strip_prefix("  ")
        .or_else(|| rest.strip_prefix(" *"))
        .filter(|name| !name.is_empty())
        .map(|name| (digest, name))
}

/// Whether `line` ends with `asset` after whitespace or a `*`.
fn mentions(line: &str, asset: &str) -> bool {
    let line = line.strip_suffix('\r').unwrap_or(line).trim_end();
    line.strip_suffix(asset)
        .and_then(|head| head.chars().next_back())
        .is_some_and(|c| c.is_whitespace() || c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::http::{Profile, agent_with_proxy};
    use crate::update::test_server::{TestServer, response};

    fn latest(location: Option<&str>, status: u16) -> Result<Version, String> {
        let headers: Vec<(&str, &str)> = location.map(|l| ("Location", l)).into_iter().collect();
        let server = TestServer::start(vec![("/releases/latest", response(status, &headers, ""))]);
        let base = server.url("/releases");
        let result = latest_version(&agent_with_proxy(Profile::Check, &base, None), &base);
        assert_eq!(server.paths(), ["/releases/latest"]);
        result
    }

    #[test]
    fn reads_a_relative_location() {
        let v = latest(Some("/PlainBytes/whip-hand/releases/tag/v0.22.0"), 302).unwrap();
        assert_eq!(v, Version::new(0, 22, 0));
    }

    #[test]
    fn reads_an_absolute_location() {
        let v = latest(
            Some("https://github.com/PlainBytes/whip-hand/releases/tag/v1.2.3-rc.1"),
            302,
        )
        .unwrap();
        assert_eq!(v, Version::parse("1.2.3-rc.1").unwrap());
    }

    #[test]
    fn reads_a_tag_without_a_v() {
        let v = latest(Some("/x/releases/tag/0.22.0"), 302).unwrap();
        assert_eq!(v, Version::new(0, 22, 0));
    }

    #[test]
    fn a_200_is_an_error() {
        let err = latest(None, 200).unwrap_err();
        assert!(err.contains("answered 200"), "{err}");
    }

    #[test]
    fn a_404_is_an_error() {
        let err = latest(None, 404).unwrap_err();
        assert!(err.contains("HTTP 404"), "{err}");
    }

    #[test]
    fn a_redirect_without_a_location_is_an_error() {
        let err = latest(None, 302).unwrap_err();
        assert!(err.contains("without a Location"), "{err}");
    }

    #[test]
    fn a_location_without_a_tag_is_an_error() {
        let err = latest(Some("/PlainBytes/whip-hand/releases"), 302).unwrap_err();
        assert!(err.contains("not a release tag"), "{err}");
    }

    #[test]
    fn a_non_semver_tag_is_an_error() {
        let err = latest(Some("/x/releases/tag/nightly"), 302).unwrap_err();
        assert!(err.contains("tag nightly is not a version"), "{err}");
        let err = latest(Some("/x/releases/tag/v1.2"), 302).unwrap_err();
        assert!(err.contains("tag v1.2 is not a version"), "{err}");
    }

    #[test]
    fn a_network_failure_is_an_error() {
        let base = {
            let server = TestServer::start(vec![]);
            server.url("/releases")
        };
        // The server is gone: the port refuses (or nothing answers in time).
        let err =
            latest_version(&agent_with_proxy(Profile::Check, &base, None), &base).unwrap_err();
        assert!(err.starts_with("could not reach"), "{err}");
    }

    #[test]
    fn location_parsing_ignores_query_and_trailing_slash() {
        assert_eq!(
            version_from_location("/r/tag/v2.0.0/?x=1#y").unwrap(),
            Version::new(2, 0, 0)
        );
        assert!(version_from_location("/r/tag/").is_err());
        assert!(version_from_location("v2.0.0").is_err());
    }

    #[test]
    fn the_base_defaults_to_github_and_drops_trailing_slashes() {
        assert_eq!(base_from(None), DEFAULT_RELEASES_URL);
        assert_eq!(base_from(Some("  ".into())), DEFAULT_RELEASES_URL);
        assert_eq!(
            base_from(Some("http://127.0.0.1:9/releases/".into())),
            "http://127.0.0.1:9/releases"
        );
    }

    #[test]
    fn download_urls() {
        let v = Version::new(0, 22, 0);
        let base = "https://github.com/PlainBytes/whip-hand/releases/";
        assert_eq!(
            asset_url(base, &v, "whiphand-linux-x86_64"),
            "https://github.com/PlainBytes/whip-hand/releases/download/v0.22.0/whiphand-linux-x86_64"
        );
        assert_eq!(
            sums_url(base, &v),
            "https://github.com/PlainBytes/whip-hand/releases/download/v0.22.0/SHA256SUMS"
        );
    }

    const A: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn parses_sums() {
        let upper = A.to_ascii_uppercase();
        let text =
            format!("{A}  whiphand-linux-x86_64\n\n{upper} *whiphand-windows-x86_64.exe\r\n");
        let sums = parse_sums(&text);
        assert_eq!(sums.len(), 2);
        assert_eq!(sums["whiphand-linux-x86_64"], A);
        assert_eq!(sums["whiphand-windows-x86_64.exe"], A);
        assert!(parse_sums("").is_empty());
    }

    #[test]
    fn skips_lines_it_cannot_read() {
        let text = format!(
            "# a comment\n{A}  ok\nnot a sum\n{A} one-space\n{A}\tname\n{A}  \n\
             {}  short\n{}g  nothex\n{A}0  long\n{B}  ok\n",
            &A[1..],
            &A[1..]
        );
        let sums = parse_sums(&text);
        // The first digest for a doubled name wins.
        assert_eq!(
            sums.into_iter().collect::<Vec<_>>(),
            [("ok".into(), A.into())]
        );
    }

    const B: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

    #[test]
    fn finds_the_assets_digest_among_odd_lines() {
        let upper = B.to_ascii_uppercase();
        let text = format!(
            "{A}  whiphand-linux-x86_64\nsomething new  whiphand-plan9\n\
             {upper} *whiphand-windows-x86_64.exe\r\n"
        );
        assert_eq!(asset_digest(&text, "whiphand-linux-x86_64").unwrap(), A);
        assert_eq!(
            asset_digest(&text, "whiphand-windows-x86_64.exe").unwrap(),
            B
        );
    }

    #[test]
    fn a_missing_asset_line_is_an_error() {
        let text = format!("{A}  whiphand-linux-x86_64\n{A}  whiphand-linux-x86_64.sig\n");
        let err = asset_digest(&text, "whiphand-linux-aarch64").unwrap_err();
        assert_eq!(err, "SHA256SUMS lists no whiphand-linux-aarch64");
        // A longer name that merely starts with the asset is not its line.
        let err = asset_digest(&format!("{A}  xwhiphand\n"), "whiphand").unwrap_err();
        assert_eq!(err, "SHA256SUMS lists no whiphand");
    }

    #[test]
    fn a_malformed_asset_line_is_an_error() {
        for (text, line) in [
            (format!("{A}  other\n{} *asset\n", &A[1..]), 2),
            (format!("{}g  asset", &A[1..]), 1),
            (format!("{A} asset"), 1),
            (format!("{A}\tasset\r\n"), 1),
            ("deadbeef  asset".to_owned(), 1),
        ] {
            let err = asset_digest(&text, "asset").unwrap_err();
            assert!(
                err.starts_with(&format!("SHA256SUMS line {line} for asset is malformed")),
                "{text:?}: {err}"
            );
        }
    }

    #[test]
    fn a_doubled_asset_line_is_an_error() {
        let err = asset_digest(&format!("{A}  x\n{A}  y\n{B} *x\n"), "x").unwrap_err();
        assert_eq!(err, "SHA256SUMS lists x twice (lines 1 and 3)");
        // Another name listed twice does not matter.
        assert_eq!(
            asset_digest(&format!("{A}  y\n{B}  y\n{B}  x\n"), "x").unwrap(),
            B
        );
    }

    #[test]
    fn asset_names() {
        assert_eq!(asset_name("linux", "x86_64"), Some("whiphand-linux-x86_64"));
        assert_eq!(
            asset_name("windows", "x86_64"),
            Some("whiphand-windows-x86_64.exe")
        );
        assert_eq!(asset_name("macos", "x86_64"), None);
        assert_eq!(asset_name("freebsd", "x86_64"), None);
        assert_eq!(asset_name("linux", "riscv64"), None);
    }

    /// The value of `name: '...'` in one target object, where `name` is a
    /// whole key (so `arch` does not match `debArch`).
    fn field<'a>(entry: &'a str, name: &str) -> &'a str {
        let key = format!("{name}: '");
        let start = entry
            .match_indices(&key)
            .find(|(i, _)| {
                entry[..*i]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_')
            })
            .map(|(i, _)| i + key.len())
            .unwrap_or_else(|| panic!("targets.mjs: a target has no `{name}: '...'`: {entry}"));
        let len = entry[start..]
            .find('\'')
            .unwrap_or_else(|| panic!("targets.mjs: unterminated `{name}` in {entry}"));
        &entry[start..start + len]
    }

    #[test]
    fn asset_names_match_targets_mjs() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../scripts/package/targets.mjs"
        );
        let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
        let open = "export const TARGETS = [";
        let start = text
            .find(open)
            .unwrap_or_else(|| panic!("{path} no longer has `{open}`: update this test"))
            + open.len();
        let len = text[start..]
            .find("\n];")
            .unwrap_or_else(|| panic!("{path}: TARGETS no longer ends with `];` on its own line"));
        let body = &text[start..start + len];
        let entries: Vec<&str> = body
            .split('{')
            .skip(1)
            .map(|e| {
                e.split_once('}')
                    .unwrap_or_else(|| panic!("{path}: unbalanced target object: {e}"))
                    .0
            })
            .collect();
        assert!(!entries.is_empty(), "{path}: TARGETS lists no targets");

        let mut listed: Vec<(&str, &str, &str)> = entries
            .iter()
            .map(|e| (field(e, "os"), field(e, "arch"), field(e, "asset")))
            .collect();
        for (os, arch, asset) in &listed {
            assert_eq!(
                asset_name(os, arch),
                Some(*asset),
                "{path} ships {asset} for {os}/{arch}"
            );
        }
        let mut table = ASSETS.to_vec();
        listed.sort();
        table.sort();
        assert_eq!(listed, table, "ASSETS and {path} list different targets");
    }
}
