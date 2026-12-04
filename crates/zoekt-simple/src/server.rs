use std::collections::BTreeMap;
use std::num::NonZeroUsize;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::PathBuf;
use std::sync::Arc;

use tokio::signal::unix::{SignalKind, signal};
use tokio_util::sync::CancellationToken;

use crate::config::Config;
use crate::config::mirror_invocation::SelfExe;
use crate::config::mirrors::Mirrors;
use crate::config::netrc::{Netrc, NetrcFile};
use crate::data_dir::DataDir;
use crate::index_api::{IndexApi, ReindexQueue};
use crate::index_set::IndexSet;
use crate::indexer::Indexer;
use crate::indexer::queue::QueueSender;
use crate::indexer::settings::IndexerSettings;
use crate::indexer::target::IndexTarget;
use crate::instructions::McpInstructions;
use crate::listen::ListenAddr;
use crate::site::Site;
use crate::tasks::TaskTracker;

#[derive(Debug, clap::Args)]
pub struct ServerArgs {
    #[arg(
        long,
        env = "ZOEKT_CONFIG",
        hide_env = true,
        value_name = "FILE",
        help = "path to YAML config file (env: ZOEKT_CONFIG)"
    )]
    config: Option<PathBuf>,
    #[arg(
        long,
        env = "ZOEKT_LISTEN",
        hide_env = true,
        value_name = "ADDR",
        help = "override listen address (env: ZOEKT_LISTEN)"
    )]
    listen: Option<ListenAddr>,
}

#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error("-config <path> or ZOEKT_CONFIG is required")]
    MissingConfig,
    #[error("load config")]
    Config(#[source] crate::config::ConfigError),
    #[error("load global instructions")]
    GlobalInstructions(#[source] crate::instructions::InstructionsError),
    #[error("build netrc entries")]
    Netrc(#[source] crate::config::netrc::NetrcError),
    #[error("write netrc")]
    WriteNetrc(#[source] std::io::Error),
    #[error("locate executable")]
    SelfExe(#[source] std::io::Error),
    #[error("convert mirrors")]
    ConvertMirrors(#[source] crate::config::mirrors::ConvertError),
    #[error(transparent)]
    DefaultIndex(#[from] crate::index_set::DefaultIndexMissing),
    #[error("create index directory {}", .path.display())]
    CreateIndexDir {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("load instructions for index {:?}", .index.as_str())]
    IndexInstructions {
        index: crate::config::IndexName,
        source: crate::instructions::InstructionsError,
    },
    #[error("compile target for index {:?}", .index.as_str())]
    Target {
        index: crate::config::IndexName,
        source: crate::indexer::target::TargetError,
    },
    #[error(transparent)]
    Settings(#[from] crate::indexer::settings::SettingsError),
    #[error("serve HTTP")]
    Serve(#[source] std::io::Error),
}

impl ServerArgs {
    /// Go zoekt-server main: load the config, write the netrc, resolve the
    /// mirrors, build each index's searcher, MCP/REST API and web UI, start
    /// the indexer and serve HTTP until SIGTERM or SIGINT.
    pub async fn run(self) -> Result<(), ServerError> {
        let config_path = self
            .config
            .filter(|path| !path.as_os_str().is_empty())
            .ok_or(ServerError::MissingConfig)?;
        let config = Config::load(&config_path).map_err(ServerError::Config)?;

        let listen = match self.listen {
            Some(addr) if !addr.to_string().is_empty() => addr,
            _ => ListenAddr::configured(&config.listen),
        };
        let data_dir = DataDir::from(config.data_dir.as_path());
        let repos_dir = data_dir.repos();

        // The global instructions are the fallback for indexes without their own.
        let global_instructions =
            McpInstructions::resolve(&config.instructions, &config.instructions_file)
                .map_err(ServerError::GlobalInstructions)?;

        // Netrc for git authentication.
        match Netrc::from_mirrors(&config.mirrors).map_err(ServerError::Netrc)? {
            NetrcFile::Needed(netrc) => {
                let home = std::env::var_os("HOME")
                    .filter(|home| !home.is_empty())
                    .map_or_else(|| PathBuf::from("/root"), PathBuf::from);
                netrc
                    .write(&home.join(".netrc"))
                    .map_err(ServerError::WriteNetrc)?;
            }
            NetrcFile::NotNeeded => {}
        }

        let exe = SelfExe::current().map_err(ServerError::SelfExe)?;
        let mirroring = Mirrors::resolve(&config.mirrors, repos_dir.as_path(), exe)
            .await
            .map_err(ServerError::ConvertMirrors)?;

        let indexes = IndexSet::try_from(&config)?;
        let default_name = indexes.default_index().clone();

        let (queue, requests) = QueueSender::channel();
        let mut routers: BTreeMap<crate::config::IndexName, axum::Router> = BTreeMap::new();
        let mut targets: Vec<IndexTarget> = Vec::new();
        let mut default_tasks = TaskTracker::default();

        for (name, index_config) in indexes.iter() {
            let index_dir = data_dir.index_dir(name);
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o755)
                .create(index_dir.as_path())
                .map_err(|source| ServerError::CreateIndexDir {
                    path: index_dir.as_path().to_path_buf(),
                    source,
                })?;

            let searcher = Arc::new(zoekt_index::DirectorySearcher::new(index_dir.clone()));

            let instructions = match McpInstructions::resolve(
                &index_config.instructions,
                &index_config.instructions_file,
            )
            .map_err(|source| ServerError::IndexInstructions {
                index: name.clone(),
                source,
            })? {
                McpInstructions::Base => global_instructions.clone(),
                own => own,
            };

            let is_default = *name == default_name;
            // Only the default index's API can queue reindex requests.
            let reindex = if is_default {
                ReindexQueue::Attached(queue.clone())
            } else {
                ReindexQueue::Detached
            };
            let api = IndexApi::new(
                Arc::clone(&searcher),
                repos_dir.clone(),
                &instructions,
                reindex,
            );
            if is_default {
                default_tasks = api.tasks().clone();
            }
            let web = zoekt_http::Server::new(searcher).into_router();
            routers.insert(name.clone(), api.router(web));

            let target = IndexTarget::compile(name.clone(), index_dir.clone(), index_config)
                .map_err(|source| ServerError::Target {
                    index: name.clone(),
                    source,
                })?;
            targets.push(target);

            tracing::info!(
                name = %name,
                dir = %index_dir.as_path().display(),
                default = is_default,
                "configured index"
            );
        }

        let default_router = routers.get(&default_name).cloned().unwrap_or_default();
        let router = Site::new(default_name, default_router, routers).into_router();

        let cpus = std::thread::available_parallelism().unwrap_or(NonZeroUsize::MIN);
        let settings = IndexerSettings::resolve(&config, cpus)?;
        let indexer = Indexer::new(
            settings,
            &data_dir,
            targets,
            mirroring,
            queue,
            default_tasks,
        );

        let shutdown = CancellationToken::new();
        let indexer_shutdown = shutdown.clone();
        let mut indexer_task =
            tokio::spawn(async move { indexer.run(requests, indexer_shutdown).await });

        let mut terminate = signal(SignalKind::terminate()).map_err(ServerError::Serve)?;
        let mut interrupt = signal(SignalKind::interrupt()).map_err(ServerError::Serve)?;
        let signalled = async move {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = interrupt.recv() => {}
            }
        };
        tokio::pin!(signalled);

        let listener = listen.bind().await.map_err(ServerError::Serve)?;
        tracing::info!(addr = %listen, "listening");
        // Go's net package sets TCP_NODELAY on every connection; without it a
        // streamed reply waits on the client's delayed ACK.
        let listener = axum::serve::ListenerExt::tap_io(listener, |tcp| {
            if let Err(err) = tcp.set_nodelay(true) {
                tracing::warn!("set TCP_NODELAY: {err}");
            }
        });
        let serve = std::future::IntoFuture::into_future(axum::serve(listener, router));
        tokio::pin!(serve);

        // Go's ListenAndServe returns as soon as Shutdown is called, and main
        // then exits without waiting for open connections or indexing.
        let mut indexer_running = true;
        loop {
            tokio::select! {
                served = &mut serve => return served.map_err(ServerError::Serve),
                () = &mut signalled => {
                    tracing::info!("shutting down");
                    shutdown.cancel();
                    return Ok(());
                }
                joined = &mut indexer_task, if indexer_running => {
                    indexer_running = false;
                    // A panic in the indexer (a non-positive interval, as in
                    // Go's time.NewTicker) takes the whole process down.
                    if let Err(err) = joined
                        && err.is_panic()
                    {
                        std::panic::resume_unwind(err.into_panic());
                    }
                }
            }
        }
    }
}
