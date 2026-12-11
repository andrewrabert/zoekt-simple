//! Shebang interpreters (go-enry getInterpreter / GetLanguagesByShebang).

use std::sync::LazyLock;

use regex::bytes::Regex;

use crate::gostd;
use crate::linguist::interpreter::LANGUAGES_BY_INTERPRETER;

static SHEBANG_EXEC_HACK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?-u)exec ([0-9A-Za-z_]+).+\$0.+\$@").expect("valid shebang pattern")
});
static PYTHON_VERSION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?-u)python[0-9]\.[0-9]+").expect("valid shebang pattern"));
static ENV_OPTION_ARGUMENTS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?-u)-[i0uCSv]*|--[^\t\n\f\r ]+").expect("valid shebang pattern")
});
static ENV_VARIABLE_ARGUMENTS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?-u)[^\t\n\f\r ]+=[^\t\n\f\r ]+").expect("valid shebang pattern")
});

/// How many lines of a "#!/bin/sh" script go-enry searches for an "exec" re-invocation.
const MULTILINE_EXEC_LINES: usize = 5;

/// bufio.MaxScanTokenSize: go-enry's line scanner stops at a longer line.
const MAX_SCAN_TOKEN_SIZE: usize = 64 * 1024;

/// The interpreter named by a shebang line (never empty).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Interpreter(String);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Shebang {
    Interpreter(Interpreter),
    Absent,
}

impl Shebang {
    /// go-enry getInterpreter.
    pub(crate) fn of(content: &[u8]) -> Shebang {
        let first_line = match content.iter().position(|&byte| byte == b'\n') {
            Some(newline) => &content[..newline],
            None => content,
        };
        let Some(after_bang) = first_line.strip_prefix(b"#!") else {
            return Shebang::Absent;
        };
        let line = gostd::trim_space(after_bang);
        let mut fields = gostd::fields(line);
        let Some(&command) = fields.first() else {
            return Shebang::Absent;
        };

        // Extract the interpreter name from the path. go-enry uses path.Base because shebangs on
        // Cygwin/Windows still use a forward slash.
        let mut interpreter = gostd::base(&String::from_utf8_lossy(command)).to_owned();

        // #!/usr/bin/env [...]
        if interpreter == "env" {
            if fields.len() == 1 {
                return Shebang::Absent;
            }
            while fields.len() > 2
                && (ENV_OPTION_ARGUMENTS.is_match(fields[1])
                    || ENV_VARIABLE_ARGUMENTS.is_match(fields[1]))
            {
                fields.remove(1);
            }
            interpreter = gostd::base(&String::from_utf8_lossy(fields[1])).to_owned();
        }

        if interpreter == "sh" {
            interpreter = Shebang::multiline_exec(content);
        }

        if PYTHON_VERSION.is_match(interpreter.as_bytes())
            && let Some(dot) = interpreter.find('.')
        {
            interpreter.truncate(dot);
        }

        // osascript -l may run another language, so it says nothing (as in Linguist).
        if interpreter == "osascript" && gostd::contains(line, b"-l") {
            return Shebang::Absent;
        }

        if interpreter.is_empty() {
            Shebang::Absent
        } else {
            Shebang::Interpreter(Interpreter(interpreter))
        }
    }

    /// go-enry lookForMultilineExec: the interpreter a "#!/bin/sh" script re-executes itself
    /// with ("exec tclsh "$0" "$@"" and the like) in its first lines, else "sh". Lines are read
    /// like bufio.Scanner with ScanLines does.
    fn multiline_exec(content: &[u8]) -> String {
        let mut rest = content;
        for _ in 0..MULTILINE_EXEC_LINES {
            if rest.is_empty() {
                break;
            }
            let (line, next) = match rest.iter().position(|&byte| byte == b'\n') {
                Some(newline) => (&rest[..newline], &rest[newline + 1..]),
                None => (rest, &rest[rest.len()..]),
            };
            if line.len() >= MAX_SCAN_TOKEN_SIZE {
                break;
            }
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if let Some(found) = SHEBANG_EXEC_HACK
                .captures(line)
                .and_then(|captures| captures.get(1))
            {
                return String::from_utf8_lossy(found.as_bytes()).into_owned();
            }
            rest = next;
        }
        "sh".to_owned()
    }
}

impl Interpreter {
    /// go-enry data.LanguagesByInterpreter.
    pub(crate) fn languages(&self) -> &'static [&'static str] {
        LANGUAGES_BY_INTERPRETER
            .get(self.0.as_str())
            .copied()
            .unwrap_or(&[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interpreter(name: &str) -> Shebang {
        Shebang::Interpreter(Interpreter(name.to_owned()))
    }

    #[test]
    fn absolute_interpreter_path() {
        assert_eq!(Shebang::of(b"#!/bin/bash\necho hi\n"), interpreter("bash"));
        assert_eq!(Shebang::of(b"#! /usr/bin/ruby -w\n"), interpreter("ruby"));
    }

    #[test]
    fn env_names_the_interpreter() {
        assert_eq!(
            Shebang::of(b"#!/usr/bin/env python3\n"),
            interpreter("python3")
        );
    }

    #[test]
    fn env_options_and_variables_are_skipped() {
        assert_eq!(
            Shebang::of(b"#!/usr/bin/env -S node --harmony\n"),
            interpreter("node")
        );
        assert_eq!(
            Shebang::of(b"#!/usr/bin/env FOO=1 ruby\n"),
            interpreter("ruby")
        );
        assert_eq!(
            Shebang::of(b"#!/usr/bin/env -i /opt/bin/perl\n"),
            interpreter("perl")
        );
    }

    #[test]
    fn env_without_command_is_absent() {
        assert_eq!(Shebang::of(b"#!/usr/bin/env\n"), Shebang::Absent);
    }

    #[test]
    fn missing_or_empty_shebang_is_absent() {
        assert_eq!(Shebang::of(b""), Shebang::Absent);
        assert_eq!(Shebang::of(b"#!\n"), Shebang::Absent);
        assert_eq!(Shebang::of(b"#!   \n"), Shebang::Absent);
        assert_eq!(Shebang::of(b"echo hi\n#!/bin/bash\n"), Shebang::Absent);
        assert_eq!(Shebang::of(b" #!/bin/bash\n"), Shebang::Absent);
    }

    #[test]
    fn python_minor_version_is_dropped() {
        assert_eq!(
            Shebang::of(b"#!/usr/bin/python2.7\n"),
            interpreter("python2")
        );
        assert_eq!(
            Shebang::of(b"#!/usr/bin/env python3.11\n"),
            interpreter("python3")
        );
    }

    #[test]
    fn sh_script_reexecuting_another_interpreter() {
        assert_eq!(
            Shebang::of(b"#!/bin/sh\n# comment\nexec tclsh \"$0\" \"$@\"\n"),
            interpreter("tclsh")
        );
        assert_eq!(
            Shebang::of(b"#!/bin/sh\r\nexec wish \"$0\" \"$@\"\r\n"),
            interpreter("wish")
        );
    }

    #[test]
    fn sh_reexec_is_only_searched_in_first_five_lines() {
        assert_eq!(
            Shebang::of(b"#!/bin/sh\n2\n3\n4\n5\nexec tclsh \"$0\" \"$@\"\n"),
            interpreter("sh")
        );
    }

    #[test]
    fn plain_sh_script() {
        assert_eq!(Shebang::of(b"#!/bin/sh\necho hi\n"), interpreter("sh"));
        assert_eq!(Shebang::of(b"#!/bin/sh"), interpreter("sh"));
    }

    #[test]
    fn osascript_running_another_language_is_absent() {
        assert_eq!(
            Shebang::of(b"#!/usr/bin/osascript -l JavaScript\n"),
            Shebang::Absent
        );
        assert_eq!(
            Shebang::of(b"#!/usr/bin/osascript\n"),
            interpreter("osascript")
        );
    }

    #[test]
    fn interpreter_languages() {
        assert_eq!(Interpreter("python3".to_owned()).languages(), &["Python"]);
        assert_eq!(Interpreter("perl".to_owned()).languages(), &["Perl", "Pod"]);
        assert!(
            Interpreter("nosuchinterpreter".to_owned())
                .languages()
                .is_empty()
        );
    }
}
