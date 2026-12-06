//! The benchmark of agent tasks in bench/tasks: every task's reference solution must pass its own checks.
//! This keeps the checks honest and catches regressions in the tools the solutions use.
use serde_json::{json, Value};
use std::collections::BTreeMap;
use tenon_core::engine::Engine;
use tenon_core::tools::{call, Session};

fn tasks() -> Vec<(String, Value)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/tasks");
    let mut l: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    l.sort();
    l.into_iter()
        .map(|p| {
            (
                p.file_name().unwrap().to_string_lossy().into_owned(),
                serde_json::from_slice(&std::fs::read(&p).unwrap())
                    .unwrap_or_else(|e| panic!("{}: {e}", p.display())),
            )
        })
        .collect()
}

/// "{Name}" in a string becomes the id of the feature that a step named so.
fn fill(v: &Value, ids: &BTreeMap<String, String>) -> Value {
    match v {
        Value::String(s) => {
            let mut s = s.clone();
            for (k, id) in ids {
                s = s.replace(&format!("{{{k}}}"), id);
            }
            json!(s)
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| fill(x, ids)).collect()),
        Value::Object(m) => {
            Value::Object(m.iter().map(|(k, x)| (k.clone(), fill(x, ids))).collect())
        }
        x => x.clone(),
    }
}

#[test]
fn reference_solutions_pass_their_checks() {
    let mut failed = vec![];
    for (file, t) in tasks() {
        for k in ["id", "prompt", "checks", "solution"] {
            assert!(!t[k].is_null(), "{file} has no '{k}'");
        }
        let dir = std::env::temp_dir().join(format!(
            "tenon-bench-{}-{}",
            std::process::id(),
            t["id"].as_str().unwrap()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let e = Engine::new(dir.join("home"));
        let s = Session::new("bench");
        let mut ids = BTreeMap::new();
        let mut ok = true;
        for (i, step) in t["solution"].as_array().unwrap().iter().enumerate() {
            let (tool, args) = (step[0].as_str().unwrap(), fill(&step[1], &ids));
            match call(&e, &s, tool, &args) {
                Ok(r) => {
                    if let (Some(n), Some(id)) = (args["name"].as_str(), r.value["id"].as_str()) {
                        ids.insert(n.to_string(), id.to_string());
                    }
                }
                Err(x) => {
                    failed.push(format!("{file}: step {} {tool}: {x}", i + 1));
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            continue;
        }
        // BENCH_SAVE=folder keeps the reference models, for trying bench_check
        if let Ok(out) = std::env::var("BENCH_SAVE") {
            let p = std::path::Path::new(&out).join(format!("{}.tenon", t["id"].as_str().unwrap()));
            call(&e, &s, "doc_save", &json!({"path": p})).unwrap();
        }
        for c in t["checks"].as_array().unwrap() {
            if let Err(x) = call(&e, &s, "require", &json!({"expr": c})) {
                failed.push(format!("{file}: check {c}: {x}"));
            }
        }
        let r = call(&e, &s, "require", &json!({})).unwrap().value;
        for q in r["requirements"].as_array().unwrap() {
            if q["state"] != "pass" {
                failed.push(format!(
                    "{file}: {} is {} ({})",
                    q["expr"],
                    q["state"],
                    q.get("error")
                        .map_or_else(|| q["values"].to_string(), |e| e.to_string())
                ));
            }
        }
    }
    assert!(failed.is_empty(), "\n{}", failed.join("\n"));
}
