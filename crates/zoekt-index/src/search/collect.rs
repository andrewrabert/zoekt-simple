//! Go collectSender and sendByRepository: aggregate shard results into one
//! ranked result.

use std::collections::BTreeMap;

use crate::{FileMatch, GoVec, SearchOptions, SearchResult, Stats, SubRepository};

/// What a [`Collector`] gathered.
#[derive(Debug)]
pub(crate) enum Aggregate {
    Empty,
    Collected(Box<SearchResult>),
}

#[derive(Debug)]
pub(crate) struct Collector<'o> {
    opts: &'o SearchOptions,
    aggregate: Aggregate,
}

impl<'o> Collector<'o> {
    pub(crate) fn new(opts: &'o SearchOptions) -> Collector<'o> {
        Collector {
            opts,
            aggregate: Aggregate::Empty,
        }
    }

    /// Adds a result's stats and files. With a display limit the aggregate is
    /// ranked and truncated after each chunk to stay bounded.
    pub(crate) fn add(&mut self, result: SearchResult) {
        let mut aggregate = match std::mem::replace(&mut self.aggregate, Aggregate::Empty) {
            Aggregate::Collected(aggregate) => aggregate,
            Aggregate::Empty => Box::default(),
        };

        aggregate.stats.add(&result.stats);

        if !result.files.is_empty() {
            aggregate.files.0.extend(result.files.0);

            if self.has_display_limit() {
                // Rank before each truncation so the bounded aggregate stays
                // the result of the chunks seen so far.
                FileMatch::sort_and_truncate(&mut aggregate.files.0, self.opts);
            }

            aggregate.repo_urls.extend(result.repo_urls);
            aggregate.line_fragments.extend(result.line_fragments);
        }

        self.aggregate = Aggregate::Collected(aggregate);
    }

    /// The aggregated result. Without a display limit every file is kept, so
    /// the files are ranked once here.
    pub(crate) fn finish(self) -> Aggregate {
        let has_display_limit = self.has_display_limit();
        match self.aggregate {
            Aggregate::Empty => Aggregate::Empty,
            Aggregate::Collected(mut aggregate) => {
                if !has_display_limit {
                    FileMatch::sort_and_truncate(&mut aggregate.files.0, self.opts);
                }
                Aggregate::Collected(aggregate)
            }
        }
    }

    fn has_display_limit(&self) -> bool {
        self.opts.max_doc_display_count.0 > 0 || self.opts.max_match_display_count.0 > 0
    }
}

impl SearchResult {
    /// Go sendByRepository: splits a shard result into one result per run of
    /// files from the same repository (by ID and name), each with the URL
    /// templates of that repository and its subrepositories. Each run is
    /// sorted; the stats travel with the last run.
    pub(crate) fn send_by_repository(mut self, collector: &mut Collector<'_>) {
        if self.repo_urls.len() <= 1 || self.files.is_empty() {
            FileMatch::sort_files(&mut self.files.0);
            collector.add(self);
            return;
        }

        let files = std::mem::take(&mut self.files.0);

        let mut runs = Vec::new();
        let mut start = 0;
        for (i, file) in files.iter().enumerate() {
            // Repositories indexed without an ID all have ID 0, so names are
            // compared too.
            if file.repository_id != files[start].repository_id
                || file.repository != files[start].repository
            {
                runs.push(i - start);
                start = i;
            }
        }
        runs.push(files.len() - start);

        let last = runs.len() - 1;
        let mut files = files.into_iter();
        for (n, len) in runs.into_iter().enumerate() {
            let mut run: Vec<FileMatch> = files.by_ref().take(len).collect();
            FileMatch::sort_files(&mut run);

            let repo = run[0].repository.clone();
            // Go reads a missing map entry as "".
            let mut repo_urls = BTreeMap::from([(
                repo.clone(),
                self.repo_urls.get(&repo).cloned().unwrap_or_default(),
            )]);
            let mut line_fragments = BTreeMap::from([(
                repo.clone(),
                self.line_fragments.get(&repo).cloned().unwrap_or_default(),
            )]);

            for file in &run {
                let SubRepository::Sub { name, .. } = &file.sub_repository else {
                    continue;
                };
                if !repo_urls.contains_key(name)
                    && let Some(url) = self.repo_urls.get(name)
                {
                    repo_urls.insert(name.clone(), url.clone());
                }
                if !line_fragments.contains_key(name)
                    && let Some(fragment) = self.line_fragments.get(name)
                {
                    line_fragments.insert(name.clone(), fragment.clone());
                }
            }

            // Stats must stay aggregatable, so they go with the last result.
            let stats = if n == last {
                std::mem::take(&mut self.stats)
            } else {
                Stats::default()
            };

            collector.add(SearchResult {
                stats,
                files: GoVec(run),
                repo_urls,
                line_fragments,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Checksum, DocLimit, FileContent, FileName, FileUrlTemplate, FileVersion,
        LineFragmentTemplate, Matches, RepoName, SubRepoPath,
    };

    fn file(repo: &str, name: &str, score: f64) -> FileMatch {
        FileMatch {
            file_name: FileName::from(name.as_bytes().to_vec()),
            repository: RepoName::try_from(repo.to_owned()).unwrap(),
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

    fn collected(collector: Collector<'_>) -> SearchResult {
        match collector.finish() {
            Aggregate::Collected(result) => *result,
            Aggregate::Empty => panic!("expected a collected result"),
        }
    }

    fn names(result: &SearchResult) -> Vec<String> {
        result
            .files
            .iter()
            .map(|f| f.file_name.to_string())
            .collect()
    }

    fn url(text: &str) -> FileUrlTemplate {
        FileUrlTemplate(text.to_owned())
    }

    #[test]
    fn nothing_added_is_empty() {
        let opts = SearchOptions::default();
        assert!(matches!(Collector::new(&opts).finish(), Aggregate::Empty));
    }

    #[test]
    fn result_without_files_still_counts_its_stats() {
        let opts = SearchOptions::default();
        let mut collector = Collector::new(&opts);
        collector.add(SearchResult {
            stats: Stats {
                shards_skipped: 2,
                ..Stats::default()
            },
            repo_urls: BTreeMap::from([(RepoName::try_from("r".to_owned()).unwrap(), url("u"))]),
            ..SearchResult::default()
        });
        let result = collected(collector);
        assert_eq!(result.stats.shards_skipped, 2);
        assert!(result.files.is_empty());
        assert!(
            result.repo_urls.is_empty(),
            "templates come only with files"
        );
    }

    #[test]
    fn ranks_all_files_once_at_the_end_without_display_limit() {
        let opts = SearchOptions::default();
        let mut collector = Collector::new(&opts);
        collector.add(SearchResult {
            files: GoVec(vec![file("r", "low.go", 1.0)]),
            stats: Stats {
                match_count: 1,
                ..Stats::default()
            },
            ..SearchResult::default()
        });
        collector.add(SearchResult {
            files: GoVec(vec![file("r", "high.go", 9.0), file("r", "mid.go", 5.0)]),
            stats: Stats {
                match_count: 2,
                ..Stats::default()
            },
            ..SearchResult::default()
        });
        let result = collected(collector);
        assert_eq!(names(&result), ["high.go", "mid.go", "low.go"]);
        assert_eq!(result.stats.match_count, 3);
    }

    #[test]
    fn display_limit_keeps_the_best_files_seen_so_far() {
        let opts = SearchOptions {
            max_doc_display_count: DocLimit(2),
            ..SearchOptions::default()
        };
        let mut collector = Collector::new(&opts);
        collector.add(SearchResult {
            files: GoVec(vec![
                file("r", "a.go", 1.0),
                file("r", "b.go", 3.0),
                file("r", "c.go", 2.0),
            ]),
            ..SearchResult::default()
        });
        collector.add(SearchResult {
            files: GoVec(vec![file("r", "d.go", 2.5)]),
            ..SearchResult::default()
        });
        assert_eq!(names(&collected(collector)), ["b.go", "d.go"]);
    }

    #[test]
    fn single_repository_result_is_sorted_and_added_whole() {
        let opts = SearchOptions::default();
        let mut collector = Collector::new(&opts);
        let result = SearchResult {
            files: GoVec(vec![file("r", "a.go", 1.0), file("r", "b.go", 2.0)]),
            repo_urls: BTreeMap::from([(RepoName::try_from("r".to_owned()).unwrap(), url("u"))]),
            ..SearchResult::default()
        };
        result.send_by_repository(&mut collector);
        let result = collected(collector);
        assert_eq!(names(&result), ["b.go", "a.go"]);
        assert_eq!(
            result.repo_urls,
            BTreeMap::from([(RepoName::try_from("r".to_owned()).unwrap(), url("u"))])
        );
    }

    #[test]
    fn multi_repository_result_carries_only_templates_of_its_runs() {
        let opts = SearchOptions::default();
        let mut collector = Collector::new(&opts);
        let mut sub_file = file("a", "sub/x.go", 1.0);
        sub_file.sub_repository = SubRepository::Sub {
            name: RepoName::try_from("a/sub".to_owned()).unwrap(),
            path: SubRepoPath("sub".to_owned()),
        };
        let result = SearchResult {
            stats: Stats {
                match_count: 3,
                ..Stats::default()
            },
            files: GoVec(vec![
                file("a", "a.go", 1.0),
                sub_file,
                file("b", "b.go", 2.0),
            ]),
            repo_urls: BTreeMap::from([
                (RepoName::try_from("a".to_owned()).unwrap(), url("ua")),
                (RepoName::try_from("a/sub".to_owned()).unwrap(), url("usub")),
                (RepoName::try_from("unused".to_owned()).unwrap(), url("ux")),
            ]),
            line_fragments: BTreeMap::from([(
                RepoName::try_from("a".to_owned()).unwrap(),
                LineFragmentTemplate("#L{{.LineNumber}}".to_owned()),
            )]),
        };
        result.send_by_repository(&mut collector);
        let result = collected(collector);
        assert_eq!(
            result.repo_urls,
            BTreeMap::from([
                (RepoName::try_from("a".to_owned()).unwrap(), url("ua")),
                (RepoName::try_from("a/sub".to_owned()).unwrap(), url("usub")),
                (RepoName::try_from("b".to_owned()).unwrap(), url("")),
            ])
        );
        assert_eq!(
            result.line_fragments,
            BTreeMap::from([
                (
                    RepoName::try_from("a".to_owned()).unwrap(),
                    LineFragmentTemplate("#L{{.LineNumber}}".to_owned())
                ),
                (
                    RepoName::try_from("b".to_owned()).unwrap(),
                    LineFragmentTemplate::default()
                ),
            ])
        );
        assert_eq!(result.stats.match_count, 3, "stats are counted once");
        assert_eq!(names(&result), ["b.go", "a.go", "sub/x.go"]);
    }

    #[test]
    fn repositories_with_same_name_but_different_ids_form_separate_runs() {
        let opts = SearchOptions {
            max_doc_display_count: DocLimit(10),
            ..SearchOptions::default()
        };
        let mut collector = Collector::new(&opts);
        let mut other = file("a", "z.go", 5.0);
        other.repository_id = zoekt_query::RepoId::from(2);
        let result = SearchResult {
            files: GoVec(vec![file("a", "x.go", 1.0), other, file("a", "y.go", 3.0)]),
            repo_urls: BTreeMap::from([
                (RepoName::try_from("a".to_owned()).unwrap(), url("ua")),
                (RepoName::try_from("b".to_owned()).unwrap(), url("ub")),
            ]),
            ..SearchResult::default()
        };
        result.send_by_repository(&mut collector);
        assert_eq!(names(&collected(collector)), ["z.go", "y.go", "x.go"]);
    }
}
