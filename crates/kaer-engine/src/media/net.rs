//! Downloads for `library import {url}`: http(s) only, size-capped, timed out,
//! no cookies, only media content types, and (for agents) no local addresses.

use kaer_core::{KaerError, Result};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::Url;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Largest download, bytes.
pub(crate) const MAX_DOWNLOAD: u64 = 64 * 1024 * 1024;
/// Whole-request timeout.
const TIMEOUT: Duration = Duration::from_secs(30);

/// A downloaded file.
#[derive(Debug)]
pub(crate) struct Fetched {
    /// The body.
    pub bytes: Vec<u8>,
    /// Content type from the response (without parameters), when given.
    pub mime: Option<String>,
    /// File name from the URL path (may be empty).
    pub name: String,
    /// Final URL after redirects.
    pub url: String,
}

/// Download `url`. `allow_local` lets the person fetch from localhost and
/// private networks; agents may not (it would let them probe local services).
pub(crate) fn fetch(url: &str, allow_local: bool, cancel: &CancellationToken) -> Result<Fetched> {
    let parsed = check_url(url, allow_local)?;
    let cancel = cancel.clone();
    let task = async move {
        tokio::select! {
            r = download(parsed, allow_local) => r,
            _ = cancel.cancelled() => Err(KaerError::timeout("download cancelled by the client")),
        }
    };
    std::thread::scope(|s| {
        s.spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| KaerError::internal(format!("could not start the downloader: {e}")))?;
            rt.block_on(task)
        })
        .join()
        .unwrap_or_else(|_| Err(KaerError::internal("the downloader stopped unexpectedly")))
    })
}

/// Parse and vet a URL: http(s), a host, and no local address for agents.
pub(crate) fn check_url(url: &str, allow_local: bool) -> Result<Url> {
    let parsed = Url::parse(url.trim()).map_err(|e| {
        KaerError::invalid(format!("not a valid URL: {e}")).with_hint("pass a full http(s) URL like https://example.com/image.png").at("url")
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(KaerError::invalid(format!("only http and https URLs can be imported, not {}:", parsed.scheme()))
            .with_hint("for a file on disk pass path instead")
            .at("url"));
    }
    if parsed.host_str().map(str::is_empty).unwrap_or(true) {
        return Err(KaerError::invalid("the URL has no host").at("url"));
    }
    if !allow_local && is_local(&parsed) {
        return Err(KaerError::denied("agents may not download from local or private network addresses")
            .with_hint("use a public URL, or ask the person to import the file")
            .at("url"));
    }
    Ok(parsed)
}

/// Loopback, private, link-local and similar hosts.
fn is_local(url: &Url) -> bool {
    let Some(host) = url.host_str() else { return true };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host.parse::<IpAddr>() {
        return is_local_ip(ip);
    }
    let d = host.trim_end_matches('.').to_ascii_lowercase();
    d == "localhost" || d.ends_with(".localhost") || d.ends_with(".local") || d.ends_with(".internal")
}

fn is_local_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let carrier_nat = v4.octets()[0] == 100 && (v4.octets()[1] & 0xc0) == 64;
            v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified() || v4.is_broadcast() || carrier_nat
        }
        IpAddr::V6(v6) => {
            let seg = v6.segments();
            v6.is_loopback() || v6.is_unspecified() || (seg[0] & 0xfe00) == 0xfc00 || (seg[0] & 0xffc0) == 0xfe80 || v6.to_ipv4_mapped().map(|v4| is_local_ip(IpAddr::V4(v4))).unwrap_or(false)
        }
    }
}

async fn download(url: Url, allow_local: bool) -> Result<Fetched> {
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 5 {
            attempt.error("too many redirects")
        } else if !matches!(attempt.url().scheme(), "http" | "https") || (!allow_local && is_local(attempt.url())) {
            attempt.error("redirected to a URL that may not be fetched")
        } else {
            attempt.follow()
        }
    });
    let mut builder = reqwest::Client::builder();
    if !allow_local {
        // Vet every resolved address (first hop and redirects): a public
        // name may point at 127.0.0.1 or a private network.
        builder = builder.dns_resolver(Arc::new(PublicOnly));
    }
    let client = builder
        .timeout(TIMEOUT)
        .connect_timeout(Duration::from_secs(10))
        .redirect(policy)
        .user_agent(concat!("KaerStudio/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| KaerError::internal(format!("could not build an HTTP client: {e}")))?;
    let mut resp = client.get(url.clone()).send().await.map_err(|e| net_err(&url, e))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(KaerError::io(format!("{url} answered HTTP {}", status.as_u16())).with_hint("check the URL in a browser; it must be a direct link to the file").at("url"));
    }
    let mime = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.split(';').next().unwrap_or("").trim().to_ascii_lowercase())
        .filter(|v| !v.is_empty());
    if let Some(m) = &mime {
        if !media_type(m) {
            return Err(KaerError::invalid(format!("{url} returned {m}, not an image, audio or video file"))
                .with_hint("use a direct link to the file (it usually ends in .png, .jpg, .webp, .mp3, .wav…)")
                .at("url"));
        }
    }
    if let Some(len) = resp.content_length() {
        if len > MAX_DOWNLOAD {
            return Err(too_big(len));
        }
    }
    let mut bytes: Vec<u8> = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| net_err(&url, e))? {
        if bytes.len() as u64 + chunk.len() as u64 > MAX_DOWNLOAD {
            return Err(too_big(bytes.len() as u64 + chunk.len() as u64));
        }
        bytes.extend_from_slice(&chunk);
    }
    let final_url = resp.url().clone();
    let name = final_url.path_segments().and_then(|mut s| s.next_back()).map(|s| s.to_string()).unwrap_or_default();
    Ok(Fetched { bytes, mime, name, url: final_url.to_string() })
}

/// A DNS resolver that refuses names resolving to any local or private
/// address, so agents cannot reach local services through DNS tricks
/// (`127.0.0.1.nip.io`, a domain with a private A record, DNS rebinding).
struct PublicOnly;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// The error [`PublicOnly`] fails a lookup with.
#[derive(Debug)]
struct LocalAddress(String);

impl std::fmt::Display for LocalAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} resolves to a local or private network address", self.0)
    }
}

impl std::error::Error for LocalAddress {}

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let found = tokio::net::lookup_host((host.as_str(), 0)).await.map_err(|e| Box::new(e) as BoxError)?;
            let addrs = vet_addrs(&host, found.collect()).map_err(|e| Box::new(e) as BoxError)?;
            Ok::<Addrs, BoxError>(Box::new(addrs.into_iter()))
        })
    }
}

/// All of `addrs` when none is local; one local address fails the whole name.
fn vet_addrs(host: &str, addrs: Vec<SocketAddr>) -> std::result::Result<Vec<SocketAddr>, LocalAddress> {
    if addrs.iter().any(|a| is_local_ip(a.ip())) {
        return Err(LocalAddress(host.to_string()));
    }
    Ok(addrs)
}

/// Content types we accept (missing / octet-stream are probed by content).
fn media_type(m: &str) -> bool {
    m.starts_with("image/") || m.starts_with("audio/") || m.starts_with("video/") || m == "application/octet-stream" || m == "binary/octet-stream"
}

fn too_big(n: u64) -> KaerError {
    KaerError::invalid(format!("the download is over {} MB ({} bytes so far)", MAX_DOWNLOAD / (1024 * 1024), n))
        .with_hint("use a smaller file, or download it and import with path")
        .at("url")
}

fn net_err(url: &Url, e: reqwest::Error) -> KaerError {
    if let Some(local) = find_source::<LocalAddress>(&e) {
        return KaerError::denied(format!("agents may not download from local or private network addresses ({local})"))
            .with_hint("use a public URL, or ask the person to import the file")
            .at("url");
    }
    if e.is_timeout() {
        KaerError::timeout(format!("{url} did not answer within {} s", TIMEOUT.as_secs())).with_hint("try again later or download the file and import it with path").at("url")
    } else {
        KaerError::io(format!("could not download {url}: {e}")).with_hint("check the URL and your connection").at("url")
    }
}

/// The first error of type `T` in `e`'s source chain.
fn find_source<'a, T: std::error::Error + 'static>(e: &'a (dyn std::error::Error + 'static)) -> Option<&'a T> {
    let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(e);
    while let Some(err) = cur {
        if let Some(t) = err.downcast_ref::<T>() {
            return Some(t);
        }
        cur = err.source();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_vetted() {
        assert!(check_url("https://example.com/a.png", false).is_ok());
        assert_eq!(check_url("file:///etc/passwd", true).unwrap_err().at.as_deref(), Some("url"));
        assert_eq!(check_url("http://127.0.0.1:4777/api", false).unwrap_err().code.as_str(), "denied");
        assert!(check_url("http://localhost/a.png", false).is_err());
        assert!(check_url("http://192.168.1.4/a.png", false).is_err());
        assert!(check_url("http://[::1]/a.png", false).is_err());
        assert!(check_url("http://10.0.0.1/a.png", true).is_ok());
        assert!(check_url("not a url", true).is_err());
        assert!(media_type("image/png") && media_type("audio/mpeg") && !media_type("text/html"));
    }

    #[test]
    fn resolved_addresses_are_vetted() {
        let public: SocketAddr = "93.184.216.34:0".parse().unwrap();
        assert_eq!(vet_addrs("example.com", vec![public]).unwrap(), vec![public]);
        for local in ["127.0.0.1:0", "10.1.2.3:0", "192.168.0.9:0", "169.254.1.1:0", "[::1]:0", "[fd00::1]:0", "[::ffff:127.0.0.1]:0"] {
            let addr: SocketAddr = local.parse().unwrap();
            assert!(vet_addrs("evil.test", vec![public, addr]).is_err(), "{local} refused");
        }
    }

    #[test]
    fn names_resolving_locally_are_denied_for_agents() {
        // "localhost" resolves through the system resolver without the network;
        // check_url's literal check is bypassed by calling download directly.
        let url = Url::parse("http://localhost:9/a.png").unwrap();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let e = rt.block_on(download(url, false)).unwrap_err();
        assert_eq!((e.code.as_str(), e.at.as_deref()), ("denied", Some("url")), "{}", e.message);
    }
}
