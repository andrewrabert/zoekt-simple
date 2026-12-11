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

#[cfg(test)]
mod tests {
    use super::*;

    fn status(tracker: &TaskTracker, id: &TaskId) -> TaskStatus {
        match tracker.get(id) {
            TaskLookup::Found(task) => task.status,
            TaskLookup::Unknown => panic!("task {id} unknown"),
        }
    }

    #[test]
    fn task_ids_are_version_4_uuids() {
        let id = TaskId::generate();
        let text = id.as_str();
        assert_eq!(text.len(), 36);
        let groups: Vec<&str> = text.split('-').collect();
        assert_eq!(
            groups.iter().map(|group| group.len()).collect::<Vec<_>>(),
            [8, 4, 4, 4, 12]
        );
        assert!(
            text.bytes()
                .all(|b| b == b'-' || b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        assert_eq!(&groups[2][..1], "4");
        assert!(matches!(&groups[3][..1], "8" | "9" | "a" | "b"), "{text}");
    }

    #[test]
    fn task_ids_differ() {
        assert_ne!(TaskId::generate(), TaskId::generate());
    }

    #[test]
    fn a_created_task_is_pending_for_its_repository() {
        let tracker = TaskTracker::default();
        let id = tracker.create(RepoPath::from("h/o/r".to_owned()));
        let TaskLookup::Found(task) = tracker.get(&id) else {
            panic!("created task not found");
        };
        assert_eq!(task.id, id);
        assert_eq!(task.repo, RepoPath::from("h/o/r".to_owned()));
        assert_eq!(task.status, TaskStatus::Pending);
    }

    #[test]
    fn unknown_task_ids_are_not_found() {
        let tracker = TaskTracker::default();
        tracker.create(RepoPath::from("h/o/r".to_owned()));
        assert!(matches!(
            tracker.get(&TaskId::from("not-a-task".to_owned())),
            TaskLookup::Unknown
        ));
    }

    #[test]
    fn updates_move_a_task_through_its_states() {
        let tracker = TaskTracker::default();
        let id = tracker.create(RepoPath::from("h/o/r".to_owned()));
        tracker.update(&id, TaskStatus::Running);
        assert_eq!(status(&tracker, &id), TaskStatus::Running);
        tracker.update(&id, TaskStatus::Failed("clone failed".to_owned()));
        assert_eq!(
            status(&tracker, &id),
            TaskStatus::Failed("clone failed".to_owned())
        );
    }

    #[test]
    fn updating_an_unknown_task_creates_nothing() {
        let tracker = TaskTracker::default();
        let unknown = TaskId::from("ghost".to_owned());
        tracker.update(&unknown, TaskStatus::Completed);
        assert!(matches!(tracker.get(&unknown), TaskLookup::Unknown));
    }

    #[test]
    fn clones_share_the_same_registry() {
        let tracker = TaskTracker::default();
        let id = tracker.clone().create(RepoPath::from("h/o/r".to_owned()));
        tracker.clone().update(&id, TaskStatus::Completed);
        assert_eq!(status(&tracker, &id), TaskStatus::Completed);
    }

    #[test]
    fn finished_tasks_are_evicted_once_over_the_threshold() {
        let tracker = TaskTracker::default();
        let ids: Vec<TaskId> = (0..=EVICTION_THRESHOLD)
            .map(|n| tracker.create(RepoPath::from(format!("h/o/r{n}"))))
            .collect();
        tracker.update(&ids[0], TaskStatus::Running);
        tracker.update(&ids[1], TaskStatus::Failed("x".to_owned()));
        for id in &ids[3..] {
            tracker.update(id, TaskStatus::Completed);
        }
        // ids[2] stays pending.
        let newest = tracker.create(RepoPath::from("h/o/new".to_owned()));

        let remaining = tracker.tasks.lock().unwrap().len();
        assert_eq!(remaining, 3);
        assert_eq!(status(&tracker, &ids[0]), TaskStatus::Running);
        assert_eq!(status(&tracker, &ids[2]), TaskStatus::Pending);
        assert_eq!(status(&tracker, &newest), TaskStatus::Pending);
        assert!(matches!(tracker.get(&ids[1]), TaskLookup::Unknown));
    }

    #[test]
    fn nothing_is_evicted_at_the_threshold() {
        let tracker = TaskTracker::default();
        let first = tracker.create(RepoPath::from("h/o/first".to_owned()));
        tracker.update(&first, TaskStatus::Completed);
        for n in 1..EVICTION_THRESHOLD {
            tracker.create(RepoPath::from(format!("h/o/r{n}")));
        }
        // Exactly the threshold before this create: no eviction yet.
        tracker.create(RepoPath::from("h/o/last".to_owned()));
        assert_eq!(status(&tracker, &first), TaskStatus::Completed);
        assert_eq!(tracker.tasks.lock().unwrap().len(), EVICTION_THRESHOLD + 1);
    }

    #[test]
    fn task_id_displays_as_its_text() {
        assert_eq!(TaskId::from("abc".to_owned()).to_string(), "abc");
    }
}
