use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Mutex, PoisonError};

use crate::repos_dir::RepoPath;

/// A reindex task identifier (a random UUID).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct TaskId(String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TaskStatus {
    Pending,
    Running,
    Completed,
    Failed(String),
}

#[derive(Debug, Clone)]
pub(crate) struct Task {
    pub(crate) id: TaskId,
    pub(crate) repo: RepoPath,
    pub(crate) status: TaskStatus,
}

#[derive(Debug, Clone)]
pub(crate) enum TaskLookup {
    Found(Task),
    Unknown,
}

/// The registry of reindex tasks (Go server.TaskTracker).
#[derive(Debug, Clone, Default)]
pub(crate) struct TaskTracker {
    tasks: Arc<Mutex<HashMap<TaskId, Task>>>,
}

/// Above this many tasks, finished tasks are evicted on the next create.
const EVICTION_THRESHOLD: usize = 1000;

impl TaskId {
    /// A version 4 UUID from the system's random source, as uuid.New does.
    /// Like uuid.New, it panics when no random bytes can be read.
    pub(crate) fn generate() -> TaskId {
        let mut bytes = [0u8; 16];
        if let Err(err) =
            std::fs::File::open("/dev/urandom").and_then(|mut source| source.read_exact(&mut bytes))
        {
            panic!("read random bytes for a task ID: {err}");
        }
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        TaskId(format!(
            "{}-{}-{}-{}-{}",
            &hex[0..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..32]
        ))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl TaskTracker {
    pub(crate) fn create(&self, repo: RepoPath) -> TaskId {
        let mut tasks = self.tasks.lock().unwrap_or_else(PoisonError::into_inner);
        if tasks.len() > EVICTION_THRESHOLD {
            tasks.retain(|_, task| {
                !matches!(task.status, TaskStatus::Completed | TaskStatus::Failed(_))
            });
        }
        let id = TaskId::generate();
        tasks.insert(
            id.clone(),
            Task {
                id: id.clone(),
                repo,
                status: TaskStatus::Pending,
            },
        );
        id
    }

    pub(crate) fn update(&self, id: &TaskId, status: TaskStatus) {
        let mut tasks = self.tasks.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(task) = tasks.get_mut(id) {
            task.status = status;
        }
    }

    pub(crate) fn get(&self, id: &TaskId) -> TaskLookup {
        let tasks = self.tasks.lock().unwrap_or_else(PoisonError::into_inner);
        match tasks.get(id) {
            Some(task) => TaskLookup::Found(task.clone()),
            None => TaskLookup::Unknown,
        }
    }
}

impl From<String> for TaskId {
    fn from(id: String) -> TaskId {
        TaskId(id)
    }
}

impl std::fmt::Display for TaskId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
