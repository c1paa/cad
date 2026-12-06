//! The examples in docs/guide have to work as printed.
use serde_json::{json, Value};
use tenon_core::engine::Engine;
use tenon_core::tools::{call, Session};

fn block(file: &str, lang: &str, n: usize) -> String {
    let t = std::fs::read_to_string(format!(
        "{}/../../docs/guide/{file}.md",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    t.split(&format!("```{lang}\n"))
        .nth(n + 1)
        .unwrap()
        .split("```")
        .next()
        .unwrap()
        .to_string()
}

#[test]
fn examples_work() {
    let dir = std::env::temp_dir().join(format!("tenon-guide-{}", std::process::id()));
    let e = Engine::new(dir.join("home"));
    let s = Session::new("reader");
    let ok = |n: &str, a: Value| {
        call(&e, &s, n, &a)
            .map(|r| r.value)
            .unwrap_or_else(|m| panic!("{n} {a}: {m}"))
    };
    for t in [
        "start",
        "references",
        "sketches",
        "assemblies",
        "teamwork",
        "strength",
        "checking",
        "coming_from",
        "plugins",
        "import",
        "api",
    ] {
        assert!(
            ok("guide", json!({"topic": t}))["text"]
                .as_str()
                .unwrap()
                .len()
                > 500
        );
    }
    // start
    ok("doc_new", json!({"name": "Guide"}));
    ok("params_set", json!({"set": {"width": 60, "wall": 2}}));
    ok("component_add", json!({"name": "Plate"}));
    let mut b: Value = serde_json::from_str(&block("start", "json", 0)).unwrap();
    for st in b["steps"].as_array_mut().unwrap() {
        st["args"]["component"] = json!("Plate");
    }
    let r = ok("batch", b);
    assert_eq!(r["ok"], true, "{r}");
    let hole = r["steps"][2]["result"].clone();
    let names = hole["new_faces"].to_string();
    for n in ["h1.wall", "h4.head", "h2.seat"] {
        assert!(names.contains(n), "{n} in {names}");
    }
    // references
    let id = r["steps"][1]["result"]["id"].as_str().unwrap().to_string();
    for (q, n) in [
        (json!({"edges": {"parallel": "Z", "convex": true}}), 0),
        (json!({"faces": {"normal": "Z", "max": "Z"}}), 1),
        (
            json!({"faces": {"type": "cylinder", "hole": true, "radius": {"gt": 2, "lt": 3}}}),
            4,
        ),
        (json!({"faces": {"nearest": [10, 0, 5]}}), 1),
    ] {
        let f = ok("find_geometry", json!({"component": "Plate", "query": q}));
        assert!(
            if n == 0 {
                f["count"].as_u64().is_some()
            } else {
                f["count"] == n
            },
            "{q} {f}"
        );
    }
    ok(
        "find_geometry",
        json!({"component": "Plate", "query": {"edges": {"feature": "Plate", "of": format!("{id}.end")}}}),
    );
    // assemblies: the screw stands in its hole
    ok(
        "feature_edit",
        json!({"feature": hole["id"], "name": "Screws"}),
    );
    let sc = ok(
        "component_add",
        json!({"plugin": "screw", "args": {"size": "M4", "length": 12}, "name": "Screw M4"}),
    );
    ok("instance_edit", json!({"instance": "Plate", "fixed": true}));
    let j: Value =
        serde_json::from_str(&format!("{{\"x\": {}}}", block("assemblies", "json", 0))).unwrap();
    let r = ok("joint_add", j["x"].clone());
    let i = r["instances"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == sc["instance"])
        .unwrap();
    assert!(
        (i["at"][0].as_f64().unwrap() - 20.0).abs() < 1e-6
            && (i["at"][1].as_f64().unwrap() - 10.0).abs() < 1e-6,
        "{i}"
    );
    // plugins
    let r = ok("plugin_save", json!({"source": block("plugins", "js", 0)}));
    assert_eq!(r["tested"][0]["bodies"][0]["valid"], true, "{r}");
    ok(
        "component_add",
        json!({"plugin": "spacer", "args": {"od": 18, "style": "soft"}}),
    );
    // the file format, without the part that the program adds for merging
    let t = block("api", "json", 0)
        .replace(
            "\"clock\": {\"...\": \"...\"}, \"blobs\": {\"...\": \"...\"}",
            "\"blobs\": {}",
        )
        .replace("\"id\": \"...\"", "\"id\": \"handmade\"");
    let p = dir.join("hand.tenon");
    std::fs::write(&p, &t).unwrap();
    let o = ok("doc_open", json!({"path": p}));
    assert_eq!(
        (o["name"].clone(), o["params"][0]["value"].clone()),
        (json!("Bracket"), json!(60.0)),
        "{o}"
    );
}

/// The example script builds, has no overlaps, and turns with one parameter.
#[test]
fn gearbox_example_turns() {
    let dir = std::env::temp_dir().join(format!("tenon-example-{}", std::process::id()));
    let e = Engine::new(dir.join("home"));
    let s = Session::new("reader");
    let ok = |n: &str, a: Value| {
        call(&e, &s, n, &a)
            .map(|r| r.value)
            .unwrap_or_else(|m| panic!("{n} {a}: {m}"))
    };
    let code = std::fs::read_to_string(format!(
        "{}/../../examples/planetary_gearbox.js",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let r = ok("script", json!({"code": code}));
    assert_eq!(
        (
            r["result"]["ok"].clone(),
            r["result"]["threads"].as_array().map(|t| t.len())
        ),
        (json!(true), Some(4)),
        "{r}"
    );
    ok("params_set", json!({"set": {"turn": 33, "height": 20}}));
    let r = ok("check", json!({}));
    assert_eq!(r["ok"], true, "{r}");
    let o = ok("doc_overview", json!({}));
    let mut names: Vec<String> = o["components"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|c| c["instances"].as_array().cloned().unwrap_or_default())
        .filter_map(|i| i["name"].as_str().map(String::from))
        .collect();
    let n = names.len();
    names.sort();
    names.dedup();
    assert_eq!((n, names.len()), (13, 13), "{names:?}");
}

#[test]
fn checking_examples_work() {
    let dir = std::env::temp_dir().join(format!("tenon-guide-check-{}", std::process::id()));
    let e = Engine::new(dir.join("home"));
    let s = Session::new("reader");
    let ok = |n: &str, a: Value| {
        call(&e, &s, n, &a)
            .map(|r| r.value)
            .unwrap_or_else(|m| panic!("{n} {a}: {m}"))
    };
    ok("doc_new", json!({"name": "Check"}));
    ok(
        "feature_add",
        json!({"type": "box", "params": {"size": [60, 40, 15]}}),
    );
    let r = ok(
        "require",
        serde_json::from_str(&block("checking", "json", 0)).unwrap(),
    );
    assert_eq!(r["requirements"][0]["state"], "pass", "{r}");
    let q = ok(
        "query",
        serde_json::from_str(&block("checking", "json", 1)).unwrap(),
    );
    assert_eq!(q["ok"], true, "{q}");
}
