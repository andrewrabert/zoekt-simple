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
    /// templates.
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
                _ if zoekt_query::Rune::from(rune).printability()
                    == zoekt_query::Printability::Printable =>
                {
                    quoted.push(rune)
                }
                _ if u32::from(rune) < 0x10000 => {
                    quoted.push_str(&format!("\\u{:04x}", u32::from(rune)))
                }
                _ => quoted.push_str(&format!("\\U{:08x}", u32::from(rune))),
            }
        }
        quoted.push('"');
        quoted
    }
}
