//! go-enry data/documentation.go: DocumentationMatchers (Go RE2 patterns converted to
//! Rust syntax with ASCII Perl classes).
// Transcribed from github.com/go-enry/go-enry/v2 v2.9.6 (Linguist commit
// 537297cdae3ab05f8d5dd1c03627a5bd73707b19). Do not edit by hand.

use std::sync::LazyLock;

use regex::Regex;

pub(crate) static DOCUMENTATION_MATCHERS: [LazyLock<Regex>; 18] = [
    LazyLock::new(|| Regex::new(r"^[Dd]ocs?/").expect("valid go-enry pattern")),
    LazyLock::new(|| Regex::new(r"(^|/)[Dd]ocumentation/").expect("valid go-enry pattern")),
    LazyLock::new(|| Regex::new(r"(^|/)[Gg]roovydoc/").expect("valid go-enry pattern")),
    LazyLock::new(|| Regex::new(r"(^|/)[Jj]avadoc/").expect("valid go-enry pattern")),
    LazyLock::new(|| Regex::new(r"^[Mm]an/").expect("valid go-enry pattern")),
    LazyLock::new(|| Regex::new(r"^[Ee]xamples/").expect("valid go-enry pattern")),
    LazyLock::new(|| Regex::new(r"^[Dd]emos?/").expect("valid go-enry pattern")),
    LazyLock::new(|| Regex::new(r"(^|/)inst/doc/").expect("valid go-enry pattern")),
    LazyLock::new(|| {
        Regex::new(r"(^|/)CITATION(\.cff|(S)?(\.(bib|md))?)$").expect("valid go-enry pattern")
    }),
    LazyLock::new(|| Regex::new(r"(^|/)CHANGE(S|LOG)?(\.|$)").expect("valid go-enry pattern")),
    LazyLock::new(|| Regex::new(r"(^|/)CONTRIBUTING(\.|$)").expect("valid go-enry pattern")),
    LazyLock::new(|| Regex::new(r"(^|/)COPYING(\.|$)").expect("valid go-enry pattern")),
    LazyLock::new(|| Regex::new(r"(^|/)INSTALL(\.|$)").expect("valid go-enry pattern")),
    LazyLock::new(|| Regex::new(r"(^|/)LICEN[CS]E(\.|$)").expect("valid go-enry pattern")),
    LazyLock::new(|| Regex::new(r"(^|/)[Ll]icen[cs]e(\.|$)").expect("valid go-enry pattern")),
    LazyLock::new(|| Regex::new(r"(^|/)README(\.|$)").expect("valid go-enry pattern")),
    LazyLock::new(|| Regex::new(r"(^|/)[Rr]eadme(\.|$)").expect("valid go-enry pattern")),
    LazyLock::new(|| Regex::new(r"^[Ss]amples?/").expect("valid go-enry pattern")),
];
