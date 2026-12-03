//! Live collaboration. Replicas exchange operations over a WebSocket; the protocol is four JSON messages:
//! hello (who, what blobs they have), state (everything), ops (changes), presence (cursor, selection).
//! The same room code runs inside the application (a peer hosts) and in the relay server.
use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tenon_core::doc::{rand_id, Op, Store};
use tenon_core::engine::{Doc, Engine, Event};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;
pub const VERSION: u64 = 1;

fn blob_refs(ops: &[Op]) -> Vec<&str> {
    ops.iter().filter(|o| o.k == "p.blob").filter_map(|o| o.v.as_str()).collect()
}
fn pack_blobs(s: &Store, want: impl Fn(&str) -> bool) -> Map<String, Value> {
    s.blobs.iter().filter(|(h, _)| want(h)).map(|(h, b)| (h.clone(), json!(B64.encode(&**b)))).collect()
}
fn unpack_blobs(v: &Value) -> Vec<(String, Vec<u8>)> {
    v.as_object().into_iter().flatten().filter_map(|(h, b)| Some((h.clone(), B64.decode(b.as_str()?).ok()?))).collect()
}
fn state_msg(s: &Store, have: &[String]) -> String {
    json!({"t": "state", "doc": s.id, "ops": s.all_ops(), "blobs": pack_blobs(s, |h| !have.iter().any(|x| x == h)), "have": s.blobs.keys().collect::<Vec<_>>()}).to_string()
}

enum Back {
    Live(Weak<Engine>, Arc<Doc>),
    /// the relay keeps only data
    Plain(Mutex<Store>, PathBuf, AtomicBool),
}

impl Back {
    fn with<T>(&self, f: impl FnOnce(&Store) -> T) -> T {
        match self {
            Back::Live(_, d) => f(&d.store.lock()),
            Back::Plain(s, ..) => f(&s.lock()),
        }
    }
    fn apply(&self, ops: &[Op], blobs: Vec<(String, Vec<u8>)>, by: &str) {
        match self {
            Back::Live(e, d) => {
                if let Some(e) = e.upgrade() {
                    e.apply_remote(d, ops, blobs, by);
                }
            }
            Back::Plain(s, _, dirty) => {
                let mut s = s.lock();
                blobs.into_iter().for_each(|(_, b)| drop(s.add_blob(b)));
                ops.iter().for_each(|o| drop(s.apply(o)));
                dirty.store(true, Ordering::Relaxed);
            }
        }
    }
}

pub struct Room {
    key: String,
    back: Back,
    peers: Mutex<BTreeMap<u64, (String, UnboundedSender<String>)>>,
    presence: Mutex<BTreeMap<u64, Value>>,
}

impl Room {
    fn send(&self, m: &str, except: u64) {
        self.peers.lock().iter().filter(|(i, _)| **i != except).for_each(|(_, p)| drop(p.1.send(m.to_string())));
    }
}

pub struct Link {
    url: String,
    tx: UnboundedSender<String>,
    stop: Arc<AtomicBool>,
    state: Arc<Mutex<String>>,
    share_url: String,
}

pub struct Hub {
    engine: Option<Weak<Engine>>,
    rooms: Mutex<HashMap<String, Arc<Room>>>,
    links: Mutex<HashMap<String, Link>>,
    next: AtomicU64,
    /// messages for windows
    pub ui: tokio::sync::broadcast::Sender<String>,
    pub port: Mutex<Option<u16>>,
    data: Option<PathBuf>,
    rt: tokio::runtime::Handle,
    me: Mutex<Weak<Hub>>,
}

impl Hub {
    pub fn new(engine: Option<&Arc<Engine>>, data: Option<PathBuf>, ui: tokio::sync::broadcast::Sender<String>) -> Arc<Hub> {
        let h = Arc::new(Hub {
            engine: engine.map(Arc::downgrade),
            rooms: Default::default(),
            links: Default::default(),
            next: AtomicU64::new(1),
            ui,
            port: Mutex::new(None),
            data,
            rt: tokio::runtime::Handle::current(),
            me: Mutex::new(Weak::new()),
        });
        *h.me.lock() = Arc::downgrade(&h);
        if let Some(e) = engine {
            let w = Arc::downgrade(&h);
            e.listen(move |ev| {
                if let (Event::Ops(d, ops), Some(h)) = (ev, w.upgrade()) {
                    h.local_ops(d, ops);
                }
            });
            let w = Arc::downgrade(&h);
            *e.net.write() = Some(Box::new(move |a, d, v| w.upgrade().ok_or("closing")?.action(a, d, v)));
        }
        h
    }

    fn local_ops(&self, doc: &str, ops: &[Op]) {
        let room = self.rooms.lock().get(doc).cloned();
        let link = self.links.lock().get(doc).map(|l| l.tx.clone());
        if room.is_none() && link.is_none() {
            return;
        }
        let refs = blob_refs(ops);
        let blobs = self.engine.as_ref().and_then(|e| e.upgrade()).and_then(|e| e.docs.read().get(doc).cloned()).map(|d| pack_blobs(&d.store.lock(), |h| refs.contains(&h))).unwrap_or_default();
        let m = json!({"t": "ops", "ops": ops, "blobs": blobs}).to_string();
        if let Some(r) = room {
            r.send(&m, 0);
        }
        if let Some(l) = link {
            let _ = l.send(m);
        }
    }

    /// Where a person is looking; `who` comes from a window of this computer.
    pub fn local_presence(&self, doc: &str, who: &Value) {
        let m = json!({"t": "presence", "who": who}).to_string();
        if let Some(r) = self.rooms.lock().get(doc) {
            r.send(&m, 0);
        }
        if let Some(l) = self.links.lock().get(doc) {
            let _ = l.tx.send(m);
        }
    }

    fn tell_ui(&self, v: Value) {
        let _ = self.ui.send(v.to_string());
    }

    pub fn status(&self, doc: Option<&str>) -> Value {
        let rooms: Vec<Value> = self
            .rooms
            .lock()
            .iter()
            .filter(|(d, _)| doc.is_none_or(|x| x == *d))
            .map(|(d, r)| json!({"doc": d, "role": "host", "url": self.url_of(d, &r.key), "people": r.peers.lock().values().map(|p| p.0.clone()).collect::<Vec<_>>()}))
            .collect();
        let links: Vec<Value> = self.links.lock().iter().filter(|(d, _)| doc.is_none_or(|x| x == *d)).map(|(d, l)| json!({"doc": d, "role": "guest", "server": l.url, "state": *l.state.lock(), "url": l.share_url})).collect();
        json!({"shared": rooms.into_iter().chain(links).collect::<Vec<_>>()})
    }

    fn url_of(&self, doc: &str, key: &str) -> String {
        // no packet is sent: this only asks which address would be used
        let ip = std::net::UdpSocket::bind("0.0.0.0:0").and_then(|s| { s.connect("192.0.2.1:9")?; s.local_addr() }).map_or("127.0.0.1".into(), |a| a.ip().to_string());
        format!("tenon://{ip}:{}/sync/{doc}?key={key}", self.port.lock().unwrap_or(0))
    }

    fn action(&self, a: &str, doc: Option<&str>, v: &Value) -> Result<Value, String> {
        let name = v["name"].as_str().map(String::from).unwrap_or_else(crate::settings::user_name);
        match a {
            "status" => Ok(self.status(doc)),
            "host" => {
                let d = doc.ok_or("open the document first")?;
                let e = self.engine.as_ref().and_then(|e| e.upgrade()).ok_or("no engine")?;
                let dc = e.doc(d)?;
                if let Some(u) = v["url"].as_str().filter(|u| !u.is_empty()) {
                    // through a relay server: everybody, including us, is a guest there
                    let key = rand_id(20);
                    let base = u.trim_end_matches('/');
                    let sep = if base.contains('?') { "&" } else { "?" };
                    let (b, q) = base.split_once('?').unwrap_or((base, ""));
                    let url = format!("{b}/sync/{d}?key={key}{}{q}", if q.is_empty() { "" } else { "&" });
                    let _ = sep;
                    self.join(&url, Some(dc), &name, &format!("{b}/sync/{d}?key={key}"))?;
                    return Ok(self.status(doc));
                }
                let mut r = self.rooms.lock();
                if !r.contains_key(d) {
                    self.listen_lan()?;
                    r.insert(d.into(), Arc::new(Room { key: rand_id(20), back: Back::Live(Arc::downgrade(&e), dc), peers: Default::default(), presence: Default::default() }));
                }
                drop(r);
                Ok(self.status(doc))
            }
            "join" => {
                let u = v["url"].as_str().filter(|u| !u.is_empty()).ok_or("'join' needs the 'url' you were given")?;
                self.join(u, None, &name, u)
            }
            "leave" => {
                let d = doc.ok_or("which document?")?;
                self.rooms.lock().remove(d);
                if let Some(l) = self.links.lock().remove(d) {
                    l.stop.store(true, Ordering::Relaxed);
                    let _ = l.tx.send(String::new());
                }
                self.tell_ui(json!({"t": "people", "doc": d}));
                Ok(self.status(doc))
            }
            _ => Err(format!("unknown action '{a}' (status, host, join, leave)")),
        }
    }

    /// Opens a port for others in the local network, once. Only shared documents can be reached, with their key.
    fn listen_lan(&self) -> Result<(), String> {
        let mut p = self.port.lock();
        if p.is_some() {
            return Ok(());
        }
        let l = [7718, 7719, 7720, 0].iter().find_map(|q| std::net::TcpListener::bind(("0.0.0.0", *q)).ok()).ok_or("no free network port")?;
        l.set_nonblocking(true).map_err(|e| e.to_string())?;
        *p = Some(l.local_addr().map_err(|e| e.to_string())?.port());
        let h = self.me.lock().upgrade().ok_or("closing")?;
        self.rt.spawn(async move {
            let l = tokio::net::TcpListener::from_std(l).expect("listener");
            let _ = axum::serve(l, routes(h)).await;
        });
        Ok(())
    }

    fn join(&self, url: &str, doc: Option<Arc<Doc>>, name: &str, share_url: &str) -> Result<Value, String> {
        let (_, rest) = url.split_once("://").ok_or("the address looks like tenon://host:port/sync/document?key=...")?;
        let ws = if url.starts_with("wss://") || url.starts_with("https://") { format!("wss://{rest}") } else { format!("ws://{rest}") };
        let id = rest.split("/sync/").nth(1).and_then(|r| r.split(['?', '/']).next()).filter(|s| !s.is_empty()).ok_or("the address has no document")?.to_string();
        if !rest.contains("key=") {
            return Err("the address has no key".into());
        }
        if self.links.lock().contains_key(&id) || self.rooms.lock().contains_key(&id) {
            return Err("this document is already shared here".into());
        }
        let e = self.engine.as_ref().and_then(|e| e.upgrade()).ok_or("no engine")?;
        let (tx, rx) = unbounded_channel::<String>();
        let (stop, state) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new("connecting".to_string())));
        self.links.lock().insert(id.clone(), Link { url: ws.split('?').next().unwrap_or("").into(), tx, stop: stop.clone(), state: state.clone(), share_url: share_url.replace("wss://", "wss://").into() });
        let (dtx, drx) = std::sync::mpsc::channel::<Result<(), String>>();
        let hub = self.me.lock().clone();
        let (id2, name) = (id.clone(), name.to_string());
        self.rt.spawn(guest(hub, e.clone(), id2, ws, name, rx, stop, state, dtx));
        // the first contact decides whether the address is any good
        let r = drx.recv_timeout(Duration::from_secs(15)).unwrap_or(Err("no answer within 15 seconds".into()));
        if let Err(m) = r {
            if let Some(l) = self.links.lock().remove(&id) {
                l.stop.store(true, Ordering::Relaxed);
            }
            return Err(format!("could not join: {m}"));
        }
        drop(doc);
        let d = e.doc(&id)?;
        Ok(json!({"doc": id, "name": d.snap().view.name, "state": "connected", "shared": self.status(Some(&id))["shared"]}))
    }

    // --- rooms
    fn room(&self, doc: &str, key: &str, secret: &str) -> Result<Arc<Room>, &'static str> {
        let mut r = self.rooms.lock();
        if let Some(x) = r.get(doc) {
            return if x.key == key { Ok(x.clone()) } else { Err("wrong key") };
        }
        let Some(dir) = &self.data else { return Err("this document is not shared") };
        if doc.len() > 64 || !doc.chars().all(|c| c.is_alphanumeric()) || key.len() < 12 {
            return Err("bad document id or key");
        }
        let (f, kf) = (dir.join(format!("{doc}.tenon")), dir.join(format!("{doc}.key")));
        let store = if f.exists() {
            if std::fs::read_to_string(&kf).map(|k| k.trim() != key).unwrap_or(true) {
                return Err("wrong key");
            }
            tenon_core::engine::read_store(&f, "relay").map_err(|_| "the stored document is damaged")?
        } else {
            // whoever comes first creates the room; a server secret keeps strangers from doing that
            if std::env::var("TENON_SYNC_SECRET").is_ok_and(|s| !s.is_empty() && s != secret) {
                return Err("this server needs its secret to create a document");
            }
            std::fs::write(&kf, key).map_err(|_| "the server cannot write its data")?;
            Store::empty(doc, "relay")
        };
        let x = Arc::new(Room { key: key.into(), back: Back::Plain(Mutex::new(store), f, AtomicBool::new(false)), peers: Default::default(), presence: Default::default() });
        r.insert(doc.into(), x.clone());
        Ok(x)
    }

    /// Relay: writes changed documents, forgets idle ones.
    pub fn flush(&self) {
        let mut r = self.rooms.lock();
        r.retain(|id, x| {
            if let Back::Plain(s, f, dirty) = &x.back {
                if dirty.swap(false, Ordering::Relaxed) {
                    let j = s.lock().to_json();
                    if let Err(e) = tenon_core::engine::write_atomic(f, j.to_string().as_bytes()) {
                        eprintln!("{id}: {e}");
                        dirty.store(true, Ordering::Relaxed);
                        return true;
                    }
                }
                return !x.peers.lock().is_empty();
            }
            true
        });
    }

    async fn serve_peer(self: Arc<Hub>, room: Arc<Room>, doc: String, ws: axum::extract::ws::WebSocket) {
        use axum::extract::ws::Message;
        let (mut out, mut inp) = ws.split();
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, mut rx) = unbounded_channel::<String>();
        let pump = tokio::spawn(async move {
            while let Some(m) = rx.recv().await {
                if out.send(Message::Text(m.into())).await.is_err() {
                    break;
                }
            }
        });
        let mut name = String::new();
        while let Some(Ok(m)) = inp.next().await {
            let t = match m {
                Message::Text(t) => t,
                Message::Close(_) => break,
                _ => continue,
            };
            let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
            match v["t"].as_str() {
                Some("hello") => {
                    if v["v"].as_u64() != Some(VERSION) {
                        let _ = tx.send(json!({"t": "error", "text": "different protocol version: update Tenon on both sides"}).to_string());
                        break;
                    }
                    name = v["name"].as_str().unwrap_or("guest").chars().take(60).collect();
                    let have: Vec<String> = v["have"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
                    // registered before the state is read, so that no operation falls between
                    room.peers.lock().insert(id, (name.clone(), tx.clone()));
                    let _ = tx.send(room.back.with(|s| state_msg(s, &have)));
                    room.presence.lock().values().for_each(|p| drop(tx.send(json!({"t": "presence", "who": p}).to_string())));
                    self.tell_ui(json!({"t": "people", "doc": doc}));
                }
                Some("state") | Some("ops") if !name.is_empty() => {
                    let ops: Vec<Op> = serde_json::from_value(v["ops"].clone()).unwrap_or_default();
                    let blobs = unpack_blobs(&v["blobs"]);
                    let fwd = json!({"t": "ops", "ops": ops, "blobs": v["blobs"]}).to_string();
                    let r2 = room.clone();
                    let n2 = name.clone();
                    let _ = tokio::task::spawn_blocking(move || r2.back.apply(&ops, blobs, &n2)).await;
                    room.send(&fwd, id);
                }
                Some("presence") => {
                    let mut who = v["who"].clone();
                    if who.is_object() {
                        who["peer"] = json!(id);
                        who["remote"] = json!(true);
                        room.presence.lock().insert(id, who.clone());
                        let m = json!({"t": "presence", "who": who}).to_string();
                        room.send(&m, id);
                        self.tell_ui(json!({"t": "presence", "doc": doc, "who": who}));
                    }
                }
                _ => {}
            }
        }
        room.peers.lock().remove(&id);
        room.presence.lock().remove(&id);
        room.send(&json!({"t": "bye", "peer": id}).to_string(), id);
        self.tell_ui(json!({"t": "bye", "doc": doc, "peer": id}));
        pump.abort();
    }
}

#[allow(clippy::too_many_arguments)]
async fn guest(hub: Weak<Hub>, e: Arc<Engine>, id: String, url: String, name: String, mut rx: UnboundedReceiver<String>, stop: Arc<AtomicBool>, state: Arc<Mutex<String>>, first: std::sync::mpsc::Sender<Result<(), String>>) {
    use tokio_tungstenite::tungstenite::{protocol::WebSocketConfig, Message};
    let mut wait = 1;
    let mut met = false;
    loop {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let cfg = WebSocketConfig::default().max_message_size(Some(1 << 30)).max_frame_size(Some(1 << 30));
        match tokio_tungstenite::connect_async_with_config(&url, Some(cfg), false).await {
            Err(x) => {
                let t = x.to_string();
                *state.lock() = format!("offline: {t}");
                if !met {
                    let _ = first.send(Err(if t.contains("403") { "wrong key, or the document is no longer shared".into() } else { t }));
                    return;
                }
            }
            Ok((ws, _)) => {
                let (mut out, mut inp) = ws.split();
                let have: Vec<String> = e.docs.read().get(&id).map(|d| d.store.lock().blobs.keys().cloned().collect()).unwrap_or_default();
                let _ = out.send(Message::Text(json!({"t": "hello", "v": VERSION, "name": name, "have": have}).to_string().into())).await;
                let mut live = false;
                loop {
                    tokio::select! {
                        m = rx.recv() => match m {
                            Some(t) if !t.is_empty() => {
                                // before the first state arrives everything goes out with our own state
                                if live && out.send(Message::Text(t.into())).await.is_err() { break; }
                            }
                            _ => return,
                        },
                        m = inp.next() => {
                            let t = match m {
                                Some(Ok(Message::Text(t))) => t,
                                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                                _ => continue,
                            };
                            let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
                            match v["t"].as_str() {
                                Some("error") => {
                                    let _ = first.send(Err(v["text"].as_str().unwrap_or("refused").into()));
                                    return;
                                }
                                Some("state") | Some("ops") => {
                                    let is_state = v["t"] == "state";
                                    let (e2, id2) = (e.clone(), id.clone());
                                    let reply = tokio::task::spawn_blocking(move || {
                                        let ops: Vec<Op> = serde_json::from_value(v["ops"].clone()).unwrap_or_default();
                                        let blobs = unpack_blobs(&v["blobs"]);
                                        let cur = e2.docs.read().get(&id2).cloned();
                                        match cur {
                                            Some(d) => drop(e2.apply_remote(&d, &ops, blobs, "")),
                                            None => {
                                                let mut s = Store::empty(&id2, &e2.actor);
                                                blobs.into_iter().for_each(|(_, b)| drop(s.add_blob(b)));
                                                ops.iter().for_each(|o| drop(s.apply(o)));
                                                if !s.objs.contains_key(tenon_core::doc::ROOT) { return Err("the shared document is empty".to_string()); }
                                                e2.insert_doc(s, None).touch();
                                            }
                                        }
                                        if !is_state { return Ok(None); }
                                        // what we have and they do not
                                        let have: Vec<String> = v["have"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
                                        Ok(e2.docs.read().get(&id2).map(|d| state_msg(&d.store.lock(), &have)))
                                    }).await.unwrap_or(Err("internal error".into()));
                                    match reply {
                                        Err(t) => { let _ = first.send(Err(t)); return; }
                                        Ok(Some(m)) => {
                                            if out.send(Message::Text(m.into())).await.is_err() { break; }
                                            live = true;
                                            met = true;
                                            wait = 1;
                                            *state.lock() = "connected".into();
                                            let _ = first.send(Ok(()));
                                            if let Some(h) = hub.upgrade() { h.tell_ui(json!({"t": "people", "doc": id})); }
                                        }
                                        Ok(None) => {}
                                    }
                                }
                                Some("presence") => if let Some(h) = hub.upgrade() { h.tell_ui(json!({"t": "presence", "doc": id, "who": v["who"]})) },
                                Some("bye") => if let Some(h) = hub.upgrade() { h.tell_ui(json!({"t": "bye", "doc": id, "peer": v["peer"]})) },
                                _ => {}
                            }
                        }
                    }
                }
                *state.lock() = "reconnecting".into();
            }
        }
        if let Some(h) = hub.upgrade() {
            h.tell_ui(json!({"t": "people", "doc": id}));
        }
        // work goes on offline; operations made meanwhile travel with the state after reconnecting
        tokio::time::sleep(Duration::from_secs(wait)).await;
        wait = (wait * 2).min(30);
        while rx.try_recv().is_ok() {}
    }
}

pub fn routes(h: Arc<Hub>) -> axum::Router {
    use axum::extract::{Path, Query, State, WebSocketUpgrade};
    use axum::http::StatusCode;
    use axum::response::{IntoResponse, Response};
    async fn sync(State(h): State<Arc<Hub>>, Path(doc): Path<String>, Query(q): Query<HashMap<String, String>>, ws: WebSocketUpgrade) -> Response {
        let g = |k: &str| q.get(k).cloned().unwrap_or_default();
        match h.room(&doc, &g("key"), &g("secret")) {
            Ok(r) => ws.max_message_size(1 << 30).max_frame_size(1 << 30).on_upgrade(move |s| h.serve_peer(r, doc, s)),
            Err(e) => (StatusCode::FORBIDDEN, e).into_response(),
        }
    }
    axum::Router::new().route("/", axum::routing::get(|| async { "Tenon sync server" })).route("/sync/{doc}", axum::routing::get(sync)).with_state(h)
}

/// `tenon sync-server`: a relay without geometry, for a small machine on the internet.
pub async fn relay(addr: &str, dir: PathBuf) -> Result<(), String> {
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let h = Hub::new(None, Some(dir), tokio::sync::broadcast::channel(16).0);
    let l = tokio::net::TcpListener::bind(addr).await.map_err(|e| format!("{addr}: {e}"))?;
    println!("Tenon sync server on {}", l.local_addr().map_err(|e| e.to_string())?);
    let h2 = h.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let h = h2.clone();
            let _ = tokio::task::spawn_blocking(move || h.flush()).await;
        }
    });
    let h3 = h.clone();
    tokio::select! {
        r = axum::serve(l, routes(h)) => r.map_err(|e| e.to_string())?,
        _ = tokio::signal::ctrl_c() => {}
    }
    h3.flush();
    Ok(())
}
