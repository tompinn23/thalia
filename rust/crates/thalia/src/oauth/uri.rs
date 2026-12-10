//! The bits of Elixir's `URI` the OAuth code relies on: splitting a URI into its parts
//! (`URI.new/1`), and `URI.encode_query/1` / `URI.decode_query/1` (www-form encoding).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;

/// A parsed URI. `scheme` is lower case; an IPv6 `host` has no brackets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Uri {
    pub scheme: Option<String>,
    pub userinfo: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub path: String,
    pub query: Option<String>,
    pub fragment: Option<String>,
}

// RFC 3986 appendix B.
static PARTS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:([^:/?#]+):)?(?://([^/?#]*))?([^?#]*)(?:\?([^#]*))?(?:#(.*))?$").unwrap()
});

// What may appear in a URI at all: RFC 3986's reserved and unreserved characters and `%`.
static ALLOWED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9\-._~:/?#\[\]@!$&'()*+,;=%]*$").unwrap());

static SCHEME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z][A-Za-z0-9+\-.]*$").unwrap());

impl Uri {
    /// `URI.new/1`: None for something that isn't a URI (spaces, a bad scheme or port ...).
    pub fn new(s: &str) -> Option<Uri> {
        if !ALLOWED.is_match(s) {
            return None;
        }
        let caps = PARTS.captures(s)?;
        let scheme = caps.get(1).map(|m| m.as_str());
        if let Some(sch) = scheme
            && !SCHEME.is_match(sch)
        {
            return None;
        }
        let (userinfo, host, port) = match caps.get(2) {
            None => (None, None, None),
            Some(authority) => {
                let authority = authority.as_str();
                let (userinfo, hostport) = match authority.rsplit_once('@') {
                    Some((u, h)) => (Some(u.to_string()), h),
                    None => (None, authority),
                };
                let (host, port) = if let Some(rest) = hostport.strip_prefix('[') {
                    let (h, after) = rest.split_once(']')?;
                    (h.to_string(), after.strip_prefix(':'))
                } else {
                    match hostport.rsplit_once(':') {
                        Some((h, p)) => (h.to_string(), Some(p)),
                        None => (hostport.to_string(), None),
                    }
                };
                let port = match port {
                    None | Some("") => None,
                    Some(p) => Some(p.parse::<u16>().ok()?),
                };
                (userinfo, Some(host), port)
            }
        };
        Some(Uri {
            scheme: scheme.map(|s| s.to_lowercase()),
            userinfo,
            host,
            port,
            path: caps.get(3).map_or("", |m| m.as_str()).to_string(),
            query: caps.get(4).map(|m| m.as_str().to_string()),
            fragment: caps.get(5).map(|m| m.as_str().to_string()),
        })
    }
}

/// `URI.encode_www_form/1`: unreserved characters as they are, spaces as `+`, the rest
/// percent-encoded.
pub fn encode_www_form(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// `URI.encode_query/1` of a map: keys in order (Elixir's small maps are sorted).
pub fn encode_query(params: &BTreeMap<String, String>) -> String {
    params
        .iter()
        .map(|(k, v)| format!("{}={}", encode_www_form(k), encode_www_form(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// `URI.decode_www_form/1`, lenient: a broken escape is kept as it is.
pub fn decode_www_form(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = |b: u8| (b as char).to_digit(16);
                match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                    (Some(h), Some(l)) => {
                        out.push((h * 16 + l) as u8);
                        i += 2;
                    }
                    _ => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `URI.decode_query/1`: the last value of a repeated key wins.
pub fn decode_query(query: &str) -> BTreeMap<String, String> {
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| match pair.split_once('=') {
            Some((k, v)) => (decode_www_form(k), decode_www_form(v)),
            None => (decode_www_form(pair), String::new()),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_like_elixir() {
        let u = Uri::new("http://evil@127.0.0.1:5000/cb?x=1#f").unwrap();
        assert_eq!(u.scheme.as_deref(), Some("http"));
        assert_eq!(u.userinfo.as_deref(), Some("evil"));
        assert_eq!(u.host.as_deref(), Some("127.0.0.1"));
        assert_eq!(u.port, Some(5000));
        assert_eq!(u.path, "/cb");
        assert_eq!(u.query.as_deref(), Some("x=1"));
        assert_eq!(u.fragment.as_deref(), Some("f"));

        let u = Uri::new("http://[::1]:3000/cb").unwrap();
        assert_eq!(u.host.as_deref(), Some("::1"));
        let u = Uri::new("org.yonside.calliope://oauth/callback").unwrap();
        assert_eq!(u.scheme.as_deref(), Some("org.yonside.calliope"));
        assert_eq!(u.host.as_deref(), Some("oauth"));
        assert!(Uri::new("not a uri").is_none());
        assert!(Uri::new("http://x:99999/").is_none());
    }

    #[test]
    fn query_round_trip() {
        let mut m = BTreeMap::new();
        m.insert("state".to_string(), "a b&c~".to_string());
        m.insert("code".to_string(), "x/y".to_string());
        let q = encode_query(&m);
        assert_eq!(q, "code=x%2Fy&state=a+b%26c~");
        assert_eq!(decode_query(&q), m);
        assert_eq!(decode_www_form("%zz%4"), "%zz%4");
    }
}
