//! Window URLs and the navigation policy: the webview stays on the studio
//! origin (the local server, or the Vite dev server in dev); other http(s) and
//! mailto links open in the system browser; everything else is blocked.

use tauri::Url;

/// The Vite dev server used when `build.devUrl` is missing from the config.
pub const DEFAULT_DEV_URL: &str = "http://localhost:1420";

/// What to do with a navigation or `window.open` request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    /// Load it in the studio window.
    Allow,
    /// Hand it to the system browser / mail client.
    External,
    /// Drop it.
    Block,
}

/// The origins the studio window may show.
#[derive(Clone, Debug)]
pub struct Allowlist {
    origins: Vec<(String, String, u16)>,
}

impl Allowlist {
    /// The server on `port` (as `127.0.0.1` and `localhost`), plus the dev
    /// server's origin when running against Vite.
    pub fn new(port: u16, dev: Option<&Url>) -> Allowlist {
        let mut origins = vec![
            ("http".to_string(), "127.0.0.1".to_string(), port),
            ("http".to_string(), "localhost".to_string(), port),
        ];
        if let Some(dev) = dev {
            if let (Some(host), Some(dev_port)) = (dev.host_str(), dev.port_or_known_default()) {
                let scheme = dev.scheme().to_string();
                origins.push((scheme.clone(), host.to_ascii_lowercase(), dev_port));
                // Vite answers on both loopback names.
                let twin = match host {
                    "localhost" => Some("127.0.0.1"),
                    "127.0.0.1" => Some("localhost"),
                    _ => None,
                };
                if let Some(twin) = twin {
                    origins.push((scheme, twin.to_string(), dev_port));
                }
            }
        }
        origins.sort();
        origins.dedup();
        Allowlist { origins }
    }

    /// True when `url` is on a studio origin.
    pub fn is_studio(&self, url: &Url) -> bool {
        let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else {
            return false;
        };
        let host = host.to_ascii_lowercase();
        self.origins.iter().any(|(s, h, p)| s == url.scheme() && *h == host && *p == port)
    }

    /// Classify a navigation of the studio window.
    pub fn classify(&self, url: &Url) -> Nav {
        match url.scheme() {
            "http" | "https" if self.is_studio(url) => Nav::Allow,
            "http" | "https" | "mailto" => Nav::External,
            // The blank page a webview starts on.
            "about" if url.path() == "blank" => Nav::Allow,
            _ => Nav::Block,
        }
    }

    /// Classify a `window.open` / `target="_blank"` request: never a second
    /// studio window, external links go to the system browser.
    pub fn classify_new_window(&self, url: &Url) -> Nav {
        match self.classify(url) {
            Nav::External => Nav::External,
            _ => Nav::Block,
        }
    }
}

/// `http://127.0.0.1:<port>`.
pub fn server_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

/// How a window URL signs the person in at the server's `/auth`: a one-time
/// launch code (`code=`), minted by the server this process runs or traded
/// for the launch key of a server another process runs. Never the bearer
/// token (that makes a caller a script, not the person) and never the
/// reusable launch key.
#[derive(Clone, PartialEq, Eq)]
pub struct SignIn(String);

impl SignIn {
    /// A one-time launch code.
    pub fn code(code: impl Into<String>) -> SignIn {
        SignIn(code.into())
    }

    /// The query parameter and its value.
    pub fn param(&self) -> (&'static str, &str) {
        ("code", &self.0)
    }
}

/// Keeps the credential out of logs.
impl std::fmt::Debug for SignIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SignIn(..)")
    }
}

/// Release window URL: `http://127.0.0.1:<port>/auth?code=<code>&next=/`. The
/// server sets the `kaer_session_<port>` cookie and redirects to the embedded
/// UI.
pub fn release_url(port: u16, sign_in: &SignIn) -> Url {
    let mut url = Url::parse(&server_url(port)).expect("a loopback URL with a u16 port always parses");
    url.set_path("/auth");
    let (name, value) = sign_in.param();
    url.query_pairs_mut().append_pair(name, value).append_pair("next", "/");
    url
}

/// Dev window URL: the Vite dev server with
/// `?server=http://<dev host>:<port>&code=<code>`. lib/api.ts keeps the server
/// base in sessionStorage, redeems the code once at the server's `/auth` and
/// strips both from the address bar.
///
/// The server base uses the dev page's own loopback host name so page and
/// server are same-site (ports do not count): the server's `SameSite=Strict`
/// `kaer_session_<port>` cookie is then sent and the window is treated as the person.
/// `localhost` and `127.0.0.1` are different sites, so mixing them would leave
/// the window signed out.
pub fn dev_url(dev: &Url, port: u16, sign_in: &SignIn) -> Url {
    let mut url = dev.clone();
    url.set_fragment(None);
    let (name, value) = sign_in.param();
    url.query_pairs_mut().append_pair("server", &dev_server_base(dev, port)).append_pair(name, value);
    url
}

/// `http://<host>:<port>` with the dev URL's host when it is a loopback name,
/// else `http://127.0.0.1:<port>`.
fn dev_server_base(dev: &Url, port: u16) -> String {
    match dev.host_str().map(str::to_ascii_lowercase) {
        Some(host) if matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]") => format!("http://{host}:{port}"),
        _ => server_url(port),
    }
}

/// The default dev server URL.
pub fn default_dev_url() -> Url {
    Url::parse(DEFAULT_DEV_URL).expect("static URL")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).expect("test url")
    }

    fn code(c: &str) -> SignIn {
        SignIn::code(c)
    }

    #[test]
    fn release_url_carries_the_code_and_next() {
        let u = release_url(4777, &code("ab12"));
        assert_eq!(u.as_str(), "http://127.0.0.1:4777/auth?code=ab12&next=%2F");
    }

    #[test]
    fn dev_url_appends_server_and_the_code() {
        let u = dev_url(&url("http://localhost:1420/#/board"), 4778, &code("ff"));
        assert_eq!(u.as_str(), "http://localhost:1420/?server=http%3A%2F%2Flocalhost%3A4778&code=ff");
    }

    #[test]
    fn window_urls_carry_only_a_one_time_code() {
        let sign_in = code("c0de");
        for u in [release_url(4777, &sign_in), dev_url(&url("http://localhost:1420/"), 4777, &sign_in)] {
            assert!(!u.query_pairs().any(|(name, _)| name == "token" || name == "key"), "{u}");
            assert!(u.query_pairs().any(|(name, value)| name == "code" && value == "c0de"), "{u}");
        }
    }

    #[test]
    fn sign_in_debug_hides_the_secret() {
        assert_eq!(format!("{:?}", code("s3cret")), "SignIn(..)");
    }

    #[test]
    fn dev_url_keeps_server_on_the_dev_pages_site() {
        let u = dev_url(&url("http://127.0.0.1:1420/"), 4778, &code("ff"));
        assert_eq!(u.as_str(), "http://127.0.0.1:1420/?server=http%3A%2F%2F127.0.0.1%3A4778&code=ff");
        let u = dev_url(&url("http://[::1]:1420/"), 4778, &code("ff"));
        assert_eq!(u.as_str(), "http://[::1]:1420/?server=http%3A%2F%2F%5B%3A%3A1%5D%3A4778&code=ff");
        // A non-loopback dev host never becomes the server base.
        let u = dev_url(&url("http://devbox.example:1420/"), 4778, &code("ff"));
        assert_eq!(u.as_str(), "http://devbox.example:1420/?server=http%3A%2F%2F127.0.0.1%3A4778&code=ff");
    }

    #[test]
    fn studio_origins_stay_in_the_window() {
        let allow = Allowlist::new(4777, None);
        assert_eq!(allow.classify(&url("http://127.0.0.1:4777/#/studio")), Nav::Allow);
        assert_eq!(allow.classify(&url("http://localhost:4777/api/state")), Nav::Allow);
        assert_eq!(allow.classify(&url("about:blank")), Nav::Allow);
        // Another local port is not the studio.
        assert_eq!(allow.classify(&url("http://127.0.0.1:3000/")), Nav::External);
        assert_eq!(allow.classify(&url("http://localhost:1420/")), Nav::External);
    }

    #[test]
    fn dev_origin_is_allowed_under_both_loopback_names() {
        let allow = Allowlist::new(4777, Some(&url("http://localhost:1420")));
        assert_eq!(allow.classify(&url("http://localhost:1420/?x=1")), Nav::Allow);
        assert_eq!(allow.classify(&url("http://127.0.0.1:1420/")), Nav::Allow);
        assert_eq!(allow.classify(&url("https://localhost:1420/")), Nav::External);
    }

    #[test]
    fn external_and_hostile_links() {
        let allow = Allowlist::new(4777, None);
        assert_eq!(allow.classify(&url("https://github.com/kaer-ai/kaer-studio")), Nav::External);
        assert_eq!(allow.classify(&url("mailto:someone@example.com")), Nav::External);
        assert_eq!(allow.classify(&url("file:///etc/passwd")), Nav::Block);
        assert_eq!(allow.classify(&url("javascript:alert(1)")), Nav::Block);
        assert_eq!(allow.classify(&url("data:text/html,hi")), Nav::Block);
        assert_eq!(allow.classify(&url("about:srcdoc")), Nav::Block);
    }

    #[test]
    fn new_windows_never_open_inside_the_app() {
        let allow = Allowlist::new(4777, None);
        assert_eq!(allow.classify_new_window(&url("https://example.com/")), Nav::External);
        assert_eq!(allow.classify_new_window(&url("http://127.0.0.1:4777/files?path=a.png")), Nav::Block);
        assert_eq!(allow.classify_new_window(&url("file:///tmp/x")), Nav::Block);
    }
}
