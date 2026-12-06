//! Sharing from the side of the application: rooms for documents that are shared from this computer, connections to
//! other computers and servers, pictures for browsers, and finding documents in the local network.
use crate::settings;
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use tenon_core::doc::{secret, Op, Store};
use tenon_core::engine::{data_dir, Doc, Engine, Event, MAY_COMMENT, MAY_EDIT, MAY_LOOK};
use tenon_core::publish;
use tenon_relay::access::{write_private, Access, Role};
use tenon_relay::room::{
    blob_refs, is_empty, pack_blobs, state_msg, unpack_blobs, Back, Config, Room, Rooms, VERSION,
};
use tenon_relay::web;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

const BEACON: u16 = 7716;

/// A document that is open here and shared from here.
struct Live {
    e: Weak<Engine>,
    d: Arc<Doc>,
    last: Mutex<Option<(u64, Arc<publish::Scene>)>>,
}
impl Live {
    fn shot(&self) -> Option<Arc<publish::Scene>> {
        let s = self.d.snap();
        let mut l = self.last.lock();
        if let Some((r, x)) = l.as_ref() {
            if *r == s.rev {
                return Some(x.clone());
            }
        }
        let x = Arc::new(publish::scene(&s, tenon_core::doc::ROOT, &settings::user_name()).ok()?);
        *l = Some((s.rev, x.clone()));
        Some(x)
    }
}
impl Back for Live {
    fn store(&self, f: &mut dyn FnMut(&Store)) {
        f(&self.d.store.lock())
    }
    fn apply(&self, ops: &[Op], blobs: Vec<(String, Vec<u8>)>, by: &str) {
        if let Some(e) = self.e.upgrade() {
            e.apply_remote(&self.d, ops, blobs, by);
        }
    }
    fn scene(&self) -> Option<Value> {
        self.shot().map(|s| s.value.clone())
    }
    fn mesh(&self, h: &str) -> Option<Vec<u8>> {
        let kept = self
            .last
            .lock()
            .as_ref()
            .and_then(|(_, s)| s.meshes.get(h).cloned());
        kept.or_else(|| self.shot()?.meshes.get(h).cloned())
            .map(|b| b.to_vec())
    }
    /// guests offer pictures to servers; here the own one is better
    fn put_scene(&self, _: &Value) -> Result<Vec<String>, String> {
        Ok(vec![])
    }
}

/// Where a shared document is: address of the computer, document, key.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub base: String,
    pub doc: String,
    pub key: String,
}
impl Place {
    pub fn parse(u: &str) -> Result<Place, String> {
        let bad = || "the address looks like https://server/v/document#key".to_string();
        let u = u.trim();
        let (sch, rest) = u.split_once("://").ok_or_else(bad)?;
        let sch = match sch {
            "https" | "wss" => "https",
            "http" | "ws" | "tenon" => "http",
            _ => return Err(bad()),
        };
        let (host, tail) = rest.split_once("/v/").ok_or_else(bad)?;
        let (doc, key) = tail.split_once('#').unwrap_or((tail, ""));
        let doc = doc.trim_end_matches('/');
        if host.is_empty() || doc.is_empty() {
            return Err(bad());
        }
        Ok(Place {
            base: format!("{sch}://{host}"),
            doc: doc.into(),
            key: key.into(),
        })
    }
    pub fn url(&self, key: &str) -> String {
        format!("{}/v/{}#{}", self.base, self.doc, key)
    }
}
/// `example.com`, `http://10.0.0.5:7719/` -> address without a path
pub fn server_base(u: &str) -> Result<String, String> {
    let u = u
        .trim()
        .trim_end_matches('/')
        .replace("wss://", "https://")
        .replace("ws://", "http://");
    let u = if u.contains("://") {
        u
    } else if u.starts_with("localhost")
        || u.split(['.', ':'])
            .next()
            .is_some_and(|x| x.parse::<u8>().is_ok())
    {
        format!("http://{u}")
    } else {
        format!("https://{u}")
    };
    let host = u.split_once("://").map_or("", |x| x.1);
    if host.is_empty() || host.contains('/') {
        return Err("give the address of the server, such as https://cad.example.com".into());
    }
    Ok(u)
}

pub struct Link {
    at: Mutex<Place>,
    tx: UnboundedSender<String>,
    stop: AtomicBool,
    state: Mutex<String>,
    role: Mutex<Role>,
    people: Mutex<Value>,
    /// the picture for browsers is older than the model
    stale: AtomicBool,
    /// this computer puts the document on the server
    create: AtomicBool,
    knock: AtomicBool,
}

// --- sign-ins and places, kept between runs
fn file(n: &str) -> PathBuf {
    data_dir().join(n)
}
fn load(n: &str) -> Value {
    std::fs::read_to_string(file(n))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .filter(|v: &Value| v.is_object())
        .unwrap_or_else(|| json!({}))
}
fn change(n: &str, k: &str, v: Value) -> Result<(), String> {
    let mut o = load(n);
    if v.is_null() {
        o.as_object_mut().unwrap().shift_remove(k);
    } else {
        o[k] = v;
    }
    write_private(&file(n), &o.to_string())
}
pub fn token_for(base: &str) -> String {
    load("servers.json")[base]["token"]
        .as_str()
        .unwrap_or("")
        .into()
}
/// Servers where somebody is signed in, without their tokens.
pub fn servers() -> Vec<Value> {
    load("servers.json")
        .as_object()
        .into_iter()
        .flatten()
        .map(|(b, v)| json!({"url": b, "name": v["name"]}))
        .collect()
}

/// A request to a server or another computer.
pub fn http(
    method: &str,
    base: &str,
    path: &str,
    key: &str,
    body: Option<&[u8]>,
) -> Result<Vec<u8>, String> {
    let a: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(60)))
        .timeout_connect(Some(Duration::from_secs(8)))
        .build()
        .into();
    let mut q = ureq::http::Request::builder()
        .method(method)
        .uri(format!("{base}{path}"));
    if !key.is_empty() {
        q = q.header("x-key", key);
    }
    let t = token_for(base);
    if !t.is_empty() {
        q = q.header("authorization", format!("Bearer {t}"));
    }
    let r = match body {
        Some(b) => a.run(
            q.header("content-type", "application/json")
                .body(b)
                .map_err(|e| e.to_string())?,
        ),
        None => a.run(q.body(()).map_err(|e| e.to_string())?),
    };
    let mut r = r.map_err(|e| format!("{base}: {e}"))?;
    let st = r.status().as_u16();
    let b = r
        .body_mut()
        .with_config()
        .limit(1 << 30)
        .read_to_vec()
        .map_err(|e| e.to_string())?;
    if st >= 400 {
        let m = serde_json::from_slice::<Value>(&b)
            .ok()
            .and_then(|v| v["error"].as_str().map(String::from));
        return Err(m.unwrap_or_else(|| format!("{base} answered {st}")));
    }
    Ok(b)
}
pub fn api(
    method: &str,
    base: &str,
    path: &str,
    key: &str,
    body: Option<&Value>,
) -> Result<Value, String> {
    let b = http(
        method,
        base,
        path,
        key,
        body.map(|v| v.to_string()).as_deref().map(str::as_bytes),
    )?;
    serde_json::from_slice(&b).map_err(|_| format!("{base} is not a Tenon server"))
}

pub struct Hub {
    engine: Weak<Engine>,
    pub rooms: Arc<Rooms>,
    links: Mutex<HashMap<String, Arc<Link>>>,
    /// messages for windows
    pub ui: tokio::sync::broadcast::Sender<String>,
    pub port: Mutex<Option<u16>>,
    rt: tokio::runtime::Handle,
    me: Mutex<Weak<Hub>>,
    nearby: Mutex<BTreeMap<String, (Instant, Value)>>,
    listening: AtomicBool,
    id: String,
}

impl Hub {
    pub fn new(e: &Arc<Engine>, ui: tokio::sync::broadcast::Sender<String>) -> Arc<Hub> {
        let u2 = ui.clone();
        let h = Arc::new(Hub {
            engine: Arc::downgrade(e),
            rooms: Rooms::new(
                Config::default(),
                Box::new(move |v| drop(u2.send(v.to_string()))),
            ),
            links: Default::default(),
            ui,
            port: Mutex::new(None),
            rt: tokio::runtime::Handle::current(),
            me: Mutex::new(Weak::new()),
            nearby: Default::default(),
            listening: AtomicBool::new(false),
            id: secret(8),
        });
        *h.me.lock() = Arc::downgrade(&h);
        let w = Arc::downgrade(&h);
        e.listen(move |ev| {
            let Some(h) = w.upgrade() else { return };
            match ev {
                Event::Ops(d, ops) => h.local_ops(d, ops),
                Event::Opened(d) => h.resume(d),
                Event::Closed(d) => h.forget(d),
                Event::Doc(d) => {
                    if let Some(r) = h.rooms.rooms.lock().get(d) {
                        r.send(r#"{"t":"model"}"#, 0, Role::Look);
                    }
                }
                _ => {}
            }
        });
        let w = Arc::downgrade(&h);
        *e.net.write() = Some(Box::new(move |a, d, v| {
            w.upgrade().ok_or("closing")?.action(a, d, v)
        }));
        let w = Arc::downgrade(&h);
        std::thread::Builder::new()
            .name("pictures".into())
            .spawn(move || loop {
                std::thread::sleep(Duration::from_millis(1200));
                let Some(h) = w.upgrade() else { return };
                h.pictures();
                h.beacon();
            })
            .unwrap();
        h
    }

    fn local_ops(&self, doc: &str, ops: &[Op]) {
        let room = self.rooms.rooms.lock().get(doc).cloned();
        let link = self.links.lock().get(doc).cloned();
        if room.is_none() && link.is_none() {
            return;
        }
        let refs = blob_refs(ops);
        let blobs = self
            .engine
            .upgrade()
            .and_then(|e| e.docs.read().get(doc).cloned())
            .map(|d| pack_blobs(&d.store.lock(), |h| refs.contains(&h)))
            .unwrap_or_default();
        let m = json!({"t": "ops", "ops": ops, "blobs": blobs}).to_string();
        if let Some(r) = room {
            r.send(&m, 0, Role::View);
        }
        if let Some(l) = link {
            l.stale.store(true, Ordering::Relaxed);
            let _ = l.tx.send(m);
        }
    }

    /// Where a person is looking; `who` comes from a window of this computer.
    pub fn local_presence(&self, doc: &str, who: &Value) {
        let m = json!({"t": "presence", "who": who}).to_string();
        if let Some(r) = self.rooms.rooms.lock().get(doc) {
            r.send(&m, 0, Role::View);
        }
        if let Some(l) = self.links.lock().get(doc) {
            let _ = l.tx.send(m);
        }
    }

    fn tell_ui(&self, v: Value) {
        let _ = self.ui.send(v.to_string());
    }
    fn doc(&self, d: Option<&str>) -> Result<Arc<Doc>, String> {
        self.engine
            .upgrade()
            .ok_or("no engine")?
            .doc(d.ok_or("open the document first")?)
    }

    // --- sharing from this computer
    fn access_file(&self, doc: &str) -> PathBuf {
        data_dir().join("shared").join(format!("{doc}.access"))
    }
    fn host(&self, d: &Arc<Doc>) -> Result<Arc<Room>, String> {
        let mut m = self.rooms.rooms.lock();
        if let Some(r) = m.get(&d.id) {
            return Ok(r.clone());
        }
        self.listen_lan()?;
        let f = self.access_file(&d.id);
        std::fs::create_dir_all(f.parent().unwrap()).map_err(|e| e.to_string())?;
        let mut a = Access::load(&f);
        a.on = true;
        a.save(&f)?;
        let r = Room::new(
            &d.id,
            a,
            Some(f),
            Box::new(Live {
                e: self.engine.clone(),
                d: d.clone(),
                last: Mutex::new(None),
            }),
        );
        m.insert(d.id.clone(), r.clone());
        Ok(r)
    }
    /// Opens a port for others in the local network, once. Only shared documents can be reached, with their keys.
    fn listen_lan(&self) -> Result<(), String> {
        let mut p = self.port.lock();
        if p.is_some() {
            return Ok(());
        }
        let l = [7718, 7719, 7720, 0]
            .iter()
            .find_map(|q| std::net::TcpListener::bind(("0.0.0.0", *q)).ok())
            .ok_or("no free network port")?;
        l.set_nonblocking(true).map_err(|e| e.to_string())?;
        *p = Some(l.local_addr().map_err(|e| e.to_string())?.port());
        let w = Arc::new(web::Web {
            rooms: self.rooms.clone(),
            catalog: None,
        });
        self.rt.spawn(async move {
            let l = tokio::net::TcpListener::from_std(l).expect("listener");
            let _ = axum::serve(l, web::routes(w)).await;
        });
        Ok(())
    }
    /// Addresses of this computer for others.
    fn bases(&self) -> Vec<String> {
        let port = self.port.lock().unwrap_or(0);
        // no packet is sent: this only asks which address would be used
        let ip = std::net::UdpSocket::bind("0.0.0.0:0")
            .and_then(|s| {
                s.connect("192.0.2.1:9")?;
                s.local_addr()
            })
            .map_or("127.0.0.1".into(), |a| a.ip().to_string());
        let mut l = vec![format!("http://{ip}:{port}")];
        if cfg!(target_os = "macos") {
            // this name stays when the address changes
            if let Some(n) = std::process::Command::new("scutil")
                .args(["--get", "LocalHostName"])
                .output()
                .ok()
                .and_then(|o| String::from_utf8(o.stdout).ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
            {
                l.push(format!("http://{n}.local:{port}"));
            }
        }
        l
    }

    /// Sharing that was going on when the program ended, or a document that belongs to a server.
    fn resume(&self, doc: &str) {
        let (Some(h), d) = (self.me.lock().upgrade(), doc.to_string()) else {
            return;
        };
        std::thread::spawn(move || {
            // the document has to be in the list first
            std::thread::sleep(Duration::from_millis(50));
            let Ok(dc) = h.doc(Some(&d)) else { return };
            let p = load("places.json")[&d].clone();
            if let (Some(b), Some(k)) = (p["base"].as_str(), p["key"].as_str()) {
                if !h.links.lock().contains_key(&d) {
                    let role = p["role"]
                        .as_str()
                        .and_then(|r| Role::parse(r).ok())
                        .unwrap_or(Role::Edit);
                    dc.may.store(level(role), Ordering::Relaxed);
                    let _ = h.connect(
                        Place {
                            base: b.into(),
                            doc: d.clone(),
                            key: k.into(),
                        },
                        false,
                        false,
                        "",
                        true,
                    );
                }
            } else if Access::load(&h.access_file(&d)).on {
                if let Err(e) = h.host(&dc) {
                    tenon_core::log::error(&format!("sharing: {e}"));
                }
            }
        });
    }
    fn forget(&self, doc: &str) {
        self.rooms.rooms.lock().remove(doc);
        if let Some(l) = self.links.lock().remove(doc) {
            l.stop.store(true, Ordering::Relaxed);
            let _ = l.tx.send(String::new());
        }
    }

    pub fn status(&self, doc: Option<&str>) -> Value {
        let mut l = vec![];
        for (d, r) in self
            .rooms
            .rooms
            .lock()
            .iter()
            .filter(|(d, _)| doc.is_none_or(|x| x == *d))
        {
            let a = r.access.lock().clone();
            let b = self.bases();
            let links: Vec<Value> = a.links.iter().map(|l| link_json(l, &b[0], d)).collect();
            l.push(json!({"doc": d, "where": "this computer", "role": "owner", "addresses": b, "links": links, "people": r.people()}));
        }
        for (d, k) in self
            .links
            .lock()
            .iter()
            .filter(|(d, _)| doc.is_none_or(|x| x == *d))
        {
            let at = k.at.lock().clone();
            l.push(json!({"doc": d, "where": at.base, "role": *k.role.lock(), "state": *k.state.lock(), "url": at.url(""), "people": *k.people.lock()}));
        }
        json!({"shared": l, "knocking": self.rooms.knocking(), "servers": servers()})
    }

    /// Talks to whoever manages the rights: this computer or the server.
    fn manage(
        &self,
        doc: &str,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, String> {
        let k = self
            .links
            .lock()
            .get(doc)
            .cloned()
            .ok_or("this document is not shared yet: use action 'host'")?;
        let at = k.at.lock().clone();
        api(
            method,
            &at.base,
            &format!("/api/doc/{doc}{path}"),
            &at.key,
            body,
        )
    }

    fn action(&self, a: &str, doc: Option<&str>, v: &Value) -> Result<Value, String> {
        let name = v["name"].as_str().map(String::from);
        let days = v["days"].as_f64();
        let role = || Role::parse(v["role"].as_str().unwrap_or("view"));
        let local = || doc.and_then(|d| self.rooms.rooms.lock().get(d).cloned());
        match a {
            "status" => Ok(self.status(doc)),
            "host" => {
                let d = self.doc(doc)?;
                if !d.may_edit() {
                    return Err("only somebody who may edit the document can share it".into());
                }
                match v["url"].as_str().filter(|u| !u.is_empty()) {
                    Some(u) => {
                        // on a server everybody is a guest, this computer too
                        let (b, sec) = u.split_once("?secret=").unwrap_or((u, ""));
                        let base = server_base(b)?;
                        self.connect(Place { base, doc: d.id.clone(), key: secret(22) }, true, false, sec, false)?;
                    }
                    None => drop(self.host(&d)?),
                }
                let l = self.action("link", doc, &json!({"role": v["role"].as_str().unwrap_or("edit")}))?;
                let mut o = self.status(doc);
                o["url"] = l["url"].clone();
                o["link"] = l;
                Ok(o)
            }
            "link" => {
                let d = self.doc(doc)?.id.clone();
                let r = role()?;
                if let Some(x) = local() {
                    let n = name.unwrap_or_default();
                    let l = x.change(|a| if n.is_empty() && days.is_none() { a.plain(r) } else { a.add(r, &n, days) })?;
                    return Ok(link_json(&l, &self.bases()[0], &d));
                }
                let l = self.manage(&d, "POST", "/links", Some(&json!({"role": r, "name": name, "days": days})))?;
                let base = self.links.lock().get(&d).map(|k| k.at.lock().base.clone()).unwrap_or_default();
                Ok(link_json(&serde_json::from_value(l).map_err(|e| e.to_string())?, &base, &d))
            }
            "links" => {
                let d = self.doc(doc)?.id.clone();
                if local().is_some() {
                    return Ok(json!({"links": self.status(doc)["shared"][0]["links"], "people": self.status(doc)["shared"][0]["people"], "members": []}));
                }
                let mut l = self.manage(&d, "GET", "/links", None)?;
                let base = self.links.lock().get(&d).map(|k| k.at.lock().base.clone()).unwrap_or_default();
                if let Some(x) = l["links"].as_array_mut() {
                    x.iter_mut().for_each(|k| if let Ok(q) = serde_json::from_value(k.clone()) { *k = link_json(&q, &base, &d) });
                }
                Ok(l)
            }
            "revoke" => {
                let d = self.doc(doc)?.id.clone();
                let id = v["link"].as_str().ok_or("'revoke' needs the id of the 'link'")?;
                match local() {
                    Some(x) => {
                        let n = x.change(|a| { let n = a.links.len(); a.links.retain(|l| l.id != id); n - a.links.len() })?;
                        if n == 0 { Err(format!("no link '{id}'")) } else { Ok(json!({"revoked": id})) }
                    }
                    None => self.manage(&d, "DELETE", &format!("/links/{id}"), None).map(|_| json!({"revoked": id})),
                }
            }
            "member" => {
                let d = self.doc(doc)?.id.clone();
                let u = v["user"].as_str().ok_or("'member' needs a 'user' of the server")?;
                let r = match v["role"].as_str() { Some("none") | None => Value::Null, Some(r) => json!(Role::parse(r)?) };
                self.manage(&d, "PUT", "/members", Some(&json!({"user": u, "role": r})))?;
                self.manage(&d, "GET", "/links", None).map(|l| json!({"members": l["members"]}))
            }
            "join" => {
                let p = Place::parse(v["url"].as_str().filter(|u| !u.is_empty()).ok_or("'join' needs the 'url' you were given")?)?;
                let knock = p.key.is_empty() && token_for(&p.base).is_empty();
                self.connect(p, false, knock, "", false)
            }
            "nearby" => {
                self.listen_beacons();
                if v["wait"] != false {
                    std::thread::sleep(Duration::from_millis(1500));
                }
                let m = self.nearby.lock();
                Ok(json!({"nearby": m.values().filter(|x| x.0.elapsed() < Duration::from_secs(12)).map(|x| x.1.clone()).collect::<Vec<_>>()}))
            }
            "documents" => {
                let mut l = vec![];
                for s in servers() {
                    let b = s["url"].as_str().unwrap_or("");
                    match api("GET", b, "/api/docs", "", None) {
                        Ok(r) => l.extend(r["docs"].as_array().into_iter().flatten().map(|d| { let mut d = d.clone(); d["url"] = json!(format!("{b}/v/{}", d["doc"].as_str().unwrap_or(""))); d })),
                        Err(e) => l.push(json!({"server": b, "error": e})),
                    }
                }
                Ok(json!({"documents": l}))
            }
            "leave" => {
                let d = doc.ok_or("which document?")?;
                if let Some(r) = self.rooms.rooms.lock().get(d).cloned() {
                    r.send(&json!({"t": "error", "text": "sharing has ended"}).to_string(), 0, Role::Look);
                    r.change(|a| a.on = false)?;
                }
                let _ = change("places.json", d, Value::Null);
                self.forget(d);
                // what is left here is an own copy
                if let Ok(x) = self.doc(Some(d)) {
                    x.may.store(MAY_EDIT, Ordering::Relaxed);
                }
                self.tell_ui(json!({"t": "people", "doc": d}));
                Ok(self.status(doc))
            }
            _ => Err(format!("unknown action '{a}' (status, host, link, links, revoke, member, join, nearby, documents, leave)")),
        }
    }

    pub fn sign_in(&self, v: &Value) -> Result<Value, String> {
        let base = server_base(v["server"].as_str().unwrap_or(""))?;
        if v["out"] == true {
            let _ = api("POST", &base, "/api/logout", "", Some(&json!({})));
            change("servers.json", &base, Value::Null)?;
            return Ok(json!({"servers": servers()}));
        }
        let t = api(
            "POST",
            &base,
            if v["invite"].is_string() {
                "/api/signup"
            } else {
                "/api/login"
            },
            "",
            Some(&json!({"name": v["name"], "password": v["password"], "invite": v["invite"]})),
        )?;
        change(
            "servers.json",
            &base,
            json!({"name": v["name"], "token": t["token"]}),
        )?;
        Ok(json!({"servers": servers()}))
    }

    /// Connects an open or a new document to a room elsewhere.
    fn connect(
        &self,
        p: Place,
        create: bool,
        knock: bool,
        sec: &str,
        again: bool,
    ) -> Result<Value, String> {
        let id = p.doc.clone();
        if self.links.lock().contains_key(&id) || self.rooms.rooms.lock().contains_key(&id) {
            return Err("this document is already shared here".into());
        }
        let e = self.engine.upgrade().ok_or("no engine")?;
        let (tx, rx) = unbounded_channel::<String>();
        let l = Arc::new(Link {
            at: Mutex::new(p),
            tx,
            stop: AtomicBool::new(false),
            state: Mutex::new("connecting".into()),
            role: Mutex::new(if create { Role::Owner } else { Role::View }),
            people: Mutex::new(json!([])),
            stale: AtomicBool::new(create),
            create: AtomicBool::new(create),
            knock: AtomicBool::new(knock),
        });
        self.links.lock().insert(id.clone(), l.clone());
        let (dtx, drx) = std::sync::mpsc::channel::<Result<(), String>>();
        self.rt.spawn(guest(
            self.me.lock().clone(),
            e.clone(),
            id.clone(),
            l.clone(),
            sec.to_string(),
            rx,
            dtx,
            again,
        ));
        if again {
            return Ok(Value::Null);
        }
        // the first contact decides whether the address is any good
        let r = drx
            .recv_timeout(Duration::from_secs(if knock { 190 } else { 20 }))
            .unwrap_or(Err("no answer within 20 seconds".into()));
        if let Err(m) = r {
            l.stop.store(true, Ordering::Relaxed);
            self.links.lock().remove(&id);
            return Err(format!("could not join: {m}"));
        }
        let d = e.doc(&id)?;
        let at = l.at.lock().clone();
        change(
            "places.json",
            &id,
            json!({"base": at.base, "key": at.key, "role": *l.role.lock()}),
        )?;
        Ok(
            json!({"doc": id, "name": d.snap().view.name, "role": *l.role.lock(), "state": "connected", "shared": self.status(Some(&id))["shared"]}),
        )
    }

    /// Brings the picture for browsers up to date on servers.
    fn pictures(&self) {
        let l: Vec<(String, Arc<Link>)> = self
            .links
            .lock()
            .iter()
            .filter(|(_, l)| {
                l.stale.load(Ordering::Relaxed)
                    && *l.role.lock() >= Role::Edit
                    && *l.state.lock() == "connected"
            })
            .map(|(d, l)| (d.clone(), l.clone()))
            .collect();
        for (d, l) in l {
            let Ok(dc) = self.doc(Some(&d)) else { continue };
            let s = dc.snap();
            if !s.busy.is_empty() {
                continue;
            }
            l.stale.store(false, Ordering::Relaxed);
            let at = l.at.lock().clone();
            let r = (|| -> Result<(), String> {
                let x = publish::scene(&s, tenon_core::doc::ROOT, &settings::user_name())?;
                let path = format!("/api/doc/{d}/scene");
                let m = api("PUT", &at.base, &path, &at.key, Some(&x.value))?;
                let miss: Vec<&str> = m["missing"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|h| h.as_str())
                    .collect();
                for h in &miss {
                    if let Some(b) = x.meshes.get(*h) {
                        http(
                            "PUT",
                            &at.base,
                            &format!("/api/doc/{d}/mesh/{h}"),
                            &at.key,
                            Some(b),
                        )?;
                    }
                }
                if !miss.is_empty() {
                    api("PUT", &at.base, &path, &at.key, Some(&x.value))?;
                }
                Ok(())
            })();
            if let Err(e) = r {
                tenon_core::log::warn(&format!("picture for the web: {e}"));
            }
        }
    }

    // --- the local network
    fn beacon(&self) {
        let rooms: Vec<Value> = self
            .rooms
            .rooms
            .lock()
            .iter()
            .map(|(d, r)| json!({"doc": d, "name": r.name()}))
            .collect();
        if rooms.is_empty() || settings::load()["nearby"] == false {
            return;
        }
        let m = json!({"tenon": VERSION, "id": self.id, "name": settings::user_name(), "port": *self.port.lock(), "docs": rooms}).to_string();
        if let Ok(s) = std::net::UdpSocket::bind("0.0.0.0:0") {
            let _ = s.set_broadcast(true);
            // the second one is for another Tenon on this computer
            for a in ["255.255.255.255", "127.0.0.1"] {
                let _ = s.send_to(m.as_bytes(), (a, BEACON));
            }
        }
    }
    fn listen_beacons(&self) {
        if self.listening.swap(true, Ordering::Relaxed) {
            return;
        }
        let s = (|| -> std::io::Result<std::net::UdpSocket> {
            use socket2::{Domain, Protocol, Socket, Type};
            let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
            s.set_reuse_address(true)?;
            #[cfg(unix)]
            s.set_reuse_port(true)?;
            s.bind(&std::net::SocketAddr::from(([0, 0, 0, 0], BEACON)).into())?;
            Ok(s.into())
        })();
        let Ok(s) = s else {
            self.listening.store(false, Ordering::Relaxed);
            return;
        };
        let w = self.me.lock().clone();
        std::thread::spawn(move || {
            let mut b = [0u8; 8192];
            while let Ok((n, from)) = s.recv_from(&mut b) {
                let Some(h) = w.upgrade() else { return };
                let Ok(v) = serde_json::from_slice::<Value>(&b[..n]) else {
                    continue;
                };
                if v["tenon"].as_u64() != Some(VERSION) || v["id"] == h.id.as_str() {
                    continue;
                }
                let cut = |x: &Value| {
                    x.as_str()
                        .unwrap_or("")
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(80)
                        .collect::<String>()
                };
                for d in v["docs"].as_array().into_iter().flatten().take(40) {
                    let (id, port) = (cut(&d["doc"]), v["port"].as_u64().unwrap_or(0));
                    if !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()) {
                        let mut m = h.nearby.lock();
                        // the loopback copy of a message must not replace the real address
                        if from.ip().is_loopback()
                            && m.get(&id)
                                .is_some_and(|x| x.0.elapsed() < Duration::from_secs(5))
                        {
                            continue;
                        }
                        m.insert(id.clone(), (Instant::now(), json!({"doc": id, "name": cut(&d["name"]), "by": cut(&v["name"]), "url": format!("http://{}:{port}/v/{id}", from.ip())})));
                    }
                }
                h.nearby
                    .lock()
                    .retain(|_, x| x.0.elapsed() < Duration::from_secs(30));
            }
        });
    }
}

fn link_json(l: &tenon_relay::access::Link, base: &str, doc: &str) -> Value {
    let p = Place {
        base: base.into(),
        doc: doc.into(),
        key: String::new(),
    };
    let mut o = json!({"id": l.id, "role": l.role, "url": p.url(&l.key)});
    if !l.name.is_empty() {
        o["name"] = json!(l.name);
    }
    if let Some(u) = l.until {
        o["hours_left"] =
            json!((u.saturating_sub(tenon_core::doc::now_ms()) as f64 / 3.6e6).round());
    }
    o
}
fn level(r: Role) -> u8 {
    if r >= Role::Edit {
        MAY_EDIT
    } else if r == Role::Comment {
        MAY_COMMENT
    } else {
        MAY_LOOK
    }
}

#[allow(clippy::too_many_arguments)]
async fn guest(
    hub: Weak<Hub>,
    e: Arc<Engine>,
    id: String,
    l: Arc<Link>,
    sec: String,
    mut rx: UnboundedReceiver<String>,
    first: std::sync::mpsc::Sender<Result<(), String>>,
    mut met: bool,
) {
    use tokio_tungstenite::tungstenite::{
        client::IntoClientRequest, protocol::WebSocketConfig, Message,
    };
    let mut wait = 1;
    let set_role = |r: Role| {
        *l.role.lock() = r;
        if let Some(d) = e.docs.read().get(&id) {
            d.may.store(level(r), Ordering::Relaxed);
        }
        if let Some(h) = hub.upgrade() {
            h.tell_ui(json!({"t": "role", "doc": id, "role": r}));
            h.tell_ui(json!({"t": "doc", "id": id}));
        }
    };
    loop {
        if l.stop.load(Ordering::Relaxed) {
            return;
        }
        let at = l.at.lock().clone();
        let url = format!("{}/sync/{id}", at.base.replacen("http", "ws", 1));
        let mut req = match url.as_str().into_client_request() {
            Ok(r) => r,
            Err(x) => {
                let _ = first.send(Err(x.to_string()));
                return;
            }
        };
        let token = token_for(&at.base);
        for (k, v) in [
            ("x-key", at.key.clone()),
            (
                "authorization",
                if token.is_empty() {
                    String::new()
                } else {
                    format!("Bearer {token}")
                },
            ),
        ] {
            if let (false, Ok(v)) = (v.is_empty(), v.parse()) {
                req.headers_mut().insert(k, v);
            }
        }
        let cfg = WebSocketConfig::default()
            .max_message_size(Some(1 << 30))
            .max_frame_size(Some(1 << 30));
        match tokio_tungstenite::connect_async_with_config(req, Some(cfg), false).await {
            Err(x) => {
                *l.state.lock() = format!("offline: {x}");
                if !met {
                    let _ = first.send(Err(x.to_string()));
                    return;
                }
            }
            Ok((ws, _)) => {
                let (mut out, mut inp) = ws.split();
                let have: Vec<String> = e
                    .docs
                    .read()
                    .get(&id)
                    .map(|d| d.store.lock().blobs.keys().cloned().collect())
                    .unwrap_or_default();
                let hi = json!({"t": "hello", "v": VERSION, "name": settings::user_name(), "have": have, "create": l.create.load(Ordering::Relaxed), "secret": sec, "knock": l.knock.load(Ordering::Relaxed)});
                let _ = out.send(Message::Text(hi.to_string().into())).await;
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
                                    let m = v["text"].as_str().unwrap_or("refused").to_string();
                                    *l.state.lock() = format!("ended: {m}");
                                    let _ = first.send(Err(m.clone()));
                                    if met {
                                        // the copy here stays, nobody else gets its changes
                                        let _ = change("places.json", &id, Value::Null);
                                        if let Some(h) = hub.upgrade() { h.tell_ui(json!({"t": "ended", "doc": id, "text": m})); h.links.lock().remove(&id); h.tell_ui(json!({"t": "people", "doc": id})); }
                                    }
                                    return;
                                }
                                Some("hi") => {
                                    let _ = first.send(Err("this link only shows the model: open it in a web browser".into()));
                                    return;
                                }
                                Some("key") => {
                                    l.at.lock().key = v["key"].as_str().unwrap_or("").into();
                                    l.knock.store(false, Ordering::Relaxed);
                                }
                                Some("role") => if let Some(r) = v["role"].as_str().and_then(|r| Role::parse(r).ok()) {
                                    set_role(r);
                                    let _ = change("places.json", &id, json!({"base": at.base, "key": l.at.lock().key, "role": r}));
                                },
                                Some("people") => {
                                    *l.people.lock() = v["people"].clone();
                                    if let Some(h) = hub.upgrade() { h.tell_ui(json!({"t": "people", "doc": id})) }
                                }
                                Some("state") | Some("ops") => {
                                    let is_state = v["t"] == "state";
                                    let role = v["role"].as_str().and_then(|r| Role::parse(r).ok());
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
                                                if is_empty(&s) { return Err("the shared document is empty".to_string()); }
                                                e2.insert_doc(s, None).touch();
                                            }
                                        }
                                        if !is_state { return Ok(None); }
                                        // what we have and they do not
                                        let have: Vec<String> = v["have"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
                                        Ok(e2.docs.read().get(&id2).map(|d| state_msg(&d.store.lock(), &have).to_string()))
                                    }).await.unwrap_or(Err("internal error".into()));
                                    match reply {
                                        Err(t) => { let _ = first.send(Err(t)); return; }
                                        Ok(Some(m)) => {
                                            if let Some(r) = role { set_role(r); }
                                            if *l.role.lock() >= Role::Edit && out.send(Message::Text(m.into())).await.is_err() { break; }
                                            live = true;
                                            met = true;
                                            wait = 1;
                                            l.create.store(false, Ordering::Relaxed);
                                            *l.state.lock() = "connected".into();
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
                *l.state.lock() = "reconnecting".into();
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn addresses() {
        let p = Place::parse("https://cad.example.com/v/abc#key1").unwrap();
        assert_eq!(
            (p.base.as_str(), p.doc.as_str(), p.key.as_str()),
            ("https://cad.example.com", "abc", "key1")
        );
        assert_eq!(
            Place::parse("tenon://10.0.0.2:7718/v/abc/").unwrap().base,
            "http://10.0.0.2:7718"
        );
        assert!(
            Place::parse("abc").is_err()
                && Place::parse("ftp://x/v/a").is_err()
                && Place::parse("http://x/").is_err()
        );
        assert_eq!(
            server_base("cad.example.com/").unwrap(),
            "https://cad.example.com"
        );
        assert_eq!(
            server_base("10.0.0.5:7719").unwrap(),
            "http://10.0.0.5:7719"
        );
        assert_eq!(
            server_base("ws://localhost:7719").unwrap(),
            "http://localhost:7719"
        );
        assert!(server_base("http://x/y").is_err());
    }
}
