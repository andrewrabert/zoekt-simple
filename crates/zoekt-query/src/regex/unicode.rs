//! Go's Unicode tables and the named groups regexp/syntax looks up.

pub(crate) mod tables;

use super::ast::Rune;
use crate::repo::Membership;

/// A Go `*unicode.RangeTable`, as sorted, merged inclusive ranges.
#[derive(Debug)]
pub(crate) struct RangeTable(pub(crate) &'static [(u32, u32)]);

/// A Unicode class named in `\p{...}`: its table, its fold table and whether it is inverted.
#[derive(Clone, Copy, Debug)]
pub(crate) struct UnicodeClass {
    pub(crate) table: &'static RangeTable,
    pub(crate) fold: CaseFold,
    pub(crate) polarity: Polarity,
}

/// A Perl (`\d`) or POSIX (`[:alpha:]`) group (Go `charGroup`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct CharGroup {
    pub(crate) polarity: Polarity,
    pub(crate) class: &'static [(u32, u32)],
}

/// The table of additional case-fold equivalents of a Unicode class.
#[derive(Clone, Copy, Debug)]
pub(crate) enum CaseFold {
    Folded(&'static RangeTable),
    Unfolded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Polarity {
    Positive,
    Negated,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum UnicodeClassLookup {
    Found(UnicodeClass),
    Unknown,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum CharGroupLookup {
    Found(CharGroup),
    Unknown,
}

/// Go regexp/syntax `anyTable`.
static ANY: RangeTable = RangeTable(&[(0, 0x10_FFFF)]);
/// Go regexp/syntax `asciiTable`.
static ASCII: RangeTable = RangeTable(&[(0, 0x7F)]);
/// Go regexp/syntax `asciiFoldTable`: ASCII plus the long s and the Kelvin sign.
static ASCII_FOLD: RangeTable = RangeTable(&[(0, 0x7F), (0x017F, 0x017F), (0x212A, 0x212A)]);

const DIGIT: &[(u32, u32)] = &[(0x30, 0x39)];
const SPACE: &[(u32, u32)] = &[(0x9, 0xA), (0xC, 0xD), (0x20, 0x20)];
const WORD: &[(u32, u32)] = &[(0x30, 0x39), (0x41, 0x5A), (0x5F, 0x5F), (0x61, 0x7A)];

/// Go `perlGroup`.
const PERL_GROUPS: &[(&str, &[(u32, u32)])] = &[("\\d", DIGIT), ("\\s", SPACE), ("\\w", WORD)];

/// Go `posixGroup`, without the `^` negations (handled by the lookup).
const POSIX_GROUPS: &[(&str, &[(u32, u32)])] = &[
    ("alnum", &[(0x30, 0x39), (0x41, 0x5A), (0x61, 0x7A)]),
    ("alpha", &[(0x41, 0x5A), (0x61, 0x7A)]),
    ("ascii", &[(0x0, 0x7F)]),
    ("blank", &[(0x9, 0x9), (0x20, 0x20)]),
    ("cntrl", &[(0x0, 0x1F), (0x7F, 0x7F)]),
    ("digit", &[(0x30, 0x39)]),
    ("graph", &[(0x21, 0x7E)]),
    ("lower", &[(0x61, 0x7A)]),
    ("print", &[(0x20, 0x7E)]),
    (
        "punct",
        &[(0x21, 0x2F), (0x3A, 0x40), (0x5B, 0x60), (0x7B, 0x7E)],
    ),
    ("space", &[(0x9, 0xD), (0x20, 0x20)]),
    ("upper", &[(0x41, 0x5A)]),
    (
        "word",
        &[(0x30, 0x39), (0x41, 0x5A), (0x5F, 0x5F), (0x61, 0x7A)],
    ),
    ("xdigit", &[(0x30, 0x39), (0x41, 0x46), (0x61, 0x66)]),
];

impl RangeTable {
    pub(crate) fn contains(&self, rune: Rune) -> Membership {
        let at = self.0.partition_point(|&(_, hi)| hi < rune.0);
        match self.0.get(at) {
            Some(&(lo, _)) if lo <= rune.0 => Membership::Member,
            _ => Membership::NonMember,
        }
    }
}

impl UnicodeClass {
    /// Go regexp/syntax `unicodeTable`: categories, scripts and their aliases, matched by canonical name.
    pub(crate) fn lookup(name: &str) -> UnicodeClassLookup {
        let name = UnicodeClass::canonical_name(name);
        let found = |table: &'static RangeTable, fold: CaseFold, polarity: Polarity| {
            UnicodeClassLookup::Found(UnicodeClass {
                table,
                fold,
                polarity,
            })
        };

        // Special cases: Any, Assigned, and ASCII. LC is the only non-canonical category key.
        match name.as_str() {
            "Any" => return found(&ANY, CaseFold::Folded(&ANY), Polarity::Positive),
            "Assigned" => {
                return found(
                    &tables::T_CN,
                    CaseFold::Folded(&tables::T_CN),
                    Polarity::Negated,
                );
            }
            "Ascii" => return found(&ASCII, CaseFold::Folded(&ASCII_FOLD), Polarity::Positive),
            "Lc" => {
                return found(
                    &tables::T_LC,
                    UnicodeClass::fold_of(tables::FOLD_CATEGORY, "LC"),
                    Polarity::Positive,
                );
            }
            _ => {}
        }
        if let Some(&(key, table)) = tables::CATEGORIES.iter().find(|(key, _)| *key == name) {
            return found(
                table,
                UnicodeClass::fold_of(tables::FOLD_CATEGORY, key),
                Polarity::Positive,
            );
        }
        if let Some(&(key, table)) = tables::SCRIPTS.iter().find(|(key, _)| *key == name) {
            return found(
                table,
                UnicodeClass::fold_of(tables::FOLD_SCRIPT, key),
                Polarity::Positive,
            );
        }
        if let Some(&(_, actual)) = tables::CATEGORY_ALIASES
            .iter()
            .find(|(alias, _)| UnicodeClass::canonical_name(alias) == name)
            && let Some(&(key, table)) = tables::CATEGORIES.iter().find(|(key, _)| *key == actual)
        {
            return found(
                table,
                UnicodeClass::fold_of(tables::FOLD_CATEGORY, key),
                Polarity::Positive,
            );
        }
        if let Some(&(key, table)) = tables::SCRIPTS
            .iter()
            .find(|(key, _)| UnicodeClass::canonical_name(key) == name)
        {
            return found(
                table,
                UnicodeClass::fold_of(tables::FOLD_SCRIPT, key),
                Polarity::Positive,
            );
        }
        UnicodeClassLookup::Unknown
    }

    /// Go `FoldCategory[name]` / `FoldScript[name]`.
    fn fold_of(folds: &'static [(&'static str, &'static RangeTable)], name: &str) -> CaseFold {
        match folds.iter().find(|(key, _)| *key == name) {
            Some(&(_, table)) => CaseFold::Folded(table),
            None => CaseFold::Unfolded,
        }
    }

    /// Go `canonicalName`: a leading upper-case letter, then lower case, without `_`, `-` and spaces.
    fn canonical_name(name: &str) -> String {
        let mut canonical = String::with_capacity(name.len());
        let mut first = true;
        for c in name.chars() {
            match c {
                '_' | '-' | ' ' => {}
                c if first => {
                    first = false;
                    canonical.push(c.to_ascii_uppercase());
                }
                c => canonical.push(c.to_ascii_lowercase()),
            }
        }
        canonical
    }
}

impl CharGroup {
    /// Go `perlGroup[name]` for `\d`, `\D`, `\s`, `\S`, `\w`, `\W`.
    pub(crate) fn perl(name: &str) -> CharGroupLookup {
        let (polarity, lower) = match name {
            "\\D" => (Polarity::Negated, "\\d"),
            "\\S" => (Polarity::Negated, "\\s"),
            "\\W" => (Polarity::Negated, "\\w"),
            other => (Polarity::Positive, other),
        };
        match PERL_GROUPS.iter().find(|(key, _)| *key == lower) {
            Some(&(_, class)) => CharGroupLookup::Found(CharGroup { polarity, class }),
            None => CharGroupLookup::Unknown,
        }
    }

    /// Go `posixGroup[name]` for names like `[:alpha:]` and `[:^alpha:]`.
    pub(crate) fn posix(name: &str) -> CharGroupLookup {
        let Some(inner) = name.strip_prefix("[:").and_then(|n| n.strip_suffix(":]")) else {
            return CharGroupLookup::Unknown;
        };
        let (polarity, key) = match inner.strip_prefix('^') {
            Some(key) => (Polarity::Negated, key),
            None => (Polarity::Positive, inner),
        };
        match POSIX_GROUPS.iter().find(|(group, _)| *group == key) {
            Some(&(_, class)) => CharGroupLookup::Found(CharGroup { polarity, class }),
            None => CharGroupLookup::Unknown,
        }
    }
}
