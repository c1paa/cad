//! Guide, batches, scripts, plugins, sharing, recognition of features in imported solids.
use super::*;
use rquickjs::{CatchResultExt, Context, Function, Runtime};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

const GUIDE: &[(&str, &str, &str)] = &[
    (
        "start",
        "how to work here, in one page",
        include_str!("../../../../docs/guide/start.md"),
    ),
    (
        "references",
        "naming faces and edges, selectors",
        include_str!("../../../../docs/guide/references.md"),
    ),
    (
        "sketches",
        "shapes, constraints, expressions, regions",
        include_str!("../../../../docs/guide/sketches.md"),
    ),
    (
        "assemblies",
        "components, joints, couplings, motion, linked parts, configurations",
        include_str!("../../../../docs/guide/assemblies.md"),
    ),
    (
        "teamwork",
        "several agents and people, sharing, versions and branches",
        include_str!("../../../../docs/guide/teamwork.md"),
    ),
    (
        "strength",
        "supports, loads, safety factor",
        include_str!("../../../../docs/guide/strength.md"),
    ),
    (
        "checking",
        "requirements, measuring walls and gaps, comparing versions",
        include_str!("../../../../docs/guide/checking.md"),
    ),
    (
        "coming_from",
        "names and habits from Fusion, Onshape and SolidWorks, and how to bring models along",
        include_str!("../../../../docs/guide/coming-from.md"),
    ),
    (
        "plugins",
        "writing custom features in JavaScript",
        include_str!("../../../../docs/guide/plugins.md"),
    ),
    (
        "import",
        "what comes in from other programs",
        include_str!("../../../../docs/guide/import.md"),
    ),
    (
        "api",
        "MCP, HTTP, command line, file format, sync protocol",
        include_str!("../../../../docs/guide/api.md"),
    ),
];

fn guide(_: &Cx, a: &Value) -> R<Reply> {
    let t = a["topic"].as_str().unwrap_or("start");
    let g = GUIDE.iter().find(|g| g.0 == t).ok_or_else(|| {
        format!(
            "no topic '{t}'. Topics: {}",
            GUIDE.iter().map(|g| g.0).collect::<Vec<_>>().join(", ")
        )
    })?;
    let mut v = json!({"topic": t, "text": g.2});
    if t == "start" {
        v["topics"] = json!(GUIDE
            .iter()
            .map(|g| (g.0.to_string(), json!(g.1)))
            .collect::<Map<_, _>>());
    }
    Ok(v.into())
}

/// Replaces {name.path} inside strings with values from earlier steps.
fn fill(v: &Value, env: &Map<String, Value>) -> R<Value> {
    Ok(match v {
        Value::String(s) => {
            let look = |p: &str| -> Option<R<Value>> {
                let mut it = p.split('.');
                let head = it.next()?;
                let mut cur = env.get(head)?;
                for k in it {
                    cur = match k.parse::<usize>() {
                        Ok(i) if cur.is_array() => &cur[i],
                        _ => &cur[k],
                    };
                    if cur.is_null() {
                        return Some(Err(format!(
                            "'{{{p}}}' has no value: the result of '{head}' is {}",
                            serde_json::to_string(&env[head])
                                .unwrap_or_default()
                                .chars()
                                .take(300)
                                .collect::<String>()
                        )));
                    }
                }
                Some(Ok(cur.clone()))
            };
            if s.starts_with('{') && s.ends_with('}') && !s[1..s.len() - 1].contains(['{', '}']) {
                if let Some(x) = look(&s[1..s.len() - 1]) {
                    return x;
                }
            }
            let (mut out, mut rest) = (String::new(), s.as_str());
            while let Some(i) = rest.find('{') {
                out += &rest[..i];
                match rest[i..]
                    .find('}')
                    .and_then(|e| look(&rest[i + 1..i + e]).map(|x| (e, x)))
                {
                    Some((e, x)) => {
                        let x = x?;
                        out += &x.as_str().map_or_else(|| x.to_string(), String::from);
                        rest = &rest[i + e + 1..];
                    }
                    None => {
                        out.push('{');
                        rest = &rest[i + 1..];
                    }
                }
            }
            Value::String(out + rest)
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| fill(x, env)).collect::<R<_>>()?),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| Ok((k.clone(), fill(x, env)?)))
                .collect::<R<_>>()?,
        ),
        v => v.clone(),
    })
}

fn run_steps(
    c: &Cx,
    steps: &[Value],
    all: &Map<String, Value>,
    go_on: bool,
) -> (Vec<Value>, Vec<Vec<u8>>, bool) {
    let (mut out, mut images, mut ok, mut env) = (vec![], vec![], true, Map::new());
    // 'doc' and 'component' of the batch hold for every step that takes them and does not say otherwise
    let with = |t: &str, mut a: Value| {
        if a.is_null() {
            a = json!({});
        }
        if let (Some(o), Some(t)) = (
            a.as_object_mut(),
            super::all().into_iter().find(|x| x.name == t),
        ) {
            let sc = super::schema(t);
            for (k, v) in all {
                if sc["properties"].get(k).is_some() && !o.contains_key(k) {
                    o.insert(k.clone(), v.clone());
                }
            }
        }
        a
    };
    for (i, s) in steps.iter().enumerate() {
        let n = s["as"]
            .as_str()
            .map_or_else(|| (i + 1).to_string(), String::from);
        let t = s["tool"].as_str().unwrap_or("");
        let r = if t == "batch" || t == "script" {
            Err(format!("'{t}' cannot be used inside a batch"))
        } else {
            fill(&s["args"], &env).and_then(|a| call(c.e, c.s, t, &with(t, a)))
        };
        match r {
            Ok(r) => {
                out.push(json!({"step": n, "tool": t, "result": r.value}));
                env.insert(n, r.value);
                images.extend(r.images);
            }
            Err(e) => {
                out.push(json!({"step": n, "tool": t, "error": e}));
                ok = false;
                if !go_on {
                    if i + 1 < steps.len() {
                        out.push(json!({"skipped": steps.len() - i - 1, "note": if i > 0 { "the steps before the error are done and stay: send only the rest, not everything again" } else { "nothing was done" }}));
                    }
                    break;
                }
            }
        }
    }
    (out, images, ok)
}

fn batch(c: &Cx, a: &Value) -> R<Reply> {
    let go_on = a["continue_on_error"].as_bool().unwrap_or(false);
    let common: Map<String, Value> = ["doc", "component"]
        .iter()
        .filter(|k| !a[**k].is_null())
        .map(|k| (k.to_string(), a[*k].clone()))
        .collect();
    let common = &common;
    if let Some(g) = a["parallel"].as_array() {
        let groups: Vec<Vec<Value>> = g
            .iter()
            .map(|x| {
                x.as_array()
                    .cloned()
                    .ok_or("'parallel' is a list of step lists")
            })
            .collect::<Result<_, _>>()?;
        let agent = c.s.agent.clone();
        let cur = c.s.doc.lock().clone();
        let res: Vec<_> = std::thread::scope(|sc| {
            let h: Vec<_> = groups
                .iter()
                .map(|steps| {
                    // every group has its own current document
                    let s = Session::new(&agent);
                    *s.doc.lock() = cur.clone();
                    let e = c.e.clone();
                    std::thread::Builder::new()
                        .stack_size(32 << 20)
                        .spawn_scoped(sc, move || {
                            run_steps(&Cx { e: &e, s: &s }, steps, common, go_on)
                        })
                        .expect("thread")
                })
                .collect();
            h.into_iter()
                .map(|h| {
                    h.join().unwrap_or_else(|_| {
                        (vec![json!({"error": "internal error"})], vec![], false)
                    })
                })
                .collect()
        });
        let ok = res.iter().all(|r| r.2);
        let mut images = vec![];
        let mut v = vec![];
        for (o, i, _) in res {
            v.push(Value::Array(o));
            images.extend(i);
        }
        return Ok(Reply {
            value: json!({"ok": ok, "groups": v}),
            images,
        });
    }
    let steps = a["steps"].as_array().ok_or("give 'steps' or 'parallel'")?;
    let atomic = a["atomic"].as_bool().unwrap_or(false);
    if atomic && go_on {
        return Err("'atomic' and 'continue_on_error' contradict each other".into());
    }
    // where every open document stands, to come back to when a step fails
    let marks: Vec<(Arc<crate::engine::Doc>, usize)> = if atomic {
        c.e.docs
            .read()
            .values()
            .map(|d| (d.clone(), c.e.undo_depth(d, c.by())))
            .collect()
    } else {
        vec![]
    };
    let (mut o, images, ok) = run_steps(c, steps, common, go_on);
    if atomic && !ok {
        let n: usize = marks.iter().map(|(d, m)| c.e.back_to(d, c.by(), *m)).sum();
        if let Some(l) = o.iter_mut().rev().find(|x| x["skipped"].is_number()) {
            l["note"] = json!("nothing stays: the batch was atomic");
        }
        o.push(json!({"rolled_back": n, "note": "the batch was atomic: every change it made is taken back, documents look as before it"}));
    }
    Ok(Reply {
        value: json!({"ok": ok, "steps": o}),
        images,
    })
}

fn script(c: &Cx, a: &Value) -> R<Reply> {
    let code = a["code"].as_str().unwrap_or("");
    let rt = Runtime::new().map_err(|e| e.to_string())?;
    rt.set_memory_limit(256 << 20);
    let end =
        Instant::now() + Duration::from_secs(a["timeout_s"].as_u64().unwrap_or(120).clamp(1, 900));
    rt.set_interrupt_handler(Some(Box::new(move || Instant::now() > end)));
    let cx = Context::full(&rt).map_err(|e| e.to_string())?;
    let log: Rc<RefCell<Vec<String>>> = Default::default();
    let images: Rc<RefCell<Vec<Vec<u8>>>> = Default::default();
    let calls = Rc::new(RefCell::new(0usize));
    let (e, s) = (c.e.clone(), c.s.clone());
    let value = cx.with(|js| -> R<Value> {
        let clean = |e: rquickjs::CaughtError| {
            let t = e.to_string();
            if t.contains("interrupted") { "the script ran for too long".to_string() } else { t.replace("Exception generated by QuickJS: ", "").replace("\n    at ", " | at ").trim().to_string() }
        };
        let g = js.globals();
        let l = log.clone();
        g.set("__log", Function::new(js.clone(), move |s: String| if l.borrow().len() < 400 { l.borrow_mut().push(s) })).catch(&js).map_err(clean)?;
        let (im, n) = (images.clone(), calls.clone());
        g.set(
            "__call",
            Function::new(js.clone(), move |t: String, a: String| {
                *n.borrow_mut() += 1;
                if *n.borrow() > 5000 {
                    return json!({"error": "more than 5000 calls in one script"}).to_string();
                }
                let a: Value = serde_json::from_str(&a).unwrap_or(Value::Null);
                if t == "script" {
                    return json!({"error": "a script cannot start another script"}).to_string();
                }
                match call(&e, &s, &t, &a) {
                    Ok(r) => {
                        im.borrow_mut().extend(r.images);
                        json!({"ok": r.value}).to_string()
                    }
                    Err(e) => json!({"error": e}).to_string(),
                }
            }),
        )
        .catch(&js)
        .map_err(clean)?;
        js.eval::<(), _>("const console = { log: (...a) => __log(a.map(x => typeof x === 'string' ? x : JSON.stringify(x)).join(' ')) };\nfunction call(tool, args) { const r = JSON.parse(__call(tool, JSON.stringify(args || {}))); if (r.error !== undefined) throw new Error(tool + ': ' + r.error); return r.ok; }\nconst tenon = new Proxy({}, { get: (_, t) => a => call(String(t), a) });").catch(&js).map_err(clean)?;
        // the body runs as a function, so that `return` gives the result
        let s: String = js.eval(format!("JSON.stringify((function () {{\n{code}\n}})() ?? null)")).catch(&js).map_err(clean)?;
        serde_json::from_str(&s).map_err(|e| e.to_string())
    });
    let mut o = json!({"calls": *calls.borrow()});
    match value {
        Ok(v) => o["result"] = v,
        Err(e) => {
            let l = log.borrow();
            return Err(format!(
                "{e}{}",
                if l.is_empty() {
                    String::new()
                } else {
                    format!("\nlog:\n{}", l.join("\n"))
                }
            ));
        }
    }
    if !log.borrow().is_empty() {
        o["log"] = json!(*log.borrow());
    }
    let images = images.borrow().clone();
    Ok(Reply { value: o, images })
}

fn plugin_list(c: &Cx, a: &Value) -> R<Reply> {
    let view = c.doc(a).ok().map(|d| d.snap());
    let bad = c.e.reload_library();
    let m = c.e.plugins(view.as_ref().map(|s| &s.view));
    if let Some(n) = a["name"].as_str() {
        let p = m.get(n).ok_or_else(|| {
            format!(
                "no plugin feature '{n}'. Installed: {}",
                m.keys().cloned().collect::<Vec<_>>().join(", ")
            )
        })?;
        let mut o = p.meta.clone();
        o["origin"] = json!(p.origin);
        if a["source"].as_bool() == Some(true) {
            o["source"] = json!(*p.source);
        }
        return Ok(o.into());
    }
    let q = a["search"].as_str().unwrap_or("").to_lowercase();
    let l: Vec<Value> = m
        .iter()
        .filter(|(n, p)| q.is_empty() || q.split_whitespace().any(|w| n.contains(w) || p.meta.to_string().to_lowercase().contains(w)))
        .map(|(n, p)| json!({"name": n, "label": p.meta["label"], "group": p.meta["group"], "doc": p.meta["doc"], "args": p.meta["params"].as_object().map(|m| m.iter().map(|(k, d)| format!("{k}={}", d["default"].as_str().map_or(d["default"].to_string(), String::from))).collect::<Vec<_>>().join(", ")), "origin": p.origin}))
        .collect();
    let mut o = json!({"plugins": l, "folder": c.e.dir.join("plugins")});
    if !bad.is_empty() {
        o["files_with_errors"] = json!(bad);
    }
    Ok(o.into())
}

fn plugin_save(c: &Cx, a: &Value) -> R<Reply> {
    let src = a["source"].as_str().unwrap_or("");
    let metas = crate::plugin::describe(src)?;
    if metas.is_empty() {
        return Err("the source calls feature() not once".into());
    }
    // try the examples before anybody else can trip over them
    let mut tried = vec![];
    if a["test"].as_bool() != Some(false) {
        for m in &metas {
            let n = m["name"].as_str().unwrap_or("");
            if m["params"].as_object().is_some_and(|p| {
                p.values()
                    .any(|d| matches!(d["type"].as_str(), Some("face" | "edge")))
            }) {
                tried.push(
                    json!({"name": n, "test": "skipped: it needs a face or edge of a model"}),
                );
                continue;
            }
            let pl: std::collections::BTreeMap<String, (String, String)> = metas
                .iter()
                .map(|m| {
                    (
                        m["name"].as_str().unwrap_or("").to_string(),
                        (String::new(), src.to_string()),
                    )
                })
                .chain(
                    c.e.plugins(None)
                        .into_iter()
                        .map(|(k, p)| (k, (String::new(), p.source.to_string()))),
                )
                .collect();
            let sc = crate::expr::Scope::default();
            let blobs = Default::default();
            let args = if m["example"].is_null() {
                json!({})
            } else {
                m["example"].clone()
            };
            let t = Instant::now();
            let o = crate::plugin::build(
                n,
                &args,
                &Default::default(),
                &crate::feature::Ctx {
                    scope: &sc,
                    blobs: &blobs,
                    plugins: &pl,
                    depth: 0,
                },
            )
            .map_err(|e| format!("'{n}' fails with its example arguments: {e}"))?;
            tried.push(json!({"name": n, "bodies": o.shapes.iter().map(|s| { let p = s.props(); json!({"size": v3(p.max - p.min), "volume": r4(p.volume), "valid": s.check().is_none()}) }).collect::<Vec<_>>(), "ms": t.elapsed().as_millis()}));
        }
    }
    let scope = a["scope"].as_str().unwrap_or("library");
    if scope == "document" {
        let d = c.doc(a)?;
        c.e.edit(&d, "save plugin", c.by(), |s, v| {
            let mut sets = vec![];
            let mut taken = vec![];
            for m in &metas {
                let n = m["name"].as_str().unwrap_or("");
                let id = v
                    .plugins
                    .get(n)
                    .map_or_else(|| s.new_id("plug", &taken), |p| p.0.clone());
                taken.push(id.clone());
                sets.extend([
                    set(&id, "kind", json!("plugin")),
                    set(&id, "name", json!(n)),
                    set(&id, "source", json!(src)),
                ]);
            }
            Ok((sets, ()))
        })?;
    } else {
        let f = a["file"].as_str().map_or_else(
            || metas[0]["name"].as_str().unwrap_or("plugin").to_string(),
            String::from,
        );
        let f = f
            .trim_end_matches(".js")
            .replace(|c: char| !c.is_alphanumeric() && c != '_' && c != '-', "_")
            + ".js";
        let p = c.e.dir.join("plugins").join(&f);
        if p.exists() && a["overwrite"].as_bool() != Some(true) {
            return Err(format!(
                "{} already exists; pass overwrite: true to replace it",
                p.display()
            ));
        }
        crate::engine::write_atomic(&p, src.as_bytes())?;
        c.e.reload_library();
        // documents that carry an older copy keep it: that is what makes them reproducible
    }
    Ok(json!({"saved": metas.iter().map(|m| m["name"].clone()).collect::<Vec<_>>(), "scope": scope, "tested": tried}).into())
}

fn recognize(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let comp = comp_id(&d.snap().view, a)?;
    c.may_edit(&d, &comp)?;
    crate::recognize::run(c.e, &d, &comp, a, c.by()).map(Into::into)
}

fn share(c: &Cx, a: &Value) -> R<Reply> {
    let h = c.e.net.read();
    let f = h
        .as_ref()
        .ok_or("sharing is available in the application and in 'tenon serve'")?;
    let d = c.doc(a).ok().map(|d| d.id.clone());
    f(a["action"].as_str().unwrap_or("status"), d.as_deref(), a).map(Into::into)
}

pub static TOOLS: &[Tool] = &[
    Tool { name: "guide", group: "help", doc: "Instructions for working with Tenon. Read topic 'start' first; others: references, sketches, assemblies, teamwork, strength, checking, coming_from, plugins, import, api.", props: r#"{"topic":{"type":"string","description":"default start"}}"#, required: &[], read: true, run: guide },
    Tool {
        name: "batch", group: "automation",
        doc: "Runs many tool calls at once, much faster than one by one. Later steps use results of earlier ones through {name.path} in strings: {\"steps\":[{\"tool\":\"sketch\",\"as\":\"s\",\"args\":{...}},{\"tool\":\"feature_add\",\"as\":\"b\",\"args\":{\"type\":\"extrude\",\"params\":{\"profile\":\"{s.id}\",\"distance\":10}}},{\"tool\":\"feature_add\",\"args\":{\"type\":\"fillet\",\"params\":{\"edges\":\"{b.id}.end\",\"r\":2}}}]}. 'parallel' takes several step lists that run at the same time on different components or documents. After an error the steps before it stay done, unless 'atomic' takes them all back. 'doc' and 'component' apply to all steps.",
        props: r#"{"doc":null,"component":null,"steps":{"type":"array","items":{"type":"object"},"description":"[{tool, args, as}]"},"parallel":{"type":"array","items":{"type":"array","items":{"type":"object"}},"description":"independent step lists"},"continue_on_error":{"type":"boolean","description":"default: stop at the first error"},"atomic":{"type":"boolean","description":"all or nothing: when a step fails, every change of the batch is taken back"},"report":{"type":"string","enum":["brief","full"],"description":"full: every step with all faces and bodies; default: only the last one"}}"#,
        required: &[], read: false, run: batch,
    },
    Tool {
        name: "script", group: "automation",
        doc: "Runs JavaScript that calls tools: for loops, calculations and decisions. tenon.<tool>(args) or call(name, args) returns the result and throws on errors; console.log is collected; `return` gives the result. Example: const s = tenon.sketch({shapes:[...]}); for (let i=0;i<5;i++) tenon.instance_add({component:'bolt', at:[i*20,0,0]}); return s.id;",
        props: r#"{"code":{"type":"string","description":"function body in JavaScript"},"timeout_s":{"type":"integer","description":"default 120"}}"#, required: &["code"], read: false, run: script,
    },
    Tool { name: "plugin_list", group: "automation", doc: "Custom features that are installed: fasteners, gears, bearings, profiles, motors, enclosures and your own. Pass a name for all arguments.", props: r#"{"doc":null,"search":{"type":"string","description":"words to look for"},"name":{"type":"string","description":"describe this one in full"},"source":{"type":"boolean","description":"include the source, a good starting point for your own"}}"#, required: &[], read: true, run: plugin_list },
    Tool {
        name: "plugin_save", group: "automation", doc: "Installs a custom feature written in JavaScript, after building its example. See guide 'plugins' for the language.",
        props: r#"{"doc":null,"source":{"type":"string","description":"JavaScript that calls feature({...})"},"scope":{"type":"string","enum":["library","document"],"description":"library (default): for all documents on this computer; document: travels with the file"},"file":{"type":"string","description":"file name in the library"},"overwrite":{"type":"boolean","description":"replace an existing file"},"test":{"type":"boolean","description":"false skips building the example"}}"#,
        required: &["source"], read: false, run: plugin_save,
    },
    Tool {
        name: "recognize_features", group: "automation",
        doc: "Rebuilds editable features from imported geometry without history: holes, fillets, chamfers and the base extrusion or revolve. The result is compared with the original by volume and kept only when it matches.",
        props: r#"{"doc":null,"component":null,"feature":{"type":"string","description":"the import feature; default: the first one"},"dry_run":{"type":"boolean","description":"only tell what would be found"}}"#, required: &[], read: false, run: recognize,
    },
    Tool {
        name: "share", group: "automation",
        doc: "Sharing. 'host' shares this document from this computer, or with 'url' puts it on a server, and returns a link. 'link' makes a link with a role: look (the model in a web browser, no history), view (read only), comment, edit, owner; 'days' ends it, 'name' makes a separate one. 'links' lists, 'revoke' ends one. 'member' gives an account on a server a role, or none. 'join' opens a link. 'nearby' finds documents that people in this network share; 'documents' lists those on servers where the person is signed in. 'leave' stops. 'status' shows who is there.",
        props: r#"{"doc":null,"action":{"type":"string","enum":["status","host","link","links","revoke","member","join","nearby","documents","leave"],"description":"default status"},"url":{"type":"string","description":"join: the link; host: address of a server"},"role":{"type":"string","enum":["look","view","comment","edit","owner","none"],"description":"link: default view; host: role of the first link, default edit"},"days":{"type":"number","description":"link: valid for so long"},"name":{"type":"string","description":"link: whom it is for"},"link":{"type":"string","description":"revoke: id of the link"},"user":{"type":"string","description":"member: account name"}}"#, required: &[], read: false, run: share,
    },
];
