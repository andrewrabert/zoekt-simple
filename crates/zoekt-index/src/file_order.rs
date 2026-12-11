//! The order results are shown in (Go `SortFiles`, `boostNovelExtension`).

use crate::file_match::{FileMatch, FileName};
use crate::go_sort::GoSort;

impl FileMatch {
    /// Go `SortFiles`: by descending score with Go's unstable sort, then a
    /// file with an extension not among the top two is boosted to third place.
    pub(crate) fn sort_files(files: &mut [FileMatch]) {
        files.go_sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        FileMatch::boost_novel_extension(files);
    }

    /// Go `boostNovelExtension(ms, 2, 0.9)`.
    fn boost_novel_extension(files: &mut [FileMatch]) {
        const BOOST_OFFSET: usize = 2;
        const MIN_SCORE_RATIO: f64 = 0.9;

        if files.len() <= BOOST_OFFSET + 1 {
            return;
        }

        let (top, candidates) = files.split_at_mut(BOOST_OFFSET);

        // Don't boost something significantly different to the result it replaces.
        let min_score_for_novelty = candidates[0].score * MIN_SCORE_RATIO;

        // Look for an extension that isn't among the top extensions.
        let extensions: Vec<&[u8]> = top.iter().map(|file| file.file_name.extension()).collect();

        // Do not assume sorted: this may be called on subsets.
        let novel = candidates.iter().position(|candidate| {
            candidate.score.partial_cmp(&min_score_for_novelty) != Some(std::cmp::Ordering::Less)
                && !extensions.contains(&candidate.file_name.extension())
        });
        if let Some(found) = novel {
            // Boost to the front of the candidates by adjacent swaps.
            candidates[..=found].rotate_right(1);
        }
    }
}

impl FileName {
    /// Go `path.Ext`: the suffix from the last '.' in the final
    /// slash-separated element, or empty.
    pub(crate) fn extension(&self) -> &[u8] {
        let bytes = self.as_bytes();
        for (i, &byte) in bytes.iter().enumerate().rev() {
            if byte == b'/' {
                break;
            }
            if byte == b'.' {
                return &bytes[i..];
            }
        }
        &[]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_match::{Checksum, FileContent, FileVersion, Matches, SubRepository};
    use crate::repository::RepoName;

    fn file(name: &str, score: f64) -> FileMatch {
        FileMatch {
            file_name: FileName::from(name.as_bytes().to_vec()),
            repository: RepoName::try_from(String::from("repo")).unwrap(),
            sub_repository: SubRepository::Root,
            version: FileVersion::Unbranched,
            language: String::new(),
            debug: String::new(),
            branches: Vec::new(),
            matches: Matches::Lines(Vec::new()),
            content: FileContent::Omitted,
            checksum: Checksum::default(),
            score,
            repository_priority: 0.0,
            repository_id: zoekt_query::RepoId::default(),
        }
    }

    fn names(files: &[FileMatch]) -> Vec<String> {
        files.iter().map(|f| f.file_name.to_string()).collect()
    }

    #[test]
    fn sorts_by_descending_score() {
        let mut files = vec![file("a.go", 1.0), file("b.go", 3.0), file("c.go", 2.0)];
        FileMatch::sort_files(&mut files);
        assert_eq!(names(&files), ["b.go", "c.go", "a.go"]);
    }

    #[test]
    fn boosts_close_scoring_novel_extension_to_third_place() {
        let mut files = vec![
            file("a.go", 10.0),
            file("b.go", 9.0),
            file("c.go", 8.5),
            file("d.md", 8.0),
        ];
        FileMatch::sort_files(&mut files);
        assert_eq!(names(&files), ["a.go", "b.go", "d.md", "c.go"]);
    }

    #[test]
    fn does_not_boost_novel_extension_scoring_below_ninety_percent() {
        let mut files = vec![
            file("a.go", 10.0),
            file("b.go", 9.0),
            file("c.go", 8.5),
            file("d.md", 7.0),
        ];
        FileMatch::sort_files(&mut files);
        assert_eq!(names(&files), ["a.go", "b.go", "c.go", "d.md"]);
    }

    #[test]
    fn third_place_already_novel_stays_put() {
        let mut files = vec![
            file("a.go", 10.0),
            file("b.go", 9.0),
            file("c.rs", 8.5),
            file("d.md", 8.4),
        ];
        FileMatch::sort_files(&mut files);
        assert_eq!(names(&files), ["a.go", "b.go", "c.rs", "d.md"]);
    }

    #[test]
    fn three_or_fewer_files_are_never_boosted() {
        let mut files = vec![file("a.go", 10.0), file("b.go", 9.0), file("c.md", 8.9)];
        FileMatch::sort_files(&mut files);
        assert_eq!(names(&files), ["a.go", "b.go", "c.md"]);
    }

    #[test]
    fn extension_is_suffix_from_last_dot_of_final_element() {
        let ext = |name: &str| {
            FileName::from(name.as_bytes().to_vec())
                .extension()
                .to_vec()
        };
        assert_eq!(ext("dir/x.tar.gz"), b".gz");
        assert_eq!(ext(".bashrc"), b".bashrc");
        assert_eq!(ext("noext"), b"");
        assert_eq!(ext("a.d/file"), b"");
        assert_eq!(ext("trailing."), b".");
        assert_eq!(ext(""), b"");
    }
}
