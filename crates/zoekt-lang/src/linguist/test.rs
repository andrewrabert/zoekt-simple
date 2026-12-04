//! go-enry data/test.go: TestMatchers (Go RE2 patterns converted to Rust syntax with ASCII
//! Perl classes).
// Transcribed from github.com/go-enry/go-enry/v2 v2.9.6 (Linguist commit
// 537297cdae3ab05f8d5dd1c03627a5bd73707b19). Do not edit by hand.

use std::sync::LazyLock;

use regex::Regex;

pub(crate) static TEST_MATCHERS: [LazyLock<Regex>; 9] = [
    LazyLock::new(|| Regex::new(r"(^|/)tests/.*Test\.php$").expect("valid go-enry pattern")),
    LazyLock::new(|| Regex::new(r"(^|/)test/.*Test(s?)\.java$").expect("valid go-enry pattern")),
    LazyLock::new(|| Regex::new(r"(^|/)test(/|/.*/)Test.*\.java$").expect("valid go-enry pattern")),
    LazyLock::new(|| {
        Regex::new(r"(^|/)test/.*(Test(s?)|Spec(s?))\.scala$").expect("valid go-enry pattern")
    }),
    LazyLock::new(|| Regex::new(r"(^|/)test_.*\.py$").expect("valid go-enry pattern")),
    LazyLock::new(|| Regex::new(r"(^|/).*_test\.go$").expect("valid go-enry pattern")),
    LazyLock::new(|| Regex::new(r"(^|/).*_(test|spec)\.rb$").expect("valid go-enry pattern")),
    LazyLock::new(|| Regex::new(r"(^|/).*Test(s?)\.cs$").expect("valid go-enry pattern")),
    LazyLock::new(|| {
        Regex::new(r"(^|/).*\.(test|spec)\.(ts|tsx|js)$").expect("valid go-enry pattern")
    }),
];
