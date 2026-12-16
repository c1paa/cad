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

/// Tool groups. A client asks for some of them with a profile; the others stay one step away behind `more`.
pub const PROFILES: &[(&str, &[&str])] = &[
    ("model", &["guide", "doc_list", "doc_new", "doc_open", "params_set", "describe", "sketch", "feature_types", "feature_add", "feature_edit", "feature_delete", "find_geometry", "measure", "check", "require", "query", "undo", "batch", "script", "export_file"]),
    ("assembly", &["component_add", "component_edit", "component_claim", "component_link", "component_split", "instance_add", "instance_edit", "instance_drag", "joint_add", "joint_edit", "configure", "variables", "reference", "bom", "doc_overview", "motion"]),
    ("sketch", &["sketch_edit", "sketch_get"]),
    ("render", &["render", "animation", "explode", "media_save"]),
    ("sheet", &["flat_pattern"]),
    ("cam", &["cam"]),
    ("strength", &["analyze", "jobs"]),
    ("drawing", &["drawing", "compare"]),
    ("team", &["share", "branch", "version", "history", "comment", "doc_save", "doc_units", "doc_close", "doc_copy", "doc_merge"]),
    ("import", &["import_file", "recognize_features", "catalog", "plugin_list", "plugin_save"]),
];
pub const DEFAULT_PROFILE: &str = "model";

/// "model,cam" into the groups it names; "all" is every group. The error lists what exists.
pub fn parse_profile(p: &str) -> Result<Vec<&'static str>, String> {
    let mut out = vec![];
    for w in p.split([',', '+', ' ']).map(str::trim).filter(|w| !w.is_empty()) {
        if w == "all" {
            return Ok(PROFILES.iter().map(|g| g.0).collect());
        }
        match PROFILES.iter().find(|g| g.0 == w) {
            Some(g) if !out.contains(&g.0) => out.push(g.0),
            Some(_) => {}
            None => return Err(format!("unknown profile '{w}'. Profiles: {}, all; combine with commas, e.g. model,cam", PROFILES.iter().map(|g| g.0).collect::<Vec<_>>().join(", "))),
        }
    }
    if out.is_empty() {
        out.push(DEFAULT_PROFILE);
    }
    Ok(out)
}

fn visible(groups: &[&str], name: &str) -> bool {
    PROFILES.iter().any(|g| groups.contains(&g.0) && g.1.contains(&name))
}

/// What the client is told when it connects. Says nothing about tools it does not have in its list.
pub fn instructions(groups: &[&str]) -> String {
    let has = |n: &str| visible(groups, n);
    let mut t = String::from("Tenon is a parametric CAD program running on this computer. Documents hold components; a component has a history of features (sketches, extrusions, holes, fillets...) that make bodies. People may have the same document open and see every change at once.\n\
Work like this: doc_list to see what is open, doc_new or doc_open. Put important sizes into parameters with params_set. Draw with `sketch`, build with `feature_add`, use `batch` to do several steps in one call. Every result returns references of the new faces (f3.end, f3.e2); use them, or selectors like {\"edges\":{\"parallel\":\"Z\"}}, in later features. Lengths are millimetres, angles degrees; strings such as \"width/2 + 3\" or \"1 in\" are expressions.\n\
Save tokens: `describe` tells in words what a part is, with holes, faces, positions and references, and `section` in it gives exact outlines. ");
    t += if has("render") { "It costs a third of a picture. Use `render` when looks matter or a shape stays unclear.\n" } else { "It costs a fraction of a picture. For a picture use `more` with tool render.\n" };
    t += "Check what you built against what was asked, not only that it built: first write the asked sizes, holes, mass or walls as requirements with `require` (\"size_max <= 80\", \"holes(6.6) == 4\", \"wall >= 1.5\", \"mass < 120\"); they are re-checked after every change and people see them. `query` measures walls, gaps between parts and overhangs. Run `check` before you finish: it fails while a requirement fails.\n";
    if has("component_add") {
        t += "Assemblies: components are parts, instances place them, joints connect them. Standard parts (screws, nuts, bearings, gears, profiles) come from plugin_list via component_add. Several agents can work at the same time on different components: claim yours with component_claim.\n";
    } else {
        t += "Assemblies with several parts and joints, rendering, sheet metal, milling, strength, drawings, sharing and import are one step away: `more`.\n";
    }
    t + "Read guide('start') for more."
}

/// JSON in fewer words: no quotes and braces where none are needed, lists of like things as tables.
pub fn terse(v: &Value) -> String {
    fn word(v: &Value) -> String {
        match v {
            Value::String(s) if s.is_empty() => "\"\"".into(),
            Value::String(s) if s.contains(['\n', '|']) => serde_json::to_string(s).unwrap_or_default(),
            Value::String(s) => s.clone(),
            Value::Number(n) => n.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 1e15).map_or_else(|| n.to_string(), |f| format!("{}", f as i64)),
            Value::Array(a) => format!("[{}]", a.iter().map(word).collect::<Vec<_>>().join(",")),
            Value::Object(o) => format!("{{{}}}", o.iter().filter(|x| !x.1.is_null()).map(|(k, v)| format!("{k}:{}", word(v))).collect::<Vec<_>>().join(" ")),
            Value::Null => "-".into(),
            v => v.to_string(),
        }
    }
    let flat = |v: &Value| match v {
        Value::Array(a) => a.iter().all(|x| !x.is_object() && !x.is_array()) || (a.len() < 5 && a.iter().all(|x| x.as_array().is_some_and(|a| a.iter().all(|y| y.is_number())))),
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
                a.iter().filter_map(|r| r.as_object()).for_each(|r| r.iter().filter(|c| !c.1.is_null()).for_each(|(c, _)| if !cols.contains(&c) { cols.push(c) }));
                if a.len() > 1 && cols.len() <= 9 && a.iter().all(|r| r.as_object().is_some_and(|r| r.values().all(flat))) {
                    // what is the same everywhere is said once
                    let same: Vec<&String> = if a.len() > 3 { cols.iter().copied().filter(|c| !a[0][c.as_str()].is_null() && a.iter().all(|r| r[c.as_str()] == a[0][c.as_str()])).collect() } else { vec![] };
                    cols.retain(|c| !same.contains(c));
                    let all = same.iter().map(|c| format!("{c} {}", word(&a[0][c.as_str()]))).collect::<Vec<_>>().join(", ");
                    *out += &format!("{pad}{k} ({}{}): {}\n", a.len(), if all.is_empty() { String::new() } else { format!(", all {all}") }, cols.iter().map(|c| c.as_str()).collect::<Vec<_>>().join(" | "));
                    for r in a {
                        *out += &format!("{pad} {}\n", cols.iter().map(|c| word(&r[c.as_str()])).collect::<Vec<_>>().join(" | "));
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
pub struct Sessions(pub Mutex<HashMap<String, Arc<Session>>>, pub Mutex<HashMap<String, Vec<&'static str>>>);

impl Sessions {
    pub fn get(&self, id: &str, name: &str) -> Arc<Session> {
        self.0.lock().entry(id.to_string()).or_insert_with(|| Session::new(name)).clone()
    }
    /// The tool groups this session asked for when it connected.
    pub fn groups(&self, id: &str) -> Vec<&'static str> {
        self.1.lock().get(id).cloned().unwrap_or_else(|| vec![DEFAULT_PROFILE])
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

/// Calls that may take long: a client can run them as tasks and fetch the result later.
const LONG: &[&str] = &["analyze", "import_file", "export_file", "cam", "batch", "script"];

fn entry(t: &tools::Tool) -> Value {
    // only what differs from what a client assumes goes into the list
    let mut v = json!({"name": t.name, "description": t.doc, "inputSchema": tools::schema(t), "annotations": if t.read { json!({"readOnlyHint": true}) } else { json!({"destructiveHint": false, "openWorldHint": false}) }});
    if LONG.contains(&t.name) {
        v["execution"] = json!({"taskSupport": "optional"});
    }
    v
}
pub fn all_tools() -> Vec<Value> {
    tools::all().into_iter().map(entry).collect()
}
/// The list a client with this profile sees: its groups in full, everything else behind `more`.
pub fn tool_list(groups: &[&str]) -> Vec<Value> {
    let (core, rest): (Vec<_>, Vec<_>) = tools::all().into_iter().partition(|t| visible(groups, t.name));
    let mut l: Vec<Value> = PROFILES.iter().filter(|g| groups.contains(&g.0)).flat_map(|g| g.1.iter()).filter_map(|n| core.iter().find(|t| t.name == *n)).map(|t| entry(t)).collect();
    if rest.is_empty() {
        return l;
    }
    // names only: `more` with just 'tool' explains one
    let mut lines: Vec<String> = vec![];
    for g in PROFILES.iter().filter(|g| !groups.contains(&g.0)) {
        let n: Vec<&str> = g.1.iter().copied().filter(|n| rest.iter().any(|t| t.name == *n)).collect();
        if !n.is_empty() {
            lines.push(format!("{}: {}", g.0, n.join(" ")));
        }
    }
    let other: Vec<&str> = rest.iter().map(|t| t.name).filter(|n| !PROFILES.iter().any(|g| g.1.contains(n))).collect();
    if !other.is_empty() {
        lines.push(format!("other: {}", other.join(" ")));
    }
    l.push(json!({"name": "more", "description": format!("Runs a tool that is not in the list. With only 'tool' it explains the arguments. Tools:\n{}", lines.join("\n")), "inputSchema": {"type": "object", "properties": {"tool": {"type": "string"}, "args": {"type": "object", "description": "arguments of that tool"}}, "required": ["tool"]}, "annotations": {"destructiveHint": false, "openWorldHint": false}, "execution": {"taskSupport": "optional"}}));
    l
}

/// In a batch only the last step tells everything; the ones before say what is needed to go on.
fn brief(v: &mut Value) {
    if let Some(l) = v["steps"].as_array_mut() {
        let n = l.len();
        for s in l.iter_mut().take(n.saturating_sub(1)) {
            if let Some(r) = s["result"].as_object_mut() {
                for k in ["new_faces", "more_faces", "regions", "entities", "bodies", "instances", "joints", "params"] {
                    r.shift_remove(k);
                }
            }
        }
    }
}

/// One tool call, answered as the protocol wants it: text, pictures, and whether it is an error.
fn call<'a>(e: &Arc<Engine>, s: &Arc<Session>, name: &'a str, args: &'a Value) -> Value {
    let (mut n, mut args) = (name, args);
    if n == "more" {
        n = args["tool"].as_str().unwrap_or("");
        args = &args["args"];
        if let (true, Some(t)) = (args.is_null(), tools::all().into_iter().find(|t| t.name == n)) {
            let sc = tools::schema(t);
            let all_optional = t.required.is_empty() && t.read;
            if !all_optional {
                let l: Vec<String> = sc["properties"].as_object().into_iter().flatten().map(|(k, v)| format!("{k}{}: {}{}", if t.required.contains(&k.as_str()) { " (required)" } else { "" }, v["description"].as_str().unwrap_or(v["type"].as_str().unwrap_or("")), v["enum"].as_array().map_or(String::new(), |e| format!(" [{}]", e.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", "))))).collect();
                return json!({"content": [{"type": "text", "text": format!("{}: {}\n{}", t.name, t.doc, l.join("\n"))}], "isError": false});
            }
        }
    }
    match tools::call(e, s, n, args) {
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
            json!({"content": c, "isError": false})
        }
        Err(e) => json!({"content": [{"type": "text", "text": format!("Error: {e}")}], "isError": true}),
    }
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
            let profile = p["_profile"].as_str().map(String::from).or_else(|| std::env::var("TENON_MCP_PROFILE").ok()).or_else(|| std::env::var("TENON_MCP_ALL").ok().map(|_| "all".into())).unwrap_or_default();
            let groups = match parse_profile(&profile) {
                Ok(g) => g,
                Err(e) => return fail(-32602, e),
            };
            ss.1.lock().insert(sid.to_string(), groups.clone());
            // the client's version when we speak it, otherwise the newest we do; the client then decides
            let v = p["protocolVersion"].as_str().filter(|v| VERSIONS.contains(v)).unwrap_or(VERSIONS[0]);
            ok(json!({"protocolVersion": v, "capabilities": {"tools": {"listChanged": false}, "resources": {}, "prompts": {}, "tasks": {"list": {}, "cancel": {}, "requests": {"tools": {"call": {}}}}}, "serverInfo": {"name": "tenon", "title": "Tenon CAD", "version": env!("CARGO_PKG_VERSION")}, "instructions": instructions(&groups)}))
        }
        "ping" => ok(json!({})),
        "tools/list" => ok(json!({"tools": tool_list(&ss.groups(sid))})),
        "resources/list" => ok(json!({"resources": []})),
        "resources/templates/list" => ok(json!({"resourceTemplates": []})),
        "prompts/list" => ok(json!({"prompts": []})),
        "tools/call" => {
            let s = ss.get(sid, "agent");
            let (name, args) = (p["name"].as_str().unwrap_or("").to_string(), p["arguments"].clone());
            // run as a task: answered at once, the result is fetched with tasks/result
            if p["task"].is_object() {
                let e = e.clone();
                let t = tenon_core::tasks::spawn(p["task"]["ttl"].as_u64(), move || {
                    let r = call(&e, &s, &name, &args);
                    let bad = r["isError"] == true;
                    (r, bad)
                });
                return ok(json!({"task": t}));
            }
            ok(call(e, &s, &name, &args))
        }
        "tasks/get" => match tenon_core::tasks::get(p["taskId"].as_str().unwrap_or("")) {
            Ok(v) => ok(v),
            Err(t) => fail(-32602, t),
        },
        "tasks/result" => {
            let tid = p["taskId"].as_str().unwrap_or("");
            match tenon_core::tasks::result(tid) {
                Ok(mut v) => {
                    v["_meta"] = json!({"io.modelcontextprotocol/related-task": {"taskId": tid}});
                    ok(v)
                }
                Err(t) => fail(-32602, t),
            }
        }
        "tasks/list" => ok(tenon_core::tasks::list()),
        "tasks/cancel" => match tenon_core::tasks::cancel(p["taskId"].as_str().unwrap_or("")) {
            Ok(v) => ok(v),
            Err(t) => fail(-32602, t),
        },
        _ => fail(-32601, format!("unknown method '{method}'")),
    }
}

/// Bridges stdin and stdout to the server, starting one in the background when none is running.
pub fn stdio(name: Option<String>, profile: Option<String>) {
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
            if let Some(n) = &profile {
                m["params"]["_profile"] = json!(n);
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_texts() {
        let v = json!({"id": "f1", "size": [1.0, 2.5, 3.0], "none": null, "faces": [{"ref": "f1.end", "center": [0.0, 0.0, 6.0]}, {"ref": "f1.e2", "r": 4.0}], "deep": {"a": {"b": {"c": 1}}}});
        assert_eq!(terse(&v), "id: f1\nsize: [1,2.5,3]\nfaces (2): ref | center | r\n f1.end | [0,0,6] | -\n f1.e2 | - | 4\ndeep:\n a:\n  b: {c:1}");
        assert!(terse(&json!({"l": [{"a": {"b": [{"c": 1}]}}]})).contains("- a:"));
    }
    /// Tokens an agent pays at the start of every session, about a quarter of the characters.
    fn size(groups: &[&str]) -> usize {
        serde_json::to_string(&tool_list(groups)).unwrap().len() + instructions(groups).len()
    }
    #[test]
    fn profiles_cover_every_tool_once() {
        let names: Vec<&str> = tools::all().into_iter().map(|t| t.name).collect();
        for g in PROFILES {
            for n in g.1 {
                assert!(names.contains(n), "profile {} lists {n}, which does not exist", g.0);
            }
        }
        let every = PROFILES.iter().map(|g| g.0).collect::<Vec<_>>();
        for n in &names {
            assert_eq!(PROFILES.iter().filter(|g| g.1.contains(n)).count(), 1, "{n} must be in exactly one profile");
        }
        // every client reaches every tool, in the list or behind `more`
        for groups in [vec!["model"], vec!["model", "assembly"], vec!["cam"], every.clone()] {
            let l = tool_list(&groups);
            let shown = l.iter().filter(|t| t["name"] != "more").count();
            let behind: usize = l.iter().find(|t| t["name"] == "more").map_or(0, |m| m["description"].as_str().unwrap().lines().skip(1).map(|x| x.split_whitespace().count() - 1).sum());
            assert_eq!(shown + behind, names.len(), "{groups:?}");
        }
        assert!(parse_profile("model,nonsense").is_err());
        assert_eq!(parse_profile("").unwrap(), vec!["model"]);
    }
    #[test]
    fn the_list_is_short() {
        let model = size(&["model"]);
        println!("model profile: {model} characters, all: {}", size(&PROFILES.iter().map(|g| g.0).collect::<Vec<_>>()));
        assert!(model < 17_500, "the model profile grew to {model} characters");
        let both = size(&["model", "assembly"]);
        assert!(both < 35_000, "model and assembly grew to {both} characters");
        // 61 000 since component_split (decisions/0064)
        let n = serde_json::to_string(&all_tools()).unwrap().len(); assert!(n < 61_000, "all tools: {n}");
    }
}
