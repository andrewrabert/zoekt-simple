//! The named groups regexp/syntax looks up: Unicode classes from ICU, Perl and POSIX groups.

use icu_properties::props::{GeneralCategory, GeneralCategoryGroup, Script};
use icu_properties::{CodePointMapData, PropertyParser};

use super::ast::Rune;
use super::class::CharClass;

/// A Unicode class named in `\p{...}`: the runes of an ICU general category or script.
#[derive(Clone, Debug)]
pub(crate) struct UnicodeClass {
    pub(crate) ranges: CharClass,
}

/// A Perl (`\d`) or POSIX (`[:alpha:]`) group (Go `charGroup`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct CharGroup {
    pub(crate) polarity: Polarity,
    pub(crate) class: &'static [(u32, u32)],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Polarity {
    Positive,
    Negated,
}

#[derive(Clone, Debug)]
pub(crate) enum UnicodeClassLookup {
    Found(UnicodeClass),
    Unknown,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum CharGroupLookup {
    Found(CharGroup),
    Unknown,
}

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

impl UnicodeClass {
    /// The general category (or group of them) or script ICU's property name parsers resolve
    /// `name` to, loosely matched as UAX #44 names are.
    pub(crate) fn lookup(name: &str) -> UnicodeClassLookup {
        let mut ranges = CharClass::default();
        if let Some(group) = PropertyParser::<GeneralCategoryGroup>::new().get_loose(name) {
            for range in CodePointMapData::<GeneralCategory>::new().iter_ranges_for_group(group) {
                ranges.push_range(Rune(*range.start()), Rune(*range.end()));
            }
        } else if let Some(script) = PropertyParser::<Script>::new().get_loose(name) {
            for range in CodePointMapData::<Script>::new().iter_ranges_for_value(script) {
                ranges.push_range(Rune(*range.start()), Rune(*range.end()));
            }
        } else {
            return UnicodeClassLookup::Unknown;
        }
        UnicodeClassLookup::Found(UnicodeClass { ranges })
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
