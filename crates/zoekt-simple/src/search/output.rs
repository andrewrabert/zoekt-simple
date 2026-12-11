use std::collections::{BTreeMap, BTreeSet};

use zoekt_index::GoSort;

use super::{CliOutputMode, When};
use crate::result_page::json::{JsonText, ResultPageJson};
use crate::result_page::{LineRanges, LineText, NumberedLine, PageResults, ResultPage, ResultPath};

const ANSI_MAGENTA: &[u8] = b"\x1b[35m";
const ANSI_GREEN: &[u8] = b"\x1b[32m";
const ANSI_BOLD_RED: &[u8] = b"\x1b[1;31m";
const ANSI_RESET: &[u8] = b"\x1b[0m";

/// Whether stdout is a character device (Go isTerminal).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stdout {
    Terminal,
    Redirected,
}

/// Whether NO_COLOR is set to a non-empty value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoColor {
    Set,
    Unset,
}

/// How search results are written (Go formatJSON, formatPlain or
/// formatRipgrep).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchOutput {
    Json(super::CliOutputMode),
    Plain(PlainListing),
    Ripgrep(RipgrepFormat),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlainListing {
    Repos,
    Paths,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RipgrepFormat {
    layout: Layout,
    position: Position,
    palette: Palette,
    listing: Listing,
    gaps: GapMarkers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layout {
    Heading,
    Inline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Position {
    Hidden,
    Line,
    Column,
    LineAndColumn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Palette {
    Ansi,
    Plain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Listing {
    Matches,
    FilesOnly,
}

/// The output flags, before the terminal and NO_COLOR are consulted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OutputChoices {
    pub(crate) encoding: Encoding,
    pub(crate) line_format: LineFormat,
    pub(crate) position: Position,
    pub(crate) listing: Listing,
    pub(crate) color: super::When,
    pub(crate) heading: super::When,
    pub(crate) gaps: GapMarkers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Encoding {
    Text,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineFormat {
    Ripgrep,
    Vimgrep,
}

/// Whether "--" separates non-adjacent context groups (only with context
/// lines).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GapMarkers {
    Shown,
    Hidden,
}

impl SearchOutput {
    pub(crate) fn new(
        choices: OutputChoices,
        mode: CliOutputMode,
        stdout: Stdout,
        no_color: NoColor,
    ) -> SearchOutput {
        if choices.encoding == Encoding::Json {
            return SearchOutput::Json(mode);
        }
        match mode {
            CliOutputMode::Repos => return SearchOutput::Plain(PlainListing::Repos),
            CliOutputMode::Files => return SearchOutput::Plain(PlainListing::Paths),
            CliOutputMode::Lines | CliOutputMode::Unrecognized => {}
        }
        let vimgrep = choices.line_format == LineFormat::Vimgrep;
        let heading = match choices.heading {
            When::Always => true,
            When::Auto => stdout == Stdout::Terminal && !vimgrep,
            When::Never => false,
        };
        let color = match choices.color {
            When::Always => true,
            When::Auto => stdout == Stdout::Terminal && no_color == NoColor::Unset,
            When::Never => false,
        };
        SearchOutput::Ripgrep(RipgrepFormat {
            layout: if heading && !vimgrep {
                Layout::Heading
            } else {
                Layout::Inline
            },
            position: choices.position,
            palette: if color { Palette::Ansi } else { Palette::Plain },
            listing: choices.listing,
            gaps: choices.gaps,
        })
    }

    /// The search output without its final newline.
    pub(crate) fn render(&self, result: &zoekt_index::SearchResult) -> Vec<u8> {
        let files: &[zoekt_index::FileMatch] = &result.files;
        match self {
            SearchOutput::Json(mode) => Self::json(&Self::page(*mode, result)),
            SearchOutput::Plain(PlainListing::Repos) => {
                let repos: BTreeSet<&[u8]> = files
                    .iter()
                    .map(|file| file.repository.as_str().as_bytes())
                    .collect();
                repos.into_iter().collect::<Vec<_>>().join(&b'\n')
            }
            SearchOutput::Plain(PlainListing::Paths) => {
                let paths: BTreeSet<Vec<u8>> = files.iter().map(Self::slash_path).collect();
                paths.into_iter().collect::<Vec<_>>().join(&b'\n')
            }
            SearchOutput::Ripgrep(format) => format.render(files),
        }
    }

    /// The repository list output without its final newline; `repos` is
    /// already sorted.
    pub(crate) fn render_repo_list(&self, repos: &[zoekt_index::RepoName]) -> Vec<u8> {
        match self {
            SearchOutput::Json(_) => {
                let names = repos.iter().map(ResultPath::from).collect();
                Self::json(&ResultPage::new(
                    repos.len(),
                    repos.len(),
                    PageResults::Names(names),
                ))
            }
            SearchOutput::Plain(_) | SearchOutput::Ripgrep(_) => repos
                .iter()
                .map(|repo| repo.as_str().as_bytes())
                .collect::<Vec<_>>()
                .join(&b'\n'),
        }
    }

    /// Go formatJSON's envelope: repos and files list unique sorted names,
    /// other modes group the matched lines of each file into ranges.
    fn page(mode: CliOutputMode, result: &zoekt_index::SearchResult) -> ResultPage {
        let files: &[zoekt_index::FileMatch] = &result.files;
        let total = match result.stats.file_count {
            0 => files.len(),
            count => count,
        };
        let results = match mode {
            CliOutputMode::Repos => {
                let repos: BTreeSet<ResultPath> = files
                    .iter()
                    .map(|file| ResultPath::from(&file.repository))
                    .collect();
                PageResults::Names(repos.into_iter().collect())
            }
            CliOutputMode::Files => {
                let names: BTreeSet<ResultPath> = files.iter().map(ResultPath::from).collect();
                PageResults::Names(names.into_iter().collect())
            }
            CliOutputMode::Lines | CliOutputMode::Unrecognized => {
                let mut grouped: BTreeMap<ResultPath, Vec<NumberedLine>> = BTreeMap::new();
                for file in files {
                    let lines = grouped.entry(ResultPath::from(file)).or_default();
                    if let zoekt_index::Matches::Lines(matches) = &file.matches {
                        lines.extend(matches.iter().map(|line| NumberedLine {
                            number: i64::from(line.line_number.0),
                            text: LineText::from(line.line.as_slice()),
                        }));
                    }
                }
                PageResults::Lines(
                    grouped
                        .into_iter()
                        .filter(|(_, lines)| !lines.is_empty())
                        .map(|(path, lines)| (path, lines.into_iter().collect::<LineRanges>()))
                        .collect(),
                )
            }
        };
        ResultPage::new(total, files.len(), results)
    }

    /// The envelope as compact JSON.
    fn json(page: &ResultPage) -> Vec<u8> {
        JsonText(&ResultPageJson::from(page))
            .to_string()
            .into_bytes()
    }

    /// Go `f.Repository + "/" + f.FileName`.
    fn slash_path(file: &zoekt_index::FileMatch) -> Vec<u8> {
        let mut path = file.repository.as_str().as_bytes().to_vec();
        path.push(b'/');
        path.extend_from_slice(file.file_name.as_bytes());
        path
    }
}

impl RipgrepFormat {
    /// Go formatRipgrep, without the final newline.
    fn render(&self, files: &[zoekt_index::FileMatch]) -> Vec<u8> {
        let styled = |content: &[u8], code: &[u8]| -> Vec<u8> {
            match self.palette {
                Palette::Plain => content.to_vec(),
                Palette::Ansi => [code, content, ANSI_RESET].concat(),
            }
        };

        if self.listing == Listing::FilesOnly {
            return files
                .iter()
                .map(|file| styled(&SearchOutput::slash_path(file), ANSI_MAGENTA))
                .collect::<Vec<_>>()
                .join(&b'\n');
        }

        let heading = self.layout == Layout::Heading;
        let (show_line, show_column) = match self.position {
            Position::Hidden => (false, false),
            Position::Line => (true, false),
            Position::Column => (false, true),
            Position::LineAndColumn => (true, true),
        };

        // Go decodeBase64 then TrimRight "\n".
        let trim_newlines = |bytes: &[u8]| -> Vec<u8> {
            let end = bytes
                .iter()
                .rposition(|&byte| byte != b'\n')
                .map_or(0, |last| last + 1);
            bytes[..end].to_vec()
        };
        // Go decodeContext.
        let context_lines = |side: &zoekt_index::SurroundingLines| -> Vec<Vec<u8>> {
            let zoekt_index::SurroundingLines::Lines(content) = side else {
                return Vec::new();
            };
            let decoded = trim_newlines(content);
            if decoded.is_empty() {
                return Vec::new();
            }
            decoded
                .split(|&byte| byte == b'\n')
                .map(<[u8]>::to_vec)
                .collect()
        };
        let context_line = |path: &[u8], number: i64, text: &[u8]| -> Vec<u8> {
            let number = styled(number.to_string().as_bytes(), ANSI_GREEN);
            match (heading, show_line) {
                (true, true) => [number.as_slice(), &b"-"[..], text].concat(),
                (true, false) => text.to_vec(),
                (false, true) => [path, &b"-"[..], number.as_slice(), &b"-"[..], text].concat(),
                (false, false) => [path, &b"-"[..], text].concat(),
            }
        };
        let match_line = |path: &[u8], number: i64, column: i64, highlighted: &[u8]| -> Vec<u8> {
            let mut parts: Vec<Vec<u8>> = Vec::new();
            if !heading {
                parts.push(path.to_vec());
            }
            match (show_line, show_column) {
                (true, true) => {
                    parts.push(styled(format!("{number}:{column}").as_bytes(), ANSI_GREEN))
                }
                (true, false) => parts.push(styled(number.to_string().as_bytes(), ANSI_GREEN)),
                (false, true) => parts.push(styled(column.to_string().as_bytes(), ANSI_GREEN)),
                (false, false) => {}
            }
            if parts.is_empty() {
                return highlighted.to_vec();
            }
            let mut line = parts.join(&b':');
            line.push(b':');
            line.extend_from_slice(highlighted);
            line
        };
        // Go highlightLine. Fragment offsets past the line are clamped where
        // Go would panic on the slice.
        let highlight = |text: &[u8], line: &zoekt_index::LineMatch| -> Vec<u8> {
            if self.palette == Palette::Plain {
                return text.to_vec();
            }
            let mut fragments: Vec<&zoekt_index::LineFragmentMatch> =
                line.line_fragments.iter().collect();
            fragments.go_sort_by(|a, b| a.line_offset.cmp(&b.line_offset));
            let mut out = Vec::with_capacity(text.len());
            let mut pos = 0usize;
            for fragment in fragments {
                let start = (fragment.line_offset.0 as usize).min(text.len());
                if start > pos {
                    out.extend_from_slice(&text[pos..start]);
                }
                out.extend_from_slice(ANSI_BOLD_RED);
                let end = (start + fragment.match_length.0 as usize).min(text.len());
                out.extend_from_slice(&text[start..end]);
                out.extend_from_slice(ANSI_RESET);
                pos = end;
            }
            if pos < text.len() {
                out.extend_from_slice(&text[pos..]);
            }
            out
        };

        let mut output: Vec<Vec<u8>> = Vec::new();
        for (index, file) in files.iter().enumerate() {
            let matches: &[zoekt_index::LineMatch] = match &file.matches {
                zoekt_index::Matches::Lines(matches) => matches,
                zoekt_index::Matches::Chunks(_) => &[],
            };
            if matches.is_empty() {
                continue;
            }

            let path = styled(&SearchOutput::slash_path(file), ANSI_MAGENTA);
            if heading {
                if index > 0 {
                    output.push(Vec::new());
                }
                output.push(path.clone());
            }

            let mut sorted: Vec<&zoekt_index::LineMatch> = matches.iter().collect();
            sorted.go_sort_by(|a, b| a.line_number.cmp(&b.line_number));

            let mut last_end: Option<i64> = None;
            for line in sorted {
                let number = i64::from(line.line_number.0);
                let column = match (show_column, line.line_fragments.first()) {
                    (false, _) => 0,
                    (true, Some(fragment)) => i64::from(fragment.line_offset.0) + 1,
                    (true, None) => 1,
                };
                let before = context_lines(&line.before);
                let after = context_lines(&line.after);

                let first = number - before.len() as i64;
                if let (GapMarkers::Shown, Some(last)) = (self.gaps, last_end)
                    && first > last + 1
                {
                    output.push(b"--".to_vec());
                }
                for (offset, text) in before.iter().enumerate() {
                    output.push(context_line(&path, first + offset as i64, text));
                }
                let text = trim_newlines(&line.line);
                output.push(match_line(&path, number, column, &highlight(&text, line)));
                for (offset, text) in after.iter().enumerate() {
                    output.push(context_line(&path, number + offset as i64 + 1, text));
                }
                last_end = Some(number + after.len() as i64);
            }
        }
        output.join(&b'\n')
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line_match(
        number: u32,
        text: &str,
        context: (&str, &str),
        fragments: &[(u32, u32)],
    ) -> zoekt_index::LineMatch {
        let side = |lines: &str| match lines {
            "" => zoekt_index::SurroundingLines::Absent,
            lines => zoekt_index::SurroundingLines::Lines(lines.as_bytes().to_vec()),
        };
        zoekt_index::LineMatch {
            line: text.as_bytes().to_vec(),
            line_start: zoekt_index::ByteOffset(0),
            line_end: zoekt_index::ByteOffset(0),
            line_number: zoekt_index::LineNumber(number),
            before: side(context.0),
            after: side(context.1),
            file_name: zoekt_index::MatchSite::Content,
            score: 0.0,
            debug_score: String::new(),
            line_fragments: fragments
                .iter()
                .map(|&(offset, length)| zoekt_index::LineFragmentMatch {
                    line_offset: zoekt_index::LineOffset(offset),
                    offset: zoekt_index::ByteOffset(0),
                    match_length: zoekt_index::ByteLen(length),
                    symbol_info: zoekt_index::SymbolInfo::NoSymbol,
                })
                .collect(),
        }
    }

    fn file_match(repo: &str, name: &str, matches: zoekt_index::Matches) -> zoekt_index::FileMatch {
        zoekt_index::FileMatch {
            file_name: zoekt_index::FileName::from(name.as_bytes().to_vec()),
            repository: zoekt_index::RepoName::try_from(repo.to_owned()).unwrap(),
            sub_repository: zoekt_index::SubRepository::Root,
            version: zoekt_index::FileVersion::Unbranched,
            language: String::new(),
            debug: String::new(),
            branches: Vec::new(),
            matches,
            content: zoekt_index::FileContent::Omitted,
            checksum: Default::default(),
            score: 0.0,
            repository_priority: 0.0,
            repository_id: Default::default(),
        }
    }

    /// r/a.go with matches on lines 5 (with context) and 1, r/b.go with
    /// only chunk matches, and q/c.go with a match on line 1.
    fn result() -> zoekt_index::SearchResult {
        zoekt_index::SearchResult {
            files: vec![
                file_match(
                    "r",
                    "a.go",
                    zoekt_index::Matches::Lines(vec![
                        line_match(5, "match five\n", ("three\nfour\n", "six\n"), &[(6, 4)]),
                        line_match(1, "one", ("", ""), &[]),
                    ]),
                ),
                file_match("r", "b.go", zoekt_index::Matches::Chunks(Vec::new())),
                file_match(
                    "q",
                    "c.go",
                    zoekt_index::Matches::Lines(vec![line_match(1, "c", ("", ""), &[(0, 1)])]),
                ),
            ]
            .into(),
            ..Default::default()
        }
    }

    fn choices() -> OutputChoices {
        OutputChoices {
            encoding: Encoding::Text,
            line_format: LineFormat::Ripgrep,
            position: Position::Line,
            listing: Listing::Matches,
            color: When::Never,
            heading: When::Never,
            gaps: GapMarkers::Hidden,
        }
    }

    fn ripgrep(choices: OutputChoices) -> String {
        let output = SearchOutput::new(
            choices,
            CliOutputMode::Lines,
            Stdout::Redirected,
            NoColor::Unset,
        );
        String::from_utf8(output.render(&result())).unwrap()
    }

    fn format(output: SearchOutput) -> RipgrepFormat {
        match output {
            SearchOutput::Ripgrep(format) => format,
            other => panic!("expected ripgrep output, got {other:?}"),
        }
    }

    #[test]
    fn json_encoding_wins_over_every_mode() {
        let json = OutputChoices {
            encoding: Encoding::Json,
            ..choices()
        };
        for mode in [
            CliOutputMode::Lines,
            CliOutputMode::Files,
            CliOutputMode::Repos,
            CliOutputMode::Unrecognized,
        ] {
            assert_eq!(
                SearchOutput::new(json, mode, Stdout::Terminal, NoColor::Unset),
                SearchOutput::Json(mode)
            );
        }
    }

    #[test]
    fn repos_and_files_modes_print_plain_listings() {
        assert_eq!(
            SearchOutput::new(
                choices(),
                CliOutputMode::Repos,
                Stdout::Terminal,
                NoColor::Unset
            ),
            SearchOutput::Plain(PlainListing::Repos)
        );
        assert_eq!(
            SearchOutput::new(
                choices(),
                CliOutputMode::Files,
                Stdout::Terminal,
                NoColor::Unset
            ),
            SearchOutput::Plain(PlainListing::Paths)
        );
    }

    #[test]
    fn auto_heading_and_color_follow_the_terminal() {
        let auto = OutputChoices {
            color: When::Auto,
            heading: When::Auto,
            ..choices()
        };
        let terminal = format(SearchOutput::new(
            auto,
            CliOutputMode::Lines,
            Stdout::Terminal,
            NoColor::Unset,
        ));
        assert_eq!(
            (terminal.layout, terminal.palette),
            (Layout::Heading, Palette::Ansi)
        );
        let redirected = format(SearchOutput::new(
            auto,
            CliOutputMode::Lines,
            Stdout::Redirected,
            NoColor::Unset,
        ));
        assert_eq!(
            (redirected.layout, redirected.palette),
            (Layout::Inline, Palette::Plain)
        );
    }

    #[test]
    fn no_color_turns_off_auto_color_only() {
        let auto = OutputChoices {
            color: When::Auto,
            ..choices()
        };
        let output = format(SearchOutput::new(
            auto,
            CliOutputMode::Lines,
            Stdout::Terminal,
            NoColor::Set,
        ));
        assert_eq!(output.palette, Palette::Plain);
        let always = OutputChoices {
            color: When::Always,
            ..choices()
        };
        let output = format(SearchOutput::new(
            always,
            CliOutputMode::Lines,
            Stdout::Redirected,
            NoColor::Set,
        ));
        assert_eq!(output.palette, Palette::Ansi);
    }

    #[test]
    fn vimgrep_never_uses_headings() {
        let vimgrep = OutputChoices {
            line_format: LineFormat::Vimgrep,
            heading: When::Always,
            ..choices()
        };
        let output = format(SearchOutput::new(
            vimgrep,
            CliOutputMode::Unrecognized,
            Stdout::Terminal,
            NoColor::Unset,
        ));
        assert_eq!(output.layout, Layout::Inline);
        let auto = OutputChoices {
            heading: When::Auto,
            ..vimgrep
        };
        let output = format(SearchOutput::new(
            auto,
            CliOutputMode::Lines,
            Stdout::Terminal,
            NoColor::Unset,
        ));
        assert_eq!(output.layout, Layout::Inline);
    }

    #[test]
    fn inline_lines_show_path_line_number_and_context() {
        assert_eq!(
            ripgrep(choices()),
            "r/a.go:1:one\nr/a.go-3-three\nr/a.go-4-four\nr/a.go:5:match five\nr/a.go-6-six\nq/c.go:1:c"
        );
    }

    #[test]
    fn gap_markers_separate_non_adjacent_groups() {
        let gaps = OutputChoices {
            gaps: GapMarkers::Shown,
            ..choices()
        };
        assert_eq!(
            ripgrep(gaps),
            "r/a.go:1:one\n--\nr/a.go-3-three\nr/a.go-4-four\nr/a.go:5:match five\nr/a.go-6-six\nq/c.go:1:c"
        );
    }

    #[test]
    fn heading_layout_prints_each_path_once() {
        let heading = OutputChoices {
            heading: When::Always,
            ..choices()
        };
        // The skipped chunk-only file still counts toward the blank line.
        assert_eq!(
            ripgrep(heading),
            "r/a.go\n1:one\n3-three\n4-four\n5:match five\n6-six\n\nq/c.go\n1:c"
        );
    }

    #[test]
    fn hidden_positions_print_only_paths_and_text() {
        let hidden = OutputChoices {
            position: Position::Hidden,
            ..choices()
        };
        assert_eq!(
            ripgrep(hidden),
            "r/a.go:one\nr/a.go-three\nr/a.go-four\nr/a.go:match five\nr/a.go-six\nq/c.go:c"
        );
        let heading = OutputChoices {
            heading: When::Always,
            ..hidden
        };
        assert_eq!(
            ripgrep(heading),
            "r/a.go\none\nthree\nfour\nmatch five\nsix\n\nq/c.go\nc"
        );
    }

    #[test]
    fn vimgrep_shows_one_based_columns_of_the_first_fragment() {
        let vimgrep = OutputChoices {
            line_format: LineFormat::Vimgrep,
            position: Position::LineAndColumn,
            ..choices()
        };
        assert_eq!(
            ripgrep(vimgrep),
            "r/a.go:1:1:one\nr/a.go-3-three\nr/a.go-4-four\nr/a.go:5:7:match five\nr/a.go-6-six\nq/c.go:1:1:c"
        );
    }

    #[test]
    fn column_only_positions_omit_line_numbers_on_matches() {
        let column = OutputChoices {
            position: Position::Column,
            ..choices()
        };
        assert_eq!(
            ripgrep(column),
            "r/a.go:1:one\nr/a.go-three\nr/a.go-four\nr/a.go:7:match five\nr/a.go-six\nq/c.go:1:c"
        );
    }

    #[test]
    fn color_styles_paths_numbers_and_matched_text() {
        let color = OutputChoices {
            color: When::Always,
            ..choices()
        };
        let mut only_c = result();
        only_c.files.0.drain(..2);
        let output = SearchOutput::new(
            color,
            CliOutputMode::Lines,
            Stdout::Redirected,
            NoColor::Unset,
        );
        assert_eq!(
            String::from_utf8(output.render(&only_c)).unwrap(),
            "\x1b[35mq/c.go\x1b[0m:\x1b[32m1\x1b[0m:\x1b[1;31mc\x1b[0m"
        );
        let mut only_a = result();
        only_a.files.0.truncate(1);
        let rendered = String::from_utf8(output.render(&only_a)).unwrap();
        assert!(
            rendered.contains("\x1b[35mr/a.go\x1b[0m:\x1b[32m5\x1b[0m:match \x1b[1;31mfive\x1b[0m"),
            "{rendered:?}"
        );
        assert!(
            rendered.contains("\x1b[35mr/a.go\x1b[0m-\x1b[32m3\x1b[0m-three"),
            "{rendered:?}"
        );
    }

    #[test]
    fn highlights_past_the_line_end_are_clamped() {
        let color = OutputChoices {
            color: When::Always,
            position: Position::Hidden,
            heading: When::Always,
            ..choices()
        };
        let result = zoekt_index::SearchResult {
            files: vec![file_match(
                "r",
                "x",
                zoekt_index::Matches::Lines(vec![line_match(
                    1,
                    "ab",
                    ("", ""),
                    &[(1, 10), (50, 2)],
                )]),
            )]
            .into(),
            ..Default::default()
        };
        let output = SearchOutput::new(
            color,
            CliOutputMode::Lines,
            Stdout::Redirected,
            NoColor::Unset,
        );
        assert_eq!(
            String::from_utf8(output.render(&result)).unwrap(),
            "\x1b[35mr/x\x1b[0m\na\x1b[1;31mb\x1b[0m\x1b[1;31m\x1b[0m"
        );
    }

    #[test]
    fn files_with_matches_lists_every_file_path() {
        let files_only = OutputChoices {
            listing: Listing::FilesOnly,
            ..choices()
        };
        assert_eq!(ripgrep(files_only), "r/a.go\nr/b.go\nq/c.go");
    }

    #[test]
    fn plain_listings_are_unique_and_sorted() {
        let mut result = result();
        result.files.push(file_match(
            "q",
            "c.go",
            zoekt_index::Matches::Lines(Vec::new()),
        ));
        assert_eq!(
            SearchOutput::Plain(PlainListing::Repos).render(&result),
            b"q\nr"
        );
        assert_eq!(
            SearchOutput::Plain(PlainListing::Paths).render(&result),
            b"q/c.go\nr/a.go\nr/b.go"
        );
    }

    #[test]
    fn json_lines_group_matched_lines_without_context() {
        let mut result = result();
        result.stats.file_count = 9;
        assert_eq!(
            String::from_utf8(SearchOutput::Json(CliOutputMode::Lines).render(&result)).unwrap(),
            r#"{"results":{"q:c.go":{"1":"c"},"r:a.go":{"1":"one","5":"match five"}},"returned":3,"total_matches":9,"truncated":true}"#
        );
    }

    #[test]
    fn json_files_and_repos_list_unique_names() {
        assert_eq!(
            String::from_utf8(SearchOutput::Json(CliOutputMode::Files).render(&result())).unwrap(),
            r#"{"results":["q:c.go","r:a.go","r:b.go"],"returned":3,"total_matches":3,"truncated":false}"#
        );
        assert_eq!(
            String::from_utf8(SearchOutput::Json(CliOutputMode::Repos).render(&result())).unwrap(),
            r#"{"results":["q","r"],"returned":3,"total_matches":3,"truncated":false}"#
        );
    }

    #[test]
    fn repo_lists_print_names_or_a_json_envelope() {
        let repos = [
            zoekt_index::RepoName::try_from("a/b/c".to_owned()).unwrap(),
            zoekt_index::RepoName::try_from("d/e/f".to_owned()).unwrap(),
        ];
        assert_eq!(
            SearchOutput::Plain(PlainListing::Repos).render_repo_list(&repos),
            b"a/b/c\nd/e/f"
        );
        assert_eq!(
            SearchOutput::Ripgrep(format(SearchOutput::new(
                choices(),
                CliOutputMode::Lines,
                Stdout::Redirected,
                NoColor::Unset
            )))
            .render_repo_list(&repos),
            b"a/b/c\nd/e/f"
        );
        assert_eq!(
            String::from_utf8(SearchOutput::Json(CliOutputMode::Repos).render_repo_list(&repos))
                .unwrap(),
            r#"{"results":["a/b/c","d/e/f"],"returned":2,"total_matches":2,"truncated":false}"#
        );
        assert_eq!(
            SearchOutput::Plain(PlainListing::Repos).render_repo_list(&[]),
            b""
        );
    }
}
