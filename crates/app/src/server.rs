//! The local server: interface files, tools over HTTP, events over WebSocket, MCP.
use crate::{client, mcp, settings, sync, view};
use axum::body::Bytes;
use axum::extract::{Path, Query, Request, State, WebSocketUpgrade};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tenon_core::doc::Feature;
use tenon_core::engine::{Engine, Event};
use tenon_core::tools;

static UI: include_dir::Dir = include_dir::include_dir!("$CARGO_MANIFEST_DIR/../../ui/dist");

pub struct App {
    pub e: Arc<Engine>,
    pub sessions: mcp::Sessions,
    pub hub: Arc<sync::Hub>,
    pub token: String,
    pub last: Mutex<Instant>,
    pub windows: std::sync::atomic::AtomicUsize,
}
type S = State<Arc<App>>;

fn jres(v: Value) -> Response {
    ([(header::CONTENT_TYPE, "application/json")], v.to_string()).into_response()
}
fn jerr(e: String) -> Response {
    jres(json!({ "error": e }))
}
/// Kernel work runs on threads with a deep stack, away from the network threads.
async fn heavy<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, Response> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "internal error").into_response())
}

/// Web pages must not be able to talk to the server: requests from other origins and for other host names are
/// refused, and browsers need the token. Programs on this computer may call without it.
async fn guard(State(a): S, req: Request, next: Next) -> Response {
    let h = req.headers();
    let get = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).unwrap_or("");
    let host = get("host")
        .rsplit_once(':')
        .map_or(get("host"), |x| x.0)
        .to_string();
    let local = matches!(host.as_str(), "127.0.0.1" | "localhost" | "[::1]");
    let token = get("x-tenon-token") == a.token
        || get("authorization") == format!("Bearer {}", a.token)
        || req
            .uri()
            .query()
            .is_some_and(|q| q.split('&').any(|p| p == format!("t={}", a.token)));
    let origin = get("origin");
    let own = origin.is_empty() || origin == format!("http://{}", get("host"));
    let browser = !origin.is_empty() || !get("sec-fetch-site").is_empty();
    let open = req.uri().path() == "/" || req.uri().path().starts_with("/assets/");
    if !local || !own || (!token && browser && !open) {
        return (StatusCode::FORBIDDEN, "forbidden").into_response();
    }
    if req.uri().path() != "/api/ping" {
        *a.last.lock() = Instant::now();
    }
    next.run(req).await
}

async fn asset(uri: axum::http::Uri) -> Response {
    let p = match uri.path().trim_start_matches('/') {
        "" => "index.html",
        p => p,
    };
    let mime = match p.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "woff2" => "font/woff2",
        "json" => "application/json",
        _ => "application/octet-stream",
    };
    // developers point this at their build folder
    let body: Option<Vec<u8>> = match std::env::var("TENON_UI_DIR") {
        Ok(d) if !p.contains("..") => std::fs::read(PathBuf::from(d).join(p)).ok(),
        _ => UI.get_file(p).map(|f| f.contents().to_vec()),
    };
    match body {
        Some(b) => (
            [
                (header::CONTENT_TYPE, mime),
                (header::CACHE_CONTROL, "no-cache"),
            ],
            b,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn tool(State(a): S, Path(name): Path<String>, h: HeaderMap, body: Bytes) -> Response {
    let args: Value = if body.is_empty() {
        json!({})
    } else {
        match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(e) => return jerr(format!("bad JSON: {e}")),
        }
    };
    let who = h
        .get("x-agent")
        .and_then(|v| v.to_str().ok())
        .map(percent)
        .unwrap_or_else(|| "http".into());
    let s = a.sessions.get(&format!("http:{who}"), &who);
    let e = a.e.clone();
    match heavy(move || tools::call(&e, &s, &name, &args)).await {
        Ok(Ok(r)) => jres(
            json!({"ok": r.value, "images": r.images.iter().map(|i| base64::engine::general_purpose::STANDARD.encode(i)).collect::<Vec<_>>()}),
        ),
        Ok(Err(e)) => jerr(e),
        Err(r) => r,
    }
}

/// Header values are ASCII: names arrive percent-encoded.
fn percent(s: &str) -> String {
    let b = s.as_bytes();
    let (mut o, mut i) = (vec![], 0);
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(x) = std::str::from_utf8(&b[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                o.push(x);
                i += 3;
                continue;
            }
        }
        o.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&o).into_owned()
}

async fn mcp_post(State(a): S, h: HeaderMap, body: Bytes) -> Response {
    let m: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    };
    let sid = h
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(String::from)
        .unwrap_or_else(|| tenon_core::doc::rand_id(16));
    let a2 = a.clone();
    let s2 = sid.clone();
    let r = heavy(move || match m {
        Value::Array(l) => {
            let r: Vec<Value> = l
                .iter()
                .filter_map(|m| mcp::handle(&a2.e, &a2.sessions, &s2, m))
                .collect();
            (!r.is_empty()).then_some(Value::Array(r))
        }
        m => mcp::handle(&a2.e, &a2.sessions, &s2, &m),
    })
    .await;
    match r {
        Ok(Some(v)) => (
            [
                (header::CONTENT_TYPE, "application/json".to_string()),
                (header::HeaderName::from_static("mcp-session-id"), sid),
            ],
            v.to_string(),
        )
            .into_response(),
        Ok(None) => StatusCode::ACCEPTED.into_response(),
        Err(r) => r,
    }
}

async fn state(State(a): S) -> Response {
    let docs: Vec<Value> = a.e.docs.read().values().map(|d| json!({"id": d.id, "name": d.snap().view.name, "file": *d.path.lock(), "branch": d.store.lock().get(tenon_core::doc::META, "branch")})).collect();
    let s = settings::load();
    jres(
        json!({"version": env!("CARGO_PKG_VERSION"), "docs": docs, "me": settings::user_name(), "settings": s, "agents": a.e.agents.lock().keys().collect::<Vec<_>>(), "feature_types": tenon_core::spec::SPECS.iter().map(tenon_core::spec::describe).collect::<Vec<_>>(), "home": std::env::var("HOME").unwrap_or_default(), "exe": std::env::current_exe().ok(), "gui": cfg!(feature = "gui"), "log": tenon_core::log::path(), "crashed": tenon_core::log::crashed()}),
    )
}

/// Errors of the interface itself (the web page), so that they land in the same log.
async fn ui_log(body: Bytes) -> Response {
    let v: Value = serde_json::from_slice(&body).unwrap_or_default();
    let m = v["message"].as_str().unwrap_or("");
    let st = v["stack"]
        .as_str()
        .map(|s| format!("\n{}", s.chars().take(3000).collect::<String>()))
        .unwrap_or_default();
    tenon_core::log::write(
        if v["level"] == "warn" {
            "WARN"
        } else {
            "ERROR"
        },
        &format!(
            "interface: {}{st}",
            m.chars().take(1000).collect::<String>()
        ),
    );
    StatusCode::OK.into_response()
}

async fn doc(
    State(a): S,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let r = heavy(move || {
        a.e.doc(&id)
            .map(|d| view::doc(&a.e, &d, q.get("me").map_or("", |s| s)))
    })
    .await;
    match r {
        Ok(Ok(v)) => jres(v),
        Ok(Err(e)) => jerr(e),
        Err(r) => r,
    }
}

async fn mesh(State(a): S, Path(uid): Path<u64>) -> Response {
    match heavy(move || {
        a.e.shape_by_uid(uid)
            .ok_or_else(|| "gone".to_string())
            .and_then(|s| tenon_core::publish::mesh(&s))
    })
    .await
    {
        Ok(Ok(b)) => (
            [
                (header::CONTENT_TYPE, "application/octet-stream"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            b,
        )
            .into_response(),
        Ok(Err(e)) => (StatusCode::NOT_FOUND, e).into_response(),
        Err(r) => r,
    }
}

/// The last strength result of a document: counts, positions, normals, displacements, stresses, triangles.
async fn analysis(Path(id): Path<String>) -> Response {
    let Some(x) = tenon_core::strength::LAST
        .lock()
        .as_ref()
        .and_then(|m| m.get(&id).cloned())
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let f = &x.field;
    let mut o: Vec<u8> = Vec::with_capacity(f.pos.len() * 40 + f.idx.len() * 4 + 16);
    for v in [f.pos.len() as u32, (f.idx.len() / 3) as u32] {
        o.extend(v.to_le_bytes());
    }
    for v in [x.max_s as f32, x.max_u as f32] {
        o.extend(v.to_le_bytes());
    }
    for l in [&f.pos, &f.nrm, &f.u] {
        l.iter().flatten().for_each(|v| o.extend(v.to_le_bytes()));
    }
    f.s.iter().for_each(|v| o.extend(v.to_le_bytes()));
    f.idx.iter().for_each(|v| o.extend(v.to_le_bytes()));
    (
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        o,
    )
        .into_response()
}

async fn topo(State(a): S, Path(uid): Path<u64>) -> Response {
    match heavy(move || {
        a.e.shape_by_uid(uid)
            .map(|s| serde_json::to_string(&*s.topo()).unwrap_or_default())
    })
    .await
    {
        Ok(Some(t)) => ([(header::CONTENT_TYPE, "application/json")], t).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(r) => r,
    }
}

fn feature_from(view: &tenon_core::doc::View, comp: &str, v: &Value) -> Result<Feature, String> {
    let old = v["feature"]
        .as_str()
        .and_then(|f| view.feature(f, None).ok().cloned());
    let ty = old
        .as_ref()
        .map(|f| f.ty.clone())
        .unwrap_or_else(|| v["type"].as_str().unwrap_or("").to_string());
    let mut p = old.as_ref().map(|f| f.p.clone()).unwrap_or_default();
    for (k, x) in tools::feature_input(view, comp, &ty, &v["params"], true)? {
        p.insert(k, x);
    }
    tenon_core::spec::validate(&ty, &p, false)?;
    Ok(Feature {
        id: old.as_ref().map_or("preview".into(), |f| f.id.clone()),
        comp: comp.into(),
        ty,
        name: "preview".into(),
        suppressed: false,
        pos: String::new(),
        p,
        ents: old.as_ref().map(|f| f.ents.clone()).unwrap_or_default(),
        cons: old.map(|f| f.cons.clone()).unwrap_or_default(),
        by: String::new(),
    })
}

/// Result of a feature that is still being edited.
async fn preview(State(a): S, body: Bytes) -> Response {
    let r = heavy(move || -> Result<Value, String> {
        let v: Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
        let d = a.e.doc(v["doc"].as_str().unwrap_or(""))?;
        let s = d.snap();
        let comp = s
            .view
            .comp(v["component"].as_str().unwrap_or(""))?
            .id
            .clone();
        let f = feature_from(&s.view, &comp, &v)?;
        let id = f.id.clone();
        let r = a.e.preview(&d, &comp, f, v["after"].as_str())?;
        let mut o = view::result(&s, &comp, &r);
        o["feature"] = json!(r.status.iter().find(|s| s.id == id));
        Ok(o)
    })
    .await;
    match r {
        Ok(Ok(v)) => jres(v),
        Ok(Err(e)) => jerr(e),
        Err(r) => r,
    }
}

/// The model as it was before or after a feature, for editing in the middle of the history.
async fn state_at(State(a): S, body: Bytes) -> Response {
    let r = heavy(move || -> Result<Value, String> {
        let v: Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
        let d = a.e.doc(v["doc"].as_str().unwrap_or(""))?;
        let comp = v["component"].as_str().unwrap_or("root");
        let r = a.e.state_at(
            &d,
            comp,
            v["feature"].as_str().unwrap_or(""),
            v["before"].as_bool().unwrap_or(false),
        )?;
        {
            let mut x = a.e.extra.lock();
            r.state
                .bodies
                .iter()
                .for_each(|b| x.push_back(b.shape.clone()));
            while x.len() > 200 {
                x.pop_front();
            }
        }
        Ok(view::result(&d.snap(), comp, &r))
    })
    .await;
    match r {
        Ok(Ok(v)) => jres(v),
        Ok(Err(e)) => jerr(e),
        Err(r) => r,
    }
}

/// Solves a sketch that exists only in the window: dragging has to be fast and must not touch the document.
async fn solve(State(a): S, body: Bytes) -> Response {
    let r = heavy(move || -> Result<Value, String> {
        let v: Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
        let d = a.e.doc(v["doc"].as_str().unwrap_or(""))?;
        let s = d.snap();
        let items = |k: &str| -> tenon_core::sketch::Items {
            v[k].as_object()
                .map(|m| m.iter().map(|(k, x)| (k.clone(), x.clone())).collect())
                .unwrap_or_default()
        };
        let f = s.view.feature(v["sketch"].as_str().unwrap_or(""), None)?;
        let st = a.e.state_at(&d, &f.comp, &f.id, true)?.state;
        let pull = v["drag"]["point"].as_str().map(|p| {
            (
                p,
                [
                    v["drag"]["to"][0].as_f64().unwrap_or(0.0),
                    v["drag"]["to"][1].as_f64().unwrap_or(0.0),
                ],
            )
        });
        let r = tools::solve_for(
            &st,
            &f.p,
            &s.scope,
            &items("entities"),
            &items("constraints"),
            pull,
        )?;
        let mut o = view::solved(&r);
        o["store"] = json!(r.store.iter().cloned().collect::<Map<_, _>>());
        Ok(o)
    })
    .await;
    match r {
        Ok(Ok(v)) => jres(v),
        Ok(Err(e)) => jerr(e),
        Err(r) => r,
    }
}

async fn set_settings(body: Bytes) -> Response {
    match serde_json::from_slice::<Value>(&body)
        .map_err(|e| e.to_string())
        .and_then(|v| settings::save(&v))
    {
        Ok(v) => jres(v),
        Err(e) => jerr(e),
    }
}

/// Things only the person at this computer decides: signing in and letting somebody in. Not a tool for agents.
async fn sign_in(State(a): S, body: Bytes) -> Response {
    match heavy(move || {
        serde_json::from_slice::<Value>(&body)
            .map_err(|e| e.to_string())
            .and_then(|v| a.hub.sign_in(&v))
    })
    .await
    {
        Ok(Ok(v)) => jres(v),
        Ok(Err(e)) => jerr(e),
        Err(r) => r,
    }
}
async fn knock(State(a): S, body: Bytes) -> Response {
    let v: Value = serde_json::from_slice(&body).unwrap_or_default();
    let role = v["role"]
        .as_str()
        .map(tenon_relay::access::Role::parse)
        .transpose();
    match role.and_then(|r| a.hub.rooms.answer(v["knock"].as_u64().unwrap_or(0), r)) {
        Ok(()) => jres(json!({"ok": true})),
        Err(e) => jerr(e),
    }
}

async fn events(State(a): S, ws: WebSocketUpgrade) -> Response {
    use axum::extract::ws::Message;
    ws.on_upgrade(move |s| async move {
        let (mut out, mut inp) = s.split();
        let mut rx = a.hub.ui.subscribe();
        a.windows.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let pump = tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(m) => {
                        if out.send(Message::Text(m.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let _ = out.send(Message::Text(r#"{"t":"refresh"}"#.into())).await;
                    }
                    Err(_) => break,
                }
            }
        });
        while let Some(Ok(m)) = inp.next().await {
            *a.last.lock() = Instant::now();
            if let Message::Text(t) = m {
                if let Ok(v) = serde_json::from_str::<Value>(&t) {
                    if v["t"] == "presence" {
                        a.hub
                            .local_presence(v["doc"].as_str().unwrap_or(""), &v["who"]);
                    }
                }
            }
        }
        a.windows.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
        pump.abort();
    })
}

pub struct Running {
    pub app: Arc<App>,
    pub port: u16,
}

fn session_file() -> PathBuf {
    tenon_core::engine::data_dir().join("session.json")
}

fn remember(e: &Engine) {
    let l: Vec<String> = e
        .docs
        .read()
        .values()
        .map(|d| {
            d.path
                .lock()
                .clone()
                .unwrap_or_else(|| e.draft_path(d))
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    let _ = tenon_core::engine::write_atomic(&session_file(), json!(l).to_string().as_bytes());
}

/// Starts the server on this computer. Documents that were open last time come back.
pub async fn start(port: u16) -> Result<Running, String> {
    let _ = tenon_core::publish::PAGE.set(tenon_relay::web::standalone());
    let e = Engine::new(tenon_core::engine::data_dir());
    let (ui, _) = tokio::sync::broadcast::channel(1024);
    let hub = sync::Hub::new(&e, ui.clone());
    let w = Arc::downgrade(&e);
    e.listen(move |ev| {
        let m = match ev {
            Event::Doc(d) => json!({"t": "doc", "id": d}),
            Event::Opened(d) => json!({"t": "opened", "id": d}),
            Event::Closed(d) => json!({"t": "closed", "id": d}),
            Event::Activity(v) => json!({"t": "activity", "a": v}),
            Event::Ops(..) => return,
        };
        let _ = ui.send(m.to_string());
        if let (Event::Opened(_) | Event::Closed(_), Some(e)) = (ev, w.upgrade()) {
            remember(&e);
        }
    });
    let old: Vec<String> = std::fs::read_to_string(session_file())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let e2 = e.clone();
    let _ = tokio::task::spawn_blocking(move || {
        for p in old {
            let p = PathBuf::from(p);
            let draft = p.starts_with(e2.dir.join("drafts"));
            let r = if draft {
                tenon_core::engine::read_store(&p, &e2.actor).map(|s| drop(e2.insert_doc(s, None)))
            } else {
                e2.open(&p).map(|_| ())
            };
            if let Err(x) = r {
                tenon_core::log::error(&format!("reopening {}: {x}", p.display()));
            }
        }
    })
    .await;

    let token = tenon_core::doc::secret(32);
    let a = Arc::new(App {
        e,
        sessions: Default::default(),
        hub,
        token: token.clone(),
        last: Mutex::new(Instant::now()),
        windows: Default::default(),
    });
    let r = axum::Router::new()
        .route("/api/ping", get(|| async { "tenon" }))
        .route("/api/state", get(state))
        .route(
            "/api/tools",
            get(|| async { jres(Value::Array(mcp::all_tools())) }),
        )
        .route("/api/tool/{name}", post(tool))
        .route("/api/doc/{id}", get(doc))
        .route("/api/mesh/{uid}", get(mesh))
        .route("/api/topo/{uid}", get(topo))
        .route("/api/analysis/{doc}", get(analysis))
        .route("/api/preview", post(preview))
        .route("/api/state_at", post(state_at))
        .route("/api/solve", post(solve))
        .route("/api/settings", post(set_settings))
        .route("/api/sign_in", post(sign_in))
        .route("/api/knock", post(knock))
        .route("/api/log", post(ui_log))
        .route(
            "/api/show_logs",
            post(|| async {
                tenon_core::log::reveal();
                StatusCode::OK
            }),
        )
        .route("/ws", get(events))
        .route(
            "/mcp",
            post(mcp_post)
                .get(|| async { StatusCode::METHOD_NOT_ALLOWED })
                .delete(|| async { StatusCode::OK }),
        )
        .fallback(get(asset))
        .layer(axum::extract::DefaultBodyLimit::max(1 << 28))
        .layer(axum::middleware::from_fn_with_state(a.clone(), guard))
        .with_state(a.clone());
    let mut l = None;
    for p in [port, 0] {
        if let Ok(x) = tokio::net::TcpListener::bind(("127.0.0.1", p)).await {
            l = Some(x);
            break;
        }
    }
    let l = l.ok_or("no free port")?;
    let port = l.local_addr().map_err(|e| e.to_string())?.port();
    let f = client::info_file();
    tenon_core::engine::write_atomic(
        &f,
        json!({"port": port, "token": token, "pid": std::process::id()})
            .to_string()
            .as_bytes(),
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600));
    }
    tokio::spawn(async move {
        let _ = axum::serve(l, r).await;
    });
    Ok(Running { app: a, port })
}

impl Running {
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/?t={}", self.port, self.app.token)
    }
    /// Saves everything and gives up the port file.
    pub fn stop(&self) {
        remember(&self.app.e);
        let docs: Vec<_> = self.app.e.docs.read().values().cloned().collect();
        for d in docs {
            if let Err(e) = self.app.e.save(&d) {
                tenon_core::log::error(&format!("saving on exit: {e}"));
            }
        }
        let f = client::info_file();
        let mine = std::fs::read_to_string(&f)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .is_some_and(|v| v["pid"] == std::process::id());
        if mine {
            let _ = std::fs::remove_file(f);
        }
    }
    pub fn idle(&self) -> Duration {
        if self.app.windows.load(std::sync::atomic::Ordering::Relaxed) > 0 {
            return Duration::ZERO;
        }
        self.app.last.lock().elapsed()
    }
}
