//! Long work that runs while the window and agents go on: strength and heat analyses. Each can be watched and stopped.
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

pub use crate::fem::Watch;

pub struct Job {
    pub id: u64,
    pub doc: String,
    pub what: String,
    /// the protocol task it runs for, if any
    pub task: Option<String>,
    pub started: Instant,
    pub watch: Arc<Watch>,
}

static JOBS: Mutex<Vec<Arc<Job>>> = Mutex::new(vec![]);
static NEXT: AtomicU64 = AtomicU64::new(1);

/// Registered while it lives.
pub struct Running(pub Arc<Job>);
impl Drop for Running {
    fn drop(&mut self) {
        JOBS.lock().retain(|j| j.id != self.0.id);
    }
}

pub fn start(doc: &str, what: &str) -> Running {
    let j = Arc::new(Job { id: NEXT.fetch_add(1, Ordering::Relaxed), doc: doc.to_string(), what: what.to_string(), task: crate::tasks::current(), started: Instant::now(), watch: Arc::default() });
    JOBS.lock().push(j.clone());
    Running(j)
}

pub fn list(doc: Option<&str>) -> Value {
    Value::Array(
        JOBS.lock()
            .iter()
            .filter(|j| doc.is_none_or(|d| d == j.doc))
            .map(|j| json!({"id": j.id, "doc": j.doc, "what": j.what, "seconds": (j.started.elapsed().as_secs_f64() * 10.0).round() / 10.0, "rounds": j.watch.rounds.load(Ordering::Relaxed)}))
            .collect(),
    )
}

/// Stops one job by id, or every job of a document; how many were told.
pub fn stop(id: Option<u64>, doc: Option<&str>) -> usize {
    let l = JOBS.lock();
    let mut n = 0;
    for j in l.iter().filter(|j| id.map_or(true, |i| i == j.id) && doc.is_none_or(|d| d == j.doc)) {
        j.watch.stop.store(true, Ordering::Relaxed);
        n += 1;
    }
    n
}

/// Stops what runs for a protocol task.
pub fn stop_task(task: &str) {
    JOBS.lock().iter().filter(|j| j.task.as_deref() == Some(task)).for_each(|j| j.watch.stop.store(true, Ordering::Relaxed));
}
