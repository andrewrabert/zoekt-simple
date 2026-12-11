//! Generates zoekt-lang's Linguist tables from the Linguist submodule (`linguist/`), deriving each
//! the way go-enry v2.9.6's code generator (internal/code-generator/generator) derives its data
//! package. Cargo.toml's `include` lists the submodule files read here.
//!
//! Each table is Rust source written to `OUT_DIR` and included by a `src/linguist/` module:
//! - `alias.rs`: LANGUAGE_BY_ALIAS, from languages.yml.
//! - `extension.rs`: LANGUAGES_BY_EXTENSION and EXTENSIONS_BY_LANGUAGE, from languages.yml.
//! - `filename.rs`: LANGUAGES_BY_FILENAME, from languages.yml and `samples/*/filenames/`.
//! - `interpreter.rs`: LANGUAGES_BY_INTERPRETER, from languages.yml.
//! - `frequencies.rs`: the Naive Bayes classifier model, trained on `samples/`.
//! - `content.rs`: CONTENT_HEURISTICS and HEURISTIC_PATTERNS, from heuristics.yml.
//! - `vendor.rs`, `documentation.rs`: FAST_VENDOR_PATTERN and DOCUMENTATION_PATTERNS, from
//!   vendor.yml and documentation.yml.
//!
//! Key/value tables are `phf` maps, built with phf_codegen; their values are baked with databake
//! and the items around them written with quote. Regexes are written as pattern strings, which
//! zoekt-lang compiles on first use as go-enry does; each pattern is parsed here first so a bad
//! one fails the build.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::error::Error;
use std::fs;
use std::iter;
use std::path::{Path, PathBuf};
use std::process::Command;

use databake::{Bake, CrateEnv};
use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use regex_syntax::ParserBuilder;
use serde::Deserialize;
use serde::de::DeserializeOwned;

#[path = "src/gostd/shared.rs"]
mod gostd;
#[path = "src/tokenizer.rs"]
mod tokenizer;

use tokenizer::Tokens;

fn main() -> Result<(), Box<dyn Error>> {
    let manifest_dir =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").ok_or("CARGO_MANIFEST_DIR is not set")?);
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").ok_or("OUT_DIR is not set")?);
    let linguist = manifest_dir.join("linguist/lib/linguist");
    let samples = manifest_dir.join("linguist/samples");

    if !manifest_dir.join("linguist/lib").exists() {
        let _ = Command::new("git")
            .args(["submodule", "update", "--init", "linguist"])
            .current_dir(&manifest_dir)
            .status();
    }
    if !linguist.join("languages.yml").is_file() {
        return Err(format!(
            "{} is missing: run `git submodule update --init crates/zoekt-lang/linguist`",
            linguist.join("languages.yml").display()
        )
        .into());
    }
    for input in [
        "languages.yml",
        "heuristics.yml",
        "vendor.yml",
        "documentation.yml",
    ] {
        println!("cargo::rerun-if-changed={}", linguist.join(input).display());
    }
    println!("cargo::rerun-if-changed={}", samples.display());
    // Training tokenizes the samples with these.
    println!("cargo::rerun-if-changed=src/tokenizer.rs");
    println!("cargo::rerun-if-changed=src/gostd/shared.rs");

    let languages: Languages = read_yaml(&linguist, "languages.yml")?;
    let heuristics: HeuristicsYaml = read_yaml(&linguist, "heuristics.yml")?;
    let mut vendor: Vec<String> = read_yaml(&linguist, "vendor.yml")?;
    let documentation: Vec<String> = read_yaml(&linguist, "documentation.yml")?;

    let write = |file: &str, code: TokenStream| fs::write(out_dir.join(file), code.to_string());
    write("alias.rs", languages.alias_table())?;
    write("extension.rs", languages.extension_tables())?;
    write("filename.rs", languages.filename_table(&samples)?)?;
    write("interpreter.rs", languages.interpreter_table())?;
    write("frequencies.rs", languages.frequencies_table(&samples)?)?;
    write("content.rs", heuristics.content_table()?)?;

    // go-enry collateAllRegexps (FastVendorMatcher): vendor.yml's patterns sorted and collated
    // into one regex, grouped by a leading "^", a leading "(^|/)", or neither.
    vendor.sort();
    let mut caret = Vec::new();
    let mut caret_or_slash = Vec::new();
    let mut rest = Vec::new();
    for pattern in &vendor {
        if let Some(pattern) = pattern.strip_prefix('^') {
            caret.push(pattern);
        } else if let Some(pattern) = pattern.strip_prefix("(^|/)") {
            caret_or_slash.push(pattern);
        } else {
            rest.push(pattern.as_str());
        }
    }
    let vendor = format!(
        "(?-u)(?:^(?:(?:{})))|(?:(?:^|/)(?:(?:{})))|(?:{})",
        caret.join(")|(?:"),
        caret_or_slash.join(")|(?:"),
        rest.join(")|(?:")
    );
    validate_regex("vendor.yml", &vendor)?;
    write(
        "vendor.rs",
        quote! { pub(crate) const FAST_VENDOR_PATTERN: &str = #vendor; },
    )?;

    // go-enry DocumentationMatchers: one regex per documentation.yml pattern.
    let documentation: Vec<String> = documentation
        .iter()
        .map(|pattern| format!("(?-u){pattern}"))
        .collect();
    for pattern in &documentation {
        validate_regex("documentation.yml", pattern)?;
    }
    write(
        "documentation.rs",
        quote! { pub(crate) const DOCUMENTATION_PATTERNS: &[&str] = &[#(#documentation),*]; },
    )?;
    Ok(())
}

/// Parses one of Linguist's YAML files.
fn read_yaml<T: DeserializeOwned>(linguist: &Path, file: &str) -> Result<T, Box<dyn Error>> {
    let yaml =
        fs::read_to_string(linguist.join(file)).map_err(|error| format!("{file}: {error}"))?;
    serde_saphyr::from_str(&yaml).map_err(|error| format!("{file}: {error}").into())
}

/// Parses `pattern` with Unicode off and non-UTF-8 matches allowed, as its "(?-u)" prefix asks:
/// matching is on bytes, as Ruby matches blob data. A pattern that does not parse fails the
/// build, naming `origin` and the pattern.
fn validate_regex(origin: &str, pattern: &str) -> Result<(), Box<dyn Error>> {
    ParserBuilder::new()
        .unicode(false)
        .utf8(false)
        .build()
        .parse(pattern)
        .map_err(|error| format!("{origin}: pattern {pattern:?}: {error}"))?;
    Ok(())
}

/// The Rust expression of `value`, for a phf_codegen entry.
fn baked(value: &impl Bake) -> String {
    value.bake(&CrateEnv::default()).to_string()
}

/// A `phf::Map<&str, &[&str]>` of `table`.
fn lists_map<K: AsRef<str>, V: AsRef<str>>(table: &BTreeMap<K, Vec<V>>) -> TokenStream {
    let mut map = phf_codegen::Map::new();
    for (key, values) in table {
        let values: Vec<&str> = values.iter().map(AsRef::as_ref).collect();
        map.entry(key.as_ref(), baked(&values.as_slice()));
    }
    map.build().into_token_stream()
}

/// `value` as go-enry writes it into frequencies.go, Go's `%f` text (six decimals), read back.
fn go_f(value: f64) -> Result<f64, Box<dyn Error>> {
    Ok(format!("{value:.6}").parse()?)
}

/// languages.yml: every Linguist language by name. Iterating the map visits names in byte
/// order, as go-enry's getAlphabeticalOrderedKeys does.
#[derive(Deserialize)]
#[serde(transparent)]
struct Languages(BTreeMap<String, Language>);

/// The parts of a languages.yml entry go-enry's tables are derived from.
#[derive(Deserialize)]
struct Language {
    /// The language's folder name under samples/, when it is not the language name.
    fs_name: Option<String>,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    extensions: Vec<String>,
    #[serde(default)]
    filenames: Vec<String>,
    #[serde(default)]
    interpreters: Vec<String>,
}

/// One language's training samples, counted.
#[derive(Default)]
struct SampleCounts {
    samples: u64,
    tokens_total: u64,
    tokens: BTreeMap<Vec<u8>, u64>,
}

impl Languages {
    /// The language whose samples are in the samples/ folder `folder`: the one with that
    /// fs_name, else the language named like the folder.
    fn name_of_samples_folder<'a>(&'a self, folder: &'a str) -> &'a str {
        self.0
            .iter()
            .find(|(_, language)| language.fs_name.as_deref() == Some(folder))
            .map_or(folder, |(name, _)| name.as_str())
    }

    /// go-enry aliases.go: every language name and alias, keyed by convertToAliasKey (spaces to
    /// '_', then Go's strings.ToLower). Languages are visited in name order, each name before
    /// its aliases, so a key claimed twice maps to the last claimant.
    fn alias_table(&self) -> TokenStream {
        let mut by_alias = BTreeMap::new();
        for (name, language) in &self.0 {
            for alias in iter::once(name).chain(&language.aliases) {
                by_alias.insert(gostd::to_lower(&alias.replace(' ', "_")), name);
            }
        }
        let mut map = phf_codegen::Map::new();
        for (alias, name) in &by_alias {
            map.entry(alias.as_str(), baked(&name.as_str()));
        }
        let map = map.build();
        quote! { pub(crate) static LANGUAGE_BY_ALIAS: phf::Map<&'static str, &'static str> = #map; }
    }

    /// go-enry extensions.go: extensions lowercased with Go's strings.ToLower.
    /// LANGUAGES_BY_EXTENSION lists, per extension, the languages declaring it in name order (a
    /// language declaring it twice is listed twice). EXTENSIONS_BY_LANGUAGE keeps each language's
    /// extensions in languages.yml order, for the languages that have any.
    fn extension_tables(&self) -> TokenStream {
        let mut by_extension: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        let mut by_language: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for (name, language) in &self.0 {
            let extensions: Vec<String> = language
                .extensions
                .iter()
                .map(|extension| gostd::to_lower(extension))
                .collect();
            for extension in &extensions {
                by_extension
                    .entry(extension.clone())
                    .or_default()
                    .push(name);
            }
            if !extensions.is_empty() {
                by_language.insert(name, extensions);
            }
        }
        let by_extension = lists_map(&by_extension);
        let by_language = lists_map(&by_language);
        quote! {
            pub(crate) static LANGUAGES_BY_EXTENSION: phf::Map<&'static str, &'static [&'static str]> =
                #by_extension;
            pub(crate) static EXTENSIONS_BY_LANGUAGE: phf::Map<&'static str, &'static [&'static str]> =
                #by_language;
        }
    }

    /// go-enry filenames.go: each language's languages.yml filenames, plus the files in its
    /// samples/<folder>/filenames/ not already among them. Samples of a language languages.yml
    /// does not define are skipped. Per filename, the languages are sorted by name.
    fn filename_table(&self, samples: &Path) -> Result<TokenStream, Box<dyn Error>> {
        let mut by_language: BTreeMap<&str, Vec<String>> = self
            .0
            .iter()
            .map(|(name, language)| (name.as_str(), language.filenames.clone()))
            .collect();
        for folder in fs::read_dir(samples)? {
            let folder = folder?;
            let filenames_dir = folder.path().join("filenames");
            if !filenames_dir.is_dir() {
                continue;
            }
            let folder_name = folder
                .file_name()
                .into_string()
                .map_err(|name| format!("samples/{name:?}: folder name is not UTF-8"))?;
            let Some(filenames) = by_language.get_mut(self.name_of_samples_folder(&folder_name))
            else {
                continue;
            };
            for sample in fs::read_dir(&filenames_dir)? {
                let sample = sample?;
                if sample.file_type()?.is_dir() {
                    continue;
                }
                let filename = sample.file_name().into_string().map_err(|name| {
                    format!("samples/{folder_name}/filenames/{name:?}: name is not UTF-8")
                })?;
                if !filenames.contains(&filename) {
                    filenames.push(filename);
                }
            }
        }

        // Languages are visited in name order, so each list comes out sorted.
        let mut by_filename: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (name, filenames) in &by_language {
            for filename in filenames {
                by_filename.entry(filename.as_str()).or_default().push(name);
            }
        }
        let by_filename = lists_map(&by_filename);
        Ok(quote! {
            pub(crate) static LANGUAGES_BY_FILENAME: phf::Map<&'static str, &'static [&'static str]> =
                #by_filename;
        })
    }

    /// go-enry interpreters.go: per interpreter, the languages declaring it in name order.
    fn interpreter_table(&self) -> TokenStream {
        let mut by_interpreter: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (name, language) in &self.0 {
            for interpreter in &language.interpreters {
                by_interpreter
                    .entry(interpreter.as_str())
                    .or_default()
                    .push(name);
            }
        }
        let by_interpreter = lists_map(&by_interpreter);
        quote! {
            pub(crate) static LANGUAGES_BY_INTERPRETER: phf::Map<&'static str, &'static [&'static str]> =
                #by_interpreter;
        }
    }

    /// go-enry frequencies.go: the Naive Bayes model trained on samples/, as TOKENS_TOTAL,
    /// LANGUAGES_LOG_PROBABILITIES (in name order) and TOKENS_LOG_PROBABILITIES.
    ///
    /// Each folder directly under samples/ (a symlink is not one) holds one language's samples,
    /// named through name_of_samples_folder. Its samples are the regular files in it and,
    /// recursively, in subdirectories named `filenames` or named like the folder; other
    /// subdirectories and the known symlinks are skipped, and any other symlink fails the build.
    /// Symlinks are not followed. A language without samples is left out. Log probabilities are
    /// Go's `%f` text of Go's math.Log. Where go-enry logs an error and carries on, the build fails
    /// instead.
    fn frequencies_table(&self, samples: &Path) -> Result<TokenStream, Box<dyn Error>> {
        // Each links to another sample in its folder (README.mdown, ant.xml), so reading it
        // would count that sample twice.
        let known_symlinks = HashSet::from([
            Path::new("Markdown/symlink.md"),
            Path::new("Ant Build System/filenames/build.xml"),
        ]);
        let mut model: BTreeMap<String, SampleCounts> = BTreeMap::new();
        for folder in fs::read_dir(samples)? {
            let folder = folder?;
            if !folder.file_type()?.is_dir() {
                continue;
            }
            let folder_name = folder
                .file_name()
                .into_string()
                .map_err(|name| format!("samples/{name:?}: folder name is not UTF-8"))?;

            let mut counts = SampleCounts::default();
            let mut dirs = vec![PathBuf::from(&folder_name)];
            while let Some(dir) = dirs.pop() {
                for entry in fs::read_dir(samples.join(&dir))
                    .map_err(|error| format!("samples/{}: {error}", dir.display()))?
                {
                    let entry = entry?;
                    let relative = dir.join(entry.file_name());
                    let file_type = entry.file_type()?;
                    if file_type.is_symlink() && !known_symlinks.contains(relative.as_path()) {
                        return Err(
                            format!("samples/{}: unknown symlink", relative.display()).into()
                        );
                    } else if file_type.is_dir() {
                        let name = entry.file_name();
                        if name == folder_name.as_str() || name == "filenames" {
                            dirs.push(relative);
                        }
                    } else if file_type.is_file() {
                        let content = fs::read(samples.join(&relative))
                            .map_err(|error| format!("samples/{}: {error}", relative.display()))?;
                        counts.samples += 1;
                        for token in Tokens::from(content.as_slice()).iter() {
                            counts.tokens_total += 1;
                            *counts.tokens.entry(token.to_vec()).or_default() += 1;
                        }
                    }
                }
            }
            if counts.samples > 0 {
                model.insert(self.name_of_samples_folder(&folder_name).to_owned(), counts);
            }
        }

        let samples_total: u64 = model.values().map(|counts| counts.samples).sum();
        let tokens_total: u64 = model.values().map(|counts| counts.tokens_total).sum();
        let mut languages = phf_codegen::OrderedMap::new();
        let mut tokens = phf_codegen::Map::new();
        for (name, counts) in &model {
            let probability = counts.samples as f64 / samples_total as f64;
            languages.entry(name.as_str(), baked(&go_f(gostd::go_log(probability))?));
            let mut language_tokens = phf_codegen::Map::new();
            for (token, &count) in &counts.tokens {
                let probability = count as f64 / counts.tokens_total as f64;
                language_tokens.entry(token.as_slice(), baked(&go_f(gostd::go_log(probability))?));
            }
            tokens.entry(name.as_str(), language_tokens.build().to_string());
        }
        let tokens_total = go_f(tokens_total as f64)?;
        let languages = languages.build();
        let tokens = tokens.build();
        Ok(quote! {
            const TOKENS_TOTAL: f64 = #tokens_total;
            static LANGUAGES_LOG_PROBABILITIES: crate::classifier::LanguageTable = #languages;
            static TOKENS_LOG_PROBABILITIES: crate::classifier::TokenTable = #tokens;
        })
    }
}

/// heuristics.yml (go-enry Heuristics).
#[derive(Deserialize)]
struct HeuristicsYaml {
    disambiguations: Vec<Disambiguation>,
    named_patterns: BTreeMap<String, Strings>,
}

/// The rules for a group of extensions, tried in order.
#[derive(Deserialize)]
struct Disambiguation {
    extensions: Vec<String>,
    rules: Vec<HeuristicRule>,
}

/// go-enry Rule: at most one of `and`, `pattern`, `negative_pattern` and `named_pattern` counts,
/// in that order; with none the rule always applies.
#[derive(Deserialize)]
struct HeuristicRule {
    #[serde(default)]
    language: Strings,
    #[serde(default)]
    and: Vec<HeuristicRule>,
    #[serde(default)]
    pattern: Strings,
    #[serde(default)]
    negative_pattern: Strings,
    named_pattern: Option<String>,
}

/// A YAML value that is one string or a list of them (go-enry StringArray).
#[derive(Default, Deserialize)]
#[serde(from = "OneOrMany")]
struct Strings(Vec<String>);

#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

impl From<OneOrMany> for Strings {
    fn from(value: OneOrMany) -> Strings {
        match value {
            OneOrMany::One(one) => Strings(vec![one]),
            OneOrMany::Many(many) => Strings(many),
        }
    }
}

impl Strings {
    /// go-enry rule.MatchingLanguages: `[""]` for no languages.
    fn matching_languages(&self) -> &'static [&'static str] {
        if self.0.is_empty() {
            return &[""];
        }
        let languages: Vec<&'static str> = self
            .0
            .iter()
            .map(|language| &*language.clone().leak())
            .collect();
        languages.leak()
    }
}

/// zoekt-lang's heuristics::Heuristic, to bake.
#[derive(Bake)]
#[databake(path = crate::heuristics)]
struct Heuristic {
    pub languages: &'static [&'static str],
    pub rule: Rule,
}

/// zoekt-lang's heuristics::Rule, to bake.
#[derive(Bake)]
#[databake(path = crate::heuristics)]
enum Rule {
    Always,
    Or(Matcher),
    And(&'static [Matcher]),
    Not(&'static [Matcher]),
}

/// zoekt-lang's heuristics::Matcher, to bake: a pattern by its index in HEURISTIC_PATTERNS, or a
/// nested heuristic.
#[derive(Bake)]
#[databake(path = crate::heuristics)]
enum Matcher {
    Pattern(usize),
    Heuristic(&'static Heuristic),
}

/// zoekt-lang's heuristics::Heuristics, to bake.
#[derive(Bake)]
#[databake(path = crate::heuristics)]
struct Heuristics(pub &'static [Heuristic]);

impl HeuristicsYaml {
    /// go-enry heuristics.go and content.go.tmpl: CONTENT_HEURISTICS maps each extension to its
    /// disambiguation's rules, in heuristics.yml order, and HEURISTIC_PATTERNS holds their
    /// patterns. An extension in two disambiguations fails the build.
    fn content_table(&self) -> Result<TokenStream, Box<dyn Error>> {
        let mut content = ContentTable {
            named_patterns: &self.named_patterns,
            patterns: Vec::new(),
            indexes: HashMap::new(),
        };
        let mut extensions = HashSet::new();
        let mut map = phf_codegen::Map::new();
        for disambiguation in &self.disambiguations {
            let mut rules = Vec::new();
            for rule in &disambiguation.rules {
                rules.push(content.heuristic(rule)?);
            }
            let heuristics = baked(&&Heuristics(rules.leak()));
            for extension in &disambiguation.extensions {
                if !extensions.insert(extension.as_str()) {
                    return Err(format!(
                        "heuristics.yml: extension {extension:?} is in more than one disambiguation"
                    )
                    .into());
                }
                map.entry(extension.as_str(), heuristics.clone());
            }
        }

        let patterns = content.patterns;
        let map = map.build();
        Ok(quote! {
            pub(crate) const HEURISTIC_PATTERNS: &[&str] = &[#(#patterns),*];
            pub(crate) static CONTENT_HEURISTICS: phf::Map<&'static str, &'static crate::heuristics::Heuristics> =
                #map;
        })
    }
}

/// The patterns of the heuristics built so far.
struct ContentTable<'a> {
    named_patterns: &'a BTreeMap<String, Strings>,
    /// Each distinct Rust pattern, in the order first used.
    patterns: Vec<String>,
    /// Each pattern's index in `patterns`.
    indexes: HashMap<String, usize>,
}

impl ContentTable<'_> {
    /// go-enry loadRule: the heuristic of `rule`. An `and` rule's rules become nested heuristics;
    /// patterns are joined with '|' into one regex.
    fn heuristic(&mut self, rule: &HeuristicRule) -> Result<Heuristic, Box<dyn Error>> {
        let languages = rule.language.matching_languages();
        let rule = if !rule.and.is_empty() {
            let mut matchers = Vec::new();
            for and in &rule.and {
                let nested: &'static Heuristic = Box::leak(Box::new(self.heuristic(and)?));
                matchers.push(Matcher::Heuristic(nested));
            }
            Rule::And(matchers.leak())
        } else if !rule.pattern.0.is_empty() {
            Rule::Or(Matcher::Pattern(self.pattern(&rule.pattern.0)?))
        } else if !rule.negative_pattern.0.is_empty() {
            let pattern = self.pattern(&rule.negative_pattern.0)?;
            Rule::Not(vec![Matcher::Pattern(pattern)].leak())
        } else if let Some(name) = &rule.named_pattern {
            let patterns = self
                .named_patterns
                .get(name)
                .ok_or_else(|| format!("heuristics.yml: unknown named_pattern {name:?}"))?;
            Rule::Or(Matcher::Pattern(self.pattern(&patterns.0)?))
        } else {
            Rule::Always
        };
        Ok(Heuristic { languages, rule })
    }

    /// The index in `patterns` of the heuristic patterns `patterns`, joined with '|'.
    ///
    /// Matching is on bytes with ASCII classes, hence the "(?-u)" prefix. Ruby's ^ and $ always
    /// match at line breaks, hence the "(?m)" prefix. Ruby's m flag (dot matches newline) is
    /// Rust's s flag, so the m of the pattern's own inline flag groups is rewritten to s.
    fn pattern(&mut self, patterns: &[String]) -> Result<usize, Box<dyn Error>> {
        let ruby = patterns.join("|");
        let mut rust = String::from("(?-u)(?m)");
        let mut chars = ruby.chars().peekable();
        let mut in_class = false;
        while let Some(c) = chars.next() {
            rust.push(c);
            match c {
                '\\' => {
                    if let Some(escaped) = chars.next() {
                        rust.push(escaped);
                    }
                }
                '[' => in_class = true,
                ']' => in_class = false,
                '(' if !in_class && chars.peek() == Some(&'?') => {
                    chars.next();
                    rust.push('?');
                    let mut flags = String::new();
                    while let Some(&flag) = chars.peek()
                        && (flag.is_ascii_alphabetic() || flag == '-')
                    {
                        flags.push(flag);
                        chars.next();
                    }
                    if matches!(chars.peek(), Some(':' | ')')) {
                        flags = flags.replace('m', "s");
                    }
                    rust.push_str(&flags);
                }
                _ => {}
            }
        }

        if let Some(&index) = self.indexes.get(&rust) {
            return Ok(index);
        }
        validate_regex("heuristics.yml", &rust)?;
        let index = self.patterns.len();
        self.indexes.insert(rust.clone(), index);
        self.patterns.push(rust);
        Ok(index)
    }
}
