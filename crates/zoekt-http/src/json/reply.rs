use std::collections::BTreeMap;

use zoekt_index::{
    ByteLen, ByteOffset, Checksum, ChunkContent, ChunkMatch, ChunkSymbolInfo, Column, CommitId,
    FileContent, FileMatch, FileName, FileVersion, FlushReason, GoVec, IndexMetadata,
    LineFragmentMatch, LineFragmentTemplate, LineMatch, LineNumber, LineOffset, ListedRepos,
    ListedReposMap, Location, MatchSite, Matches, MinimalRepoListEntry, NanoDuration, Range,
    RepoList, RepoListEntry, RepoMetadata, RepoName, RepoStats, Repository, RepositoryBranch,
    SearchResult, SkippedFileCount, SkippedFiles, Stats, SubRepoPath, SubRepository,
    SurroundingLines, Symbol, SymbolIndex, SymbolInfo, Tombstone,
};

/// The /api/search reply (Go jsonSearchReply).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SearchReply {
    pub result: SearchResultJson,
}

/// The /api/list reply (Go jsonListReply).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct ListReply {
    pub list: RepoListJson,
}

/// The body of a JSON API error.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ErrorReply {
    pub(crate) error: String,
}

/// A Go []byte on the wire: standard padded base64.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Base64Bytes(#[serde(with = "serde_with::As::<serde_with::base64::Base64>")] pub Vec<u8>);

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SearchResultJson {
    #[serde(flatten)]
    pub stats: StatsJson,
    pub files: Option<Vec<FileMatchJson>>,
    #[serde(rename = "RepoURLs")]
    pub repo_urls: Option<BTreeMap<String, String>>,
    pub line_fragments: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct StatsJson {
    pub content_bytes_loaded: i64,
    pub index_bytes_loaded: i64,
    pub crashes: usize,
    pub duration: i64,
    pub file_count: usize,
    pub shard_files_considered: usize,
    pub files_considered: usize,
    pub files_loaded: usize,
    pub files_skipped: usize,
    pub files_skipped_due_to_cancellation: usize,
    pub shards_scanned: usize,
    pub shards_skipped: usize,
    pub shards_skipped_filter: usize,
    pub match_count: usize,
    pub ngram_matches: usize,
    pub ngram_lookups: usize,
    pub wait: i64,
    pub match_tree_construction: i64,
    pub match_tree_search: i64,
    pub regexps_considered: usize,
    pub flush_reason: u8,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct FileMatchJson {
    pub file_name: String,
    pub repository: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub sub_repository_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub sub_repository_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub version: Option<String>,
    pub language: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub debug: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub branches: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub line_matches: Option<Vec<LineMatchJson>>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub chunk_matches: Option<Vec<ChunkMatchJson>>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub content: Option<Base64Bytes>,
    pub checksum: Base64Bytes,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub score: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub repository_priority: Option<f64>,
    #[serde(
        rename = "RepositoryID",
        skip_serializing_if = "Option::is_none",
        default
    )]
    pub repository_id: Option<u32>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct LineMatchJson {
    pub line: Base64Bytes,
    pub line_start: u32,
    pub line_end: u32,
    pub line_number: u32,
    pub before: Option<Base64Bytes>,
    pub after: Option<Base64Bytes>,
    pub file_name: bool,
    pub score: f64,
    pub debug_score: String,
    pub line_fragments: Option<Vec<LineFragmentMatchJson>>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct LineFragmentMatchJson {
    pub line_offset: u32,
    pub offset: u32,
    pub match_length: u32,
    pub symbol_info: Option<SymbolJson>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SymbolJson {
    pub sym: String,
    pub kind: String,
    pub parent: String,
    pub parent_kind: String,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct ChunkMatchJson {
    pub debug_score: String,
    pub content: Option<Base64Bytes>,
    pub ranges: Option<Vec<RangeJson>>,
    pub symbol_info: Option<Vec<Option<SymbolJson>>>,
    pub file_name: bool,
    pub content_start: LocationJson,
    pub score: f64,
    pub best_line_match: u32,
}

#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct RangeJson {
    pub start: LocationJson,
    pub end: LocationJson,
}

#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct LocationJson {
    pub byte_offset: u32,
    pub line_number: u32,
    pub column: u32,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct RepoListJson {
    pub repos: Option<Vec<RepoListEntryJson>>,
    pub repos_map: Option<BTreeMap<u32, MinimalRepoListEntryJson>>,
    pub crashes: usize,
    pub stats: RepoStatsJson,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct RepoListEntryJson {
    pub repository: RepositoryJson,
    pub index_metadata: IndexMetadataJson,
    pub stats: RepoStatsJson,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct RepositoryJson {
    #[serde(rename = "TenantID")]
    pub tenant_id: i64,
    #[serde(rename = "ID")]
    pub id: u32,
    pub name: String,
    #[serde(rename = "URL")]
    pub url: String,
    pub metadata: Option<BTreeMap<String, String>>,
    pub source: String,
    pub branches: Option<Vec<RepositoryBranchJson>>,
    pub sub_repo_map: Option<BTreeMap<String, RepositoryJson>>,
    #[serde(rename = "CommitURLTemplate")]
    pub commit_url_template: String,
    #[serde(rename = "FileURLTemplate")]
    pub file_url_template: String,
    pub line_fragment_template: String,
    pub raw_config: Option<BTreeMap<String, String>>,
    pub rank: u16,
    pub index_options: String,
    pub has_symbols: bool,
    pub tombstone: bool,
    pub latest_commit_date: chrono::DateTime<chrono::FixedOffset>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub skipped_files: Option<SkippedFilesJson>,
}

#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SkippedFilesJson {
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub too_large: Option<SkippedFileCountJson>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub too_small: Option<SkippedFileCountJson>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub binary: Option<SkippedFileCountJson>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub too_many_trigrams: Option<SkippedFileCountJson>,
}

#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SkippedFileCountJson {
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub default_branch: Option<u64>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct RepositoryBranchJson {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct IndexMetadataJson {
    pub index_format_version: i64,
    pub index_feature_version: i64,
    pub index_min_reader_version: i64,
    pub index_time: chrono::DateTime<chrono::FixedOffset>,
    #[serde(rename = "PlainASCII")]
    pub plain_ascii: bool,
    pub language_map: BTreeMap<String, u16>,
    pub zoekt_version: String,
    #[serde(rename = "ID")]
    pub id: String,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct RepoStatsJson {
    pub repos: usize,
    pub shards: usize,
    pub documents: usize,
    pub index_bytes: i64,
    pub content_bytes: i64,
    pub file_content_bytes: i64,
    pub new_lines_count: u64,
    pub default_branch_new_lines_count: u64,
    pub other_branches_new_lines_count: u64,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct MinimalRepoListEntryJson {
    pub has_symbols: bool,
    pub branches: Option<Vec<RepositoryBranchJson>>,
    pub index_time_unix: i64,
}

/// A search reply that does not convert back into a search result.
#[derive(Debug, thiserror::Error)]
pub enum ReplyError {
    #[error("unknown flush reason {0}")]
    FlushReason(u8),
    #[error("checksum has {0} bytes, expected 8")]
    Checksum(usize),
}

impl From<&SearchResult> for SearchResultJson {
    fn from(result: &SearchResult) -> SearchResultJson {
        SearchResultJson {
            stats: (&result.stats).into(),
            files: Some(result.files.iter().map(FileMatchJson::from).collect())
                .filter(|items: &Vec<_>| !items.is_empty()),
            repo_urls: Some(
                result
                    .repo_urls
                    .iter()
                    .map(|(repo, template)| (repo.0.clone(), template.0.clone()))
                    .collect(),
            ),
            line_fragments: Some(
                result
                    .line_fragments
                    .iter()
                    .map(|(repo, template)| (repo.0.clone(), template.0.clone()))
                    .collect(),
            ),
        }
    }
}

impl From<&Stats> for StatsJson {
    fn from(stats: &Stats) -> StatsJson {
        StatsJson {
            content_bytes_loaded: i64::try_from(stats.content_bytes_loaded).unwrap_or(i64::MAX),
            index_bytes_loaded: i64::try_from(stats.index_bytes_loaded).unwrap_or(i64::MAX),
            crashes: stats.crashes,
            duration: stats.duration.0,
            file_count: stats.file_count,
            shard_files_considered: stats.shard_files_considered,
            files_considered: stats.files_considered,
            files_loaded: stats.files_loaded,
            files_skipped: stats.files_skipped,
            files_skipped_due_to_cancellation: stats.files_skipped_due_to_cancellation,
            shards_scanned: stats.shards_scanned,
            shards_skipped: stats.shards_skipped,
            shards_skipped_filter: stats.shards_skipped_filter,
            match_count: stats.match_count,
            ngram_matches: stats.ngram_matches,
            ngram_lookups: stats.ngram_lookups,
            wait: stats.wait.0,
            match_tree_construction: stats.match_tree_construction.0,
            match_tree_search: stats.match_tree_search.0,
            regexps_considered: stats.regexps_considered,
            flush_reason: stats.flush_reason as u8,
        }
    }
}

impl From<&FileMatch> for FileMatchJson {
    fn from(file: &FileMatch) -> FileMatchJson {
        let (sub_repository_name, sub_repository_path) = match &file.sub_repository {
            SubRepository::Root => (None, None),
            SubRepository::Sub { name, path } => (
                Some(name.0.clone()).filter(|text: &String| !text.is_empty()),
                Some(path.0.clone()).filter(|text: &String| !text.is_empty()),
            ),
        };
        let (line_matches, chunk_matches) = match &file.matches {
            Matches::Lines(lines) => (
                Some(lines.iter().map(LineMatchJson::from).collect())
                    .filter(|items: &Vec<_>| !items.is_empty()),
                None,
            ),
            Matches::Chunks(chunks) => (
                None,
                Some(chunks.iter().map(ChunkMatchJson::from).collect())
                    .filter(|items: &Vec<_>| !items.is_empty()),
            ),
        };
        FileMatchJson {
            file_name: file.file_name.to_string(),
            repository: file.repository.0.clone(),
            sub_repository_name,
            sub_repository_path,
            version: match &file.version {
                FileVersion::Unbranched => None,
                FileVersion::Commit(commit) => {
                    Some(commit.0.clone()).filter(|text: &String| !text.is_empty())
                }
            },
            language: file.language.clone(),
            debug: Some(file.debug.clone()).filter(|text: &String| !text.is_empty()),
            branches: Some(
                file.branches
                    .iter()
                    .map(|branch| branch.0.clone())
                    .collect(),
            )
            .filter(|items: &Vec<_>| !items.is_empty()),
            line_matches,
            chunk_matches,
            content: match &file.content {
                FileContent::Omitted => None,
                FileContent::Whole(content) => {
                    (!content.is_empty()).then(|| Base64Bytes(content.clone()))
                }
            },
            checksum: Base64Bytes(file.checksum.0.to_vec()),
            score: (file.score != 0.0).then_some(file.score),
            repository_priority: (file.repository_priority != 0.0)
                .then_some(file.repository_priority),
            repository_id: Some(u32::from(file.repository_id)).filter(|&id| id != 0),
        }
    }
}

impl From<&LineMatch> for LineMatchJson {
    fn from(line: &LineMatch) -> LineMatchJson {
        let context = |lines: &SurroundingLines| match lines {
            SurroundingLines::Absent => None,
            SurroundingLines::Lines(bytes) => Some(Base64Bytes(bytes.clone())),
        };
        LineMatchJson {
            line: Base64Bytes(line.line.clone()),
            line_start: line.line_start.0,
            line_end: line.line_end.0,
            line_number: line.line_number.0,
            before: context(&line.before),
            after: context(&line.after),
            file_name: line.file_name == MatchSite::FileName,
            score: line.score,
            debug_score: line.debug_score.clone(),
            line_fragments: Some(
                line.line_fragments
                    .iter()
                    .map(LineFragmentMatchJson::from)
                    .collect(),
            )
            .filter(|items: &Vec<_>| !items.is_empty()),
        }
    }
}

impl From<&LineFragmentMatch> for LineFragmentMatchJson {
    fn from(fragment: &LineFragmentMatch) -> LineFragmentMatchJson {
        LineFragmentMatchJson {
            line_offset: fragment.line_offset.0,
            offset: fragment.offset.0,
            match_length: fragment.match_length.0,
            symbol_info: match &fragment.symbol_info {
                SymbolInfo::NoSymbol => None,
                SymbolInfo::Symbol(symbol) => Some(symbol.into()),
            },
        }
    }
}

impl From<&Symbol> for SymbolJson {
    fn from(symbol: &Symbol) -> SymbolJson {
        SymbolJson {
            sym: symbol.sym.clone(),
            kind: symbol.kind.clone(),
            parent: symbol.parent.clone(),
            parent_kind: symbol.parent_kind.clone(),
        }
    }
}

impl From<&ChunkMatch> for ChunkMatchJson {
    fn from(chunk: &ChunkMatch) -> ChunkMatchJson {
        ChunkMatchJson {
            debug_score: chunk.debug_score.clone(),
            content: match &chunk.content {
                ChunkContent::Absent => None,
                ChunkContent::Bytes(bytes) => Some(Base64Bytes(bytes.clone())),
            },
            ranges: Some(chunk.ranges.iter().map(RangeJson::from).collect())
                .filter(|items: &Vec<_>| !items.is_empty()),
            symbol_info: match &chunk.symbol_info {
                ChunkSymbolInfo::Unset => None,
                ChunkSymbolInfo::PerRange(infos) => Some(
                    infos
                        .iter()
                        .map(|info| match info {
                            SymbolInfo::NoSymbol => None,
                            SymbolInfo::Symbol(symbol) => Some(symbol.into()),
                        })
                        .collect(),
                ),
            },
            file_name: chunk.file_name == MatchSite::FileName,
            content_start: (&chunk.content_start).into(),
            score: chunk.score,
            best_line_match: chunk.best_line_match.0,
        }
    }
}

impl From<&Range> for RangeJson {
    fn from(range: &Range) -> RangeJson {
        RangeJson {
            start: (&range.start).into(),
            end: (&range.end).into(),
        }
    }
}

impl From<&Location> for LocationJson {
    fn from(location: &Location) -> LocationJson {
        LocationJson {
            byte_offset: location.byte_offset.0,
            line_number: location.line_number.0,
            column: location.column.0,
        }
    }
}

impl From<&RepoList> for RepoListJson {
    fn from(list: &RepoList) -> RepoListJson {
        RepoListJson {
            repos: match &list.repos {
                ListedRepos::Unset => None,
                ListedRepos::Entries(entries) => {
                    Some(entries.iter().map(RepoListEntryJson::from).collect())
                }
            },
            repos_map: match &list.repos_map {
                ListedReposMap::Unset => None,
                ListedReposMap::Entries(map) => Some(
                    map.0
                        .iter()
                        .map(|(id, entry)| (u32::from(*id), MinimalRepoListEntryJson::from(entry)))
                        .collect(),
                ),
            },
            crashes: list.crashes,
            stats: (&list.stats).into(),
        }
    }
}

impl From<&RepoListEntry> for RepoListEntryJson {
    fn from(entry: &RepoListEntry) -> RepoListEntryJson {
        RepoListEntryJson {
            repository: (&entry.repository).into(),
            index_metadata: (&entry.index_metadata).into(),
            stats: (&entry.stats).into(),
        }
    }
}

impl RepositoryJson {
    /// A SubRepoMap entry: shards store sub-repositories with null maps, so Go
    /// decodes them as nil and writes `null` here.
    fn sub_repository(repo: &Repository) -> RepositoryJson {
        RepositoryJson {
            sub_repo_map: None,
            raw_config: None,
            ..RepositoryJson::from(repo)
        }
    }
}

impl From<&Repository> for RepositoryJson {
    fn from(repo: &Repository) -> RepositoryJson {
        RepositoryJson {
            tenant_id: repo.tenant_id.0,
            id: u32::from(repo.id),
            name: repo.name.0.clone(),
            url: repo.url.0.clone(),
            metadata: match &repo.metadata {
                RepoMetadata::Unset => None,
                RepoMetadata::Entries(entries) => Some(entries.clone()),
            },
            source: repo.source.0.clone(),
            branches: Some(
                repo.branches
                    .iter()
                    .map(RepositoryBranchJson::from)
                    .collect(),
            )
            .filter(|items: &Vec<_>| !items.is_empty()),
            sub_repo_map: Some(
                repo.sub_repo_map
                    .iter()
                    .map(|(path, sub)| (path.0.clone(), RepositoryJson::sub_repository(sub)))
                    .collect(),
            ),
            commit_url_template: repo.commit_url_template.0.clone(),
            file_url_template: repo.file_url_template.0.clone(),
            line_fragment_template: repo.line_fragment_template.0.clone(),
            raw_config: Some(repo.raw_config.clone()),
            rank: repo.rank.0,
            index_options: repo.index_options.0.clone(),
            has_symbols: repo.has_symbols == SymbolIndex::Indexed,
            tombstone: repo.tombstone == Tombstone::Tombstoned,
            latest_commit_date: *repo.latest_commit_date.as_datetime(),
            skipped_files: (repo.skipped_files != SkippedFiles::default())
                .then(|| (&repo.skipped_files).into()),
        }
    }
}

impl From<&SkippedFiles> for SkippedFilesJson {
    fn from(skipped: &SkippedFiles) -> SkippedFilesJson {
        let count = |count: &SkippedFileCount| {
            (*count != SkippedFileCount::default()).then(|| count.into())
        };
        SkippedFilesJson {
            too_large: count(&skipped.too_large),
            too_small: count(&skipped.too_small),
            binary: count(&skipped.binary),
            too_many_trigrams: count(&skipped.too_many_trigrams),
        }
    }
}

impl From<&SkippedFileCount> for SkippedFileCountJson {
    fn from(count: &SkippedFileCount) -> SkippedFileCountJson {
        SkippedFileCountJson {
            total: (count.total != 0).then_some(count.total),
            default_branch: (count.default_branch != 0).then_some(count.default_branch),
        }
    }
}

impl From<&RepositoryBranch> for RepositoryBranchJson {
    fn from(branch: &RepositoryBranch) -> RepositoryBranchJson {
        RepositoryBranchJson {
            name: branch.name.0.clone(),
            version: branch.version.0.clone(),
        }
    }
}

impl From<&IndexMetadata> for IndexMetadataJson {
    fn from(metadata: &IndexMetadata) -> IndexMetadataJson {
        IndexMetadataJson {
            index_format_version: metadata.index_format_version.0,
            index_feature_version: metadata.index_feature_version.0,
            index_min_reader_version: metadata.index_min_reader_version.0,
            index_time: *metadata.index_time.as_datetime(),
            plain_ascii: metadata.plain_ascii == zoekt_index::ContentCharset::PlainAscii,
            language_map: metadata
                .language_map
                .iter()
                .map(|(language, code)| (language.clone(), code.0))
                .collect(),
            zoekt_version: metadata.zoekt_version.0.clone(),
            id: metadata.id.0.clone(),
        }
    }
}

impl From<&RepoStats> for RepoStatsJson {
    fn from(stats: &RepoStats) -> RepoStatsJson {
        RepoStatsJson {
            repos: stats.repos,
            shards: stats.shards,
            documents: stats.documents,
            index_bytes: i64::try_from(stats.index_bytes).unwrap_or(i64::MAX),
            content_bytes: i64::try_from(stats.content_bytes).unwrap_or(i64::MAX),
            file_content_bytes: i64::try_from(stats.file_content_bytes).unwrap_or(i64::MAX),
            new_lines_count: stats.new_lines_count,
            default_branch_new_lines_count: stats.default_branch_new_lines_count,
            other_branches_new_lines_count: stats.other_branches_new_lines_count,
        }
    }
}

impl From<&MinimalRepoListEntry> for MinimalRepoListEntryJson {
    fn from(entry: &MinimalRepoListEntry) -> MinimalRepoListEntryJson {
        MinimalRepoListEntryJson {
            has_symbols: entry.has_symbols == SymbolIndex::Indexed,
            branches: Some(
                entry
                    .branches
                    .iter()
                    .map(RepositoryBranchJson::from)
                    .collect(),
            )
            .filter(|items: &Vec<_>| !items.is_empty()),
            index_time_unix: entry.index_time_unix,
        }
    }
}

impl TryFrom<SearchResultJson> for SearchResult {
    type Error = ReplyError;

    fn try_from(json: SearchResultJson) -> Result<SearchResult, ReplyError> {
        Ok(SearchResult {
            stats: json.stats.try_into()?,
            files: json
                .files
                .unwrap_or_default()
                .into_iter()
                .map(FileMatch::try_from)
                .collect::<Result<GoVec<_>, _>>()?,
            repo_urls: json
                .repo_urls
                .unwrap_or_default()
                .into_iter()
                .map(|(repo, template)| (RepoName(repo), zoekt_index::FileUrlTemplate(template)))
                .collect(),
            line_fragments: json
                .line_fragments
                .unwrap_or_default()
                .into_iter()
                .map(|(repo, template)| (RepoName(repo), LineFragmentTemplate(template)))
                .collect(),
        })
    }
}

impl TryFrom<StatsJson> for Stats {
    type Error = ReplyError;

    fn try_from(json: StatsJson) -> Result<Stats, ReplyError> {
        let flush_reason = match json.flush_reason {
            0 => FlushReason::None,
            other => return Err(ReplyError::FlushReason(other)),
        };
        Ok(Stats {
            content_bytes_loaded: u64::try_from(json.content_bytes_loaded).unwrap_or_default(),
            index_bytes_loaded: u64::try_from(json.index_bytes_loaded).unwrap_or_default(),
            crashes: json.crashes,
            duration: NanoDuration(json.duration),
            file_count: json.file_count,
            shard_files_considered: json.shard_files_considered,
            files_considered: json.files_considered,
            files_loaded: json.files_loaded,
            files_skipped: json.files_skipped,
            files_skipped_due_to_cancellation: json.files_skipped_due_to_cancellation,
            shards_scanned: json.shards_scanned,
            shards_skipped: json.shards_skipped,
            shards_skipped_filter: json.shards_skipped_filter,
            match_count: json.match_count,
            ngram_matches: json.ngram_matches,
            ngram_lookups: json.ngram_lookups,
            wait: NanoDuration(json.wait),
            match_tree_construction: NanoDuration(json.match_tree_construction),
            match_tree_search: NanoDuration(json.match_tree_search),
            regexps_considered: json.regexps_considered,
            flush_reason,
        })
    }
}

impl TryFrom<FileMatchJson> for FileMatch {
    type Error = ReplyError;

    fn try_from(json: FileMatchJson) -> Result<FileMatch, ReplyError> {
        let checksum_len = json.checksum.0.len();
        let checksum = <[u8; 8]>::try_from(json.checksum.0.as_slice())
            .map_err(|_| ReplyError::Checksum(checksum_len))?;
        let sub_repository = match json.sub_repository_name.filter(|name| !name.is_empty()) {
            Some(name) => SubRepository::Sub {
                name: RepoName(name),
                path: SubRepoPath(json.sub_repository_path.unwrap_or_default()),
            },
            None => SubRepository::Root,
        };
        let matches = match json.chunk_matches {
            Some(chunks) => Matches::Chunks(chunks.into_iter().map(ChunkMatch::from).collect()),
            None => Matches::Lines(
                json.line_matches
                    .unwrap_or_default()
                    .into_iter()
                    .map(LineMatch::from)
                    .collect(),
            ),
        };
        Ok(FileMatch {
            file_name: FileName::from(json.file_name.into_bytes()),
            repository: RepoName(json.repository),
            sub_repository,
            version: match json.version.filter(|version| !version.is_empty()) {
                Some(version) => FileVersion::Commit(CommitId(version)),
                None => FileVersion::Unbranched,
            },
            language: json.language,
            debug: json.debug.unwrap_or_default(),
            branches: json
                .branches
                .unwrap_or_default()
                .into_iter()
                .map(zoekt_index::BranchName)
                .collect(),
            matches,
            content: match json.content {
                Some(content) => FileContent::Whole(content.0),
                None => FileContent::Omitted,
            },
            checksum: Checksum(checksum),
            score: json.score.unwrap_or_default(),
            repository_priority: json.repository_priority.unwrap_or_default(),
            repository_id: zoekt_query::RepoId::from(json.repository_id.unwrap_or_default()),
        })
    }
}

impl From<LineMatchJson> for LineMatch {
    fn from(json: LineMatchJson) -> LineMatch {
        let context = |bytes: Option<Base64Bytes>| match bytes {
            Some(bytes) => SurroundingLines::Lines(bytes.0),
            None => SurroundingLines::Absent,
        };
        LineMatch {
            line: json.line.0,
            line_start: ByteOffset(json.line_start),
            line_end: ByteOffset(json.line_end),
            line_number: LineNumber(json.line_number),
            before: context(json.before),
            after: context(json.after),
            file_name: if json.file_name {
                MatchSite::FileName
            } else {
                MatchSite::Content
            },
            score: json.score,
            debug_score: json.debug_score,
            line_fragments: json
                .line_fragments
                .unwrap_or_default()
                .into_iter()
                .map(LineFragmentMatch::from)
                .collect(),
        }
    }
}

impl From<LineFragmentMatchJson> for LineFragmentMatch {
    fn from(json: LineFragmentMatchJson) -> LineFragmentMatch {
        LineFragmentMatch {
            line_offset: LineOffset(json.line_offset),
            offset: ByteOffset(json.offset),
            match_length: ByteLen(json.match_length),
            symbol_info: match json.symbol_info {
                Some(symbol) => SymbolInfo::Symbol(symbol.into()),
                None => SymbolInfo::NoSymbol,
            },
        }
    }
}

impl From<SymbolJson> for Symbol {
    fn from(json: SymbolJson) -> Symbol {
        Symbol {
            sym: json.sym,
            kind: json.kind,
            parent: json.parent,
            parent_kind: json.parent_kind,
        }
    }
}

impl From<ChunkMatchJson> for ChunkMatch {
    fn from(json: ChunkMatchJson) -> ChunkMatch {
        ChunkMatch {
            debug_score: json.debug_score,
            content: match json.content {
                Some(content) => ChunkContent::Bytes(content.0),
                None => ChunkContent::Absent,
            },
            ranges: json
                .ranges
                .unwrap_or_default()
                .into_iter()
                .map(Range::from)
                .collect(),
            symbol_info: match json.symbol_info {
                Some(infos) => ChunkSymbolInfo::PerRange(
                    infos
                        .into_iter()
                        .map(|info| match info {
                            Some(symbol) => SymbolInfo::Symbol(symbol.into()),
                            None => SymbolInfo::NoSymbol,
                        })
                        .collect(),
                ),
                None => ChunkSymbolInfo::Unset,
            },
            file_name: if json.file_name {
                MatchSite::FileName
            } else {
                MatchSite::Content
            },
            content_start: json.content_start.into(),
            score: json.score,
            best_line_match: LineNumber(json.best_line_match),
        }
    }
}

impl From<RangeJson> for Range {
    fn from(json: RangeJson) -> Range {
        Range {
            start: json.start.into(),
            end: json.end.into(),
        }
    }
}

impl From<LocationJson> for Location {
    fn from(json: LocationJson) -> Location {
        Location {
            byte_offset: ByteOffset(json.byte_offset),
            line_number: LineNumber(json.line_number),
            column: Column(json.column),
        }
    }
}
