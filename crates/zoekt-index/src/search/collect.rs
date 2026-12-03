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
                if name.0.is_empty() {
                    continue;
                }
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
