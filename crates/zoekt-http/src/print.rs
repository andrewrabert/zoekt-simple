use zoekt_index::{FileContent, FileMatch, FileName, RepoName};

use crate::last_input::LastInput;
use crate::request::PrintRequest;
use crate::snippet::Snippet;

/// The print page (Go PrintInput): a whole file, line by line.
#[derive(Clone, Debug)]
pub(crate) struct PrintInput {
    pub(crate) repo: RepoName,
    pub(crate) name: FileName,
    pub(crate) lines: Vec<Snippet>,
    pub(crate) last: LastInput,
}

impl PrintInput {
    pub(crate) fn new(request: &PrintRequest, file: FileMatch) -> PrintInput {
        let content: &[u8] = match &file.content {
            FileContent::Whole(content) => content.as_slice(),
            FileContent::Omitted => &[],
        };
        PrintInput {
            lines: content.split(|&b| b == b'\n').map(Snippet::from).collect(),
            repo: file.repository,
            name: file.file_name,
            last: LastInput {
                query: request.query_text.clone(),
                num: request.num,
                ..Default::default()
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zoekt_index::{Checksum, FileVersion, Matches, QueryValues, SubRepository};

    fn file(content: FileContent) -> FileMatch {
        FileMatch {
            file_name: FileName::from(b"dir/a.go".to_vec()),
            repository: RepoName::try_from("github.com/x/y".to_owned()).unwrap(),
            sub_repository: SubRepository::Root,
            version: FileVersion::Unbranched,
            language: "Go".to_owned(),
            debug: String::new(),
            branches: Vec::new(),
            matches: Matches::Lines(Vec::new()),
            content,
            checksum: Checksum::default(),
            score: 0.0,
            repository_priority: 0.0,
            repository_id: zoekt_query::RepoId::from(0),
        }
    }

    fn request() -> PrintRequest {
        PrintRequest::from(&QueryValues::from(
            "f=dir%2Fa.go&r=github.com%2Fx%2Fy&q=needle&num=9",
        ))
    }

    fn lines(input: &PrintInput) -> Vec<&[u8]> {
        input.lines.iter().map(Snippet::as_bytes).collect()
    }

    #[test]
    fn splits_the_whole_file_into_lines() {
        let input = PrintInput::new(&request(), file(FileContent::Whole(b"a\nb\n".to_vec())));
        assert_eq!(lines(&input), [&b"a"[..], b"b", b""]);
        assert_eq!(
            input.repo,
            RepoName::try_from("github.com/x/y".to_owned()).unwrap()
        );
        assert_eq!(input.name.as_bytes(), b"dir/a.go");
    }

    #[test]
    fn omitted_content_is_one_empty_line() {
        let input = PrintInput::new(&request(), file(FileContent::Omitted));
        assert_eq!(lines(&input), [&b""[..]]);
    }

    #[test]
    fn carries_the_query_and_page_size_but_not_focus() {
        let input = PrintInput::new(&request(), file(FileContent::Omitted));
        assert_eq!(
            input.last.query,
            crate::last_input::QueryText::from("needle")
        );
        assert_eq!(input.last.num, crate::last_input::MaxResults(9));
        assert_eq!(
            input.last.auto_focus,
            crate::last_input::AutoFocus::Unfocused
        );
    }
}
