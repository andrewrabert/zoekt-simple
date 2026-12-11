//! Go's `net/url` (Go 1.27 with go 1.26 GODEBUG defaults): `url.Parse`,
//! `URL.String`, `ResolveReference`, `JoinPath` and `url.Values`.
//!
//! Go strings may hold any bytes; Rust strings hold UTF-8. Unescaping that
//! yields invalid UTF-8 (e.g. "%FF") keeps the text as lossy UTF-8. Escaping
//! re-derives the raw form from `raw_path`/`raw_fragment` when they still
//! decode to the stored text, so such URLs still print as they were parsed.

mod values;

pub use values::QueryValues;

use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};

/// A parsed URL (Go `url.URL`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GoUrl {
    scheme: String,
    opaque: String,
    user: UrlUser,
    host: String,
    path: String,
    raw_path: String,
    omit_host: EmptyHost,
    force_query: EmptyQuery,
    raw_query: String,
    fragment: String,
    raw_fragment: String,
}

/// A username and optional password (Go `url.Userinfo`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserInfo {
    username: String,
    password: Password,
}

/// Go's `*Userinfo`, nil when the URL has no userinfo.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UrlUser {
    #[default]
    Anonymous,
    User(UserInfo),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Password {
    Unset,
    Set(String),
}

/// Go `OmitHost`: whether an empty authority is left out when printing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum EmptyHost {
    #[default]
    Write,
    Omit,
}

/// Go `ForceQuery`: whether an empty query still prints its '?'.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum EmptyQuery {
    #[default]
    Omit,
    Force,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("parse URL {url:?}")]
pub struct GoUrlError {
    url: String,
    #[source]
    kind: GoUrlErrorKind,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GoUrlErrorKind {
    #[error("missing protocol scheme")]
    MissingProtocolScheme,
    #[error("invalid control character in URL")]
    InvalidControlCharacter,
    #[error("first path segment in URL cannot contain colon")]
    FirstPathSegmentColon,
    #[error("invalid URL escape {0:?}")]
    InvalidEscape(String),
    #[error("invalid character {0:?} in host name")]
    InvalidHostCharacter(String),
    #[error("invalid port {0:?} after host")]
    InvalidPort(String),
    #[error("missing ']' in host")]
    MissingIpv6Bracket,
    #[error("invalid userinfo")]
    InvalidUserinfo,
    #[error("invalid IP-literal")]
    InvalidIpLiteral,
    #[error("invalid host {0:?}")]
    InvalidHost(String),
}

/// Which part of a URL is being escaped (Go's `encoding` modes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Path,
    Host,
    Zone,
    UserPassword,
    QueryComponent,
    Fragment,
}

impl Encoding {
    const UPPER_HEX: &'static [u8; 16] = b"0123456789ABCDEF";

    /// Go `shouldEscape` (the reference implementation behind its table).
    fn should_escape(self, c: u8) -> bool {
        // §2.3 Unreserved characters (alphanum)
        if c.is_ascii_alphanumeric() {
            return false;
        }

        if matches!(self, Encoding::Host | Encoding::Zone)
            && matches!(
                c,
                b'!' | b'$'
                    | b'&'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'='
                    | b':'
                    | b'['
                    | b']'
                    | b'<'
                    | b'>'
                    | b'"'
            )
        {
            return false;
        }

        match c {
            // §2.3 Unreserved characters (mark)
            b'-' | b'_' | b'.' | b'~' => return false,
            // §2.2 Reserved characters (reserved)
            b'$' | b'&' | b'+' | b',' | b'/' | b':' | b';' | b'=' | b'?' | b'@' => match self {
                Encoding::Path => return c == b'?',
                Encoding::UserPassword => return matches!(c, b'@' | b'/' | b'?' | b':'),
                Encoding::QueryComponent => return true,
                Encoding::Fragment => return false,
                Encoding::Host | Encoding::Zone => {}
            },
            _ => {}
        }

        if self == Encoding::Fragment && matches!(c, b'!' | b'(' | b')' | b'*') {
            return false;
        }

        // Everything else must be escaped.
        true
    }

    /// Go `escape`.
    fn escape(self, s: &str) -> String {
        let bytes = s.as_bytes();
        let needs = bytes.iter().any(|&c| self.should_escape(c));
        if !needs {
            return s.to_owned();
        }
        let mut out = Vec::with_capacity(bytes.len() * 3);
        for &c in bytes {
            if c == b' ' && self == Encoding::QueryComponent {
                out.push(b'+');
            } else if self.should_escape(c) {
                out.push(b'%');
                out.push(Self::UPPER_HEX[usize::from(c >> 4)]);
                out.push(Self::UPPER_HEX[usize::from(c & 15)]);
            } else {
                out.push(c);
            }
        }
        // Every byte >= 0x80 was escaped, so the output is ASCII.
        String::from_utf8_lossy(&out).into_owned()
    }

    /// Go `unescape`.
    fn unescape(self, s: &str) -> Result<String, GoUrlErrorKind> {
        let bytes = s.as_bytes();
        let lossy = |b: &[u8]| String::from_utf8_lossy(b).into_owned();

        // Count %, check that they're well-formed.
        let mut n = 0;
        let mut has_plus = false;
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'%' => {
                    n += 1;
                    if i + 2 >= bytes.len()
                        || !bytes[i + 1].is_ascii_hexdigit()
                        || !bytes[i + 2].is_ascii_hexdigit()
                    {
                        let rest = &bytes[i..];
                        return Err(GoUrlErrorKind::InvalidEscape(lossy(
                            &rest[..rest.len().min(3)],
                        )));
                    }
                    let sequence = &bytes[i..i + 3];
                    // RFC 3986: in the host, %-encoding is only for non-ASCII
                    // bytes, except %25 (RFC 6874 zone separator).
                    if self == Encoding::Host && Self::unhex(bytes[i + 1]) < 8 && sequence != b"%25"
                    {
                        return Err(GoUrlErrorKind::InvalidEscape(lossy(sequence)));
                    }
                    if self == Encoding::Zone {
                        let v = Self::unhex(bytes[i + 1]) << 4 | Self::unhex(bytes[i + 2]);
                        if sequence != b"%25" && v != b' ' && Encoding::Host.should_escape(v) {
                            return Err(GoUrlErrorKind::InvalidEscape(lossy(sequence)));
                        }
                    }
                    i += 3;
                }
                b'+' => {
                    has_plus = self == Encoding::QueryComponent;
                    i += 1;
                }
                c => {
                    if matches!(self, Encoding::Host | Encoding::Zone)
                        && c < 0x80
                        && self.should_escape(c)
                    {
                        return Err(GoUrlErrorKind::InvalidHostCharacter(lossy(
                            &bytes[i..i + 1],
                        )));
                    }
                    i += 1;
                }
            }
        }

        if n == 0 && !has_plus {
            return Ok(s.to_owned());
        }

        let unescaped_plus = if self == Encoding::QueryComponent {
            b' '
        } else {
            b'+'
        };
        let mut out = Vec::with_capacity(bytes.len() - 2 * n);
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'%' => {
                    out.push(Self::unhex(bytes[i + 1]) << 4 | Self::unhex(bytes[i + 2]));
                    i += 2;
                }
                b'+' => out.push(unescaped_plus),
                c => out.push(c),
            }
            i += 1;
        }
        Ok(lossy(&out))
    }

    /// Go `unhex`; the byte is a hex digit.
    fn unhex(c: u8) -> u8 {
        9 * (c >> 6) + (c & 15)
    }

    /// Go `validEncoded`: no byte that would need escaping.
    fn valid_encoded(self, s: &str) -> bool {
        s.bytes().all(|c| {
            matches!(
                c,
                b'!' | b'$'
                    | b'&'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'='
                    | b':'
                    | b'@'
                    | b'['
                    | b']'
                    | b'%'
            ) || !self.should_escape(c)
        })
    }
}

impl GoUrl {
    pub fn scheme(&self) -> &str {
        &self.scheme
    }

    /// "host" or "host:port".
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Go `Hostname`: the host without a valid port and without IPv6 brackets.
    pub fn hostname(&self) -> &str {
        let mut host = self.host.as_str();
        if let Some(colon) = host.rfind(':')
            && GoUrl::valid_optional_port(&host[colon..])
        {
            host = &host[..colon];
        }
        if host.len() >= 2 && host.starts_with('[') && host.ends_with(']') {
            host = &host[1..host.len() - 1];
        }
        host
    }

    /// The decoded path.
    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn user(&self) -> &UrlUser {
        &self.user
    }

    pub fn with_scheme(self, scheme: String) -> GoUrl {
        GoUrl { scheme, ..self }
    }

    pub fn with_user(self, user: UserInfo) -> GoUrl {
        GoUrl {
            user: UrlUser::User(user),
            ..self
        }
    }

    pub fn without_user(&self) -> GoUrl {
        GoUrl {
            user: UrlUser::Anonymous,
            ..self.clone()
        }
    }

    /// Sets the decoded path, as Go code assigning `u.Path` does; a stale raw
    /// path is ignored when printing.
    pub fn with_path(self, path: String) -> GoUrl {
        GoUrl { path, ..self }
    }

    pub fn with_raw_query(self, raw_query: String) -> GoUrl {
        GoUrl { raw_query, ..self }
    }

    /// Go `ResolveReference` (RFC 3986 §5.2).
    pub fn resolve_reference(&self, reference: &GoUrl) -> GoUrl {
        let mut url = reference.clone();
        if reference.scheme.is_empty() {
            url.scheme = self.scheme.clone();
        }
        if !reference.scheme.is_empty()
            || !reference.host.is_empty()
            || reference.user != UrlUser::Anonymous
        {
            // The "absoluteURI" or "net_path" cases; the path is validly escaped.
            let _ = url.set_path(&GoUrl::resolve_path(&reference.escaped_path(), ""));
            return url;
        }
        if !reference.opaque.is_empty() {
            url.user = UrlUser::Anonymous;
            url.host.clear();
            url.path.clear();
            return url;
        }
        if reference.path.is_empty()
            && reference.force_query == EmptyQuery::Omit
            && reference.raw_query.is_empty()
        {
            url.raw_query = self.raw_query.clone();
            if reference.fragment.is_empty() {
                url.fragment = self.fragment.clone();
                url.raw_fragment = self.raw_fragment.clone();
            }
        }
        if reference.path.is_empty() && !self.opaque.is_empty() {
            url.opaque = self.opaque.clone();
            url.user = UrlUser::Anonymous;
            url.host.clear();
            url.path.clear();
            return url;
        }
        // The "abs_path" or "rel_path" cases.
        url.host = self.host.clone();
        url.user = self.user.clone();
        let _ = url.set_path(&GoUrl::resolve_path(
            &self.escaped_path(),
            &reference.escaped_path(),
        ));
        url
    }

    /// Go `URL.Parse`: parses `reference` in the context of this URL.
    pub fn parse_relative(&self, reference: &str) -> Result<GoUrl, GoUrlError> {
        let reference: GoUrl = reference.parse()?;
        Ok(self.resolve_reference(&reference))
    }

    /// Go `URL.JoinPath` (via `url.JoinPath`): joins escaped path elements
    /// and cleans the result, keeping one trailing slash.
    pub(crate) fn join_path(&self, elems: &[&str]) -> Result<GoUrl, GoUrlError> {
        let mut all: Vec<String> = Vec::with_capacity(elems.len() + 1);
        all.push(self.escaped_path());
        all.extend(elems.iter().map(|elem| (*elem).to_owned()));

        let path = if all[0].starts_with('/') {
            GoUrl::join_segments(&all.iter().map(String::as_str).collect::<Vec<_>>())
        } else {
            // Return a relative path if the URL is relative, but without ../ elements.
            all[0].insert(0, '/');
            GoUrl::join_segments(&all.iter().map(String::as_str).collect::<Vec<_>>())[1..]
                .to_owned()
        };
        let mut path = path;
        // path.Join removes trailing slashes; preserve at least one.
        if all.last().is_some_and(|last| last.ends_with('/')) && !path.ends_with('/') {
            path.push('/');
        }

        let mut url = self.clone();
        url.set_path(&path).map_err(|kind| GoUrlError {
            url: path.clone(),
            kind,
        })?;
        Ok(url)
    }

    /// Go `path.Join`: joins non-empty elements with '/' and cleans the result.
    pub(crate) fn join_segments(elems: &[&str]) -> String {
        if elems.iter().all(|elem| elem.is_empty()) {
            return String::new();
        }
        let mut joined = String::new();
        for elem in elems {
            if !joined.is_empty() || !elem.is_empty() {
                if !joined.is_empty() {
                    joined.push('/');
                }
                joined.push_str(elem);
            }
        }
        GoUrl::clean_path(&joined)
    }

    /// Go `path.Clean`.
    fn clean_path(path: &str) -> String {
        if path.is_empty() {
            return ".".to_owned();
        }
        let p = path.as_bytes();
        let n = p.len();
        let rooted = p[0] == b'/';

        // Go's lazybuf: out[..w] is the result; bytes past w stay readable.
        let mut out = vec![0u8; n];
        let mut w = 0;
        let (mut r, mut dotdot) = (0, 0);
        if rooted {
            out[w] = b'/';
            w += 1;
            r = 1;
            dotdot = 1;
        }

        while r < n {
            if p[r] == b'/' {
                // Empty path element.
                r += 1;
            } else if p[r] == b'.' && (r + 1 == n || p[r + 1] == b'/') {
                // . element
                r += 1;
            } else if p[r] == b'.' && p[r + 1] == b'.' && (r + 2 == n || p[r + 2] == b'/') {
                // .. element: remove to last /
                r += 2;
                if w > dotdot {
                    // Can backtrack.
                    w -= 1;
                    while w > dotdot && out[w] != b'/' {
                        w -= 1;
                    }
                } else if !rooted {
                    // Cannot backtrack, but not rooted, so append .. element.
                    if w > 0 {
                        out[w] = b'/';
                        w += 1;
                    }
                    out[w] = b'.';
                    out[w + 1] = b'.';
                    w += 2;
                    dotdot = w;
                }
            } else {
                // Real path element; add a slash if needed.
                if (rooted && w != 1) || (!rooted && w != 0) {
                    out[w] = b'/';
                    w += 1;
                }
                while r < n && p[r] != b'/' {
                    out[w] = p[r];
                    w += 1;
                    r += 1;
                }
            }
        }

        if w == 0 {
            return ".".to_owned();
        }
        String::from_utf8_lossy(&out[..w]).into_owned()
    }

    /// Go `getScheme`: splits off a leading "scheme:".
    fn split_scheme(raw: &str) -> Result<(&str, &str), GoUrlErrorKind> {
        for (i, c) in raw.bytes().enumerate() {
            match c {
                b'a'..=b'z' | b'A'..=b'Z' => {}
                b'0'..=b'9' | b'+' | b'-' | b'.' => {
                    if i == 0 {
                        return Ok(("", raw));
                    }
                }
                b':' => {
                    if i == 0 {
                        return Err(GoUrlErrorKind::MissingProtocolScheme);
                    }
                    return Ok((&raw[..i], &raw[i + 1..]));
                }
                // An invalid character, so there is no valid scheme.
                _ => return Ok(("", raw)),
            }
        }
        Ok(("", raw))
    }

    /// Go `parse(rawURL, false)`: a URL without its fragment.
    fn parse_reference(raw: &str) -> Result<GoUrl, GoUrlErrorKind> {
        if raw.bytes().any(|b| b < b' ' || b == 0x7f) {
            return Err(GoUrlErrorKind::InvalidControlCharacter);
        }

        let mut url = GoUrl::default();

        if raw == "*" {
            url.path = "*".to_owned();
            return Ok(url);
        }

        // Split off a possible leading "http:", "mailto:", etc.
        let (scheme, mut rest) = GoUrl::split_scheme(raw)?;
        url.scheme = scheme.to_ascii_lowercase();

        if rest.ends_with('?') && rest.matches('?').count() == 1 {
            url.force_query = EmptyQuery::Force;
            rest = &rest[..rest.len() - 1];
        } else if let Some((before, query)) = rest.split_once('?') {
            url.raw_query = query.to_owned();
            rest = before;
        }

        if !rest.starts_with('/') {
            if !url.scheme.is_empty() {
                // Rootless paths per RFC 3986 are opaque.
                url.opaque = rest.to_owned();
                return Ok(url);
            }
            // The first segment of a relative path cannot contain a colon.
            let segment = rest.split_once('/').map_or(rest, |(segment, _)| segment);
            if segment.contains(':') {
                return Err(GoUrlErrorKind::FirstPathSegmentColon);
            }
        }

        if (!url.scheme.is_empty() || !rest.starts_with("///")) && rest.starts_with("//") {
            let mut authority = &rest[2..];
            rest = "";
            if let Some(i) = authority.find('/') {
                rest = &authority[i..];
                authority = &authority[..i];
            }
            let (user, host) = GoUrl::parse_authority(&url.scheme, authority)?;
            url.user = user;
            url.host = host;
        } else if !url.scheme.is_empty() && rest.starts_with('/') {
            // An empty host (authority); see golang.org/issue/46059.
            url.omit_host = EmptyHost::Omit;
        }

        url.set_path(rest)?;
        Ok(url)
    }

    /// Go `parseAuthority`.
    fn parse_authority(scheme: &str, authority: &str) -> Result<(UrlUser, String), GoUrlErrorKind> {
        let at = authority.rfind('@');
        let host = match at {
            Some(i) => GoUrl::parse_host(scheme, &authority[i + 1..])?,
            None => GoUrl::parse_host(scheme, authority)?,
        };
        let Some(i) = at else {
            return Ok((UrlUser::Anonymous, host));
        };
        let userinfo = &authority[..i];
        if !GoUrl::valid_userinfo(userinfo) {
            return Err(GoUrlErrorKind::InvalidUserinfo);
        }
        let user = match userinfo.split_once(':') {
            None => UserInfo {
                username: Encoding::UserPassword.unescape(userinfo)?,
                password: Password::Unset,
            },
            Some((username, password)) => UserInfo {
                username: Encoding::UserPassword.unescape(username)?,
                password: Password::Set(Encoding::UserPassword.unescape(password)?),
            },
        };
        Ok((UrlUser::User(user), host))
    }

    /// Go `parseHost`: host[:port], with IP-literal rules.
    fn parse_host(scheme: &str, host: &str) -> Result<String, GoUrlErrorKind> {
        match host.rfind('[') {
            Some(open) if open > 0 => return Err(GoUrlErrorKind::InvalidIpLiteral),
            Some(_) => {
                // An IP-Literal (RFC 3986 and RFC 6874), e.g. "[fe80::1%25en0]:80".
                let Some(close) = host.rfind(']') else {
                    return Err(GoUrlErrorKind::MissingIpv6Bracket);
                };
                let colon_port = &host[close + 1..];
                if !GoUrl::valid_optional_port(colon_port) {
                    return Err(GoUrlErrorKind::InvalidPort(colon_port.to_owned()));
                }
                let unescaped_colon_port = Encoding::Host.unescape(colon_port)?;

                let hostname = &host[1..close];
                // %25 introduces the zone identifier, which may use any
                // %-encoding, unlike the host.
                let unescaped_hostname = match hostname.find("%25") {
                    Some(zone) => {
                        Encoding::Host.unescape(&hostname[..zone])?
                            + &Encoding::Zone.unescape(&hostname[zone..])?
                    }
                    None => Encoding::Host.unescape(hostname)?,
                };

                // Only a valid IPv6 address may be bracketed.
                GoUrl::check_ipv6_literal(&unescaped_hostname)?;
                return Ok(format!("[{unescaped_hostname}]{unescaped_colon_port}"));
            }
            None => {
                if let Some(first) = host.find(':') {
                    let last = host.rfind(':').unwrap_or(first);
                    // Colons in the host are only strict for http and https
                    // (GODEBUG urlstrictcolons=1, the go 1.26 default).
                    let colon = if last != first && scheme != "http" && scheme != "https" {
                        last
                    } else {
                        first
                    };
                    let colon_port = &host[colon..];
                    if !GoUrl::valid_optional_port(colon_port) {
                        return Err(GoUrlErrorKind::InvalidPort(colon_port.to_owned()));
                    }
                }
            }
        }
        Encoding::Host.unescape(host)
    }

    /// Go's `netip.ParseAddr` check on a bracketed host: an IPv6 address
    /// (optionally with a non-empty zone), not an IPv4 one.
    fn check_ipv6_literal(hostname: &str) -> Result<(), GoUrlErrorKind> {
        let invalid = || GoUrlErrorKind::InvalidHost(hostname.to_owned());
        if hostname.contains(':') {
            let address = match hostname.split_once('%') {
                Some((_, "")) => return Err(invalid()),
                Some((address, _)) => address,
                None => hostname,
            };
            address
                .parse::<Ipv6Addr>()
                .map(|_| ())
                .map_err(|_| invalid())
        } else if hostname.parse::<Ipv4Addr>().is_ok() {
            Err(GoUrlErrorKind::InvalidIpLiteral)
        } else {
            Err(invalid())
        }
    }

    /// Go `validUserinfo` (RFC 3986 §3.2.1, plus '@').
    fn valid_userinfo(s: &str) -> bool {
        s.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(
                    c,
                    '-' | '.'
                        | '_'
                        | ':'
                        | '~'
                        | '!'
                        | '$'
                        | '&'
                        | '\''
                        | '('
                        | ')'
                        | '*'
                        | '+'
                        | ','
                        | ';'
                        | '='
                        | '%'
                        | '@'
                )
        })
    }

    /// Go `validOptionalPort`: empty, or ':' followed by digits.
    fn valid_optional_port(port: &str) -> bool {
        port.is_empty()
            || port
                .strip_prefix(':')
                .is_some_and(|digits| digits.bytes().all(|b| b.is_ascii_digit()))
    }

    /// Go `setPath`: stores the decoded path, keeping the escaped form only
    /// when it differs from the default encoding. Unchanged on error.
    fn set_path(&mut self, escaped: &str) -> Result<(), GoUrlErrorKind> {
        let path = Encoding::Path.unescape(escaped)?;
        self.raw_path = if Encoding::Path.escape(&path) == escaped {
            String::new()
        } else {
            escaped.to_owned()
        };
        self.path = path;
        Ok(())
    }

    /// Go `EscapedPath`.
    fn escaped_path(&self) -> String {
        if !self.raw_path.is_empty()
            && Encoding::Path.valid_encoded(&self.raw_path)
            && Encoding::Path
                .unescape(&self.raw_path)
                .is_ok_and(|path| path == self.path)
        {
            return self.raw_path.clone();
        }
        if self.path == "*" {
            // Don't escape (Go issue 11202).
            return "*".to_owned();
        }
        Encoding::Path.escape(&self.path)
    }

    /// Go `setFragment`.
    fn set_fragment(&mut self, escaped: &str) -> Result<(), GoUrlErrorKind> {
        let fragment = Encoding::Fragment.unescape(escaped)?;
        self.raw_fragment = if Encoding::Fragment.escape(&fragment) == escaped {
            String::new()
        } else {
            escaped.to_owned()
        };
        self.fragment = fragment;
        Ok(())
    }

    /// Go `EscapedFragment`.
    fn escaped_fragment(&self) -> String {
        if !self.raw_fragment.is_empty()
            && Encoding::Fragment.valid_encoded(&self.raw_fragment)
            && Encoding::Fragment
                .unescape(&self.raw_fragment)
                .is_ok_and(|fragment| fragment == self.fragment)
        {
            return self.raw_fragment.clone();
        }
        Encoding::Fragment.escape(&self.fragment)
    }

    /// Go `resolvePath`: applies dot segments of `reference` to `base`.
    fn resolve_path(base: &str, reference: &str) -> String {
        let full = if reference.is_empty() {
            base.to_owned()
        } else if !reference.starts_with('/') {
            let keep = base.rfind('/').map_or(0, |i| i + 1);
            format!("{}{reference}", &base[..keep])
        } else {
            reference.to_owned()
        };
        if full.is_empty() {
            return String::new();
        }

        let mut dst: Vec<u8> = Vec::with_capacity(full.len() + 1);
        dst.push(b'/');
        let mut remaining = full.as_str();
        let mut first = true;
        let last = loop {
            let (elem, more) = match remaining.split_once('/') {
                Some((head, tail)) => {
                    remaining = tail;
                    (head, true)
                }
                None => (remaining, false),
            };
            match elem {
                "." => first = false,
                ".." => {
                    match dst[1..].iter().rposition(|&b| b == b'/') {
                        Some(i) => dst.truncate(i + 1),
                        None => dst.truncate(1),
                    }
                    first = dst.len() == 1;
                }
                _ => {
                    if !first {
                        dst.push(b'/');
                    }
                    dst.extend_from_slice(elem.as_bytes());
                    first = false;
                }
            }
            if !more {
                break elem;
            }
        };

        if last == "." || last == ".." {
            dst.push(b'/');
        }

        // We wrote an initial '/', but we don't want two.
        let start = if dst.len() > 1 && dst[1] == b'/' {
            1
        } else {
            0
        };
        String::from_utf8_lossy(&dst[start..]).into_owned()
    }
}

impl GoUrlError {
    /// The URL text that failed to parse.
    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    pub(crate) fn kind(&self) -> &GoUrlErrorKind {
        &self.kind
    }
}

impl GoUrlErrorKind {
    /// The error text Go's net/url gives for this error.
    pub(crate) fn go_text(&self) -> String {
        match self {
            GoUrlErrorKind::InvalidControlCharacter => {
                "net/url: invalid control character in URL".to_owned()
            }
            GoUrlErrorKind::InvalidUserinfo => "net/url: invalid userinfo".to_owned(),
            GoUrlErrorKind::InvalidHost(host) => {
                format!("invalid host: ParseAddr({host:?}): invalid IP address")
            }
            other => other.to_string(),
        }
    }
}

impl UserInfo {
    /// Go `url.UserPassword`.
    pub fn new(username: String, password: String) -> UserInfo {
        UserInfo {
            username,
            password: Password::Set(password),
        }
    }

    pub fn username(&self) -> &str {
        &self.username
    }

    pub fn password(&self) -> &Password {
        &self.password
    }
}

impl fmt::Display for UserInfo {
    /// Go `Userinfo.String`: "username[:password]", escaped.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&Encoding::UserPassword.escape(&self.username))?;
        if let Password::Set(password) = &self.password {
            write!(f, ":{}", Encoding::UserPassword.escape(password))?;
        }
        Ok(())
    }
}

impl std::str::FromStr for GoUrl {
    type Err = GoUrlError;

    /// Go `url.Parse`.
    fn from_str(raw: &str) -> Result<GoUrl, GoUrlError> {
        let (reference, fragment) = raw.split_once('#').unwrap_or((raw, ""));
        let mut url = GoUrl::parse_reference(reference).map_err(|kind| GoUrlError {
            url: reference.to_owned(),
            kind,
        })?;
        if fragment.is_empty() {
            return Ok(url);
        }
        url.set_fragment(fragment).map_err(|kind| GoUrlError {
            url: raw.to_owned(),
            kind,
        })?;
        Ok(url)
    }
}

impl fmt::Display for GoUrl {
    /// Go `URL.String`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut buf = String::new();
        let has_user = self.user != UrlUser::Anonymous;

        if !self.scheme.is_empty() {
            buf.push_str(&self.scheme);
            buf.push(':');
        }
        if !self.opaque.is_empty() {
            buf.push_str(&self.opaque);
        } else {
            let omit_empty_host =
                self.omit_host == EmptyHost::Omit && self.host.is_empty() && !has_user;
            if (!self.scheme.is_empty() || !self.host.is_empty() || has_user) && !omit_empty_host {
                if !self.host.is_empty() || !self.path.is_empty() || has_user {
                    buf.push_str("//");
                }
                if let UrlUser::User(user) = &self.user {
                    buf.push_str(&user.to_string());
                    buf.push('@');
                }
                if !self.host.is_empty() {
                    buf.push_str(&Encoding::Host.escape(&self.host));
                }
            }
            let mut path = self.escaped_path();
            if omit_empty_host && path.starts_with("//") {
                // Escape the first '/' so re-parsing doesn't see an authority.
                buf.push_str("%2F");
                path.remove(0);
            }
            if !path.is_empty() && !path.starts_with('/') && !self.host.is_empty() {
                buf.push('/');
            }
            if buf.is_empty() {
                // RFC 3986 §4.2: a first segment with a colon needs "./".
                let segment = path
                    .split_once('/')
                    .map_or(path.as_str(), |(segment, _)| segment);
                if segment.contains(':') {
                    buf.push_str("./");
                }
            }
            buf.push_str(&path);
        }
        if self.force_query == EmptyQuery::Force || !self.raw_query.is_empty() {
            buf.push('?');
            buf.push_str(&self.raw_query);
        }
        if !self.fragment.is_empty() {
            buf.push('#');
            buf.push_str(&self.escaped_fragment());
        }
        f.write_str(&buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(raw: &str) -> GoUrl {
        raw.parse().unwrap_or_else(|err| panic!("{raw:?}: {err}"))
    }

    fn parse_error(raw: &str) -> GoUrlErrorKind {
        raw.parse::<GoUrl>().unwrap_err().kind
    }

    #[test]
    fn parses_url_components() {
        let url = parse("http://u:p%40@h:8080/a%20b?x=1#a%20b");
        assert_eq!(url.scheme(), "http");
        assert_eq!(url.host(), "h:8080");
        assert_eq!(url.hostname(), "h");
        assert_eq!(url.path(), "/a b");
        assert_eq!(url.raw_query, "x=1");
        assert_eq!(url.fragment, "a b");
        assert_eq!(
            url.user(),
            &UrlUser::User(UserInfo {
                username: "u".to_owned(),
                password: Password::Set("p@".to_owned()),
            })
        );
    }

    #[test]
    fn prints_parsed_urls_as_go_does() {
        for (raw, printed) in [
            (
                "http://u:p%40@h/a%20b?x=1#a%20b",
                "http://u:p%40@h/a%20b?x=1#a%20b",
            ),
            ("file:///tmp/x", "file:///tmp/x"),
            ("http:/x", "http:/x"),
            ("http://h/p?", "http://h/p?"),
            ("mailto:x@y", "mailto:x@y"),
            ("*", "*"),
            (
                "http://[fe80::1%25en0]:8080/",
                "http://[fe80::1%25en0]:8080/",
            ),
            ("ssh://a:b:80/x", "ssh://a:b:80/x"),
            ("//host/p", "//host/p"),
            ("/a/b?q#f", "/a/b?q#f"),
            ("http://h/a%2Fb", "http://h/a%2Fb"),
            ("HTTP://H/x", "http://H/x"),
            ("http://h", "http://h"),
            ("a/b:c", "a/b:c"),
            ("http://h/#frag!()*", "http://h/#frag!()*"),
            ("http:%2F%2Fx", "http:%2F%2Fx"),
            ("http://h?%zz", "http://h?%zz"),
        ] {
            assert_eq!(parse(raw).to_string(), printed, "{raw:?}");
        }
    }

    #[test]
    fn keeps_raw_path_only_when_it_differs_from_default_escaping() {
        let escaped_slash = parse("http://h/a%2Fb");
        assert_eq!(escaped_slash.path(), "/a/b");
        assert_eq!(escaped_slash.raw_path, "/a%2Fb");
        assert_eq!(parse("http://h/a%20b").raw_path, "");
    }

    #[test]
    fn rootless_path_after_scheme_is_opaque() {
        let url = parse("mailto:x@y");
        assert_eq!(url.opaque, "x@y");
        assert_eq!(url.path(), "");
        assert_eq!(url.host(), "");
    }

    #[test]
    fn hostname_strips_port_and_ipv6_brackets() {
        assert_eq!(
            parse("http://[fe80::1%25en0]:8080/").hostname(),
            "fe80::1%en0"
        );
        assert_eq!(parse("http://[::1]/").hostname(), "::1");
        assert_eq!(parse("http://h:/").hostname(), "h");
        assert_eq!(parse("ssh://a:b:80/x").hostname(), "a:b");
    }

    #[test]
    fn colons_in_host_are_strict_only_for_http_and_https() {
        assert_eq!(
            parse_error("http://a:b:80"),
            GoUrlErrorKind::InvalidPort(":b:80".to_owned())
        );
        assert_eq!(
            parse_error("https://a:b:80"),
            GoUrlErrorKind::InvalidPort(":b:80".to_owned())
        );
        assert_eq!(parse("ssh://a:b:80/x").host(), "a:b:80");
    }

    #[test]
    fn rejects_malformed_urls_with_go_error_kinds() {
        for (raw, kind) in [
            ("://x", GoUrlErrorKind::MissingProtocolScheme),
            ("1a:b", GoUrlErrorKind::FirstPathSegmentColon),
            ("http://a\x01", GoUrlErrorKind::InvalidControlCharacter),
            ("http://a\x7f", GoUrlErrorKind::InvalidControlCharacter),
            (
                "http://host:abc",
                GoUrlErrorKind::InvalidPort(":abc".to_owned()),
            ),
            ("http://[::1", GoUrlErrorKind::MissingIpv6Bracket),
            ("http://a[::1]", GoUrlErrorKind::InvalidIpLiteral),
            ("http://[1.2.3.4]", GoUrlErrorKind::InvalidIpLiteral),
            ("http://[zz]", GoUrlErrorKind::InvalidHost("zz".to_owned())),
            (
                "http://[fe80::1%25]/",
                GoUrlErrorKind::InvalidHost("fe80::1%".to_owned()),
            ),
            ("http://us er@host", GoUrlErrorKind::InvalidUserinfo),
            (
                "http://host/%zz",
                GoUrlErrorKind::InvalidEscape("%zz".to_owned()),
            ),
            (
                "http://host/%4",
                GoUrlErrorKind::InvalidEscape("%4".to_owned()),
            ),
            (
                "http://ho st",
                GoUrlErrorKind::InvalidHostCharacter(" ".to_owned()),
            ),
            (
                "http://h/#%zz",
                GoUrlErrorKind::InvalidEscape("%zz".to_owned()),
            ),
            (
                "http://h%41/",
                GoUrlErrorKind::InvalidEscape("%41".to_owned()),
            ),
        ] {
            assert_eq!(parse_error(raw), kind, "{raw:?}");
        }
    }

    #[test]
    fn error_names_reference_without_fragment_unless_fragment_failed() {
        let host_error = "http://ho st#frag".parse::<GoUrl>().unwrap_err();
        assert_eq!(host_error.url(), "http://ho st");
        let fragment_error = "http://h/#%zz".parse::<GoUrl>().unwrap_err();
        assert_eq!(fragment_error.url(), "http://h/#%zz");
        assert_eq!(fragment_error.to_string(), "parse URL \"http://h/#%zz\"");
    }

    #[test]
    fn go_error_text_matches_net_url_messages() {
        assert_eq!(
            GoUrlErrorKind::InvalidControlCharacter.go_text(),
            "net/url: invalid control character in URL"
        );
        assert_eq!(
            GoUrlErrorKind::InvalidUserinfo.go_text(),
            "net/url: invalid userinfo"
        );
        assert_eq!(
            GoUrlErrorKind::MissingProtocolScheme.go_text(),
            "missing protocol scheme"
        );
        assert_eq!(
            GoUrlErrorKind::InvalidPort(":abc".to_owned()).go_text(),
            "invalid port \":abc\" after host"
        );
        assert_eq!(
            GoUrlErrorKind::InvalidEscape("%zz".to_owned()).go_text(),
            "invalid URL escape \"%zz\""
        );
    }

    #[test]
    fn resolves_rfc_3986_reference_examples() {
        let base = parse("http://a/b/c/d;p?q");
        for (reference, resolved) in [
            ("g", "http://a/b/c/g"),
            ("./g", "http://a/b/c/g"),
            ("g/", "http://a/b/c/g/"),
            ("/g", "http://a/g"),
            ("//g", "http://g"),
            ("?y", "http://a/b/c/d;p?y"),
            ("g?y", "http://a/b/c/g?y"),
            ("#s", "http://a/b/c/d;p?q#s"),
            ("g#s", "http://a/b/c/g#s"),
            ("", "http://a/b/c/d;p?q"),
            (".", "http://a/b/c/"),
            ("./", "http://a/b/c/"),
            ("..", "http://a/b/"),
            ("../", "http://a/b/"),
            ("../g", "http://a/b/g"),
            ("../..", "http://a/"),
            ("../../g", "http://a/g"),
            ("../../../g", "http://a/g"),
            ("/./g", "http://a/g"),
            ("g.", "http://a/b/c/g."),
            ("..g", "http://a/b/c/..g"),
            ("./../g", "http://a/b/g"),
            ("g/./h", "http://a/b/c/g/h"),
            ("g/../h", "http://a/b/c/h"),
            ("mailto:x", "mailto:x"),
        ] {
            assert_eq!(
                base.parse_relative(reference).unwrap().to_string(),
                resolved,
                "{reference:?}"
            );
        }
    }

    #[test]
    fn parse_relative_propagates_reference_parse_errors() {
        let base = parse("http://a/b");
        assert_eq!(
            base.parse_relative("http://ho st").unwrap_err().kind(),
            &GoUrlErrorKind::InvalidHostCharacter(" ".to_owned())
        );
    }

    #[test]
    fn join_path_appends_escaped_elements_and_cleans() {
        let join = |base: &str, elems: &[&str]| parse(base).join_path(elems).unwrap().to_string();
        assert_eq!(join("https://h/a", &["b", "c/"]), "https://h/a/b/c/");
        assert_eq!(join("https://h/a/", &["../x"]), "https://h/x");
        assert_eq!(join("a/b", &[".."]), "a");
        assert_eq!(join("https://h", &["x y", "z"]), "https://h/x%20y/z");
        assert_eq!(join("https://h/a", &["b%2Fc"]), "https://h/a/b%2Fc");
    }

    #[test]
    fn join_path_rejects_invalid_escape_in_element() {
        let err = parse("https://h/a").join_path(&["%zz"]).unwrap_err();
        assert_eq!(err.kind(), &GoUrlErrorKind::InvalidEscape("%zz".to_owned()));
        assert_eq!(err.url(), "/a/%zz");
    }

    #[test]
    fn join_segments_skips_empty_elements_and_cleans() {
        assert_eq!(GoUrl::join_segments(&["", ""]), "");
        assert_eq!(GoUrl::join_segments(&["a", "", "b"]), "a/b");
        assert_eq!(GoUrl::join_segments(&["host", "/path/"]), "host/path");
        assert_eq!(GoUrl::join_segments(&["", "/x"]), "/x");
    }

    #[test]
    fn clean_path_follows_go_path_clean() {
        for (path, cleaned) in [
            ("", "."),
            ("./", "."),
            ("a/../../b", "../b"),
            ("/../a", "/a"),
            ("a//b/./c/", "a/b/c"),
            ("/", "/"),
            ("../../x", "../../x"),
            ("a/b/..", "a"),
        ] {
            assert_eq!(GoUrl::clean_path(path), cleaned, "{path:?}");
        }
    }

    #[test]
    fn builders_replace_single_components() {
        let url = parse("http://user@h/old?x")
            .with_scheme("https".to_owned())
            .with_path("/new path".to_owned())
            .with_raw_query("y=2".to_owned());
        assert_eq!(url.to_string(), "https://user@h/new%20path?y=2");
        assert_eq!(url.without_user().to_string(), "https://h/new%20path?y=2");
        let with_user = url.with_user(UserInfo::new("me".to_owned(), "secret".to_owned()));
        assert_eq!(with_user.to_string(), "https://me:secret@h/new%20path?y=2");
    }

    #[test]
    fn with_path_ignores_stale_raw_path() {
        let url = parse("http://h/a%2Fb").with_path("/c".to_owned());
        assert_eq!(url.to_string(), "http://h/c");
    }

    #[test]
    fn userinfo_escapes_reserved_characters() {
        let user = UserInfo::new("a b".to_owned(), "c:d/@?".to_owned());
        assert_eq!(user.to_string(), "a%20b:c%3Ad%2F%40%3F");
        assert_eq!(user.username(), "a b");
        assert_eq!(user.password(), &Password::Set("c:d/@?".to_owned()));
    }

    #[test]
    fn username_without_password_prints_no_colon() {
        let url = parse("ssh://git@host/repo");
        assert_eq!(
            url.user(),
            &UrlUser::User(UserInfo {
                username: "git".to_owned(),
                password: Password::Unset,
            })
        );
        assert_eq!(url.to_string(), "ssh://git@host/repo");
    }

    #[test]
    fn first_segment_with_colon_is_prefixed_when_printed() {
        let url = GoUrl::default().with_path("a:b/c".to_owned());
        assert_eq!(url.to_string(), "./a:b/c");
    }

    #[test]
    fn empty_host_path_starting_with_double_slash_escapes_first_slash() {
        let url = parse("http:/x").with_path("//y".to_owned());
        assert_eq!(url.to_string(), "http:%2F/y");
    }
}
