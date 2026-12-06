//! Model Context Protocol: JSON-RPC over HTTP in the server, and a stdio bridge for clients that start a process.
use base64::Engine as _;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::Arc;
use tenon_core::engine::Engine;
use tenon_core::tools::{self, Session};

/// Protocol versions this server speaks, newest first.
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

pub const INSTRUCTIONS: &str = "Tenon is a parametric CAD program running on this computer. Documents hold components; a component has a history of features (sketches, extrusions, holes, fillets...) that make bodies; assemblies place instances of components and connect them with joints. People may have the same document open and see every change at once.\n\
Work like this: doc_list to see what is open, doc_new or doc_open. Put important sizes into parameters with params_set. Draw with `sketch`, build with `feature_add`, use `batch` to do several steps in one call. Every result returns references of the new faces (f3.end, f3.e2); use them, or selectors like {\"edges\":{\"parallel\":\"Z\"}}, in later features. Lengths are millimetres, angles degrees; strings such as \"width/2 + 3\" or \"1 in\" are expressions.\n\
Save tokens: `describe` tells in words what a part or an assembly is, with holes, faces, positions and references, and `section` in it gives exact outlines. It costs a third of a picture. Use `render` when looks matter or a shape stays unclear.\n\
Check what you built against what was asked, not only that it built: first write the asked sizes, holes, mass or walls as requirements with `require` (\"size_max <= 80\", \"holes(6.6) == 4\", \"wall >= 1.5\", \"mass < 120\"); they are re-checked after every change and people see them. `query` measures walls, gaps between parts and overhangs. Run `check` before you finish: it fails while a requirement fails.\n\
Standard parts (screws, nuts, bearings, gears, profiles) come from plugin_list via component_add. Several agents can work at the same time on different components: claim yours with component_claim. Tools that are needed less often are behind `more`. Read guide('start') for more.";

/// Listed for every client. The others are one step away, so that the list stays short.
const CORE: &[&str] = &[
    "guide",
    "doc_list",
    "doc_new",
    "doc_open",
    "params_set",
    "describe",
    "sketch",
    "feature_types",
    "feature_add",
    "feature_edit",
    "feature_delete",
    "component_add",
    "instance_add",
    "joint_add",
    "find_geometry",
    "measure",
    "render",
    "check",
    "require",
    "query",
    "undo",
    "batch",
    "script",
    "export_file",
];

/// JSON in fewer words: no quotes and braces where none are needed, lists of like things as tables.
pub fn terse(v: &Value) -> String {
    fn word(v: &Value) -> String {
        match v {
            Value::String(s) if s.is_empty() => "\"\"".into(),
            Value::String(s) if s.contains(['\n', '|']) => {
                serde_json::to_string(s).unwrap_or_default()
            }
            Value::String(s) => s.clone(),
            Value::Number(n) => n
                .as_f64()
                .filter(|f| f.fract() == 0.0 && f.abs() < 1e15)
                .map_or_else(|| n.to_string(), |f| format!("{}", f as i64)),
            Value::Array(a) => format!("[{}]", a.iter().map(word).collect::<Vec<_>>().join(",")),
            Value::Object(o) => format!(
                "{{{}}}",
                o.iter()
                    .filter(|x| !x.1.is_null())
                    .map(|(k, v)| format!("{k}:{}", word(v)))
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
            Value::Null => "-".into(),
            v => v.to_string(),
        }
    }
    let flat = |v: &Value| match v {
        Value::Array(a) => {
            a.iter().all(|x| !x.is_object() && !x.is_array())
                || (a.len() < 5
                    && a.iter().all(|x| {
                        x.as_array()
                            .is_some_and(|a| a.iter().all(|y| y.is_number()))
                    }))
        }
        Value::Object(o) => o.len() <= 4 && o.values().all(|x| !x.is_object() && !x.is_array()),
        _ => true,
    };
    fn go(v: &Value, ind: usize, out: &mut String, flat: &dyn Fn(&Value) -> bool) {
        let pad = " ".repeat(ind);
        let Some(o) = v.as_object() else {
            *out += &format!("{pad}{}\n", word(v));
            return;
        };
        for (k, x) in o.iter().filter(|x| !x.1.is_null()) {
            if flat(x) {
                *out += &format!("{pad}{k}: {}\n", word(x));
            } else if let Some(a) = x.as_array() {
                let mut cols: Vec<&String> = vec![];
                a.iter().filter_map(|r| r.as_object()).for_each(|r| {
                    r.iter().filter(|c| !c.1.is_null()).for_each(|(c, _)| {
                        if !cols.contains(&c) {
                            cols.push(c)
                        }
                    })
                });
                if a.len() > 1
                    && cols.len() <= 9
                    && a.iter()
                        .all(|r| r.as_object().is_some_and(|r| r.values().all(flat)))
                {
                    // what is the same everywhere is said once
                    let same: Vec<&String> = if a.len() > 3 {
                        cols.iter()
                            .copied()
                            .filter(|c| {
                                !a[0][c.as_str()].is_null()
                                    && a.iter().all(|r| r[c.as_str()] == a[0][c.as_str()])
                            })
                            .collect()
                    } else {
                        vec![]
                    };
                    cols.retain(|c| !same.contains(c));
                    let all = same
                        .iter()
                        .map(|c| format!("{c} {}", word(&a[0][c.as_str()])))
                        .collect::<Vec<_>>()
                        .join(", ");
                    *out += &format!(
                        "{pad}{k} ({}{}): {}\n",
                        a.len(),
                        if all.is_empty() {
                            String::new()
                        } else {
                            format!(", all {all}")
                        },
                        cols.iter()
                            .map(|c| c.as_str())
                            .collect::<Vec<_>>()
                            .join(" | ")
                    );
                    for r in a {
                        *out += &format!(
                            "{pad} {}\n",
                            cols.iter()
                                .map(|c| word(&r[c.as_str()]))
                                .collect::<Vec<_>>()
                                .join(" | ")
                        );
                    }
                } else {
                    *out += &format!("{pad}{k}:\n");
                    for r in a {
                        let mut t = String::new();
                        go(r, ind + 2, &mut t, flat);
                        t.replace_range(ind..ind + 2, "- ");
                        *out += &t;
                    }
                }
            } else {
                *out += &format!("{pad}{k}:\n");
                go(x, ind + 1, out, flat);
            }
        }
    }
    let mut out = String::new();
    go(v, 0, &mut out, &flat);
    out.trim_end().to_string()
}

#[derive(Default)]
pub struct Sessions(pub Mutex<HashMap<String, Arc<Session>>>);

impl Sessions {
    pub fn get(&self, id: &str, name: &str) -> Arc<Session> {
        self.0
            .lock()
            .entry(id.to_string())
            .or_insert_with(|| Session::new(name))
            .clone()
    }
    /// A readable name that no other session has.
    pub fn unique(&self, want: &str) -> String {
        let m = self.0.lock();
        let taken = |n: &str| m.values().any(|s| s.agent == n);
        if !taken(want) {
            return want.into();
        }
        (2..)
            .map(|i| format!("{want}-{i}"))
            .find(|n| !taken(n))
            .unwrap()
    }
}

fn entry(t: &tools::Tool) -> Value {
    json!({"name": t.name, "description": t.doc, "inputSchema": tools::schema(t), "annotations": {"title": t.name.replace('_', " "), "readOnlyHint": t.read, "destructiveHint": false, "openWorldHint": false}})
}
pub fn all_tools() -> Vec<Value> {
    tools::all().into_iter().map(entry).collect()
}
pub fn tool_list() -> Vec<Value> {
    if std::env::var("TENON_MCP_ALL").is_ok() {
        return all_tools();
    }
    let (core, rest): (Vec<_>, Vec<_>) = tools::all()
        .into_iter()
        .partition(|t| CORE.contains(&t.name));
    let mut l: Vec<Value> = CORE
        .iter()
        .filter_map(|n| core.iter().find(|t| t.name == *n))
        .map(|t| entry(t))
        .collect();
    let short = |d: &str| d.split(['.', ':']).next().unwrap_or("").to_string();
    let names = rest
        .iter()
        .map(|t| format!("{}: {}", t.name, short(t.doc)))
        .collect::<Vec<_>>()
        .join("\n");
    l.push(json!({"name": "more", "description": format!("Runs one of the less used tools. With only 'tool' it explains the arguments. Available:\n{names}"), "inputSchema": {"type": "object", "properties": {"tool": {"type": "string", "enum": rest.iter().map(|t| t.name).collect::<Vec<_>>()}, "args": {"type": "object", "description": "arguments of that tool", "additionalProperties": true}}, "required": ["tool"], "additionalProperties": false}, "annotations": {"title": "more tools", "readOnlyHint": false, "destructiveHint": false, "openWorldHint": false}}));
    l
}

/// In a batch only the last step tells everything; the ones before say what is needed to go on.
fn brief(v: &mut Value) {
    if let Some(l) = v["steps"].as_array_mut() {
        let n = l.len();
        for s in l.iter_mut().take(n.saturating_sub(1)) {
            if let Some(r) = s["result"].as_object_mut() {
                for k in [
                    "new_faces",
                    "more_faces",
                    "regions",
                    "entities",
                    "bodies",
                    "instances",
                    "joints",
                    "params",
                ] {
                    r.shift_remove(k);
                }
            }
        }
    }
}

/// Handles one JSON-RPC message. Returns None for notifications.
pub fn handle(e: &Arc<Engine>, ss: &Sessions, sid: &str, m: &Value) -> Option<Value> {
    let id = m.get("id").cloned();
    let method = m["method"].as_str().unwrap_or("");
    let p = &m["params"];
    let ok = |r: Value| Some(json!({"jsonrpc": "2.0", "id": id, "result": r}));
    let fail = |c: i32, t: String| {
        Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": c, "message": t}}))
    };
    if id.is_none() {
        return None;
    }
    match method {
        "initialize" => {
            let want = std::env::var("TENON_AGENT")
                .ok()
                .or_else(|| p["_agent"].as_str().map(String::from))
                .unwrap_or_else(|| {
                    p["clientInfo"]["name"]
                        .as_str()
                        .unwrap_or("agent")
                        .to_string()
                });
            let name = ss.unique(&want);
            ss.get(sid, &name);
            // the client's version when we speak it, otherwise the newest we do; the client then decides
            let v = p["protocolVersion"]
                .as_str()
                .filter(|v| VERSIONS.contains(v))
                .unwrap_or(VERSIONS[0]);
            ok(
                json!({"protocolVersion": v, "capabilities": {"tools": {"listChanged": false}, "resources": {}, "prompts": {}}, "serverInfo": {"name": "tenon", "title": "Tenon CAD", "version": env!("CARGO_PKG_VERSION")}, "instructions": INSTRUCTIONS}),
            )
        }
        "ping" => ok(json!({})),
        "tools/list" => ok(json!({"tools": tool_list()})),
        "resources/list" => ok(json!({"resources": []})),
        "resources/templates/list" => ok(json!({"resourceTemplates": []})),
        "prompts/list" => ok(json!({"prompts": []})),
        "tools/call" => {
            let s = ss.get(sid, "agent");
            let (mut n, mut args) = (p["name"].as_str().unwrap_or(""), &p["arguments"]);
            if n == "more" {
                n = args["tool"].as_str().unwrap_or("");
                args = &args["args"];
                if let (true, Some(t)) = (
                    args.is_null(),
                    tools::all().into_iter().find(|t| t.name == n),
                ) {
                    let sc = tools::schema(t);
                    let all_optional = t.required.is_empty() && t.read;
                    if !all_optional {
                        let l: Vec<String> = sc["properties"]
                            .as_object()
                            .into_iter()
                            .flatten()
                            .map(|(k, v)| {
                                format!(
                                    "{k}{}: {}{}",
                                    if t.required.contains(&k.as_str()) {
                                        " (required)"
                                    } else {
                                        ""
                                    },
                                    v["description"]
                                        .as_str()
                                        .unwrap_or(v["type"].as_str().unwrap_or("")),
                                    v["enum"].as_array().map_or(String::new(), |e| format!(
                                        " [{}]",
                                        e.iter()
                                            .filter_map(|x| x.as_str())
                                            .collect::<Vec<_>>()
                                            .join(", ")
                                    ))
                                )
                            })
                            .collect();
                        return ok(
                            json!({"content": [{"type": "text", "text": format!("{}: {}\n{}", t.name, t.doc, l.join("\n"))}], "isError": false}),
                        );
                    }
                }
            }
            match tools::call(e, &s, n, args) {
                Ok(r) => {
                    let mut c = vec![];
                    // long texts read better raw than as escaped JSON
                    let mut v = r.value;
                    if v["text"].as_str().is_some_and(|t| t.contains('\n')) {
                        let t = v["text"].take();
                        v.as_object_mut().unwrap().shift_remove("text");
                        c.push(json!({"type": "text", "text": t}));
                    }
                    if !v.as_object().is_some_and(|o| o.is_empty()) {
                        if n == "batch" && args["report"] != "full" {
                            brief(&mut v);
                        }
                        c.push(json!({"type": "text", "text": if std::env::var("TENON_MCP_JSON").is_ok() { v.to_string() } else { terse(&v) }}));
                    }
                    c.extend(r.images.iter().map(|i| json!({"type": "image", "mimeType": "image/png", "data": base64::engine::general_purpose::STANDARD.encode(i)})));
                    ok(json!({"content": c, "isError": false}))
                }
                Err(e) => ok(
                    json!({"content": [{"type": "text", "text": format!("Error: {e}")}], "isError": true}),
                ),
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
        let Ok(mut m) = serde_json::from_str::<Value>(&l) else {
            continue;
        };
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
                Err(e) if m.get("id").is_some() => {
                    json!({"jsonrpc": "2.0", "id": m["id"], "error": {"code": -32000, "message": format!("Tenon is not reachable: {e}")}})
                }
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_texts() {
        let v = json!({"id": "f1", "size": [1.0, 2.5, 3.0], "none": null, "faces": [{"ref": "f1.end", "center": [0.0, 0.0, 6.0]}, {"ref": "f1.e2", "r": 4.0}], "deep": {"a": {"b": {"c": 1}}}});
        assert_eq!(terse(&v), "id: f1\nsize: [1,2.5,3]\nfaces (2): ref | center | r\n f1.end | [0,0,6] | -\n f1.e2 | - | 4\ndeep:\n a:\n  b: {c:1}");
        assert!(terse(&json!({"l": [{"a": {"b": [{"c": 1}]}}]})).contains("- a:"));
    }
    #[test]
    fn the_list_is_short_and_complete() {
        let (a, b) = (all_tools(), tool_list());
        let more = b.last().unwrap();
        assert_eq!(
            b.len() - 1
                + more["inputSchema"]["properties"]["tool"]["enum"]
                    .as_array()
                    .unwrap()
                    .len(),
            a.len()
        );
        assert!(
            serde_json::to_string(&b).unwrap().len() < 32_000,
            "{}",
            serde_json::to_string(&b).unwrap().len()
        );
    }
}
