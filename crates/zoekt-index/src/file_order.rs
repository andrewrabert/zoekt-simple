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
