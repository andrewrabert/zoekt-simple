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
        match LANGUAGES_BY_INTERPRETER
            .binary_search_by(|&(interpreter, _)| interpreter.cmp(self.0.as_str()))
        {
            Ok(found) => LANGUAGES_BY_INTERPRETER[found].1,
            Err(_) => &[],
        }
    }
}
