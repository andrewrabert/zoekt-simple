//! The fixture repositories both servers index. Each one exercises a part of
//! indexing or search that a port can get subtly wrong.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::git::{GitError, WorkTree, bare_clone, set_origin};

/// A real-world repository indexed alongside the fixtures, given on the
/// command line as `NAME=PATH` (for example
/// `github.com/torvalds/linux=/src/linux`).
#[derive(Debug, Clone)]
pub struct RealRepo {
    name: String,
    source: PathBuf,
}

impl std::str::FromStr for RealRepo {
    type Err = String;

    fn from_str(text: &str) -> Result<RealRepo, String> {
        match text.split_once('=') {
            Some((name, source)) if !name.is_empty() && !source.is_empty() => Ok(RealRepo {
                name: name.to_owned(),
                source: PathBuf::from(source),
            }),
            _ => Err(format!("expected NAME=PATH, got {text:?}")),
        }
    }
}

/// Bare mirrors laid out as `<repos>/<host>/<owner>/<name>.git`, as zoekt-simple stores them,
/// and a git config that sends each mirror's fetches to its local source.
#[derive(Debug)]
pub struct FixtureSet {
    repos: PathBuf,
    names: Vec<String>,
    git_config: PathBuf,
    rewrites: String,
}

impl FixtureSet {
    pub fn create(root: &Path, real: &[RealRepo]) -> Result<FixtureSet, GitError> {
        let work = root.join("work");
        let mut set = FixtureSet {
            repos: root.join("repos"),
            names: Vec::new(),
            git_config: root.join("gitconfig"),
            rewrites: String::new(),
        };

        let basic = basic(work.join("basic"))?;
        set.publish(&basic, "github.com/fixtures/basic")?;
        set.publish(
            &branches(work.join("branches"))?,
            "example.com/fixtures/branches",
        )?;
        set.publish(
            &with_submodule(work.join("withsub"), basic.dir())?,
            "example.com/fixtures/withsub",
        )?;
        set.publish(&edge_cases(work.join("edge"))?, "example.com/fixtures/edge")?;
        set.publish(&other_host(work.join("other"))?, "gitlab.com/team/other")?;
        for repo in real {
            let bare = set.bare_path(&repo.name);
            bare_clone(&repo.source, &bare)?;
            set_origin(&bare, &repo.name)?;
            set.names.push(repo.name.clone());
            set.rewrite(&repo.source, &repo.name)?;
        }
        std::fs::write(&set.git_config, &set.rewrites).map_err(|source| GitError::Write {
            path: set.git_config.clone(),
            source,
        })?;
        Ok(set)
    }

    /// The global git config for the servers: `url.<source>.insteadOf`
    /// rules that point every mirror's origin at the repository it was
    /// cloned from, so fetches never leave the machine. It is global, not
    /// in the mirrors, because go-git applies a mirror's own insteadOf
    /// rules when naming the repository.
    pub fn git_config(&self) -> &Path {
        &self.git_config
    }

    pub fn repos(&self) -> &Path {
        &self.repos
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    fn bare_path(&self, name: &str) -> PathBuf {
        self.repos.join(format!("{name}.git"))
    }

    fn publish(&mut self, tree: &WorkTree, name: &str) -> Result<(), GitError> {
        let bare = self.bare_path(name);
        tree.publish(&bare)?;
        set_origin(&bare, name)?;
        self.names.push(name.to_owned());
        self.rewrite(tree.dir(), name)
    }

    fn rewrite(&mut self, source: &Path, name: &str) -> Result<(), GitError> {
        let source = std::path::absolute(source).map_err(|e| GitError::Write {
            path: source.to_owned(),
            source: e,
        })?;
        let source = source
            .to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        writeln!(
            self.rewrites,
            "[url \"{source}\"]\n\tinsteadOf = https://{name}.git"
        )
        .ok();
        Ok(())
    }
}

/// Several languages with symbols for ctags, mixed case and Unicode text, and a long file for context lines.
fn basic(dir: PathBuf) -> Result<WorkTree, GitError> {
    let mut tree = WorkTree::init(dir)?;
    tree.write("main.go", "package main\n\nimport \"fmt\"\n\n// Answer is the needle in a haystack.\nconst Answer = 42\n\ntype Server struct {\n\tName string\n}\n\nfunc (s *Server) Hello() string {\n\treturn \"needle \" + s.Name\n}\n\nfunc main() {\n\tfmt.Println(Answer, Needle())\n}\n\nfunc Needle() string { return \"NEEDLE\" }\n")?;
    tree.write("main_test.go", "package main\n\nimport \"testing\"\n\nfunc TestNeedle(t *testing.T) {\n\tif Needle() != \"NEEDLE\" {\n\t\tt.Fatal(\"needle\")\n\t}\n}\n")?;
    tree.write("util/strings.py", "class Needle:\n    \"\"\"Finds a needle in a haystack.\"\"\"\n\n    def find_needle(self, haystack):\n        return haystack.find(\"needle\")\n\n\ndef haystack():\n    return \"hay\" * 10 + \"needle\"\n")?;
    tree.write("src/lib.rs", "pub struct Haystack {\n    straw: Vec<String>,\n}\n\nimpl Haystack {\n    pub fn needle(&self) -> Option<&String> {\n        self.straw.iter().find(|s| s.as_str() == \"needle\")\n    }\n}\n\npub enum Kind { Needle, Straw }\n")?;
    tree.write("web/app.ts", "export function searchNeedle(haystack: string[]): number {\n  return haystack.indexOf('needle');\n}\n\nexport interface Haystack { size: number }\n")?;
    tree.write("web/app.js", "function searchNeedle(haystack) {\n  return haystack.indexOf('needle');\n}\nmodule.exports = { searchNeedle };\n")?;
    tree.write(
        "include/needle.h",
        "#ifndef NEEDLE_H\n#define NEEDLE_H\nint find_needle(const char *haystack);\n#endif\n",
    )?;
    tree.write("src/needle.c", "#include \"needle.h\"\n#include <string.h>\n\nint find_needle(const char *haystack) {\n    return strstr(haystack, \"needle\") != 0;\n}\n")?;
    tree.write("README.md", "# Needle\n\nA needle in a haystack. NEEDLE needle Needle nEeDlE.\n\nnaïve café Ünïcödé straße ΣΊΣΥΦΟΣ σίσυφος İstanbul ǅ 🦀 needle\n")?;
    tree.write(
        "Makefile",
        "all:\n\tgo build ./...\n\nneedle:\n\techo needle\n",
    )?;
    tree.write(
        "config/settings.yaml",
        "needle: true\nhaystack:\n  size: 10\n",
    )?;
    tree.write(
        "vendor/github.com/acme/hay/hay.go",
        "package hay\n\n// Needle is vendored.\nfunc Needle() {}\n",
    )?;
    let mut long = String::new();
    for line in 1..=400 {
        if line % 37 == 0 {
            writeln!(long, "line {line} has the needle").ok();
        } else {
            writeln!(long, "line {line} is hay").ok();
        }
    }
    tree.write("docs/long.txt", long)?;
    tree.commit("basic fixture")?;
    tree.write("CHANGELOG.md", "## 1.1\n\n- moved the needle\n")?;
    tree.commit("second commit")?;
    Ok(tree)
}

/// Branch- and tag-scoped content, indexed through an include rule with `refs`.
fn branches(dir: PathBuf) -> Result<WorkTree, GitError> {
    let mut tree = WorkTree::init(dir)?;
    tree.write("shared.txt", "shared needle on every branch\n")?;
    tree.write("main-only.txt", "mainneedle\n")?;
    tree.commit("main")?;
    tree.tag("v1.0")?;
    tree.branch("dev")?;
    tree.write("dev-only.txt", "devneedle\n")?;
    tree.write(
        "shared.txt",
        "shared needle on every branch, changed on dev\n",
    )?;
    tree.commit("dev")?;
    tree.branch("feature/x")?;
    tree.write("feature.txt", "featureneedle\n")?;
    tree.commit("feature")?;
    tree.checkout("main")?;
    Ok(tree)
}

/// A submodule whose URL resolves to another fixture through zoekt-simple's repo cache.
fn with_submodule(dir: PathBuf, basic: &Path) -> Result<WorkTree, GitError> {
    let mut tree = WorkTree::init(dir)?;
    tree.write(
        "top.go",
        "package top\n\n// Uses the needle from the submodule.\nfunc Top() {}\n",
    )?;
    tree.commit("top")?;
    tree.add_submodule(
        basic,
        "vendor/basic",
        "https://github.com/fixtures/basic.git",
    )?;
    Ok(tree)
}

/// Content the indexer must skip, truncate, or decode carefully.
fn edge_cases(dir: PathBuf) -> Result<WorkTree, GitError> {
    let mut tree = WorkTree::init(dir)?;
    tree.write(
        "binary.bin",
        [0u8, 1, 2, 0, b'n', b'e', b'e', b'd', b'l', b'e', 0, 255],
    )?;
    tree.write("latin1.txt", b"caf\xe9 needle \xff\xfe bytes\n".as_slice())?;
    let mut long_line = "hay ".repeat(5000);
    long_line.push_str("needle");
    long_line.push_str(&" hay".repeat(5000));
    long_line.push('\n');
    tree.write("long_line.txt", long_line)?;
    tree.write("empty.txt", "")?;
    tree.write("big.txt", "needle hay\n".repeat(300_000))?;
    tree.write("crlf.txt", "needle\r\nhay\r\nneedle again\r\n")?;
    tree.write(
        "tabs.go",
        "package tabs\n\nfunc F() {\n\t\tx := \"needle\"\n\t\t_ = x\n}\n",
    )?;
    tree.write("dir with space/ünïcode file.txt", "unicode path needle\n")?;
    tree.write(
        "deep/a/b/c/d/e/f/g/deep.go",
        "package g\n\nfunc DeepNeedle() {}\n",
    )?;
    tree.write("emoji.txt", "🦀🦀 needle 🦀 ñeedle\n")?;
    tree.write(".sourcegraph/ignore", "ignored/\n")?;
    tree.write("ignored/secret.txt", "ignored needle\n")?;
    tree.write("node_modules/pkg/index.js", "module.exports = 'needle';\n")?;
    tree.write(
        "generated.pb.go",
        "// Code generated by protoc-gen-go. DO NOT EDIT.\npackage gen\n\nvar Needle = 1\n",
    )?;
    tree.symlink("link.txt", "crlf.txt")?;
    tree.commit("edge cases")?;
    Ok(tree)
}

/// A second host and owner, for repo filters and the repo list.
fn other_host(dir: PathBuf) -> Result<WorkTree, GitError> {
    let mut tree = WorkTree::init(dir)?;
    tree.write("other.py", "def other_needle():\n    return 'needle'\n")?;
    tree.commit("other")?;
    Ok(tree)
}
