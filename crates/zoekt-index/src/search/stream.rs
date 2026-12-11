//! Go streamSearch: search the selected shards on parallel workers and feed
//! their results to the collector.

use std::sync::mpsc::{self, TrySendError};
use std::sync::{Arc, Mutex, PoisonError};

use super::collect::Collector;
use super::error::SearchError;
use super::ranked::RankedShard;
use super::sched::Process;
use super::select::Selection;
use crate::{SearchContext, SearchOptions, SearchResult};

impl Selection {
    /// Searches each shard on up to one worker per CPU, in rank order. Once
    /// TotalMaxMatchCount is exceeded, or a shard fails, no further shard is
    /// handed out; shards already handed out still finish. The last shard
    /// error is returned after every pending result was consumed.
    pub(crate) fn search(
        self,
        ctx: &SearchContext,
        process: &mut Process<'_>,
        opts: &SearchOptions,
        collector: &mut Collector<'_>,
    ) -> Result<(), SearchError> {
        let Selection { shards, q } = self;
        if shards.is_empty() {
            return Ok(());
        }

        let parallelism = std::thread::available_parallelism().map_or(1, |n| n.get());
        let workers = parallelism.min(shards.len());
        let q = &q;

        // Both channels hold up to one item per worker, as Go's buffered
        // channels do; a shard in the work buffer counts as handed out.
        let (work_tx, work_rx) = mpsc::sync_channel::<Arc<RankedShard>>(workers);
        let work_rx = Mutex::new(work_rx);
        let (result_tx, result_rx) =
            mpsc::sync_channel::<Result<SearchResult, SearchError>>(workers);

        std::thread::scope(|scope| {
            for _ in 0..workers {
                let result_tx = result_tx.clone();
                let work_rx = &work_rx;
                scope.spawn(move || {
                    loop {
                        let next = work_rx
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .recv();
                        let Ok(shard) = next else { break };
                        if result_tx.send(shard.search(ctx, q, opts)).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(result_tx);

            let mut work = Some(work_tx);
            let mut handed_out = 0;
            let mut total_match_count: i64 = 0;
            let mut err = None;

            loop {
                // Let the process give up its time slice; shard searches
                // handle context errors themselves.
                let _ = process.yield_now(ctx);

                if let Some(tx) = &work {
                    match tx.try_send(Arc::clone(&shards[handed_out])) {
                        Ok(()) => {
                            handed_out += 1;
                            if handed_out == shards.len() {
                                work = None;
                            }
                            continue;
                        }
                        // Every worker is busy: wait for a result.
                        Err(TrySendError::Full(_)) => {}
                        Err(TrySendError::Disconnected(_)) => work = None,
                    }
                }

                let Ok(result) = result_rx.recv() else { break };
                match result {
                    Err(shard_err) => {
                        // Stop handing out shards, but consume the pending
                        // results.
                        work = None;
                        err = Some(shard_err);
                    }
                    Ok(mut result) => {
                        total_match_count = total_match_count.saturating_add(
                            i64::try_from(result.stats.match_count).unwrap_or(i64::MAX),
                        );
                        let limit = opts.total_max_match_count.0;
                        if limit > 0 && total_match_count > limit && work.is_some() {
                            // Shards never handed to a worker are abandoned;
                            // report them once, on this result.
                            result.stats.shards_skipped += shards.len() - handed_out;
                            work = None;
                        }
                        result.send_by_repository(collector);
                    }
                }
            }

            err.map_or(Ok(()), Err)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SchedulingClass;
    use crate::search::collect::Aggregate;
    use crate::search::sched::{Admission, Scheduler};
    use crate::search::set::tests::{alpha_and_beta, loaded};
    use std::num::NonZeroUsize;

    fn run(query: &str) -> Result<Aggregate, SearchError> {
        let dir = tempfile::tempdir().unwrap();
        let set = alpha_and_beta(dir.path());
        let scheduler = Scheduler::new(NonZeroUsize::MIN);
        let ctx = SearchContext::background();
        let mut process = scheduler
            .acquire(&ctx, SchedulingClass::Interactive, Admission::Wait)
            .unwrap();
        let opts = SearchOptions::default();
        let mut collector = Collector::new(&opts);
        loaded(&set).select(query.parse().unwrap()).search(
            &ctx,
            &mut process,
            &opts,
            &mut collector,
        )?;
        Ok(collector.finish())
    }

    #[test]
    fn collects_results_of_every_selected_shard() {
        let Aggregate::Collected(result) = run("foo").unwrap() else {
            panic!("expected collected results");
        };
        assert_eq!(result.files.len(), 2);
        assert_eq!(result.stats.shards_scanned, 2);
    }

    #[test]
    fn empty_selection_collects_nothing() {
        assert!(matches!(run("repo:gamma foo").unwrap(), Aggregate::Empty));
    }

    #[test]
    fn shard_error_is_returned_after_all_results() {
        assert!(matches!(
            run("type:repo foo"),
            Err(SearchError::MatchTree(
                crate::MatchTreeError::UnresolvedTypeRepo
            ))
        ));
    }
}
