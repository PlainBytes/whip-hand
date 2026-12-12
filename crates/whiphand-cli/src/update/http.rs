//! The HTTP client for release lookups: ureq on rustls with the ring
//! provider and Mozilla's roots (webpki-roots), so the binary carries its own
//! TLS and trust store and needs nothing from the system.
//!
//! The only header that says anything about the caller is
//! `User-Agent: whiphand/<version>`: no token, no auth, no machine id.
//! Proxies come from the environment (`ALL_PROXY`, `HTTPS_PROXY`,
//! `HTTP_PROXY`, either case, and `NO_PROXY`), as ureq reads them.

use std::sync::Arc;
use std::time::Duration;

use ureq::config::Config;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::{Agent, Proxy};

/// The User-Agent every request sends, and the only thing identifying it.
pub(crate) const USER_AGENT: &str = concat!("whiphand/", env!("CARGO_PKG_VERSION"));

/// What a request is for, which sets its timeouts and redirect handling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Profile {
    /// The release lookup: short, so a slow network never holds up a
    /// command, and no redirects followed, since the answer is the
    /// `releases/latest` redirect's own `Location`.
    Check,
    /// A release asset: GitHub redirects downloads to its CDN, and a binary
    /// takes a while on a slow link, but a stalled read still gives up.
    Download,
}

/// An agent for `profile` that fetches from `base` (the releases URL), with
/// the proxy the environment names.
///
/// The base sets the scheme the agent allows: an `https://` base (and any
/// base that is not plainly `http://`) makes it https-only, so no redirect
/// can drop a download to plain http; only an `http://` base, which a test
/// or a mirror names through `WHIPHAND_RELEASES_URL`, allows http.
pub(crate) fn agent(profile: Profile, base: &str) -> Agent {
    agent_with_proxy(profile, base, Proxy::try_from_env())
}

/// [`agent`] through `proxy` (none: direct).
pub(crate) fn agent_with_proxy(profile: Profile, base: &str, proxy: Option<Proxy>) -> Agent {
    Agent::new_with_config(config(profile, https_only(base), proxy))
}

/// Whether an agent for `base` refuses plain http: unless the base itself
/// is http.
fn https_only(base: &str) -> bool {
    !base
        .get(..7)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("http://"))
}

fn config(profile: Profile, https_only: bool, proxy: Option<Proxy>) -> Config {
    let builder = Agent::config_builder()
        .tls_config(tls_config())
        .proxy(proxy)
        .https_only(https_only)
        .user_agent(USER_AGENT);
    match profile {
        // Every status comes back as a response, not an error: the lookup
        // reads the 302 itself, and a 200 or a 404 there says something
        // different from a network failure, which stays an `Err`. Its
        // messages can then name the status and the URL.
        Profile::Check => builder
            .timeout_connect(Some(Duration::from_secs(3)))
            .timeout_global(Some(Duration::from_secs(5)))
            .max_redirects(0)
            .http_status_as_error(false),
        Profile::Download => builder
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_per_read(Some(Duration::from_secs(30)))
            .timeout_global(Some(Duration::from_secs(300))),
    }
    .build()
}

/// rustls with ring handed to the agent, not installed process-wide, and
/// webpki-roots as the trust store.
///
/// rustls 0.23.48 deprecated ring's `default_provider` because ring has no
/// post-quantum key exchange (aws-lc-rs does). ring is the chosen provider
/// (#183), keeping aws-lc-rs out of the CLI's tree; the connections fetch
/// public release metadata and assets, so classical key exchange will do.
#[allow(deprecated)]
fn tls_config() -> TlsConfig {
    TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .root_certs(RootCerts::WebPki)
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::test_server::{TestServer, response};

    fn header<'a>(request: &'a str, name: &str) -> Vec<&'a str> {
        request
            .lines()
            .filter_map(|line| line.split_once(':'))
            .filter(|(k, _)| k.trim().eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim())
            .collect()
    }

    #[test]
    fn sends_only_the_whiphand_user_agent() {
        let server = TestServer::start(vec![("/", response(200, &[], "ok"))]);
        for profile in [Profile::Check, Profile::Download] {
            let mut res = agent_with_proxy(profile, &server.url(""), None)
                .get(server.url("/"))
                .call()
                .unwrap();
            assert_eq!(res.body_mut().read_to_string().unwrap(), "ok");
        }
        let requests = server.requests();
        assert_eq!(requests.len(), 2);
        for request in &requests {
            assert_eq!(
                header(request, "user-agent"),
                [format!("whiphand/{}", env!("CARGO_PKG_VERSION"))]
            );
            assert!(header(request, "authorization").is_empty(), "{request}");
            assert!(header(request, "cookie").is_empty(), "{request}");
        }
    }

    #[test]
    fn check_returns_the_redirect_without_following_it() {
        let server = TestServer::start(vec![
            ("/latest", response(302, &[("Location", "/tag/v9.9.9")], "")),
            ("/tag/v9.9.9", response(200, &[], "followed")),
        ]);
        let res = agent_with_proxy(Profile::Check, &server.url(""), None)
            .get(server.url("/latest"))
            .call()
            .unwrap();
        assert_eq!(res.status(), 302);
        assert_eq!(res.headers()["location"], "/tag/v9.9.9");
        assert_eq!(server.accepts(), 1);
        assert_eq!(server.paths(), ["/latest"]);
    }

    #[test]
    fn download_follows_redirects() {
        let server = TestServer::start(vec![
            ("/asset", response(302, &[("Location", "/cdn/asset")], "")),
            ("/cdn/asset", response(200, &[], "binary")),
        ]);
        let mut res = agent_with_proxy(Profile::Download, &server.url(""), None)
            .get(server.url("/asset"))
            .call()
            .unwrap();
        assert_eq!(res.body_mut().read_to_string().unwrap(), "binary");
        assert_eq!(server.paths(), ["/asset", "/cdn/asset"]);
    }

    #[test]
    fn profiles_set_their_timeouts() {
        let check = config(Profile::Check, true, None);
        assert_eq!(check.timeouts().connect, Some(Duration::from_secs(3)));
        assert_eq!(check.timeouts().global, Some(Duration::from_secs(5)));
        assert_eq!(check.max_redirects(), 0);
        assert!(!check.http_status_as_error());

        let download = config(Profile::Download, true, None);
        assert_eq!(download.timeouts().connect, Some(Duration::from_secs(10)));
        assert_eq!(download.timeout_per_read(), Some(Duration::from_secs(30)));
        assert_eq!(download.timeouts().global, Some(Duration::from_secs(300)));
        assert!(download.max_redirects() > 0);
    }

    #[test]
    fn https_runs_on_the_ring_provider() {
        // A plain-HTTP server answers the ClientHello by hanging up: the
        // handshake fails as a TLS error, which it can only reach once the
        // agent has a crypto provider (ureq panics without one).
        let server = TestServer::start(vec![]);
        let url = server.url("/").replacen("http://", "https://", 1);
        let err = agent_with_proxy(Profile::Check, &url, None)
            .get(&url)
            .call()
            .unwrap_err();
        assert!(!matches!(err, ureq::Error::Timeout(_)), "{err}");
        assert_eq!(server.accepts(), 1);
    }

    #[test]
    fn the_base_sets_https_only() {
        assert!(https_only(
            "https://github.com/PlainBytes/whip-hand/releases"
        ));
        assert!(https_only("HTTPS://mirror.example/releases"));
        assert!(https_only("ftp://mirror.example/releases"));
        assert!(https_only(""));
        assert!(!https_only("http://127.0.0.1:8080/releases"));
        assert!(!https_only("HTTP://mirror.example/releases"));
        for profile in [Profile::Check, Profile::Download] {
            assert!(config(profile, true, None).https_only());
            assert!(!config(profile, false, None).https_only());
        }
    }

    #[test]
    fn an_https_agent_refuses_http() {
        let server = TestServer::start(vec![("/asset", response(200, &[], "binary"))]);
        let err = agent_with_proxy(Profile::Download, "https://mirror.example/releases", None)
            .get(server.url("/asset"))
            .call()
            .unwrap_err();
        assert!(matches!(err, ureq::Error::RequireHttpsOnly(_)), "{err}");
        assert_eq!(server.accepts(), 0);
    }

    #[test]
    fn an_http_agent_allows_http() {
        let server = TestServer::start(vec![("/asset", response(200, &[], "binary"))]);
        let mut res = agent_with_proxy(Profile::Download, &server.url(""), None)
            .get(server.url("/asset"))
            .call()
            .unwrap();
        assert_eq!(res.body_mut().read_to_string().unwrap(), "binary");
    }
}
