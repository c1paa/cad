//! Catalogues of custom features: find, install and publish packages. A catalogue is an index.json with one JavaScript
//! file per package, on a Tenon server, on any web server (a git repository will do) or in a folder.
use super::*;
use sha2::Digest;
use std::time::Duration;

/// The catalogue that comes with Tenon.
pub const DEFAULT: &str = "https://raw.githubusercontent.com/c1paa/cad/main/catalog/";

fn sources_file(c: &Cx) -> std::path::PathBuf {
    c.e.dir.join("catalogs.json")
}

/// Where to look: the user's list (or the default one), and every server where somebody is signed in.
fn sources(c: &Cx) -> Vec<String> {
    let mine: Option<Vec<String>> = std::fs::read_to_string(sources_file(c))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| {
            v["sources"].as_array().map(|l| {
                l.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
        });
    let mut l = mine.unwrap_or_else(|| vec![DEFAULT.to_string()]);
    for s in servers(c) {
        let u = format!("{}/catalog/", s.0.trim_end_matches('/'));
        if !l.contains(&u) {
            l.push(u);
        }
    }
    l
}

/// Servers with a sign-in: (address, token).
fn servers(c: &Cx) -> Vec<(String, String)> {
    let v: Value = std::fs::read_to_string(c.e.dir.join("servers.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    v.as_object()
        .into_iter()
        .flatten()
        .map(|(k, x)| (k.clone(), x["token"].as_str().unwrap_or("").to_string()))
        .collect()
}

fn token_for(c: &Cx, url: &str) -> Option<String> {
    servers(c)
        .into_iter()
        .find(|(b, _)| url.starts_with(b.trim_end_matches('/')))
        .map(|x| x.1)
        .filter(|t| !t.is_empty())
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .timeout_connect(Some(Duration::from_secs(5)))
        .http_status_as_error(false)
        .build()
        .into()
}

/// Reads a file of a catalogue, from the web or from a folder.
fn fetch(c: &Cx, base: &str, file: &str) -> R<Vec<u8>> {
    if base.starts_with("http://") || base.starts_with("https://") {
        let url = format!("{}/{file}", base.trim_end_matches('/'));
        let mut q = agent().get(&url);
        if let Some(t) = token_for(c, base) {
            q = q.header("authorization", format!("Bearer {t}"));
        }
        let mut r = q.call().map_err(|e| format!("{url}: {e}"))?;
        if !r.status().is_success() {
            return Err(format!("{url}: {}", r.status()));
        }
        r.body_mut()
            .with_config()
            .limit(4 << 20)
            .read_to_vec()
            .map_err(|e| format!("{url}: {e}"))
    } else {
        let p = super::docs::expand(base.trim_start_matches("file://")).join(file);
        std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))
    }
}

fn index(c: &Cx, base: &str) -> R<Vec<Value>> {
    let v: Value = serde_json::from_slice(&fetch(c, base, "index.json")?)
        .map_err(|e| format!("{base}: the index is not JSON: {e}"))?;
    if v["tenon_catalog"].is_null() {
        return Err(format!("{base}: this is not a Tenon catalogue"));
    }
    Ok(v["packages"].as_array().cloned().unwrap_or_default())
}

fn catalog(c: &Cx, a: &Value) -> R<Reply> {
    let installed: std::collections::BTreeSet<String> =
        c.e.plugins(None)
            .into_values()
            .filter(|p| p.origin == "library")
            .map(|p| p.file.trim_end_matches(".js").to_string())
            .collect();
    match a["action"].as_str().unwrap_or("search") {
        "search" => {
            let words: Vec<String> = a["query"]
                .as_str()
                .unwrap_or("")
                .split_whitespace()
                .map(|w| w.to_lowercase())
                .collect();
            let from: Vec<String> = a["source"]
                .as_str()
                .map_or_else(|| sources(c), |s| vec![s.to_string()]);
            let mut found = vec![];
            let mut notes = vec![];
            for s in &from {
                match index(c, s) {
                    Ok(l) => {
                        for p in l {
                            let hay = format!(
                                "{} {} {} {} {}",
                                p["name"], p["label"], p["doc"], p["group"], p["features"]
                            )
                            .to_lowercase();
                            if words.iter().all(|w| hay.contains(w)) {
                                let n = p["name"].as_str().unwrap_or("").to_string();
                                found.push(json!({"name": n, "label": p["label"], "doc": p["doc"], "features": p["features"], "author": p["author"], "version": p["version"], "source": s, "installed": installed.contains(&n)}));
                            }
                        }
                    }
                    Err(e) => notes.push(e),
                }
            }
            let mut o = json!({"packages": found, "sources": from});
            if !notes.is_empty() {
                o["unreachable"] = json!(notes);
            }
            Ok(o.into())
        }
        "install" => {
            let n = a["name"].as_str().ok_or("which package? give its 'name'")?;
            let from: Vec<String> = a["source"]
                .as_str()
                .map_or_else(|| sources(c), |s| vec![s.to_string()]);
            let mut why = vec![];
            for s in &from {
                let p = match index(c, s) {
                    Ok(l) => match l.into_iter().find(|p| p["name"] == n) {
                        Some(p) => p,
                        None => continue,
                    },
                    Err(e) => {
                        why.push(e);
                        continue;
                    }
                };
                let file = p["file"]
                    .as_str()
                    .map_or_else(|| format!("{n}.js"), String::from);
                if file.contains('/') || file.contains("..") {
                    return Err(format!(
                        "{s}: the package names a file outside the catalogue"
                    ));
                }
                let src = fetch(c, s, &file)?;
                let sum: String = sha2::Sha256::digest(&src)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                if p["sha256"].as_str().is_some_and(|x| x != sum) {
                    return Err(format!("{s}{file} does not match its checksum in the index: it was changed or damaged, nothing was installed"));
                }
                let src =
                    String::from_utf8(src).map_err(|_| "the package is not text".to_string())?;
                let r = super::call(
                    c.e,
                    c.s,
                    "plugin_save",
                    &json!({"source": src, "file": n, "overwrite": true}),
                )?;
                return Ok(json!({"installed": n, "version": p["version"], "from": s, "features": r.value["saved"], "tested": r.value["tested"]}).into());
            }
            Err(if why.is_empty() {
                format!("no package '{n}' in {}", from.join(", "))
            } else {
                format!("no package '{n}' found; could not read {}", why.join("; "))
            })
        }
        "publish" => {
            let n = a["name"]
                .as_str()
                .ok_or("which package? give the 'name' of a file in your library")?;
            let path =
                c.e.dir
                    .join("plugins")
                    .join(format!("{}.js", n.trim_end_matches(".js")));
            let src =
                std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let metas = crate::plugin::describe(&src)?;
            let srv = match a["server"].as_str() {
                Some(s) => s.trim_end_matches('/').to_string(),
                None => servers(c).into_iter().next().map(|x| x.0.trim_end_matches('/').to_string()).ok_or("sign in to a Tenon server first (Share, Through a server), or give 'server'")?,
            };
            let t = token_for(c, &srv).ok_or_else(|| format!("you are not signed in to {srv}"))?;
            let m0 = metas.first().cloned().unwrap_or_default();
            let body = json!({"name": n, "label": a["label"].as_str().or(m0["label"].as_str()).unwrap_or(n), "doc": a["doc"].as_str().or(m0["doc"].as_str()).unwrap_or(""), "group": m0["group"], "license": a["license"].as_str().unwrap_or("MIT"), "features": metas.iter().map(|m| m["name"].clone()).collect::<Vec<_>>(), "source": src});
            let mut r = agent()
                .post(&format!("{srv}/catalog"))
                .header("authorization", format!("Bearer {t}"))
                .header("content-type", "application/json")
                .send(body.to_string().as_bytes())
                .map_err(|e| format!("{srv}: {e}"))?;
            let txt = r.body_mut().read_to_string().unwrap_or_default();
            if !r.status().is_success() {
                return Err(format!(
                    "{srv}: {}",
                    serde_json::from_str::<Value>(&txt)
                        .ok()
                        .and_then(|v| v["error"].as_str().map(String::from))
                        .unwrap_or(txt)
                ));
            }
            Ok(json!({"published": n, "server": srv, "entry": serde_json::from_str::<Value>(&txt).unwrap_or_default()}).into())
        }
        "sources" => {
            let mut l = std::fs::read_to_string(sources_file(c))
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .and_then(|v| v["sources"].as_array().cloned())
                .unwrap_or_else(|| vec![json!(DEFAULT)]);
            if let Some(u) = a["add"].as_str() {
                if !l.iter().any(|x| x == u) {
                    l.push(json!(u));
                }
            }
            if let Some(u) = a["remove"].as_str() {
                l.retain(|x| x != u);
            }
            if !a["add"].is_null() || !a["remove"].is_null() {
                crate::engine::write_atomic(
                    &sources_file(c),
                    json!({"sources": l}).to_string().as_bytes(),
                )?;
            }
            Ok(json!({"sources": l, "servers": servers(c).into_iter().map(|x| x.0).collect::<Vec<_>>()}).into())
        }
        x => Err(format!(
            "unknown action '{x}' (search, install, publish, sources)"
        )),
    }
}

pub static TOOLS: &[Tool] = &[Tool {
    name: "catalog", group: "automation",
    doc: "Catalogues of custom features shared by others: search them, install a package into your library (its checksum and example are checked), publish one of yours to a Tenon server where you are signed in. Sources are the Tenon catalogue, your servers and any you add: a web address or a folder with index.json.",
    props: r#"{"action":{"type":"string","enum":["search","install","publish","sources"],"description":"default search"},"query":{"type":"string","description":"search: words"},"name":{"type":"string","description":"install, publish: package name"},"source":{"type":"string","description":"only this catalogue"},"server":{"type":"string","description":"publish: server address"},"label":{"type":"string","description":"publish: title"},"doc":{"type":"string","description":"publish: what it makes"},"license":{"type":"string","description":"publish: default MIT"},"add":{"type":"string","description":"sources: add a catalogue"},"remove":{"type":"string","description":"sources: remove one"}}"#,
    required: &[], read: false, run: catalog,
}];
