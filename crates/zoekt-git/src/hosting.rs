use std::str::FromStr;

use zoekt_index::{CommitUrlTemplate, FileUrlTemplate, GoUrl, LineFragmentTemplate, RepoUrl};

/// The git hosting sites with known URL layouts (zoekt.web-url-type).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WebUrlType {
    Gitiles,
    Github,
    Cgit,
    Gitweb,
    SourceBazelBuild,
    BitbucketServer,
    BitbucketCloud,
    AzureDevops,
    Gitlab,
    Gitea,
}

/// The hosting site an origin URL points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OriginHost {
    Known(WebUrlType),
    Unknown,
}

/// A repository URL and the link templates of its hosting site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WebTemplates {
    pub(crate) url: RepoUrl,
    pub(crate) commit: CommitUrlTemplate,
    pub(crate) file: FileUrlTemplate,
    pub(crate) line: LineFragmentTemplate,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown URL scheme type {0:?}")]
pub(crate) struct UnknownWebUrlType(String);

/// Template variables passed to URLJoinPath unquoted.
const VERSION: &str = ".Version";
const PATH: &str = ".Path";

impl FromStr for WebUrlType {
    type Err = UnknownWebUrlType;

    fn from_str(kind: &str) -> Result<WebUrlType, UnknownWebUrlType> {
        Ok(match kind {
            "gitiles" => WebUrlType::Gitiles,
            "github" => WebUrlType::Github,
            "cgit" => WebUrlType::Cgit,
            "gitweb" => WebUrlType::Gitweb,
            "source.bazel.build" => WebUrlType::SourceBazelBuild,
            "bitbucket-server" => WebUrlType::BitbucketServer,
            "bitbucket-cloud" => WebUrlType::BitbucketCloud,
            "azuredevops" => WebUrlType::AzureDevops,
            "gitlab" => WebUrlType::Gitlab,
            "gitea" => WebUrlType::Gitea,
            other => return Err(UnknownWebUrlType(other.to_owned())),
        })
    }
}

impl WebUrlType {
    /// The hosting site of an origin URL (Go `SetTemplatesFromOrigin`): hosts
    /// under ".googlesource.com" are gitiles, "github.com" is GitHub.
    pub(crate) fn of_origin(url: &GoUrl) -> OriginHost {
        if url.host().ends_with(".googlesource.com") {
            OriginHost::Known(WebUrlType::Gitiles)
        } else if url.host() == "github.com" {
            OriginHost::Known(WebUrlType::Github)
        } else {
            OriginHost::Unknown
        }
    }

    /// The URL and link templates for a repository at `url` (Go
    /// `setTemplates`). An "ssh+git" URL becomes "https" without user info.
    pub(crate) fn templates(self, url: &GoUrl) -> WebTemplates {
        let url = if url.scheme() == "ssh+git" {
            url.clone().with_scheme("https".to_owned()).without_user()
        } else {
            url.clone()
        };
        let base = url.to_string();

        // {{URLJoinPath "<base>" <elem>...}} with literal elements quoted.
        let join_path = |elems: &[&str]| -> String {
            let mut parts = vec![Self::quote(&base)];
            for elem in elems {
                if *elem == VERSION || *elem == PATH {
                    parts.push((*elem).to_owned());
                } else {
                    parts.push(Self::quote(elem));
                }
            }
            format!("{{{{URLJoinPath {}}}}}", parts.join(" "))
        };

        let (commit, file, line) = match self {
            WebUrlType::Gitiles => (
                join_path(&["+", VERSION]),
                join_path(&["+", VERSION, PATH]),
                "#{{.LineNumber}}".to_owned(),
            ),
            WebUrlType::Github => (
                join_path(&["commit", VERSION]),
                join_path(&["blob", VERSION, PATH]),
                "#L{{.LineNumber}}".to_owned(),
            ),
            WebUrlType::Cgit => (
                join_path(&["commit"]) + "/?id={{.Version}}",
                join_path(&["tree", PATH]) + "/?id={{.Version}}",
                "#n{{.LineNumber}}".to_owned(),
            ),
            WebUrlType::Gitweb => (
                format!("{base};a=commit;h={{{{.Version}}}}"),
                format!("{base};a=blob;f={{{{.Path}}}};hb={{{{.Version}}}}"),
                "#l{{.LineNumber}}".to_owned(),
            ),
            WebUrlType::SourceBazelBuild => (
                format!("{base}/%2B/{{{{.Version}}}}"),
                format!("{base}/%2B/{{{{.Version}}}}:{{{{.Path}}}}"),
                ";l={{.LineNumber}}".to_owned(),
            ),
            WebUrlType::BitbucketServer => (
                join_path(&["commits", VERSION]),
                join_path(&[PATH]) + "?at={{.Version}}",
                "#{{.LineNumber}}".to_owned(),
            ),
            WebUrlType::BitbucketCloud => (
                join_path(&["commits", VERSION]),
                join_path(&["src", VERSION, PATH]),
                "#{{.LineNumber}}".to_owned(),
            ),
            WebUrlType::AzureDevops => (
                join_path(&["commit", VERSION]),
                join_path(&[]) + "?path=/{{.Path}}&version=GC{{.Version}}&_a=contents",
                "&line={{.LineNumber}}&lineEnd={{.LineNumber}}&lineStartColumn=1&lineEndColumn=200"
                    .to_owned(),
            ),
            WebUrlType::Gitlab => (
                join_path(&["-/commit", VERSION]),
                join_path(&["-/blob", VERSION, PATH]),
                "#L{{.LineNumber}}".to_owned(),
            ),
            WebUrlType::Gitea => (
                join_path(&["commit", VERSION]),
                join_path(&["src/commit", VERSION, PATH]) + "?display=source",
                "#L{{.LineNumber}}".to_owned(),
            ),
        };

        WebTemplates {
            url: RepoUrl(base),
            commit: CommitUrlTemplate(commit),
            file: FileUrlTemplate(file),
            line: LineFragmentTemplate(line),
        }
    }

    /// Go `strconv.Quote`, which writes the literals into the stored
    /// templates. Printability of non-ASCII runes approximates
    /// `unicode.IsPrint` without Go's tables.
    fn quote(text: &str) -> String {
        let mut quoted = String::with_capacity(text.len() + 2);
        quoted.push('"');
        for rune in text.chars() {
            match rune {
                '"' => quoted.push_str("\\\""),
                '\\' => quoted.push_str("\\\\"),
                '\u{7}' => quoted.push_str("\\a"),
                '\u{8}' => quoted.push_str("\\b"),
                '\u{c}' => quoted.push_str("\\f"),
                '\n' => quoted.push_str("\\n"),
                '\r' => quoted.push_str("\\r"),
                '\t' => quoted.push_str("\\t"),
                '\u{b}' => quoted.push_str("\\v"),
                ' '..='~' => quoted.push(rune),
                _ if rune < ' ' || rune == '\u{7f}' => {
                    quoted.push_str(&format!("\\x{:02x}", u32::from(rune)))
                }
                _ if Self::is_printable(rune) => quoted.push(rune),
                _ if u32::from(rune) < 0x10000 => {
                    quoted.push_str(&format!("\\u{:04x}", u32::from(rune)))
                }
                _ => quoted.push_str(&format!("\\U{:08x}", u32::from(rune))),
            }
        }
        quoted.push('"');
        quoted
    }

    /// Non-ASCII runes Go's `unicode.IsPrint` accepts, approximated: control,
    /// space, format, private-use and noncharacter code points are not.
    fn is_printable(rune: char) -> bool {
        let code = u32::from(rune);
        !(rune.is_control()
            || rune.is_whitespace()
            || matches!(code, 0xAD | 0x600..=0x605 | 0x61C | 0x6DD | 0x70F | 0x180E | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF | 0xFFF9..=0xFFFB | 0x110BD | 0x1D173..=0x1D17A | 0xE0001 | 0xE0020..=0xE007F)
            || matches!(code, 0xE000..=0xF8FF | 0xF0000..=0xFFFFD | 0x100000..=0x10FFFD)
            || (code & 0xFFFE) == 0xFFFE
            || matches!(code, 0xFDD0..=0xFDEF))
    }
}
