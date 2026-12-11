use std::str::FromStr;

use zoekt_index::{
    CommitUrlTemplate, FileUrlTemplate, GoUrl, GoUrlError, LineFragmentTemplate, RepoName, RepoUrl,
};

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
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct WebTemplates {
    pub(crate) url: RepoUrl,
    pub(crate) commit: CommitUrlTemplate,
    pub(crate) file: FileUrlTemplate,
    pub(crate) line: LineFragmentTemplate,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown URL scheme type {0:?}")]
pub(crate) struct UnknownWebUrlType(String);

/// Why a repository's URL and link templates could not be set; logged.
#[derive(Debug, thiserror::Error)]
pub(crate) enum TemplateError {
    #[error(transparent)]
    WebUrl(GoUrlError),
    #[error(transparent)]
    UnknownType(#[from] UnknownWebUrlType),
    #[error(transparent)]
    OriginUrl(GoUrlError),
    #[error("unknown git hosting site {:?}", .0.to_string())]
    UnknownHost(Box<GoUrl>),
}

/// What an origin remote URL says about its repository. The name is the
/// host plus the path without ".git". googlesource.com hosts get gitiles
/// templates. github.com gets GitHub templates for the path without ".git".
/// Other hosts name the repository but have no templates.
pub(crate) fn origin(url: &GoUrl) -> (Option<RepoName>, Result<WebTemplates, TemplateError>) {
    let trimmed = url.clone().with_path(
        url.path()
            .strip_suffix(".git")
            .unwrap_or(url.path())
            .to_owned(),
    );
    let name = RepoName::try_from(&trimmed).ok();
    let templates = match WebUrlType::of_origin(url) {
        OriginHost::Known(WebUrlType::Github) => Ok(WebUrlType::Github.templates(&trimmed)),
        OriginHost::Known(kind) => Ok(kind.templates(url)),
        OriginHost::Unknown => Err(TemplateError::UnknownHost(Box::new(url.clone()))),
    };
    (name, templates)
}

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

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> GoUrl {
        text.parse().expect("the URL parses")
    }

    #[test]
    fn parses_every_known_web_url_type() {
        let kinds = [
            ("gitiles", WebUrlType::Gitiles),
            ("github", WebUrlType::Github),
            ("cgit", WebUrlType::Cgit),
            ("gitweb", WebUrlType::Gitweb),
            ("source.bazel.build", WebUrlType::SourceBazelBuild),
            ("bitbucket-server", WebUrlType::BitbucketServer),
            ("bitbucket-cloud", WebUrlType::BitbucketCloud),
            ("azuredevops", WebUrlType::AzureDevops),
            ("gitlab", WebUrlType::Gitlab),
            ("gitea", WebUrlType::Gitea),
        ];
        for (text, kind) in kinds {
            assert_eq!(text.parse::<WebUrlType>(), Ok(kind), "{text}");
        }
    }

    #[test]
    fn rejects_unknown_web_url_type_case_sensitively() {
        assert_eq!(
            "GitHub".parse::<WebUrlType>(),
            Err(UnknownWebUrlType("GitHub".to_owned()))
        );
        assert_eq!(
            UnknownWebUrlType("svn".to_owned()).to_string(),
            "unknown URL scheme type \"svn\""
        );
    }

    #[test]
    fn googlesource_subdomain_origin_is_gitiles() {
        assert_eq!(
            WebUrlType::of_origin(&url("https://chromium.googlesource.com/chromium/src")),
            OriginHost::Known(WebUrlType::Gitiles)
        );
    }

    #[test]
    fn bare_googlesource_host_is_unknown() {
        assert_eq!(
            WebUrlType::of_origin(&url("https://googlesource.com/x")),
            OriginHost::Unknown
        );
    }

    #[test]
    fn github_origin_is_github_only_for_the_exact_host() {
        assert_eq!(
            WebUrlType::of_origin(&url("https://github.com/org/repo")),
            OriginHost::Known(WebUrlType::Github)
        );
        assert_eq!(
            WebUrlType::of_origin(&url("https://www.github.com/org/repo")),
            OriginHost::Unknown
        );
        assert_eq!(
            WebUrlType::of_origin(&url("https://gitlab.com/org/repo")),
            OriginHost::Unknown
        );
    }

    #[test]
    fn github_templates_link_commits_and_blobs() {
        let templates = WebUrlType::Github.templates(&url("https://github.com/org/repo"));
        assert_eq!(
            templates,
            WebTemplates {
                url: RepoUrl("https://github.com/org/repo".to_owned()),
                commit: CommitUrlTemplate(
                    "{{URLJoinPath \"https://github.com/org/repo\" \"commit\" .Version}}"
                        .to_owned()
                ),
                file: FileUrlTemplate(
                    "{{URLJoinPath \"https://github.com/org/repo\" \"blob\" .Version .Path}}"
                        .to_owned()
                ),
                line: LineFragmentTemplate("#L{{.LineNumber}}".to_owned()),
            }
        );
    }

    #[test]
    fn ssh_git_url_becomes_https_without_user() {
        let templates = WebUrlType::Gitlab.templates(&url("ssh+git://git@gitlab.com/org/repo"));
        assert_eq!(
            templates.url,
            RepoUrl("https://gitlab.com/org/repo".to_owned())
        );
        assert_eq!(
            templates.commit,
            CommitUrlTemplate(
                "{{URLJoinPath \"https://gitlab.com/org/repo\" \"-/commit\" .Version}}".to_owned()
            )
        );
    }

    #[test]
    fn other_schemes_keep_their_user() {
        let templates = WebUrlType::Github.templates(&url("https://me@github.com/org/repo"));
        assert_eq!(
            templates.url,
            RepoUrl("https://me@github.com/org/repo".to_owned())
        );
    }

    #[test]
    fn templates_follow_each_hosting_site_layout() {
        let base = "https://example.com/r";
        let join = |elems: &str| format!("{{{{URLJoinPath \"{base}\"{elems}}}}}");
        let expected = [
            (
                WebUrlType::Gitiles,
                join(" \"+\" .Version"),
                join(" \"+\" .Version .Path"),
                "#{{.LineNumber}}".to_owned(),
            ),
            (
                WebUrlType::Cgit,
                join(" \"commit\"") + "/?id={{.Version}}",
                join(" \"tree\" .Path") + "/?id={{.Version}}",
                "#n{{.LineNumber}}".to_owned(),
            ),
            (
                WebUrlType::Gitweb,
                format!("{base};a=commit;h={{{{.Version}}}}"),
                format!("{base};a=blob;f={{{{.Path}}}};hb={{{{.Version}}}}"),
                "#l{{.LineNumber}}".to_owned(),
            ),
            (
                WebUrlType::SourceBazelBuild,
                format!("{base}/%2B/{{{{.Version}}}}"),
                format!("{base}/%2B/{{{{.Version}}}}:{{{{.Path}}}}"),
                ";l={{.LineNumber}}".to_owned(),
            ),
            (
                WebUrlType::BitbucketServer,
                join(" \"commits\" .Version"),
                join(" .Path") + "?at={{.Version}}",
                "#{{.LineNumber}}".to_owned(),
            ),
            (
                WebUrlType::BitbucketCloud,
                join(" \"commits\" .Version"),
                join(" \"src\" .Version .Path"),
                "#{{.LineNumber}}".to_owned(),
            ),
            (
                WebUrlType::AzureDevops,
                join(" \"commit\" .Version"),
                join("") + "?path=/{{.Path}}&version=GC{{.Version}}&_a=contents",
                "&line={{.LineNumber}}&lineEnd={{.LineNumber}}&lineStartColumn=1&lineEndColumn=200"
                    .to_owned(),
            ),
            (
                WebUrlType::Gitlab,
                join(" \"-/commit\" .Version"),
                join(" \"-/blob\" .Version .Path"),
                "#L{{.LineNumber}}".to_owned(),
            ),
            (
                WebUrlType::Gitea,
                join(" \"commit\" .Version"),
                join(" \"src/commit\" .Version .Path") + "?display=source",
                "#L{{.LineNumber}}".to_owned(),
            ),
        ];
        for (kind, commit, file, line) in expected {
            assert_eq!(
                kind.templates(&url(base)),
                WebTemplates {
                    url: RepoUrl(base.to_owned()),
                    commit: CommitUrlTemplate(commit),
                    file: FileUrlTemplate(file),
                    line: LineFragmentTemplate(line),
                },
                "{kind:?}"
            );
        }
    }

    #[test]
    fn quote_escapes_quotes_backslashes_and_named_controls() {
        assert_eq!(
            WebUrlType::quote("a\"b\\c\n\t\r\u{7}\u{8}\u{b}\u{c}"),
            "\"a\\\"b\\\\c\\n\\t\\r\\a\\b\\v\\f\""
        );
    }

    #[test]
    fn quote_hex_escapes_other_controls_and_delete() {
        assert_eq!(WebUrlType::quote("\u{1}\u{7f}"), "\"\\x01\\x7f\"");
    }

    #[test]
    fn quote_keeps_printable_unicode() {
        assert_eq!(
            WebUrlType::quote("caf\u{e9} \u{65e5}"),
            "\"caf\u{e9} \u{65e5}\""
        );
    }

    #[test]
    fn quote_escapes_unprintable_unicode_by_width() {
        assert_eq!(WebUrlType::quote("\u{200b}"), "\"\\u200b\"");
        assert_eq!(WebUrlType::quote("\u{e0001}"), "\"\\U000e0001\"");
    }

    #[test]
    fn github_origin_names_the_repository_and_links_without_dot_git() {
        let url: GoUrl = "https://github.com/org/lib.git"
            .parse()
            .expect("the URL parses");
        let (name, templates) = origin(&url);
        assert_eq!(
            name.map(String::from).as_deref(),
            Some("github.com/org/lib")
        );
        let templates = templates.expect("github.com has templates");
        assert_eq!(
            templates.url,
            RepoUrl("https://github.com/org/lib".to_owned())
        );
        assert_eq!(
            templates.line,
            LineFragmentTemplate("#L{{.LineNumber}}".to_owned())
        );
    }

    #[test]
    fn unknown_origin_host_names_the_repository_without_templates() {
        let url: GoUrl = "https://example.com/lib.git"
            .parse()
            .expect("the URL parses");
        let (name, templates) = origin(&url);
        assert_eq!(name.map(String::from).as_deref(), Some("example.com/lib"));
        assert!(matches!(templates, Err(TemplateError::UnknownHost(_))));
    }

    #[test]
    fn origin_without_host_or_path_names_nothing() {
        let url: GoUrl = "mailto:".parse().expect("the URL parses");
        assert!(origin(&url).0.is_none());
    }
}
