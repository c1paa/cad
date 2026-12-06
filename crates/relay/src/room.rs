//! Rooms: everybody who has one document open. The protocol is JSON over a WebSocket:
//! hello (who, with what key), state (everything), ops (changes), presence (cursor, selection), people, model (a new
//! picture for browsers). The same code runs in the application, when it shares a document, and in the server.
use crate::access::{Access, Accounts, Pass, Role};
use axum::extract::ws::{Message, WebSocket};
use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tenon_doc::doc::{now_ms, Op, Store, ROOT};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;
pub const VERSION: u64 = 2;

/// Blobs that operations refer to.
pub fn blob_refs(ops: &[Op]) -> Vec<&str> {
    ops.iter()
        .filter(|o| tenon_doc::doc::is_blob_key(&o.k))
        .filter_map(|o| o.v.as_str())
        .collect()
}
pub fn pack_blobs(s: &Store, want: impl Fn(&str) -> bool) -> Map<String, Value> {
    s.blobs
        .iter()
        .filter(|(h, _)| want(h))
        .map(|(h, b)| (h.clone(), json!(B64.encode(&**b))))
        .collect()
}
pub fn unpack_blobs(v: &Value) -> Vec<(String, Vec<u8>)> {
    v.as_object()
        .into_iter()
        .flatten()
        .filter_map(|(h, b)| Some((h.clone(), B64.decode(b.as_str()?).ok()?)))
        .collect()
}
pub fn state_msg(s: &Store, have: &[String]) -> Value {
    json!({"t": "state", "doc": s.id, "ops": s.all_ops(), "blobs": pack_blobs(s, |h| !have.iter().any(|x| x == h)), "have": s.blobs.keys().collect::<Vec<_>>()})
}
fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(String::from))
        .collect()
}

/// Where a shared document lives: in a running engine, or in a file of the server.
pub trait Back: Send + Sync {
    fn store(&self, f: &mut dyn FnMut(&Store));
    fn apply(&self, ops: &[Op], blobs: Vec<(String, Vec<u8>)>, by: &str);
    /// what a browser shows
    fn scene(&self) -> Option<Value>;
    fn mesh(&self, hash: &str) -> Option<Vec<u8>>;
    /// Takes a new scene from somebody who computed it. Returns the meshes that are missing.
    fn put_scene(&self, _: &Value) -> Result<Vec<String>, String> {
        Err("this document is computed here".into())
    }
    fn put_mesh(&self, _: &str, _: &[u8]) -> Result<(), String> {
        Err("this document is computed here".into())
    }
    fn flush(&self) {}
    fn updated(&self) -> u64 {
        now_ms()
    }
}

/// The server keeps data and knows nothing about geometry.
pub struct Plain {
    s: Mutex<Store>,
    file: PathBuf,
    models: PathBuf,
    dirty: AtomicBool,
    time: AtomicU64,
}
impl Plain {
    fn new(s: Store, file: PathBuf) -> Plain {
        let time = std::fs::metadata(&file)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(now_ms(), |d| d.as_millis() as u64);
        Plain {
            s: Mutex::new(s),
            models: file.with_extension("model"),
            file,
            dirty: AtomicBool::new(false),
            time: AtomicU64::new(time),
        }
    }
}
fn hash_ok(h: &str) -> bool {
    !h.is_empty() && h.len() <= 64 && h.chars().all(|c| c.is_ascii_alphanumeric())
}
const MODEL_LIMIT: u64 = 600 << 20;
impl Back for Plain {
    fn store(&self, f: &mut dyn FnMut(&Store)) {
        f(&self.s.lock())
    }
    fn apply(&self, ops: &[Op], blobs: Vec<(String, Vec<u8>)>, _: &str) {
        let mut s = self.s.lock();
        blobs.into_iter().for_each(|(_, b)| drop(s.add_blob(b)));
        ops.iter().for_each(|o| drop(s.apply(o)));
        self.dirty.store(true, Ordering::Relaxed);
        self.time.store(now_ms(), Ordering::Relaxed);
    }
    fn scene(&self) -> Option<Value> {
        serde_json::from_slice(&std::fs::read(self.models.join("scene.json")).ok()?).ok()
    }
    fn mesh(&self, h: &str) -> Option<Vec<u8>> {
        hash_ok(h).then(|| std::fs::read(self.models.join(h)).ok())?
    }
    fn put_scene(&self, v: &Value) -> Result<Vec<String>, String> {
        std::fs::create_dir_all(&self.models).map_err(|e| e.to_string())?;
        let want = strings(&v["meshes"]);
        if want.iter().any(|h| !hash_ok(h)) {
            return Err("bad mesh name".into());
        }
        let miss: Vec<String> = want
            .iter()
            .filter(|h| !self.models.join(h).exists())
            .cloned()
            .collect();
        if miss.is_empty() {
            crate::write_atomic(&self.models.join("scene.json"), v.to_string().as_bytes())?;
            // what no picture uses any more
            for f in std::fs::read_dir(&self.models)
                .map_err(|e| e.to_string())?
                .flatten()
            {
                let n = f.file_name().to_string_lossy().into_owned();
                if n != "scene.json" && !want.contains(&n) {
                    let _ = std::fs::remove_file(f.path());
                }
            }
        }
        Ok(miss)
    }
    fn put_mesh(&self, h: &str, b: &[u8]) -> Result<(), String> {
        if !hash_ok(h) {
            return Err("bad mesh name".into());
        }
        let used: u64 = std::fs::read_dir(&self.models)
            .map(|d| {
                d.flatten()
                    .filter_map(|f| f.metadata().ok())
                    .map(|m| m.len())
                    .sum()
            })
            .unwrap_or(0);
        if used + b.len() as u64 > MODEL_LIMIT {
            return Err("the model is too large for the web view".into());
        }
        std::fs::create_dir_all(&self.models).map_err(|e| e.to_string())?;
        crate::write_atomic(&self.models.join(h), b)
    }
    fn flush(&self) {
        if self.dirty.swap(false, Ordering::Relaxed) {
            let j = self.s.lock().to_json();
            if let Err(e) = crate::write_atomic(&self.file, j.to_string().as_bytes()) {
                eprintln!("{e}");
                self.dirty.store(true, Ordering::Relaxed);
            }
        }
    }
    fn updated(&self) -> u64 {
        self.time.load(Ordering::Relaxed)
    }
}

struct Peer {
    name: String,
    pass: Pass,
    role: Role,
    /// a page that shows the picture and needs no document
    web: bool,
    tx: UnboundedSender<String>,
}

pub struct Room {
    pub doc: String,
    pub access: Mutex<Access>,
    file: Option<PathBuf>,
    pub back: Box<dyn Back>,
    peers: Mutex<BTreeMap<u64, Peer>>,
    presence: Mutex<BTreeMap<u64, Value>>,
}

impl Room {
    pub fn new(doc: &str, access: Access, file: Option<PathBuf>, back: Box<dyn Back>) -> Arc<Room> {
        Arc::new(Room {
            doc: doc.into(),
            access: Mutex::new(access),
            file,
            back,
            peers: Default::default(),
            presence: Default::default(),
        })
    }
    /// Sends to everybody with at least this role, except one.
    pub fn send(&self, m: &str, except: u64, role: Role) {
        for (_, p) in self
            .peers
            .lock()
            .iter()
            .filter(|(i, p)| **i != except && p.role >= role)
        {
            if !p.web
                || ["model", "role", "error"]
                    .iter()
                    .any(|t| m.starts_with(&format!(r#"{{"t":"{t}""#)))
            {
                let _ = p.tx.send(m.to_string());
            } else if m.starts_with(r#"{"t":"ops""#)
                && (m.contains("\"comment\"") || m.contains("\"resolved\""))
            {
                let _ = p.tx.send(r#"{"t":"note"}"#.into());
            }
        }
    }
    pub fn people(&self) -> Vec<Value> {
        self.peers
            .lock()
            .iter()
            .map(|(i, p)| json!({"peer": i, "name": p.name, "role": p.role}))
            .collect()
    }
    fn tell_people(&self) {
        self.send(
            &json!({"t": "people", "people": self.people()}).to_string(),
            0,
            Role::View,
        );
    }
    pub fn with<T>(&self, f: impl FnOnce(&Store) -> T) -> T {
        let (mut f, mut r) = (Some(f), None);
        self.back.store(&mut |s| {
            if let Some(f) = f.take() {
                r = Some(f(s))
            }
        });
        r.expect("the store was shown")
    }
    /// Changes rights, keeps them, and lets everybody who is here feel it.
    pub fn change<T>(&self, f: impl FnOnce(&mut Access) -> T) -> Result<T, String> {
        let t = {
            let mut a = self.access.lock();
            let t = f(&mut a);
            if let Some(p) = &self.file {
                a.save(p)?;
            }
            t
        };
        let a = self.access.lock().clone();
        for p in self.peers.lock().values_mut() {
            match a.role(&p.pass) {
                None => drop(
                    p.tx.send(
                        json!({"t": "error", "text": "your access to this document has ended"})
                            .to_string(),
                    ),
                ),
                Some(r) if r != p.role => {
                    p.role = r;
                    let _ = p.tx.send(json!({"t": "role", "role": r}).to_string());
                }
                _ => {}
            }
        }
        self.tell_people();
        Ok(t)
    }
    pub fn name(&self) -> String {
        self.with(|s| s.str(tenon_doc::doc::META, "name"))
    }
}

/// May somebody with this role make this change?
fn allowed(role: Role, s: &Store, ops: &[Op], o: &Op) -> bool {
    role >= Role::Edit
        || (role == Role::Comment
            && (s.kind(&o.o) == "comment"
                || (!s.objs.contains_key(&o.o)
                    && ops
                        .iter()
                        .any(|q| q.o == o.o && q.k == "kind" && q.v == "comment"))))
}

#[derive(Default)]
pub struct Config {
    /// folder with documents; none in the application, which shares what is open
    pub data: Option<PathBuf>,
    /// anybody may put new documents here
    pub open: bool,
    /// this word also allows to put new documents here
    pub secret: String,
}

type Answer = tokio::sync::oneshot::Sender<Option<Role>>;
pub struct Rooms {
    pub cfg: Config,
    pub accounts: Option<Accounts>,
    pub rooms: Mutex<HashMap<String, Arc<Room>>>,
    next: AtomicU64,
    /// news for the windows of this computer
    pub news: Box<dyn Fn(Value) + Send + Sync>,
    /// people who ask to be let in
    knocks: Mutex<BTreeMap<u64, (Value, Answer)>>,
}

impl Rooms {
    pub fn new(cfg: Config, news: Box<dyn Fn(Value) + Send + Sync>) -> Arc<Rooms> {
        let accounts = cfg.data.as_ref().map(|d| Accounts::open(d));
        Arc::new(Rooms {
            cfg,
            accounts,
            rooms: Default::default(),
            next: AtomicU64::new(1),
            news,
            knocks: Default::default(),
        })
    }
    pub fn get(&self, doc: &str) -> Option<Arc<Room>> {
        let mut m = self.rooms.lock();
        if let Some(r) = m.get(doc) {
            return Some(r.clone());
        }
        let dir = self.cfg.data.as_ref()?;
        if doc.is_empty() || doc.len() > 64 || !doc.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        let f = dir.join(format!("{doc}.tenon"));
        let v: Value = serde_json::from_slice(&std::fs::read(&f).ok()?).ok()?;
        let s = Store::from_json(&v, "relay").ok()?;
        let af = f.with_extension("access");
        let r = Room::new(doc, Access::load(&af), Some(af), Box::new(Plain::new(s, f)));
        m.insert(doc.into(), r.clone());
        Some(r)
    }
    /// A new document on the server. Its first owner is an account or whoever holds the key.
    fn create(&self, doc: &str, pass: &Pass, secret: &str) -> Result<Arc<Room>, String> {
        let Some(dir) = &self.cfg.data else {
            return Err("this document is not shared any more".into());
        };
        if doc.is_empty() || doc.len() > 64 || !doc.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err("bad document id".into());
        }
        if pass.user.is_none()
            && !self.cfg.open
            && (self.cfg.secret.is_empty() || self.cfg.secret != secret)
        {
            return Err("sign in to put documents on this server".into());
        }
        if pass.user.is_none() && pass.key.len() < 16 {
            return Err("the key is too short".into());
        }
        let mut a = Access {
            on: true,
            ..Default::default()
        };
        match &pass.user {
            Some(u) => drop(a.members.insert(u.clone(), Role::Owner)),
            None => {
                let l = a.add(Role::Owner, "", None);
                a.links
                    .iter_mut()
                    .filter(|x| x.id == l.id)
                    .for_each(|x| x.key = pass.key.clone());
            }
        }
        let f = dir.join(format!("{doc}.tenon"));
        let af = f.with_extension("access");
        a.save(&af)?;
        let r = Room::new(
            doc,
            a,
            Some(af),
            Box::new(Plain::new(Store::empty(doc, "relay"), f)),
        );
        self.rooms.lock().insert(doc.into(), r.clone());
        Ok(r)
    }

    /// Writes what changed and forgets rooms where nobody is.
    pub fn flush(&self) {
        if self.cfg.data.is_none() {
            return;
        }
        self.rooms.lock().retain(|_, r| {
            r.back.flush();
            !r.peers.lock().is_empty() || Arc::strong_count(r) > 1
        });
    }

    pub fn knocking(&self) -> Vec<Value> {
        self.knocks.lock().values().map(|k| k.0.clone()).collect()
    }
    /// The person at this computer lets somebody in, or not.
    pub fn answer(&self, id: u64, role: Option<Role>) -> Result<(), String> {
        let (_, tx) = self.knocks.lock().remove(&id).ok_or("they are gone")?;
        let _ = tx.send(role);
        Ok(())
    }

    pub async fn serve(self: Arc<Rooms>, doc: String, mut pass: Pass, ws: WebSocket) {
        let (mut out, mut inp) = ws.split();
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, mut rx) = unbounded_channel::<String>();
        let pump = tokio::spawn(async move {
            while let Some(m) = rx.recv().await {
                let end = m.starts_with(r#"{"t":"error""#);
                if out.send(Message::Text(m.into())).await.is_err() || end {
                    break;
                }
            }
            let _ = out.close().await;
        });
        let refuse = |t: &str| drop(tx.send(json!({"t": "error", "text": t}).to_string()));
        // the first message says who it is
        let first = tokio::time::timeout(Duration::from_secs(20), async {
            while let Some(Ok(m)) = inp.next().await {
                if let Message::Text(t) = m {
                    return serde_json::from_str::<Value>(&t).ok();
                }
            }
            None
        });
        let Ok(Some(hi)) = first.await else { return };
        if hi["t"] != "hello" {
            return;
        }
        if hi["v"].as_u64() != Some(VERSION) {
            refuse("different protocol version: update Tenon on both sides");
            let _ = pump.await;
            return;
        }
        if let Some(k) = hi["key"].as_str() {
            pass.key = k.into();
        }
        if let (None, Some(t), Some(a)) = (&pass.user, hi["token"].as_str(), &self.accounts) {
            pass.user = a.who(t).map(|u| u.0);
        }
        let mut name: String = hi["name"]
            .as_str()
            .unwrap_or("guest")
            .chars()
            .filter(|c| !c.is_control())
            .take(60)
            .collect();
        if let (Some(u), Some(a)) = (&pass.user, &self.accounts) {
            name = a.name_of(u);
        }
        let room = match self.get(&doc) {
            Some(r) => r,
            None if hi["create"] == true => {
                match self.create(&doc, &pass, hi["secret"].as_str().unwrap_or("")) {
                    Ok(r) => r,
                    Err(e) => {
                        refuse(&e);
                        let _ = pump.await;
                        return;
                    }
                }
            }
            None => {
                refuse("there is no such document here, or it is not shared any more");
                let _ = pump.await;
                return;
            }
        };
        if hi["knock"] == true
            && room.access.lock().role(&pass).is_none()
            && self.cfg.data.is_none()
        {
            let (a, b) = tokio::sync::oneshot::channel();
            let who = json!({"t": "knock", "knock": id, "name": name, "doc": doc, "document": room.name()});
            self.knocks.lock().insert(id, (who.clone(), a));
            (self.news)(who);
            let _ = tx.send(json!({"t": "wait"}).to_string());
            let r = tokio::select! {
                r = tokio::time::timeout(Duration::from_secs(180), b) => r.ok().and_then(|r| r.ok()).flatten(),
                _ = async { while let Some(Ok(_)) = inp.next().await {} } => None,
            };
            self.knocks.lock().remove(&id);
            (self.news)(json!({"t": "knock", "knock": id, "gone": true}));
            match r.map(|r| room.change(|a| a.add(r, &name, None))) {
                Some(Ok(l)) => {
                    pass.key = l.key.clone();
                    let _ = tx.send(json!({"t": "key", "key": l.key}).to_string());
                }
                _ => {
                    refuse("they did not let you in");
                    let _ = pump.await;
                    return;
                }
            }
        }
        let Some(role) = room.access.lock().role(&pass) else {
            refuse("this link is not valid any more, or the key is wrong");
            let _ = pump.await;
            return;
        };
        let web = hi["web"] == true;
        // registered before the state is read, so that no operation falls between
        room.peers.lock().insert(
            id,
            Peer {
                name: name.clone(),
                pass,
                role,
                web,
                tx: tx.clone(),
            },
        );
        if role >= Role::View && !web {
            let have = strings(&hi["have"]);
            let mut m = room.with(|s| state_msg(s, &have));
            m["role"] = json!(role);
            m["peer"] = json!(id);
            let _ = tx.send(m.to_string());
            room.presence
                .lock()
                .values()
                .for_each(|p| drop(tx.send(json!({"t": "presence", "who": p}).to_string())));
        } else {
            let _ = tx.send(json!({"t": "hi", "role": role}).to_string());
        }
        room.tell_people();
        (self.news)(json!({"t": "people", "doc": doc}));

        while let Some(Ok(m)) = inp.next().await {
            let t = match m {
                Message::Text(t) => t,
                Message::Close(_) => break,
                _ => continue,
            };
            let Ok(v) = serde_json::from_str::<Value>(&t) else {
                continue;
            };
            let Some(role) = room.peers.lock().get(&id).map(|p| p.role) else {
                break;
            };
            match v["t"].as_str() {
                Some("state") | Some("ops") if role >= Role::Comment => {
                    let mut ops: Vec<Op> =
                        serde_json::from_value(v["ops"].clone()).unwrap_or_default();
                    let n = ops.len();
                    if role < Role::Edit {
                        let all = ops.clone();
                        ops = room.with(|s| {
                            all.iter()
                                .filter(|o| allowed(role, s, &all, o))
                                .cloned()
                                .collect()
                        });
                    }
                    // clocks far in the future would win over everybody for ever
                    let late = (now_ms() + 86_400_000) * 1000;
                    ops.retain(|o| o.t.0 < late);
                    if ops.is_empty() {
                        if n > 0 && v["t"] == "ops" {
                            let _ = tx.send(json!({"t": "denied"}).to_string());
                        }
                        continue;
                    }
                    let blobs = if role >= Role::Edit {
                        v["blobs"].clone()
                    } else {
                        json!({})
                    };
                    let fwd = json!({"t": "ops", "ops": ops, "blobs": blobs}).to_string();
                    let (r2, n2) = (room.clone(), name.clone());
                    let _ = tokio::task::spawn_blocking(move || {
                        r2.back.apply(&ops, unpack_blobs(&blobs), &n2)
                    })
                    .await;
                    room.send(&fwd, id, Role::View);
                }
                Some("presence") if role >= Role::View => {
                    let mut who = v["who"].clone();
                    if who.is_object() && t.len() < 20_000 {
                        who["peer"] = json!(id);
                        who["remote"] = json!(true);
                        who["name"] = json!(name);
                        room.presence.lock().insert(id, who.clone());
                        room.send(
                            &json!({"t": "presence", "who": who}).to_string(),
                            id,
                            Role::View,
                        );
                        (self.news)(json!({"t": "presence", "doc": doc, "who": who}));
                    }
                }
                _ => {}
            }
        }
        room.peers.lock().remove(&id);
        room.presence.lock().remove(&id);
        room.send(&json!({"t": "bye", "peer": id}).to_string(), id, Role::View);
        room.tell_people();
        (self.news)(json!({"t": "bye", "doc": doc, "peer": id}));
        pump.abort();
    }

    /// Documents that an account may open.
    pub fn docs_of(&self, user: &str) -> Vec<Value> {
        let Some(dir) = &self.cfg.data else {
            return vec![];
        };
        let mut l = vec![];
        for f in std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|f| f.path())
            .filter(|p| p.extension().is_some_and(|e| e == "access"))
        {
            let Some(role) = Access::load(&f).members.get(user).copied() else {
                continue;
            };
            let id = f
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            if let Some(r) = self.get(&id) {
                l.push(json!({"doc": id, "name": r.name(), "role": role, "updated": r.back.updated(), "people": r.people().len()}));
            }
        }
        l.sort_by_key(|d| std::cmp::Reverse(d["updated"].as_u64()));
        l
    }
    pub fn delete(&self, doc: &str) -> Result<(), String> {
        let dir = self.cfg.data.as_ref().ok_or("only on a server")?;
        let r = self.rooms.lock().remove(doc);
        if let Some(r) = r {
            r.send(
                &json!({"t": "error", "text": "the document was removed from the server"})
                    .to_string(),
                0,
                Role::Look,
            );
        }
        let f = dir.join(format!("{doc}.tenon"));
        let _ = std::fs::remove_dir_all(f.with_extension("model"));
        let _ = std::fs::remove_file(f.with_extension("access"));
        std::fs::remove_file(&f).map_err(|e| e.to_string())
    }
}

/// Is there anything to show?
pub fn is_empty(s: &Store) -> bool {
    !s.objs.contains_key(ROOT)
}

pub fn data_dir_ok(d: &Path) -> Result<(), String> {
    std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))
}
