use crate::last_input::LastInput;

/// The data of the search box and about pages (Go SearchBoxInput).
#[derive(Clone, Debug)]
pub(crate) struct SearchBoxInput {
    pub(crate) last: LastInput,
    pub(crate) stats: zoekt_index::RepoStats,
    pub(crate) uptime: zoekt_index::NanoDuration,
}
