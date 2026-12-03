//! Model Context Protocol: JSON-RPC over HTTP in the server, and a stdio bridge for clients that start a process.
use base64::Engine as _;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::Arc;
use tenon_core::engine::Engine;
use tenon_core::tools::{self, Session};

pub const INSTRUCTIONS: &str = "Tenon is a parametric CAD program running on this computer. Documents hold components; a component has a history of features (sketches, extrusions, holes, fillets...) that make bodies; assemblies place instances of components and connect them with joints. People may have the same document open and see every change at once.\n\
Work like this: doc_list to see what is open, doc_new or doc_open. Put important sizes into parameters with params_set. Draw with `sketch`, build with `feature_add`, use `batch` to do several steps in one call. Every result returns references of the new faces (f3.end, f3.e2); use them, or selectors like {\"edges\":{\"parallel\":\"Z\"}}, in later features. Look at the model with `render` (labels: \"faces\" shows the references) after important steps, and run `check` before you finish. Lengths are millimetres, angles degrees; strings such as \"width/2 + 3\" or \"1 in\" are expressions.\n\
Standard parts (screws, nuts, bearings, gears, profiles) come from plugin_list via component_add. Several agents can work at the same time on different components: claim yours with component_claim. Read guide('start') for more, guide('plugins') to write your own features.";

#[derive(Default)]
pub struct Sessions(pub Mutex<HashMap<String, Arc<Session>>>);

impl Sessions {
    pub fn get(&self, id: &str, name: &str) -> Arc<Session> {
        self.0.lock().entry(id.to_string()).or_insert_with(|| Session::new(name)).clone()
    }
    /// A readable name that no other session has.
    pub fn unique(&self, want: &str) -> String {
        let m = self.0.lock();
        let taken = |n: &str| m.values().any(|s| s.agent == n);
        if !taken(want) {
            return want.into();
        }
        (2..).map(|i| format!("{want}-{i}")).find(|n| !taken(n)).unwrap()
    }
}

pub fn tool_list() -> Vec<Value> {
    tools::all()
        .into_iter()
        .map(|t| json!({"name": t.name, "description": t.doc, "inputSchema": tools::schema(t), "annotations": {"title": t.name.replace('_', " "), "readOnlyHint": t.read, "destructiveHint": false, "openWorldHint": false}}))
        .collect()
}

/// Handles one JSON-RPC message. Returns None for notifications.
pub fn handle(e: &Arc<Engine>, ss: &Sessions, sid: &str, m: &Value) -> Option<Value> {
    let id = m.get("id").cloned();
    let method = m["method"].as_str().unwrap_or("");
    let p = &m["params"];
    let ok = |r: Value| Some(json!({"jsonrpc": "2.0", "id": id, "result": r}));
    let fail = |c: i32, t: String| Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": c, "message": t}}));
    if id.is_none() {
        return None;
    }
    match method {
        "initialize" => {
            let want = std::env::var("TENON_AGENT").ok().or_else(|| p["_agent"].as_str().map(String::from)).unwrap_or_else(|| p["clientInfo"]["name"].as_str().unwrap_or("agent").to_string());
            let name = ss.unique(&want);
            ss.get(sid, &name);
            let v = p["protocolVersion"].as_str().unwrap_or("2025-06-18");
            ok(json!({"protocolVersion": v, "capabilities": {"tools": {"listChanged": false}, "resources": {}, "prompts": {}}, "serverInfo": {"name": "tenon", "title": "Tenon CAD", "version": env!("CARGO_PKG_VERSION")}, "instructions": INSTRUCTIONS}))
        }
        "ping" => ok(json!({})),
        "tools/list" => ok(json!({"tools": tool_list()})),
        "resources/list" => ok(json!({"resources": []})),
        "resources/templates/list" => ok(json!({"resourceTemplates": []})),
        "prompts/list" => ok(json!({"prompts": []})),
        "tools/call" => {
            let s = ss.get(sid, "agent");
            let n = p["name"].as_str().unwrap_or("");
            match tools::call(e, &s, n, &p["arguments"]) {
                Ok(r) => {
                    let mut c = vec![];
                    // long texts read better raw than as escaped JSON
                    let mut v = r.value;
                    if n == "guide" {
                        let t = v["text"].take();
                        v.as_object_mut().unwrap().shift_remove("text");
                        c.push(json!({"type": "text", "text": t}));
                    }
                    c.push(json!({"type": "text", "text": v.to_string()}));
                    c.extend(r.images.iter().map(|i| json!({"type": "image", "mimeType": "image/png", "data": base64::engine::general_purpose::STANDARD.encode(i)})));
                    ok(json!({"content": c, "isError": false}))
                }
                Err(e) => ok(json!({"content": [{"type": "text", "text": format!("Error: {e}")}], "isError": true})),
            }
        }
        _ => fail(-32601, format!("unknown method '{method}'")),
    }
}

/// Bridges stdin and stdout to the server, starting one in the background when none is running.
pub fn stdio(name: Option<String>) {
    let sid = tenon_core::doc::rand_id(16);
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let mut jobs = vec![];
    for l in std::io::stdin().lock().lines() {
        let Ok(l) = l else { break };
        if l.trim().is_empty() {
            continue;
        }
        let Ok(mut m) = serde_json::from_str::<Value>(&l) else { continue };
        if m["method"] == "initialize" {
            if let Some(n) = &name {
                m["params"]["_agent"] = json!(n);
            }
        }
        let (out, sid) = (out.clone(), sid.clone());
        let first = m["method"] == "initialize";
        let job = move || {
            let r = crate::client::post("/mcp", &m, &[("mcp-session-id", &sid)]);
            let v = match r {
                Ok(v) if v.is_null() => return,
                Ok(v) => v,
                Err(e) if m.get("id").is_some() => json!({"jsonrpc": "2.0", "id": m["id"], "error": {"code": -32000, "message": format!("Tenon is not reachable: {e}")}}),
                Err(_) => return,
            };
            let mut o = out.lock();
            let _ = writeln!(o, "{v}");
            let _ = o.flush();
        };
        if first {
            job();
        } else {
            jobs.push(std::thread::spawn(job)); // calls of one agent may overlap too
            jobs.retain(|j: &std::thread::JoinHandle<()>| !j.is_finished());
        }
    }
    jobs.into_iter().for_each(|j| drop(j.join()));
}
