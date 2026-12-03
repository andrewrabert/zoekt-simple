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
