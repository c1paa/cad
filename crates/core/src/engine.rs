//! Open documents and everything that happens to them: edits, parallel recomputation, undo per author,
//! autosave, merging with changes made outside, claims of agents and events for listeners.
use crate::asm::{self, Placed, Results};
use crate::doc::*;
use crate::doc::Component;
use crate::eval::{evaluate, Cache, CompResult};
use crate::expr::Scope;
use crate::plugin;
use parking_lot::{Mutex, RwLock};
use rayon::prelude::*;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant, SystemTime};
use tenon_kernel::Shape;

pub type R<T> = Result<T, String>;
pub type Sets = Vec<(String, String, Value)>;

/// Parameters that hold plain text or a choice, never an expression: renames leave them alone.
pub fn text_param(ty: &str, p: &str) -> bool {
    use crate::spec::Ty;
    matches!(p, "plugin" | "text" | "font") || crate::spec::spec(ty).and_then(|s| s.params.iter().find(|q| q.name == p)).is_some_and(|q| matches!(q.ty, Ty::Text | Ty::Enum))
}

thread_local! {
    /// What edits made on this thread did besides what was asked, for the reply of the tool that made them:
    /// expressions rewritten after a rename, expressions left with a name that is gone.
    static NOTES: std::cell::RefCell<serde_json::Map<String, Value>> = Default::default();
}

/// Adds items to a list of the notes of this thread.
pub fn note(key: &str, items: Vec<Value>) {
    if items.is_empty() {
        return;
    }
    NOTES.with(|n| {
        let mut n = n.borrow_mut();
        let e = n.entry(key.to_string()).or_insert_with(|| json!([]));
        if let Some(a) = e.as_array_mut() {
            a.extend(items);
        }
    });
}

/// Takes the notes of this thread: a tool call starts and ends with this.
pub fn take_notes() -> serde_json::Map<String, Value> {
    NOTES.with(|n| std::mem::take(&mut *n.borrow_mut()))
}

/// New values of `edges` and `faces` parameters that carry the history key and signature of what each named
/// reference found in the last computation (decisions/0019). Only features that computed without errors.
fn pin_sets(snap: &Snap) -> Sets {
    use crate::spec::Ty;
    let mut sets = crate::measure::pin_sets(snap);
    for c in snap.view.comps.values() {
        let Some(r) = snap.results.get(&c.id) else { continue };
        for f in &c.features {
            let Some(st) = r.status.iter().find(|s| s.id == f.id && !s.pins.is_empty() && s.state != "error") else { continue };
            let Some(spec) = crate::spec::spec(&f.ty) else { continue };
            for q in spec.params.iter().filter(|q| matches!(q.ty, Ty::Edges | Ty::Faces)) {
                let Some(v) = f.p.get(q.name) else { continue };
                let faces = q.ty == Ty::Faces;
                let pinned = |x: &Value| -> Value {
                    let (r, mut o) = match x {
                        Value::String(s) => (s.as_str(), serde_json::Map::new()),
                        Value::Object(o) => match o.get("ref").and_then(|r| r.as_str()) {
                            Some(r) => (r, o.clone()),
                            None => return x.clone(),
                        },
                        _ => return x.clone(),
                    };
                    let Some(p) = st.pins.iter().find(|p| p.r == r && p.faces == faces) else { return x.clone() };
                    o.insert("ref".into(), json!(r));
                    match &p.hist {
                        Some(h) => o.insert("hist".into(), json!(h)),
                        None => o.remove("hist"),
                    };
                    o.insert("sig".into(), p.sig.clone());
                    Value::Object(o)
                };
                let n = match v {
                    Value::Array(a) => Value::Array(a.iter().map(pinned).collect()),
                    x => pinned(x),
                };
                if &n != v {
                    sets.push((f.id.clone(), format!("p.{}", q.name), n));
                }
            }
        }
    }
    sets
}

/// Everything known about a document at one moment. Cheap to keep.
pub struct Snap {
    pub rev: u64,
    pub view: View,
    pub scope: Scope,
    pub results: Results,
    pub placed: HashMap<String, Arc<Placed>>,
    /// components that are being recomputed right now
    pub busy: Vec<String>,
}

impl Snap {
    /// Parameters as a component sees them.
    pub fn scope_of(&self, _comp: &str) -> &Scope {
        &self.scope
    }
    pub fn result(&self, comp: &str) -> R<&Arc<CompResult>> {
        self.results.get(comp).ok_or_else(|| "the component is not computed yet".into())
    }
}

#[derive(Clone, Debug)]
pub struct LogEntry {
    pub time: u64,
    pub by: String,
    pub label: String,
    pub objects: Vec<String>,
}

pub struct Doc {
    pub id: String,
    pub store: Mutex<Store>,
    pub path: Mutex<Option<PathBuf>>,
    snap: RwLock<Arc<Snap>>,
    results: Mutex<HashMap<String, (u64, Arc<CompResult>)>>,
    busy: Mutex<HashMap<String, usize>>,
    caches: Mutex<HashMap<String, Arc<Mutex<Cache>>>>,
    undo: Mutex<HashMap<String, (Vec<Tx>, Vec<Tx>)>>,
    pub log: Mutex<VecDeque<LogEntry>>,
    pub claims: Mutex<BTreeMap<String, (String, String)>>, // component -> (agent, note)
    rev: AtomicU64,
    dirty: AtomicBool,
    mtime: Mutex<Option<SystemTime>>,
    publish: Mutex<()>,
    /// what the link allows through which the document was opened
    pub may: AtomicU8,
    /// fingerprint of the parameters, which other documents may use
    params_key: AtomicU64,
}
pub const MAY_LOOK: u8 = 0;
pub const MAY_COMMENT: u8 = 1;
pub const MAY_EDIT: u8 = 2;

/// Id prefix of documents computed on the side.
pub const SIDE: &str = "aside:";

#[derive(Clone, Debug)]
pub enum Event {
    /// geometry or structure is new
    Doc(String),
    /// operations made here, for replication
    Ops(String, Arc<Vec<Op>>),
    /// something worth showing in the activity list
    Activity(Value),
    Opened(String),
    Closed(String),
}

type Listener = Box<dyn Fn(&Event) + Send + Sync>;
/// Network functions live in the application: (action, document, arguments).
pub type Net = Box<dyn Fn(&str, Option<&str>, &Value) -> R<Value> + Send + Sync>;

/// What a linked component is computed from.
pub struct Source {
    pub comp: Component,
    pub scope: Scope,
    pub blobs: BTreeMap<String, Arc<Vec<u8>>>,
    pub plugins: BTreeMap<String, (String, String)>,
    pub key: u64,
}

pub struct Engine {
    /// documents that are linked from others without being open: file, time, contents
    files: Mutex<HashMap<PathBuf, (Option<SystemTime>, Arc<Store>)>>,
    pub docs: RwLock<BTreeMap<String, Arc<Doc>>>,
    listeners: RwLock<Vec<Listener>>,
    pub actor: String,
    pub dir: PathBuf,
    lib: RwLock<BTreeMap<String, PluginInfo>>,
    /// shapes shown outside of documents: previews
    pub extra: Mutex<VecDeque<Shape>>,
    pub agents: Mutex<BTreeMap<String, Instant>>,
    pub net: RwLock<Option<Net>>,
    me: Weak<Engine>,
}

#[derive(Clone, Debug)]
pub struct PluginInfo {
    pub source: Arc<String>,
    pub meta: Value,
    /// builtin, library or document
    pub origin: String,
    pub file: String,
}

const BUILTIN: &[(&str, &str)] = &[
    ("fasteners.js", include_str!("../../../libs/fasteners.js")),
    ("gears.js", include_str!("../../../libs/gears.js")),
    ("profiles.js", include_str!("../../../libs/profiles.js")),
    ("mechanics.js", include_str!("../../../libs/mechanics.js")),
];

pub fn data_dir() -> PathBuf {
    if let Ok(d) = std::env::var("TENON_HOME") {
        return d.into();
    }
    let h = PathBuf::from(std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_else(|_| ".".into()));
    if cfg!(target_os = "macos") {
        h.join("Library/Application Support/Tenon")
    } else {
        h.join(".tenon")
    }
}

impl Engine {
    pub fn new(dir: PathBuf) -> Arc<Engine> {
        tenon_kernel::init();
        for d in ["plugins", "drafts"] {
            let _ = std::fs::create_dir_all(dir.join(d));
        }
        // every installation writes under its own name, which keeps merges unambiguous
        let af = dir.join("actor");
        let actor = std::fs::read_to_string(&af).ok().map(|s| s.trim().to_string()).filter(|s| s.len() >= 6).unwrap_or_else(|| {
            let a = rand_id(8);
            let _ = std::fs::write(&af, &a);
            a
        });
        let e = Arc::new_cyclic(|me| Engine {
            files: Default::default(),
            docs: Default::default(),
            listeners: Default::default(),
            actor,
            dir,
            lib: Default::default(),
            extra: Default::default(),
            agents: Default::default(),
            net: Default::default(),
            me: me.clone(),
        });
        e.reload_library();
        let w = Arc::downgrade(&e);
        std::thread::Builder::new()
            .name("autosave".into())
            .spawn(move || loop {
                std::thread::sleep(Duration::from_millis(700));
                let Some(e) = w.upgrade() else { return };
                e.housekeeping();
            })
            .unwrap();
        e
    }

    pub fn arc(&self) -> Arc<Engine> {
        self.me.upgrade().expect("engine is alive")
    }
    pub fn listen(&self, f: impl Fn(&Event) + Send + Sync + 'static) {
        self.listeners.write().push(Box::new(f));
    }
    pub fn emit(&self, e: Event) {
        // documents computed on the side, such as an old version, are nobody's business
        if let Event::Doc(id) = &e {
            if id.starts_with(SIDE) {
                return;
            }
        }
        for l in self.listeners.read().iter() {
            l(&e);
        }
    }

    // --- plugin library
    pub fn reload_library(&self) -> Vec<String> {
        let mut m = BTreeMap::new();
        let mut bad = vec![];
        let mut load = |file: &str, src: String, origin: &str| match plugin::describe(&src) {
            Ok(l) => {
                let s = Arc::new(src);
                for meta in l {
                    m.insert(meta["name"].as_str().unwrap_or("").to_string(), PluginInfo { source: s.clone(), meta, origin: origin.into(), file: file.into() });
                }
            }
            Err(e) => bad.push(format!("{file}: {e}")),
        };
        for (n, s) in BUILTIN {
            load(n, s.to_string(), "builtin");
        }
        if let Ok(d) = std::fs::read_dir(self.dir.join("plugins")) {
            let mut files: Vec<PathBuf> = d.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "js")).collect();
            files.sort();
            for p in files {
                if let Ok(s) = std::fs::read_to_string(&p) {
                    load(&p.file_name().unwrap_or_default().to_string_lossy(), s, "library");
                }
            }
        }
        *self.lib.write() = m;
        bad
    }
    /// Plugins of the library together with those stored in a document; the document wins.
    pub fn plugins(&self, view: Option<&View>) -> BTreeMap<String, PluginInfo> {
        let mut m = self.lib.read().clone();
        if let Some(v) = view {
            for (n, (_, src)) in &v.plugins {
                if m.get(n).is_some_and(|p| *p.source == *src) {
                    continue;
                }
                if let Some(meta) = plugin::describe(src).ok().and_then(|l| l.into_iter().find(|x| x["name"] == n.as_str())) {
                    m.insert(n.clone(), PluginInfo { source: Arc::new(src.clone()), meta, origin: "document".into(), file: String::new() });
                }
            }
        }
        m
    }
    pub fn plugin(&self, name: &str, view: &View) -> Option<PluginInfo> {
        if let Some((_, src)) = view.plugins.get(name) {
            let meta = plugin::describe(src).ok()?.into_iter().find(|x| x["name"] == name)?;
            return Some(PluginInfo { source: Arc::new(src.clone()), meta, origin: "document".into(), file: String::new() });
        }
        self.lib.read().get(name).cloned()
    }

    // --- documents
    /// Computes a store without opening it as a document: for comparing with an old version.
    pub fn compute_aside(&self, mut store: Store) -> Arc<Snap> {
        store.id = format!("{SIDE}{}", store.id);
        let d = self.make_doc(store, None);
        self.recompute(&d, None)
    }
    pub fn insert_doc(&self, store: Store, path: Option<PathBuf>) -> Arc<Doc> {
        let d = self.make_doc(store, path);
        self.docs.write().insert(d.id.clone(), d.clone());
        self.recompute(&d, None);
        self.emit(Event::Opened(d.id.clone()));
        d
    }
    fn make_doc(&self, store: Store, path: Option<PathBuf>) -> Arc<Doc> {
        let id = store.id.clone();
        let view = store.view();
        let scope = view.scope();
        let mtime = path.as_ref().and_then(|p| std::fs::metadata(p).ok()).and_then(|m| m.modified().ok());
        let d = Arc::new(Doc {
            id: id.clone(),
            store: Mutex::new(store),
            path: Mutex::new(path),
            snap: RwLock::new(Arc::new(Snap { rev: 0, view, scope, results: HashMap::new(), placed: HashMap::new(), busy: vec![] })),
            results: Default::default(),
            busy: Default::default(),
            caches: Default::default(),
            undo: Default::default(),
            log: Default::default(),
            claims: Default::default(),
            rev: AtomicU64::new(1),
            dirty: AtomicBool::new(false),
            mtime: Mutex::new(mtime),
            publish: Mutex::new(()),
            may: AtomicU8::new(MAY_EDIT),
            params_key: AtomicU64::new(0),
        });
        d
    }
    pub fn new_doc(&self, name: &str, path: Option<PathBuf>) -> R<Arc<Doc>> {
        let s = Store::new(name, &self.actor);
        if let Some(p) = &path {
            if p.exists() {
                return Err(format!("{} already exists: open it, or choose another name", p.display()));
            }
        }
        let d = self.insert_doc(s, path);
        d.dirty.store(true, Ordering::Relaxed);
        self.save(&d)?;
        Ok(d)
    }
    pub fn open(&self, path: &Path) -> R<Arc<Doc>> {
        let full = std::fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if let Some(d) = self.docs.read().values().find(|d| d.path.lock().as_deref() == Some(full.as_path())) {
            return Ok(d.clone());
        }
        let s = read_store(&full, &self.actor)?;
        if let Some(d) = self.docs.read().get(&s.id).cloned() {
            let other = d.path.lock().clone();
            return Err(format!(
                "this is another copy of a document that is already open{}. Use doc_merge to bring its changes in",
                other.map_or(String::new(), |p| format!(" from {}", p.display()))
            ));
        }
        Ok(self.insert_doc(s, Some(full)))
    }
    pub fn doc(&self, r: &str) -> R<Arc<Doc>> {
        let docs = self.docs.read();
        if let Some(d) = docs.get(r) {
            return Ok(d.clone());
        }
        let m: Vec<&Arc<Doc>> = docs.values().filter(|d| d.snap().view.name.eq_ignore_ascii_case(r) || d.path.lock().as_ref().is_some_and(|p| p.to_string_lossy() == r)).collect();
        match m.len() {
            1 => Ok(m[0].clone()),
            0 => Err(format!("no open document '{r}'. Open: {}", if docs.is_empty() { "none, use doc_new or doc_open".to_string() } else { docs.values().map(|d| format!("{} ({})", d.snap().view.name, d.id)).collect::<Vec<_>>().join(", ") })),
            _ => Err(format!("several documents are called '{r}': use the id")),
        }
    }
    pub fn close(&self, d: &Arc<Doc>) -> R<()> {
        self.save(d)?;
        self.docs.write().remove(&d.id);
        self.emit(Event::Closed(d.id.clone()));
        Ok(())
    }
    pub fn draft_path(&self, d: &Doc) -> PathBuf {
        self.dir.join("drafts").join(format!("{}.tenon", d.id))
    }

    /// Writes the document when it changed. Documents without a file live among the drafts.
    pub fn save(&self, d: &Doc) -> R<()> {
        if !d.dirty.swap(false, Ordering::Relaxed) {
            return Ok(());
        }
        let p = d.path.lock().clone().unwrap_or_else(|| self.draft_path(d));
        let j = d.store.lock().to_json();
        let r = write_atomic(&p, serde_json::to_string_pretty(&j).map_err(|e| e.to_string())?.as_bytes());
        if r.is_err() {
            d.dirty.store(true, Ordering::Relaxed);
        } else {
            *d.mtime.lock() = std::fs::metadata(&p).ok().and_then(|m| m.modified().ok());
        }
        r
    }
    pub fn save_as(&self, d: &Doc, path: &Path) -> R<()> {
        let draft = d.path.lock().is_none();
        if let Some(p) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        *d.path.lock() = Some(path.to_path_buf());
        d.dirty.store(true, Ordering::Relaxed);
        self.save(d)?;
        if let Ok(f) = std::fs::canonicalize(path) {
            *d.path.lock() = Some(f);
        }
        if draft {
            let _ = std::fs::remove_file(self.draft_path(d));
        }
        self.emit(Event::Doc(d.id.clone()));
        Ok(())
    }

    fn housekeeping(&self) {
        let docs: Vec<Arc<Doc>> = self.docs.read().values().cloned().collect();
        // linked files that are not open and changed on disk are read again
        let stale = {
            let mut f = self.files.lock();
            let n = f.len();
            f.retain(|p, (t, _)| std::fs::metadata(p).and_then(|m| m.modified()).ok() == *t);
            f.len() != n
        };
        for d in docs {
            // someone else wrote the file: git, another copy of the app, a sync folder
            let p = d.path.lock().clone();
            if let Some(p) = p {
                let m = std::fs::metadata(&p).ok().and_then(|m| m.modified().ok());
                if m.is_some() && m != *d.mtime.lock() {
                    *d.mtime.lock() = m;
                    if let Ok(o) = read_store(&p, &self.actor) {
                        if o.id == d.id {
                            self.merge(&d, &o, "file changed outside");
                        }
                    }
                }
            }
            if let Err(e) = self.save(&d) {
                crate::log::error(&format!("autosave: {e}"));
            }
            if stale && { let v = &d.snap().view; v.comps.values().any(|c| c.link.is_object()) || !v.param_links.is_empty() } {
                self.recompute(&d, None);
            }
        }
        self.agents.lock().retain(|_, t| t.elapsed() < Duration::from_secs(600));
    }

    pub fn merge(&self, d: &Arc<Doc>, other: &Store, why: &str) -> usize {
        let ops = d.store.lock().merge(other);
        if !ops.is_empty() {
            let n = ops.len();
            self.after(d, why, "", &ops, true);
            return n;
        }
        0
    }

    /// Operations from another replica.
    pub fn apply_remote(&self, d: &Arc<Doc>, ops: &[Op], blobs: Vec<(String, Vec<u8>)>, by: &str) -> usize {
        let done: Vec<Op> = {
            let mut s = d.store.lock();
            for (_, b) in blobs {
                s.add_blob(b);
            }
            ops.iter().filter(|o| s.apply(o).is_some()).cloned().collect()
        };
        if !done.is_empty() {
            self.after(d, "", by, &done, false);
        }
        done.len()
    }

    fn after(&self, d: &Arc<Doc>, label: &str, by: &str, ops: &[Op], replicate: bool) {
        d.rev.fetch_add(1, Ordering::Relaxed);
        d.dirty.store(true, Ordering::Relaxed);
        if !label.is_empty() {
            let mut objects: Vec<String> = ops.iter().map(|o| o.o.clone()).collect();
            objects.dedup();
            let mut l = d.log.lock();
            l.push_back(LogEntry { time: now_ms(), by: by.into(), label: label.into(), objects });
            if l.len() > 2000 {
                l.pop_front();
            }
        }
        if replicate {
            self.emit(Event::Ops(d.id.clone(), Arc::new(ops.to_vec())));
        }
        self.recompute(d, None);
    }

    /// The only way to change a document. `f` turns the current state into field assignments.
    /// Returns the document state after recomputation of what the edit touched.
    pub fn edit<T>(&self, d: &Arc<Doc>, label: &str, by: &str, f: impl FnOnce(&mut Store, &View) -> R<(Sets, T)>) -> R<(T, Arc<Snap>, Option<Tx>)> {
        self.edit_inner(d, label, by, true, f)
    }

    /// The caller previews without writing, then commits the whole gesture.
    /// Two separate grabs must never coalesce merely because they were quick.
    pub fn edit_separate<T>(&self, d: &Arc<Doc>, label: &str, by: &str, f: impl FnOnce(&mut Store, &View) -> R<(Sets, T)>) -> R<(T, Arc<Snap>, Option<Tx>)> {
        self.edit_inner(d, label, by, false, f)
    }

    fn edit_inner<T>(&self, d: &Arc<Doc>, label: &str, by: &str, coalesce: bool, f: impl FnOnce(&mut Store, &View) -> R<(Sets, T)>) -> R<(T, Arc<Snap>, Option<Tx>)> {
        let mut renamed: Vec<crate::refs::Rename> = vec![];
        let (tx, t) = {
            let mut s = d.store.lock();
            let v = s.view();
            let (mut sets, t) = f(&mut s, &v)?;
            // a rename reaches every expression that uses the name, in this same change (decisions/0024)
            let rules = crate::refs::renames(&s, &sets);
            let rewritten = crate::refs::follow(&s, &mut sets, &rules, &text_param);
            let gone = crate::refs::removed(&s, &sets);
            note("dangling_expressions", crate::refs::dangling(&s, &sets, &gone, &text_param));
            note("rewritten_expressions", rewritten);
            renamed = rules.into_iter().filter(|r| matches!(r, crate::refs::Rename::Name { old, .. } if v.params.iter().any(|p| p.name == *old && !p.id.starts_with("link:")))).collect();
            let may = d.may.load(Ordering::Relaxed);
            let note = |o: &str| s.kind(o) == "comment" || sets.iter().any(|x| x.0 == o && x.1 == "kind" && x.2 == "comment");
            if may == MAY_LOOK || (may == MAY_COMMENT && !sets.iter().all(|x| note(&x.0))) {
                return Err(if may == MAY_LOOK { "this document was opened with a link for viewing: it cannot be changed. Save a copy with doc_copy to work on your own".into() } else { "the link of this document allows comments only. Save a copy with doc_copy to work on your own".to_string() });
            }
            (s.commit(label, by, sets), t)
        };
        let Some(tx) = tx else { return Ok((t, d.snap(), None)) };
        d.rev.fetch_add(1, Ordering::Relaxed);
        d.dirty.store(true, Ordering::Relaxed);
        let mut objects: Vec<String> = tx.ops.iter().map(|o| o.o.clone()).collect();
        objects.dedup();
        // dragging sends many small changes of the same fields: together they are one step
        let key = |t: &Tx| { let mut k: Vec<(String, String)> = t.ops.iter().map(|o| (o.o.clone(), o.k.clone())).collect(); k.sort(); k };
        let joined = coalesce && d.undo.lock().get(by).and_then(|e| e.0.last()).is_some_and(|l| l.label == label && tx.time.saturating_sub(l.time) < 1500 && tx.ops.iter().all(|o| o.k != "kind" && o.k != "_del") && key(l) == key(&tx));
        {
            let mut l = d.log.lock();
            if !joined {
                l.push_back(LogEntry { time: tx.time, by: by.into(), label: label.into(), objects });
            }
            if l.len() > 2000 {
                l.pop_front();
            }
        }
        self.emit(Event::Ops(d.id.clone(), Arc::new(tx.ops.clone())));
        if !joined {
            self.emit(Event::Activity(json!({"doc": d.id, "by": by, "label": label, "time": tx.time})));
        }
        {
            let mut u = d.undo.lock();
            let e = u.entry(by.to_string()).or_default();
            if let (true, Some(old)) = (joined, e.0.pop_if(|_| joined)) {
                let mut t = tx.clone();
                for (op, p) in t.ops.iter().zip(t.prev.iter_mut()) {
                    if let Some(i) = old.ops.iter().position(|q| q.o == op.o && q.k == op.k) {
                        *p = old.prev[i].clone();
                    }
                }
                e.0.push(t);
            } else {
                e.0.push(tx.clone());
            }
            e.1.clear();
            if e.0.len() > 500 {
                e.0.remove(0);
            }
        }
        let snap = self.recompute(d, None);
        let (snap, tx) = self.pin_refs(d, by, snap, tx);
        if !renamed.is_empty() {
            self.rename_in_linked(d, by, &renamed);
        }
        Ok((t, snap, Some(tx)))
    }

    /// Stage an Extrude Intersect without broadcasting anything. Commit only from the same local store.
    /// No document lock is held when resolving linked inputs or running the geometry kernel.
    pub(crate) fn edit_intersection<T>(
        &self, d: &Arc<Doc>, label: &str, by: &str, comp: &str, keep_other_errors: bool,
        prepare: impl FnOnce(&mut Store, &View) -> R<(Sets, T, String)>,
    ) -> R<(T, Arc<Snap>, Option<Tx>)> {
        let base = d.store.lock().clone();
        let mut draft = base.clone();
        let (sets, value, id) = prepare(&mut draft, &base.view())?;
        let mut preview_sets = sets.clone();
        let rules = crate::refs::renames(&draft, &preview_sets);
        crate::refs::follow(&draft, &mut preview_sets, &rules, &text_param);
        draft.commit(label, by, preview_sets);
        let view = draft.view();
        let c = view.comp(comp)?;
        if c.link.is_object() {
            return Err("edit the source of the linked component before intersecting it".into());
        }
        let external = self.linked_params(d, &view);
        let mut resolved = view.clone();
        resolved.params.splice(0..0, external.iter().cloned());
        let res = {
            let cache = d.caches.lock().entry(comp.into()).or_default().clone();
            let mut cache = cache.lock();
            evaluate(c, &resolved.scope(), &draft.blobs, &self.all_plugins(&resolved), &mut cache, Some(&id), &AtomicBool::new(false))
        };
        let status = res.status.iter().find(|f| f.id == id).ok_or("the intersection could not be checked in the candidate history")?;
        if status.state == "error" && (!keep_other_errors || status.messages.iter().any(|m| m == crate::feature::NO_INTERSECTION_SOLID)) {
            return Err(format!("{label} was not made: {}", status.messages.join("; ")));
        }
        let changed = "the model changed while checking the intersection. Open the command again";
        if external != self.linked_params(d, &view) {
            return Err(changed.into());
        }
        self.edit(d, label, by, |s, _| {
            if s.objs != base.objs || s.blobs != base.blobs || s.actor != base.actor {
                return Err(changed.into());
            }
            Ok((sets, value))
        })
    }

    /// Open documents that use the parameters of this one (`variables`) follow the rename of a parameter, each in
    /// a change of its own. Their own parameters of the old name win, so those are left alone.
    fn rename_in_linked(&self, d: &Arc<Doc>, by: &str, renamed: &[crate::refs::Rename]) {
        let others: Vec<Arc<Doc>> = self.docs.read().values().filter(|x| x.id != d.id && x.snap().view.param_links.iter().any(|l| l["doc"] == d.id.as_str())).cloned().collect();
        for o in others {
            let own: Vec<String> = o.store.lock().view().params.iter().map(|p| p.name.clone()).collect();
            let rules: Vec<_> = renamed.iter().filter(|r| matches!(r, crate::refs::Rename::Name { old, .. } if !own.contains(old))).cloned().collect();
            if rules.is_empty() {
                continue;
            }
            let name = o.snap().view.name.clone();
            let r = self.edit(&o, "rename variables", by, |s, _| {
                let mut sets = vec![];
                let rep = crate::refs::follow(s, &mut sets, &rules, &text_param);
                Ok((sets, rep))
            });
            if let Ok((rep, ..)) = r {
                note("rewritten_expressions", rep.into_iter().map(|mut x| { x["doc"] = json!(name); x }).collect());
            }
        }
    }

    /// Writes the history key and signature of what named edge and face references found into the document, so that
    /// they can be found again when the name changes (decisions/0019). Outside undo: fields that the edit itself wrote
    /// take the pinned value in its transaction, so that undoing the edit still takes them back.
    fn pin_refs(&self, d: &Arc<Doc>, by: &str, snap: Arc<Snap>, mut tx: Tx) -> (Arc<Snap>, Tx) {
        let sets = pin_sets(&snap);
        if sets.is_empty() {
            return (snap, tx);
        }
        let Some(pin) = d.store.lock().commit("", by, sets) else { return (snap, tx) };
        let amend = |t: &mut Tx| {
            for op in &pin.ops {
                if let Some(x) = t.ops.iter_mut().find(|x| x.o == op.o && x.k == op.k) {
                    x.v = op.v.clone();
                    x.t = op.t.clone();
                }
            }
        };
        if let Some(e) = d.undo.lock().get_mut(by) {
            if let Some(u) = e.0.iter_mut().rev().find(|u| u.ops.first() == tx.ops.first()) {
                amend(u);
            }
        }
        amend(&mut tx);
        d.rev.fetch_add(1, Ordering::Relaxed);
        self.emit(Event::Ops(d.id.clone(), Arc::new(pin.ops)));
        (self.recompute(d, None), tx)
    }

    /// Takes back a transaction that turned out bad, as if it had never been made.
    /// How many changes of this author can be undone in a document: a mark to go back to.
    pub fn undo_depth(&self, d: &Doc, by: &str) -> usize {
        d.undo.lock().get(by).map_or(0, |e| e.0.len())
    }
    /// Takes back this author's changes made after a mark, newest first, as if they never happened. Returns how many.
    pub fn back_to(&self, d: &Arc<Doc>, by: &str, depth: usize) -> usize {
        let mut n = 0;
        loop {
            let tx = { d.undo.lock().get(by).filter(|e| e.0.len() > depth).and_then(|e| e.0.last().cloned()) };
            let Some(tx) = tx else { break };
            self.rollback(d, by, &tx);
            n += 1;
            if self.undo_depth(d, by) > depth + 10_000 {
                break;
            }
        }
        n
    }
    pub fn rollback(&self, d: &Arc<Doc>, by: &str, tx: &Tx) -> Arc<Snap> {
        let back = d.store.lock().revert(tx, "rollback", by);
        if let Some(e) = d.undo.lock().get_mut(by) {
            if let Some(i) = e.0.iter().rposition(|x| x.ops.first() == tx.ops.first()) {
                e.0.remove(i);
            }
        }
        {
            let mut l = d.log.lock();
            if let Some(i) = l.iter().rposition(|x| x.label == tx.label && x.by == by && x.time == tx.time) {
                l.remove(i);
            }
        }
        if let Some(b) = back {
            self.emit(Event::Ops(d.id.clone(), Arc::new(b.ops)));
            d.rev.fetch_add(1, Ordering::Relaxed);
            return self.recompute(d, None);
        }
        d.snap()
    }

    /// Undoes or redoes the last own change of an author.
    pub fn undo(&self, d: &Arc<Doc>, by: &str, redo: bool) -> R<String> {
        if !d.may_edit() {
            return Err("this document cannot be changed through this link".into());
        }
        let tx = {
            let mut u = d.undo.lock();
            let e = u.entry(by.to_string()).or_default();
            if redo { e.1.pop() } else { e.0.pop() }
        };
        let tx = tx.ok_or(if redo { "nothing to redo" } else { "nothing to undo" })?;
        let word = if redo { "redo" } else { "undo" };
        let back = d.store.lock().revert(&tx, &tx.label, by);
        if let Some(back) = back {
            let ops = back.ops.clone();
            {
                let mut u = d.undo.lock();
                let e = u.entry(by.to_string()).or_default();
                if redo { e.0.push(back) } else { e.1.push(back) }
            }
            self.after(d, &format!("{word}: {}", tx.label), by, &ops, true);
        }
        Ok(tx.label)
    }

    /// The document behind a link: open, or read from its file.
    pub fn linked_store(&self, d: &Doc, link: &Value) -> R<Arc<Store>> {
        if let Some(id) = link["doc"].as_str().filter(|i| *i != d.id) {
            if let Some(x) = self.docs.read().get(id) {
                return Ok(Arc::new(x.store.lock().clone()));
            }
        }
        let f = link["file"].as_str().filter(|f| !f.is_empty()).ok_or("the linked document is not open and has no file")?;
        let mut p = PathBuf::from(f);
        if p.is_relative() {
            if let Some(dir) = d.path.lock().as_ref().and_then(|p| p.parent().map(Path::to_path_buf)) {
                p = dir.join(p);
            }
        }
        if let Some(x) = self.docs.read().values().find(|x| x.path.lock().as_ref() == std::fs::canonicalize(&p).ok().as_ref()) {
            return Ok(Arc::new(x.store.lock().clone()));
        }
        let m = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
        if let Some((t, s)) = self.files.lock().get(&p) {
            if *t == m {
                return Ok(s.clone());
            }
        }
        let s = Arc::new(read_store(&p, &self.actor).map_err(|e| format!("linked document: {e}"))?);
        self.files.lock().insert(p, (m, s.clone()));
        Ok(s)
    }

    fn linked_params(&self, d: &Doc, view: &View) -> Vec<Param> {
        // variables of other documents come first, own ones may use them
        let mut extra = vec![];
        for l in &view.param_links {
            if let Ok(st) = self.linked_store(d, l) {
                let v = st.view();
                let sc = v.scope();
                for p in v.params.iter().filter(|p| !view.params.iter().any(|q| q.name == p.name)) {
                    let expr = sc.vals.get(&p.name).and_then(|x| x.as_ref().ok()).map_or(p.expr.clone(), |x| x.to_string());
                    extra.push(Param { id: format!("link:{}", p.name), name: p.name.clone(), expr, note: format!("from {}", v.name), pos: String::new() });
                }
            }
        }
        extra
    }

    /// The view of a document with the parameters of linked documents, and the sources of linked components.
    pub fn full_view(&self, d: &Doc) -> (View, BTreeMap<String, Arc<Vec<u8>>>, HashMap<String, Result<Arc<Source>, String>>) {
        let (mut view, blobs) = {
            let s = d.store.lock();
            (s.view(), s.blobs.clone())
        };
        let extra = self.linked_params(d, &view);
        view.params.splice(0..0, extra);
        let mut src = HashMap::new();
        for c in view.comps.values().filter(|c| c.link.is_object()) {
            let r = (|| -> R<Arc<Source>> {
                let st = self.linked_store(d, &c.link)?;
                let mut v = st.view();
                if let Some(cfg) = c.link["config"].as_str() {
                    if !v.configs.iter().any(|x| x["name"] == cfg) {
                        return Err(format!("the linked document has no configuration '{cfg}'"));
                    }
                    v.use_config(cfg);
                }
                let k = c.link["comp"].as_str().unwrap_or(ROOT);
                let mut comp = v.comp(k)?.clone();
                comp.id = c.id.clone();
                let scope = v.scope();
                let mut plugins = v.plugins.clone();
                for (n, p) in self.lib.read().iter() {
                    plugins.entry(n.clone()).or_insert_with(|| (String::new(), p.source.to_string()));
                }
                let key = def_key(&comp, &scope, &plugins) ^ 0x5bd1e995;
                Ok(Arc::new(Source { comp, scope, blobs: st.blobs.clone(), plugins, key }))
            })();
            src.insert(c.id.clone(), r);
        }
        (view, blobs, src)
    }

    /// Recomputes components whose definition changed, each on its own thread, and publishes a new state.
    /// With `only`, returns as soon as that component is ready; others continue on their own threads.
    pub fn recompute(&self, d: &Arc<Doc>, only: Option<&str>) -> Arc<Snap> {
        let (view, blobs, src) = self.full_view(d);
        let scope = view.scope();
        let mut plugins = view.plugins.clone();
        for c in view.comps.values().flat_map(|c| &c.features).filter(|f| f.ty == "custom") {
            if let Some(n) = c.p.get("plugin").and_then(|v| v.as_str()) {
                if !plugins.contains_key(n) {
                    if let Some(p) = self.lib.read().get(n) {
                        plugins.insert(n.into(), (String::new(), p.source.to_string()));
                    }
                }
            }
        }
        let todo: Vec<(String, u64)> = {
            let r = d.results.lock();
            view.comps
                .values()
                .filter(|c| only.is_none_or(|o| o == c.id))
                .map(|c| (c.id.clone(), match src.get(&c.id) { Some(Ok(x)) => x.key, Some(Err(e)) => fnv(e.as_bytes(), 3), None => def_key(c, &scope, &plugins) }))
                .filter(|(id, k)| r.get(id).is_none_or(|x| x.0 != *k))
                .collect()
        };
        if !todo.is_empty() {
            {
                let mut b = d.busy.lock();
                todo.iter().for_each(|(c, _)| *b.entry(c.clone()).or_default() += 1);
            }
            self.publish(d, true);
            let stop = AtomicBool::new(false);
            todo.par_iter().for_each(|(id, key)| {
                let cache = d.caches.lock().entry(id.clone()).or_default().clone();
                let r = {
                    let mut c = cache.lock();
                    match src.get(id) {
                        Some(Ok(x)) => Arc::new(evaluate(&x.comp, &x.scope, &x.blobs, &x.plugins, &mut c, None, &stop)),
                        Some(Err(e)) => Arc::new(CompResult::failed(e)),
                        None => Arc::new(evaluate(&view.comps[id], &scope, &blobs, &plugins, &mut c, None, &stop)),
                    }
                };
                d.results.lock().insert(id.clone(), (*key, r));
                let mut b = d.busy.lock();
                if let Some(n) = b.get_mut(id) {
                    *n -= 1;
                    if *n == 0 {
                        b.remove(id);
                    }
                }
            });
        }
        let snap = self.publish(d, false);
        let pk = fnv(format!("{:?}", snap.scope.vals).as_bytes(), 1);
        let params_changed = d.params_key.swap(pk, Ordering::Relaxed) != pk;
        if !todo.is_empty() || params_changed {
            self.dependents(d);
        }
        snap
    }

    /// Documents that link to this one follow it.
    fn dependents(&self, d: &Arc<Doc>) {
        let path = d.path.lock().clone();
        let mine = |l: &Value| l["doc"] == d.id.as_str() || (path.is_some() && l["file"].as_str().is_some_and(|f| path.as_ref().is_some_and(|p| p.ends_with(f))));
        let l: Vec<Arc<Doc>> = self.docs.read().values().filter(|x| x.id != d.id).filter(|x| { let v = &x.snap().view; v.comps.values().any(|c| mine(&c.link)) || v.param_links.iter().any(mine) }).cloned().collect();
        for x in l {
            let e = self.arc();
            std::thread::Builder::new().stack_size(32 << 20).spawn(move || drop(e.recompute(&x, None))).ok();
        }
    }

    fn publish(&self, d: &Arc<Doc>, early: bool) -> Arc<Snap> {
        let _g = d.publish.lock();
        let rev = d.rev.load(Ordering::Relaxed);
        let view = self.full_view(d).0;
        let scope = view.scope();
        let results: Results = {
            let mut r = d.results.lock();
            r.retain(|k, _| view.comps.contains_key(k));
            r.iter().map(|(k, v)| (k.clone(), v.1.clone())).collect()
        };
        let old = d.snap();
        let mut placed = HashMap::new();
        if !early {
            for c in view.comps.values().filter(|c| !c.instances.is_empty()) {
                placed.insert(c.id.clone(), Arc::new(asm::place(&view, &results, &c.id)));
            }
        } else {
            placed = old.placed.clone();
        }
        let busy = d.busy.lock().keys().cloned().collect();
        // measurements on the final geometry, so that parameters and requirements can use them (decisions/0026)
        let scope = crate::measure::final_scope(&view, &results, scope);
        let s = Arc::new(Snap { rev, view, scope, results, placed, busy });
        *d.snap.write() = s.clone();
        self.emit(Event::Doc(d.id.clone()));
        s
    }

    /// State of a component as it was right after (or before) a feature.
    pub fn state_at(&self, d: &Arc<Doc>, comp: &str, feature: &str, before: bool) -> R<CompResult> {
        let (view, blobs, _) = self.full_view(d);
        let scope = view.scope();
        let plugins = self.all_plugins(&view);
        let mut c = view.comps.get(comp).ok_or("no such component")?.clone();
        let i = c.features.iter().position(|f| f.id == feature).ok_or("no such feature")?;
        c.features.truncate(if before { i } else { i + 1 });
        let cache = d.caches.lock().entry(comp.into()).or_default().clone();
        let mut g = cache.lock();
        Ok(evaluate(&c, &scope, &blobs, &plugins, &mut g, None, &AtomicBool::new(false)))
    }

    pub fn all_plugins(&self, view: &View) -> BTreeMap<String, (String, String)> {
        let mut m: BTreeMap<String, (String, String)> = self.lib.read().iter().map(|(k, p)| (k.clone(), (String::new(), p.source.to_string()))).collect();
        m.extend(view.plugins.clone());
        m
    }

    /// Computes a component with a feature added or changed, without touching the document.
    pub fn preview(&self, d: &Arc<Doc>, comp: &str, f: Feature, at: Option<&str>) -> R<CompResult> {
        let (view, blobs, _) = self.full_view(d);
        let scope = view.scope();
        let plugins = self.all_plugins(&view);
        let mut c = view.comps.get(comp).ok_or("no such component")?.clone();
        match c.features.iter().position(|x| x.id == f.id) {
            Some(i) => {
                c.features.truncate(i);
                c.features.push(Arc::new(f));
            }
            None => {
                if let Some(a) = at.and_then(|a| c.features.iter().position(|x| x.id == a)) {
                    c.features.truncate(a + 1);
                }
                c.features.push(Arc::new(f));
            }
        }
        let cache = d.caches.lock().entry(comp.into()).or_default().clone();
        let mut g = cache.lock();
        let r = evaluate(&c, &scope, &blobs, &plugins, &mut g, None, &AtomicBool::new(false));
        let mut x = self.extra.lock();
        for b in &r.state.bodies {
            x.push_back(b.shape.clone());
        }
        while x.len() > 200 {
            x.pop_front();
        }
        Ok(r)
    }

    /// Finds a shape that was announced to clients.
    pub fn shape_by_uid(&self, uid: u64) -> Option<Shape> {
        for d in self.docs.read().values() {
            for r in d.snap().results.values() {
                if let Some(b) = r.state.bodies.iter().find(|b| b.shape.uid() == uid) {
                    return Some(b.shape.clone());
                }
            }
        }
        self.extra.lock().iter().find(|s| s.uid() == uid).cloned()
    }
}

impl Doc {
    pub fn snap(&self) -> Arc<Snap> {
        self.snap.read().clone()
    }
    pub fn touch(&self) {
        self.dirty.store(true, Ordering::Relaxed);
    }
    pub fn may_edit(&self) -> bool {
        self.may.load(Ordering::Relaxed) == MAY_EDIT
    }
    pub fn is_saved(&self) -> bool {
        !self.dirty.load(Ordering::Relaxed)
    }
    pub fn can_undo(&self, by: &str) -> (bool, bool) {
        self.undo.lock().get(by).map_or((false, false), |e| (!e.0.is_empty(), !e.1.is_empty()))
    }
}

/// Fingerprint of everything the geometry of a component depends on.
fn def_key(c: &Component, scope: &Scope, plugins: &BTreeMap<String, (String, String)>) -> u64 {
    let mut h = 11u64;
    for f in &c.features {
        let t = serde_json::to_vec(&**f).unwrap_or_default();
        h = fnv(&t, h);
        if f.ty == "custom" {
            if let Some(p) = f.p.get("plugin").and_then(|v| v.as_str()).and_then(|n| plugins.get(n)) {
                h = fnv(p.1.as_bytes(), h);
            }
        }
    }
    if !c.measures.is_empty() {
        h = fnv(crate::measure::def_text(c).as_bytes(), h);
    }
    if !c.features.is_empty() {
        let text = serde_json::to_string(&c.features).unwrap_or_default();
        for (n, v) in &scope.vals {
            if text.contains(n.as_str()) {
                h = fnv(format!("{n}={v:?}").as_bytes(), h);
            }
        }
    }
    h
}

pub fn read_store(p: &Path, actor: &str) -> R<Store> {
    let t = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let v: Value = serde_json::from_str(&t).map_err(|e| format!("{} is not a Tenon document: {e}", p.display()))?;
    let mut s = Store::from_json(&v, actor)?;
    crate::sketch::hold_old_spline_poles(&mut s);
    Ok(s)
}

pub fn write_atomic(p: &Path, data: &[u8]) -> R<()> {
    let t = p.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&t, data).and_then(|_| std::fs::rename(&t, p)).map_err(|e| {
        let _ = std::fs::remove_file(&t);
        format!("{}: {e}", p.display())
    })
}

/// Triangulation quality that suits the size of a body.
pub fn mesh_tol(s: &Shape) -> (f64, f64) {
    let p = s.props();
    (((p.max - p.min).length() * 0.0007).clamp(0.002, 0.6), 0.28)
}

#[cfg(test)]
mod intersection_write_tests {
    use super::*;
    use crate::tools::{self, Session};

    #[test]
    fn intersect_candidate_refuses_a_changed_base_without_replicating() {
        let dir = std::env::temp_dir().join(format!("tenon-intersection-candidate-{}", rand_id(12)));
        let eng = Engine::new(dir.clone());
        let d = eng.new_doc("Shared blank", None).unwrap();
        let builder = Session::new("builder");
        let collaborator = Session::new("collaborator");
        let r = tools::call(&eng, &builder, "feature_add", &json!({"doc":d.id,"type":"box","params":{"size":[10,10,10]}})).unwrap();
        let face = format!("{}.top", r.value["id"].as_str().unwrap());
        tools::call(&eng, &builder, "params_set", &json!({"doc":d.id,"set":{"lift":0}})).unwrap();
        let id = "f_guard_race";
        let hits = Arc::new(AtomicU64::new(0));
        let out = hits.clone();
        eng.listen(move |e| {
            if let Event::Ops(_, ops) = e {
                if ops.iter().any(|o| o.o == id) {
                    out.fetch_add(1, Ordering::SeqCst);
                }
            }
        });
        let r = eng.edit_intersection(&d, "add guarded feature", "builder", ROOT, false, |_, _| {
            // Deterministically change the live model after the staged copy was taken.
            // The old stock overlaps; the new inputs would put the prism entirely above it.
            tools::call(&eng, &collaborator, "params_set", &json!({"doc":d.id,"set":{"lift":10}}))?;
            let ops = [
                ("kind", json!("feature")), ("component", json!(ROOT)), ("name", json!("racing overlap")), ("type", json!("extrude")),
                ("pos", json!("zz")), ("p.op", json!("intersect")), ("p.profile", json!(face)), ("p.start", json!("lift")),
                ("p.distance", json!(-5)), ("p.require_overlap", json!(true)),
            ].map(|(k, v)| (id.into(), k.into(), v)).into();
            Ok((ops, (), id.into()))
        });
        assert!(matches!(r, Err(ref e) if e.contains("changed while checking")));
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        let snap = d.snap();
        assert_eq!(snap.view.comp(ROOT).unwrap().features.len(), 1);
        assert_eq!(snap.scope.vals["lift"], Ok(10.0));
        assert_eq!(eng.undo_depth(&d, "builder"), 2);
        // Best-effort cleanup; the engine's background task holds only a weak reference.
        drop(eng);
        let _ = std::fs::remove_dir_all(dir);
    }
}
