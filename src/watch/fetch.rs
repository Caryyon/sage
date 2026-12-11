//! HTTP for URL watches (WATCH_SPEC §4): conditional GET, a 10 MiB body cap enforced while
//! reading, same-host redirects followed by hand (a refused target is never requested), and
//! robots.txt. The client is created on the first request of a pass, so a watcher with no URL
//! watch never builds one (§4.1: no network at all).

use std::io::Read;
use std::time::{Duration, Instant};

use reqwest::blocking::{Client, Response};
use reqwest::header::{HeaderMap, CONTENT_LENGTH, CONTENT_TYPE, ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED, LOCATION, RETRY_AFTER};
use reqwest::Url;

/// Largest body read (§4.3).
pub const MAX_BODY: u64 = 10 * 1024 * 1024;
/// Largest robots.txt read; the rest is ignored (§4.2).
const MAX_ROBOTS: u64 = 500 * 1024;
/// Redirects followed at most (§4.4).
const MAX_REDIRECTS: usize = 5;
/// The whole check, redirects and body included (§4.3).
const TOTAL_TIMEOUT: Duration = Duration::from_secs(60);

/// A failed check: why, the HTTP status if there was one, and a `Retry-After` in seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub reason: String,
    pub status: Option<u16>,
    pub retry_after: Option<u64>,
}

impl Failure {
    fn new(reason: impl Into<String>) -> Self {
        Failure { reason: reason.into(), status: None, retry_after: None }
    }
}

/// A response that passed the checks.
#[derive(Debug)]
pub enum Fetched {
    NotModified { etag: Option<String> },
    Body { bytes: Vec<u8>, content_type: Option<String>, etag: Option<String>, last_modified: Option<String> },
}

/// What robots.txt said.
#[derive(Debug)]
pub enum RobotsFetch {
    Rules(String),
    /// 4xx: everything allowed.
    AllowAll,
}

pub struct Http {
    client: Option<Client>,
}

impl Http {
    /// No client yet: one is built by the first request.
    pub fn new() -> Self {
        Http { client: None }
    }

    /// Whether a request was ever made (the client exists).
    pub fn is_built(&self) -> bool {
        self.client.is_some()
    }

    fn client(&mut self) -> Result<&Client, Failure> {
        if self.client.is_none() {
            let c = Client::builder()
                .user_agent(user_agent())
                .connect_timeout(Duration::from_secs(15))
                .timeout(Duration::from_secs(60))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|e| Failure::new(format!("could not start the HTTP client: {e}")))?;
            self.client = Some(c);
        }
        Ok(self.client.as_ref().expect("built above"))
    }

    /// GET `url`, following same-host redirects (§4.4) and sending the validators.
    fn get(&mut self, url: &Url, etag: Option<&str>, last_modified: Option<&str>) -> Result<Response, Failure> {
        let mut cur = url.clone();
        for hop in 0..=MAX_REDIRECTS {
            let mut req = self.client()?.get(cur.clone());
            if let Some(e) = etag {
                req = req.header(IF_NONE_MATCH, e);
            }
            if let Some(lm) = last_modified {
                req = req.header(IF_MODIFIED_SINCE, lm);
            }
            let resp = req.send().map_err(|e| Failure::new(describe(&e)))?;
            let status = resp.status();
            if status.is_redirection() && status.as_u16() != 304 {
                let Some(loc) = resp.headers().get(LOCATION).and_then(|v| v.to_str().ok()) else {
                    return Err(Failure { reason: format!("HTTP {} without a Location", status.as_u16()), status: Some(status.as_u16()), retry_after: None });
                };
                if hop == MAX_REDIRECTS {
                    return Err(Failure::new("too many redirects"));
                }
                let next = cur.join(loc).map_err(|_| Failure::new("redirected to an invalid URL"))?;
                check_redirect(url, &cur, &next)?;
                cur = next;
                continue;
            }
            return Ok(resp);
        }
        Err(Failure::new("too many redirects"))
    }

    /// Check `url` (§4.3).
    pub fn fetch(&mut self, url: &Url, etag: Option<&str>, last_modified: Option<&str>) -> Result<Fetched, Failure> {
        let start = Instant::now();
        let resp = self.get(url, etag, last_modified)?;
        let code = resp.status().as_u16();
        let headers = resp.headers().clone();
        let etag_new = header(&headers, ETAG);
        if code == 304 {
            return Ok(Fetched::NotModified { etag: etag_new });
        }
        if code != 200 {
            let retry_after = if code == 429 || code == 503 { header(&headers, RETRY_AFTER).and_then(|v| parse_retry_after(&v)) } else { None };
            return Err(Failure { reason: format!("HTTP {code}"), status: Some(code), retry_after });
        }
        let fail = |reason: String| Failure { reason, status: Some(code), retry_after: None };
        if header(&headers, CONTENT_LENGTH).and_then(|v| v.trim().parse::<u64>().ok()).is_some_and(|n| n > MAX_BODY) {
            return Err(fail("larger than 10 MiB".into()));
        }
        let bytes = read_capped(resp, MAX_BODY, start).map_err(fail)?.ok_or_else(|| fail("larger than 10 MiB".into()))?;
        Ok(Fetched::Body {
            bytes,
            content_type: header(&headers, CONTENT_TYPE),
            etag: etag_new,
            last_modified: header(&headers, LAST_MODIFIED),
        })
    }

    /// Read `<origin>/robots.txt` (§4.2). 5xx and network failures are failures.
    pub fn robots(&mut self, origin: &Url) -> Result<RobotsFetch, Failure> {
        let url = origin.join("/robots.txt").map_err(|_| Failure::new("invalid robots.txt URL"))?;
        let resp = self.get(&url, None, None).map_err(|f| Failure { reason: format!("robots.txt: {}", f.reason), ..f })?;
        let code = resp.status().as_u16();
        match code {
            200..=299 => {
                let mut buf = Vec::new();
                resp.take(MAX_ROBOTS)
                    .read_to_end(&mut buf)
                    .map_err(|e| Failure { reason: format!("robots.txt: {e}"), status: Some(code), retry_after: None })?;
                Ok(RobotsFetch::Rules(String::from_utf8_lossy(&buf).into_owned()))
            }
            400..=499 => Ok(RobotsFetch::AllowAll),
            _ => Err(Failure { reason: format!("robots.txt: HTTP {code}"), status: Some(code), retry_after: None }),
        }
    }
}

impl Default for Http {
    fn default() -> Self {
        Self::new()
    }
}

pub fn user_agent() -> String {
    format!("sage/{} (+https://github.com/Caryyon/sage)", env!("CARGO_PKG_VERSION"))
}

fn header(h: &HeaderMap, name: reqwest::header::HeaderName) -> Option<String> {
    h.get(name).and_then(|v| v.to_str().ok()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Read at most `cap` bytes, within [`TOTAL_TIMEOUT`] of `start` (a server trickling bytes
/// can't keep a check going); `Ok(None)` when the body is longer.
fn read_capped(mut resp: Response, cap: u64, start: Instant) -> Result<Option<Vec<u8>>, String> {
    let mut buf = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        if start.elapsed() > TOTAL_TIMEOUT {
            return Err("timed out".into());
        }
        let n = resp.read(&mut chunk).map_err(|e| format!("reading the response failed: {e}"))?;
        if n == 0 {
            return Ok(Some(buf));
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() as u64 > cap {
            return Ok(None);
        }
    }
}

/// May a redirect from `cur` (watching `orig`) go to `next`? Same scheme family, same host,
/// same port; `http` → `https` on the default ports is allowed, `https` → `http` is not.
fn check_redirect(orig: &Url, cur: &Url, next: &Url) -> Result<(), Failure> {
    if !matches!(next.scheme(), "http" | "https") {
        return Err(Failure::new(format!("redirected to a non-http URL ({}:); watch that URL instead", next.scheme())));
    }
    if cur.scheme() == "https" && next.scheme() == "http" {
        return Err(Failure::new("redirected from https to http; refused"));
    }
    let host = |u: &Url| u.host_str().unwrap_or("").to_ascii_lowercase();
    let port = |u: &Url| u.port_or_known_default().unwrap_or(0);
    let upgrade = orig.scheme() == "http" && port(orig) == 80 && next.scheme() == "https" && port(next) == 443;
    if host(next) != host(orig) || (port(next) != port(orig) && !upgrade) {
        return Err(Failure::new(format!(
            "redirected to another host ({}:{}); watch that URL instead",
            host(next),
            port(next)
        )));
    }
    Ok(())
}

/// `Retry-After`: seconds, or an HTTP date (then seconds from now).
fn parse_retry_after(v: &str) -> Option<u64> {
    if let Ok(n) = v.trim().parse::<u64>() {
        return Some(n);
    }
    let ts = jiff::fmt::rfc2822::DateTimeParser::new().parse_timestamp(v.trim()).ok()?;
    let now = jiff::Timestamp::now();
    Some((ts.as_second() - now.as_second()).max(0) as u64)
}

/// A network error in a few words.
fn describe(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "timed out".into()
    } else if e.is_connect() {
        let mut s = e.to_string();
        let mut src = std::error::Error::source(e);
        while let Some(inner) = src {
            s = inner.to_string();
            src = inner.source();
        }
        format!("could not connect: {s}")
    } else {
        format!("request failed: {e}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn redirect_policy() {
        let o = u("http://example.org/a");
        assert!(check_redirect(&o, &o, &u("http://example.org/b")).is_ok());
        assert!(check_redirect(&o, &o, &u("https://example.org/b")).is_ok(), "http -> https on default ports");
        assert!(check_redirect(&o, &u("https://example.org/b"), &u("http://example.org/c")).is_err(), "https -> http");
        let e = check_redirect(&o, &o, &u("http://www.example.org/b")).unwrap_err();
        assert!(e.reason.contains("another host"), "{}", e.reason);
        assert!(check_redirect(&o, &o, &u("http://example.org:8080/b")).is_err(), "another port");
        assert!(check_redirect(&o, &o, &u("file:///etc/passwd")).is_err());
        let l = u("http://127.0.0.1:9000/a");
        assert!(check_redirect(&l, &l, &u("http://localhost:9000/a")).is_err(), "127.0.0.1 and localhost are different hosts");
        assert!(check_redirect(&l, &l, &u("https://127.0.0.1:9000/a")).is_ok(), "same host, same port");
        assert!(check_redirect(&o, &o, &u("https://example.org:8443/a")).is_err(), "upgrade only to the default port");
    }

    #[test]
    fn retry_after() {
        assert_eq!(parse_retry_after("120"), Some(120));
        assert_eq!(parse_retry_after("Mon, 07 Dec 2020 10:00:00 GMT"), Some(0));
        assert!(parse_retry_after("Mon, 07 Dec 2099 10:00:00 GMT").unwrap() > 1_000_000);
        assert_eq!(parse_retry_after("soon"), None);
    }
}
