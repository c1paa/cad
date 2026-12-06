//! HTTP side of sharing: the web view of a model, rights, accounts, the catalogue.
use crate::access::{Pass, Role};
use crate::catalog::Catalog;
use crate::room::{Room, Rooms};
use axum::body::Bytes;
use axum::extract::{Path, State, WebSocketUpgrade};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use serde_json::{json, Value};
use std::sync::Arc;
use tenon_doc::doc::{now_ms, secret, Op, Stamp};

static PAGES: include_dir::Dir = include_dir::include_dir!("$CARGO_MANIFEST_DIR/../../ui/dist-web");

pub struct Web {
    pub rooms: Arc<Rooms>,
    pub catalog: Option<Catalog>,
}
type S = State<Arc<Web>>;
type Res = Result<Response, Response>;

fn no(c: StatusCode, t: impl ToString) -> Response {
    (
        c,
        [(header::CONTENT_TYPE, "application/json")],
        json!({"error": t.to_string()}).to_string(),
    )
        .into_response()
}
fn bad(t: impl ToString) -> Response {
    no(StatusCode::BAD_REQUEST, t)
}
fn ok(v: Value) -> Res {
    Ok((
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        v.to_string(),
    )
        .into_response())
}
async fn heavy<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, Response> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| no(StatusCode::INTERNAL_SERVER_ERROR, "internal error"))
}
fn body(b: &Bytes) -> Result<Value, Response> {
    if b.is_empty() {
        Ok(json!({}))
    } else {
        serde_json::from_slice(b).map_err(bad)
    }
}

impl Web {
    fn pass(&self, h: &HeaderMap) -> Pass {
        let g = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).unwrap_or("");
        let user = self.rooms.accounts.as_ref().and_then(|a| {
            a.who(g("authorization").strip_prefix("Bearer ").unwrap_or(""))
                .map(|u| u.0)
        });
        Pass {
            key: g("x-key").into(),
            user,
        }
    }
    fn room(&self, doc: &str, h: &HeaderMap, need: Role) -> Result<(Arc<Room>, Role), Response> {
        // a wrong key and a missing document look the same from outside
        let gone = || {
            no(
                StatusCode::FORBIDDEN,
                "this link is not valid, or the document is not shared any more",
            )
        };
        let r = self.rooms.get(doc).ok_or_else(gone)?;
        let role = r.access.lock().role(&self.pass(h)).ok_or_else(gone)?;
        if role < need {
            return Err(no(
                StatusCode::FORBIDDEN,
                format!(
                    "this needs the right to {}, you have '{}'",
                    match need {
                        Role::Edit => "edit",
                        Role::Owner => "manage",
                        Role::Comment => "comment",
                        _ => "view",
                    },
                    role.name()
                ),
            ));
        }
        Ok((r, role))
    }
    fn user(&self, h: &HeaderMap) -> Result<(String, crate::access::User), Response> {
        let t = h
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or("");
        self.rooms
            .accounts
            .as_ref()
            .and_then(|a| a.who(t))
            .ok_or_else(|| no(StatusCode::UNAUTHORIZED, "sign in first"))
    }
}

async fn info(State(w): S) -> Res {
    ok(
        json!({"tenon": env!("CARGO_PKG_VERSION"), "protocol": crate::room::VERSION, "server": w.rooms.cfg.data.is_some(), "accounts": w.rooms.accounts.is_some(), "open": w.rooms.cfg.open}),
    )
}
async fn doc_info(State(w): S, Path(d): Path<String>, h: HeaderMap) -> Res {
    let (r, role) = w.room(&d, &h, Role::Look)?;
    let mut o = json!({"doc": d, "name": r.name(), "role": role, "updated": r.back.updated()});
    if role >= Role::View {
        o["people"] = json!(r.people());
    }
    ok(o)
}
async fn scene(State(w): S, Path(d): Path<String>, h: HeaderMap) -> Res {
    let (r, _) = w.room(&d, &h, Role::Look)?;
    match heavy(move || r.back.scene()).await? {
        Some(v) => ok(v),
        None => Err(no(StatusCode::NOT_FOUND, "nobody has published a picture of this model yet: it appears when somebody opens it in Tenon")),
    }
}
async fn mesh(State(w): S, Path((d, m)): Path<(String, String)>, h: HeaderMap) -> Res {
    let (r, _) = w.room(&d, &h, Role::Look)?;
    match heavy(move || r.back.mesh(&m)).await? {
        // named after its contents, so it never changes
        Some(b) => Ok((
            [
                (header::CONTENT_TYPE, "application/octet-stream"),
                (
                    header::CACHE_CONTROL,
                    "private, max-age=31536000, immutable",
                ),
            ],
            b,
        )
            .into_response()),
        None => Err(no(StatusCode::NOT_FOUND, "no such mesh")),
    }
}
async fn put_scene(State(w): S, Path(d): Path<String>, h: HeaderMap, b: Bytes) -> Res {
    let (r, _) = w.room(&d, &h, Role::Edit)?;
    let v = body(&b)?;
    let r2 = r.clone();
    let miss = heavy(move || r2.back.put_scene(&v)).await?.map_err(bad)?;
    if miss.is_empty() {
        r.send(&json!({"t": "model"}).to_string(), 0, Role::Look);
    }
    ok(json!({"missing": miss}))
}
async fn put_mesh(
    State(w): S,
    Path((d, m)): Path<(String, String)>,
    h: HeaderMap,
    b: Bytes,
) -> Res {
    let (r, _) = w.room(&d, &h, Role::Edit)?;
    heavy(move || r.back.put_mesh(&m, &b)).await?.map_err(bad)?;
    ok(json!({"ok": true}))
}

async fn links(State(w): S, Path(d): Path<String>, h: HeaderMap) -> Res {
    let (r, _) = w.room(&d, &h, Role::Owner)?;
    let a = r.access.lock().clone();
    let m: Vec<Value> = a.members.iter().map(|(u, role)| json!({"user": u, "name": w.rooms.accounts.as_ref().map_or(u.clone(), |a| a.name_of(u)), "role": role})).collect();
    ok(json!({"links": a.links, "members": m, "people": r.people()}))
}
async fn add_link(State(w): S, Path(d): Path<String>, h: HeaderMap, b: Bytes) -> Res {
    let (r, _) = w.room(&d, &h, Role::Owner)?;
    let v = body(&b)?;
    let role = Role::parse(v["role"].as_str().unwrap_or("view")).map_err(bad)?;
    let (n, days) = (
        v["name"].as_str().unwrap_or("").to_string(),
        v["days"].as_f64(),
    );
    let l = r
        .change(|a| {
            if n.is_empty() && days.is_none() {
                a.plain(role)
            } else {
                a.add(role, &n, days)
            }
        })
        .map_err(bad)?;
    ok(json!(l))
}
async fn del_link(State(w): S, Path((d, id)): Path<(String, String)>, h: HeaderMap) -> Res {
    let (r, _) = w.room(&d, &h, Role::Owner)?;
    let left = r.access.lock().clone();
    if left.members.values().all(|m| *m != Role::Owner)
        && left
            .links
            .iter()
            .filter(|l| l.role == Role::Owner && l.id != id)
            .count()
            == 0
    {
        return Err(bad(
            "this is the last link of an owner: without it nobody could manage the document",
        ));
    }
    r.change(|a| a.links.retain(|l| l.id != id)).map_err(bad)?;
    ok(json!({"ok": true}))
}
async fn put_member(State(w): S, Path(d): Path<String>, h: HeaderMap, b: Bytes) -> Res {
    let (r, _) = w.room(&d, &h, Role::Owner)?;
    let v = body(&b)?;
    let a = w
        .rooms
        .accounts
        .as_ref()
        .ok_or_else(|| bad("there are no accounts here: send a link instead"))?;
    let n = v["user"].as_str().unwrap_or("");
    let (id, _) = a
        .find(n)
        .ok_or_else(|| bad(format!("nobody is called '{n}' on this server")))?;
    let role = v["role"]
        .as_str()
        .map(Role::parse)
        .transpose()
        .map_err(bad)?;
    let others = r
        .access
        .lock()
        .members
        .iter()
        .any(|(u, m)| *u != id && *m == Role::Owner)
        || r.access.lock().links.iter().any(|l| l.role == Role::Owner);
    if role != Some(Role::Owner) && !others {
        return Err(bad("a document needs an owner"));
    }
    r.change(|a| match role {
        Some(x) => drop(a.members.insert(id, x)),
        None => drop(a.members.remove(&id)),
    })
    .map_err(bad)?;
    ok(json!({"ok": true}))
}
async fn del_doc(State(w): S, Path(d): Path<String>, h: HeaderMap) -> Res {
    w.room(&d, &h, Role::Owner)?;
    let w2 = w.clone();
    heavy(move || w2.rooms.delete(&d)).await?.map_err(bad)?;
    ok(json!({"ok": true}))
}

async fn comments(State(w): S, Path(d): Path<String>, h: HeaderMap) -> Res {
    let (r, _) = w.room(&d, &h, Role::View)?;
    ok(json!({"comments": r.with(|s| s.view().comments)}))
}
async fn comment(State(w): S, Path(d): Path<String>, h: HeaderMap, b: Bytes) -> Res {
    let (r, _) = w.room(&d, &h, Role::Comment)?;
    let v = body(&b)?;
    let text: String = v["text"]
        .as_str()
        .unwrap_or("")
        .chars()
        .take(4000)
        .collect();
    if text.trim().is_empty() {
        return Err(bad("the comment is empty"));
    }
    let who = match &w.pass(&h).user {
        Some(u) => w
            .rooms
            .accounts
            .as_ref()
            .map_or(u.clone(), |a| a.name_of(u)),
        None => v["name"]
            .as_str()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or("guest")
            .chars()
            .take(60)
            .collect(),
    };
    let id = format!("note{}", secret(10));
    let t = now_ms();
    let ops: Vec<Op> = [
        ("kind", json!("comment")),
        ("text", json!(text)),
        ("by", json!(who)),
        ("time", json!(t)),
        ("at", v["at"].clone()),
        ("on", v["on"].clone()),
    ]
    .into_iter()
    .filter(|x| !x.1.is_null())
    .map(|(k, v)| Op {
        o: id.clone(),
        k: k.into(),
        v,
        t: Stamp(t * 1000, "web".into()),
    })
    .collect();
    let m = json!({"t": "ops", "ops": ops, "blobs": {}}).to_string();
    let r2 = r.clone();
    heavy(move || r2.back.apply(&ops, vec![], &who)).await?;
    r.send(&m, 0, Role::View);
    ok(json!({"id": id}))
}

// --- accounts
async fn signup(State(w): S, b: Bytes) -> Res {
    let v = body(&b)?;
    let w2 = w.clone();
    let g = move |k: &str| v[k].as_str().unwrap_or("").to_string();
    let t = heavy(move || {
        w2.rooms
            .accounts
            .as_ref()
            .ok_or("this computer has no accounts".to_string())?
            .signup(&g("invite"), &g("name"), &g("password"))
    })
    .await?
    .map_err(bad)?;
    ok(json!({"token": t}))
}
async fn login(State(w): S, b: Bytes) -> Res {
    let v = body(&b)?;
    let w2 = w.clone();
    let g = move |k: &str| v[k].as_str().unwrap_or("").to_string();
    let t = heavy(move || {
        w2.rooms
            .accounts
            .as_ref()
            .ok_or("this computer has no accounts".to_string())?
            .login(&g("name"), &g("password"))
    })
    .await?
    .map_err(|e| no(StatusCode::UNAUTHORIZED, e))?;
    ok(json!({"token": t}))
}
async fn logout(State(w): S, h: HeaderMap) -> Res {
    if let (Some(a), Some(t)) = (
        &w.rooms.accounts,
        h.get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer ")),
    ) {
        a.logout(t);
    }
    ok(json!({"ok": true}))
}
async fn me(State(w): S, h: HeaderMap) -> Res {
    let (_, u) = w.user(&h)?;
    ok(json!({"name": u.name, "admin": u.admin}))
}
async fn docs(State(w): S, h: HeaderMap) -> Res {
    let (u, _) = w.user(&h)?;
    let w2 = w.clone();
    ok(json!({"docs": heavy(move || w2.rooms.docs_of(&u)).await?}))
}
async fn people(State(w): S, h: HeaderMap) -> Res {
    let (_, u) = w.user(&h)?;
    let l = w
        .rooms
        .accounts
        .as_ref()
        .map(|a| a.list())
        .unwrap_or_default();
    ok(if u.admin {
        json!({"people": l})
    } else {
        json!({"people": l.as_array().into_iter().flatten().map(|x| json!({"name": x["name"]})).collect::<Vec<_>>()})
    })
}
async fn invite(State(w): S, h: HeaderMap, b: Bytes) -> Res {
    let (_, u) = w.user(&h)?;
    if !u.admin {
        return Err(no(
            StatusCode::FORBIDDEN,
            "only an administrator invites people",
        ));
    }
    let v = body(&b)?;
    let c = w
        .rooms
        .accounts
        .as_ref()
        .ok_or_else(|| bad("no accounts"))?
        .invite(v["admin"] == true)
        .map_err(bad)?;
    ok(json!({"code": c, "path": format!("/#join={c}")}))
}
async fn del_user(State(w): S, Path(n): Path<String>, h: HeaderMap) -> Res {
    let (me, u) = w.user(&h)?;
    let a = w
        .rooms
        .accounts
        .as_ref()
        .ok_or_else(|| bad("no accounts"))?;
    if !u.admin || a.find(&n).is_some_and(|x| x.0 == me) {
        return Err(no(
            StatusCode::FORBIDDEN,
            "only another administrator removes an account",
        ));
    }
    a.remove(&n).map_err(bad)?;
    ok(json!({"ok": true}))
}

// --- catalogue
async fn cat_index(State(w): S) -> Res {
    ok(w.catalog.as_ref().map_or_else(
        || json!({"tenon_catalog": 1, "packages": []}),
        |c| c.index(),
    ))
}
async fn cat_file(State(w): S, Path(f): Path<String>) -> Res {
    match w.catalog.as_ref().and_then(|c| c.file(&f)) {
        Some(b) => Ok(([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], b).into_response()),
        None => Err(no(StatusCode::NOT_FOUND, "no such package")),
    }
}
async fn cat_put(State(w): S, h: HeaderMap, b: Bytes) -> Res {
    let (_, u) = w.user(&h)?;
    let v = body(&b)?;
    let c = w.catalog.as_ref().ok_or_else(|| bad("no catalogue here"))?;
    ok(c.publish(&v, &u.name, u.admin).map_err(bad)?)
}
async fn cat_del(State(w): S, Path(n): Path<String>, h: HeaderMap) -> Res {
    let (_, u) = w.user(&h)?;
    w.catalog
        .as_ref()
        .ok_or_else(|| bad("no catalogue here"))?
        .remove(&n, &u.name, u.admin)
        .map_err(bad)?;
    ok(json!({"ok": true}))
}

/// The page that shows a model without a server.
pub fn standalone() -> String {
    PAGES
        .get_file("standalone.html")
        .and_then(|f| f.contents_utf8())
        .unwrap_or("")
        .into()
}

// --- pages
async fn page(State(w): S, uri: axum::http::Uri) -> Response {
    let p = uri.path().trim_start_matches('/');
    let f = if p.is_empty() {
        if w.rooms.cfg.data.is_some() {
            "home.html"
        } else {
            "lan.html"
        }
    } else if p.starts_with("v/") {
        "view.html"
    } else {
        p
    };
    let mime = match f.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        _ => "application/octet-stream",
    };
    let b: Option<Vec<u8>> = match std::env::var("TENON_WEB_DIR") {
        Ok(d) if !f.contains("..") => std::fs::read(std::path::PathBuf::from(d).join(f)).ok(),
        _ => PAGES.get_file(f).map(|f| f.contents().to_vec()),
    };
    match b {
        Some(b) => (
            [
                (header::CONTENT_TYPE, mime),
                (header::CACHE_CONTROL, "no-cache"),
                // keys are part of the address after '#': they must not travel on
                (header::REFERRER_POLICY, "no-referrer"),
                (header::CONTENT_SECURITY_POLICY, "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self' ws: wss:; frame-ancestors *"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            b,
        )
            .into_response(),
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

async fn sync(
    State(w): S,
    Path(doc): Path<String>,
    h: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let p = w.pass(&h);
    // only those who bring a key before the connection may send large messages
    let big = p.user.is_some() || !p.key.is_empty();
    let max = if big { 1 << 30 } else { 1 << 20 };
    let r = w.rooms.clone();
    ws.max_message_size(max)
        .max_frame_size(max)
        .on_upgrade(move |s| r.serve(doc, p, s))
}

pub fn routes(w: Arc<Web>) -> axum::Router {
    axum::Router::new()
        .route("/api/info", get(info))
        .route("/api/doc/{doc}", get(doc_info).delete(del_doc))
        .route("/api/doc/{doc}/scene", get(scene).put(put_scene))
        .route("/api/doc/{doc}/mesh/{hash}", get(mesh).put(put_mesh))
        .route("/api/doc/{doc}/links", get(links).post(add_link))
        .route("/api/doc/{doc}/links/{id}", delete(del_link))
        .route("/api/doc/{doc}/members", put(put_member))
        .route("/api/doc/{doc}/comments", get(comments).post(comment))
        .route("/api/signup", post(signup))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/me", get(me))
        .route("/api/docs", get(docs))
        .route("/api/people", get(people))
        .route("/api/people/{name}", delete(del_user))
        .route("/api/invite", post(invite))
        .route("/catalog/index.json", get(cat_index))
        .route("/catalog/{file}", get(cat_file).delete(cat_del))
        .route("/catalog", post(cat_put))
        .route("/sync/{doc}", get(sync))
        .fallback(get(page))
        .layer(axum::extract::DefaultBodyLimit::max(200 << 20))
        .with_state(w)
}

/// The server: rooms, accounts, web view and catalogue over one folder.
pub async fn serve(addr: &str, cfg: crate::room::Config) -> Result<(), String> {
    let dir = cfg.data.clone().ok_or("a server needs a folder")?;
    crate::room::data_dir_ok(&dir)?;
    let open = cfg.open;
    let rooms = Rooms::new(cfg, Box::new(|_| {}));
    let l = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| format!("{addr}: {e}"))?;
    let a = l.local_addr().map_err(|e| e.to_string())?;
    println!("Tenon server on http://{a}, data in {}", dir.display());
    if open {
        println!("Anybody who reaches it may put documents here (--open).");
    }
    if let Some(x) = rooms.accounts.as_ref().filter(|x| x.is_empty()) {
        println!("There are no accounts yet. Create the first one, an administrator, with this address within a week:\n  http://{a}/#join={}", x.invite(true)?);
    }
    let w = Arc::new(Web {
        rooms: rooms.clone(),
        catalog: Some(Catalog::open(&dir)),
    });
    let r2 = rooms.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            let r = r2.clone();
            let _ = tokio::task::spawn_blocking(move || r.flush()).await;
        }
    });
    let end = async {
        #[cfg(unix)]
        {
            let mut t = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .expect("signals");
            tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = t.recv() => {} }
        }
        #[cfg(not(unix))]
        let _ = tokio::signal::ctrl_c().await;
    };
    tokio::select! {
        r = axum::serve(l, routes(w)) => r.map_err(|e| e.to_string())?,
        _ = end => {}
    }
    rooms.flush();
    Ok(())
}
