//! Tasks of the Model Context Protocol: a long call (an analysis, a big import) is started, answered at once with an
//! id, and its result is fetched later. The analyses started inside a task stop when it is cancelled.
use parking_lot::{Condvar, Mutex};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::sync::Arc;

type R<T> = Result<T, String>;

struct Task {
    id: String,
    created: u64,
    ttl: Option<u64>,
    /// status, message, when it last changed, the result once there is one
    st: Mutex<(&'static str, String, u64, Option<Value>)>,
    done: Condvar,
}

static TASKS: Mutex<Vec<Arc<Task>>> = Mutex::new(vec![]);

thread_local! {
    static CURRENT: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The task the calling thread works for, if any.
pub fn current() -> Option<String> {
    CURRENT.with(|c| c.borrow().clone())
}

/// ISO 8601 in UTC from milliseconds since 1970.
pub fn iso(ms: u64) -> String {
    let (s, ms) = (ms / 1000, ms % 1000);
    let (days, rest) = ((s / 86_400) as i64, s % 86_400);
    // civil date from days (H. Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{ms:03}Z", rest / 3600, rest / 60 % 60, rest % 60)
}

fn view(t: &Task) -> Value {
    let s = t.st.lock();
    let mut v = json!({"taskId": t.id, "status": s.0, "createdAt": iso(t.created), "lastUpdatedAt": iso(s.2), "ttl": t.ttl, "pollInterval": 1000});
    if !s.1.is_empty() {
        v["statusMessage"] = json!(s.1);
    }
    v
}

fn terminal(s: &str) -> bool {
    matches!(s, "completed" | "failed" | "cancelled")
}

/// Finished tasks are kept for their time to live, then forgotten.
fn sweep() {
    let now = crate::doc::now_ms();
    TASKS.lock().retain(|t| {
        let s = t.st.lock();
        !(terminal(s.0) && t.ttl.is_some_and(|l| now > s.2 + l))
    });
}

fn find(id: &str) -> R<Arc<Task>> {
    sweep();
    TASKS.lock().iter().find(|t| t.id == id).cloned().ok_or_else(|| format!("no task '{id}': it is unknown or its time to live has passed"))
}

/// Runs `f` in the background. It answers with its result and whether that result is an error.
pub fn spawn(ttl: Option<u64>, f: impl FnOnce() -> (Value, bool) + Send + 'static) -> Value {
    sweep();
    let now = crate::doc::now_ms();
    let t = Arc::new(Task { id: crate::doc::rand_id(12), created: now, ttl, st: Mutex::new(("working", String::new(), now, None)), done: Condvar::new() });
    TASKS.lock().push(t.clone());
    let v = view(&t);
    std::thread::spawn(move || {
        CURRENT.with(|c| *c.borrow_mut() = Some(t.id.clone()));
        let (r, bad) = f();
        let mut s = t.st.lock();
        if s.0 != "cancelled" {
            *s = (if bad { "failed" } else { "completed" }, String::new(), crate::doc::now_ms(), Some(r));
        }
        t.done.notify_all();
    });
    v
}

pub fn get(id: &str) -> R<Value> {
    Ok(view(&*find(id)?))
}

/// Waits until the task has ended and gives its result.
pub fn result(id: &str) -> R<Value> {
    let t = find(id)?;
    let mut s = t.st.lock();
    while !terminal(s.0) {
        t.done.wait(&mut s);
    }
    match &s.3 {
        Some(r) => Ok(r.clone()),
        None => Err(format!("task '{id}' was cancelled")),
    }
}

pub fn list() -> Value {
    sweep();
    json!({"tasks": TASKS.lock().iter().map(|t| view(t)).collect::<Vec<_>>()})
}

pub fn cancel(id: &str) -> R<Value> {
    let t = find(id)?;
    {
        let mut s = t.st.lock();
        if terminal(s.0) {
            return Err(format!("task '{id}' has already ended: {}", s.0));
        }
        *s = ("cancelled", "cancelled by the client".into(), crate::doc::now_ms(), None);
    }
    crate::jobs::stop_task(id);
    t.done.notify_all();
    Ok(view(&t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(1_788_653_045_123), "2026-09-06T00:04:05.123Z");
        assert_eq!(iso(951_782_400_000), "2000-02-29T00:00:00.000Z");
    }

    #[test]
    fn a_task_runs_and_ends() {
        let v = spawn(Some(60_000), || (json!({"x": current().is_some()}), false));
        let id = v["taskId"].as_str().unwrap().to_string();
        assert_eq!(v["status"], "working");
        assert_eq!(result(&id).unwrap(), json!({"x": true}));
        assert_eq!(get(&id).unwrap()["status"], "completed");
        assert!(cancel(&id).unwrap_err().contains("already ended"));
        let v = spawn(None, || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            (json!(1), false)
        });
        let id = v["taskId"].as_str().unwrap();
        assert_eq!(cancel(id).unwrap()["status"], "cancelled");
        assert!(result(id).unwrap_err().contains("cancelled"));
        assert!(list()["tasks"].as_array().unwrap().iter().any(|t| t["taskId"] == id));
        assert!(get("nope").is_err());
    }
}
