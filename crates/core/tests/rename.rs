//! Renames reach every expression; sketch dimensions are named and used in expressions (decisions/0024).
use serde_json::{json, Value};
use std::sync::Arc;
use tenon_core::engine::Engine;
use tenon_core::tools::{call, Session};

struct A {
    e: Arc<Engine>,
    s: Arc<Session>,
}
impl A {
    fn new(name: &str) -> A {
        let dir = std::env::temp_dir().join(format!("tenon-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        A { e: Engine::new(dir.join("home")), s: Session::new("tester") }
    }
    fn t(&self, n: &str, a: Value) -> Result<Value, String> {
        call(&self.e, &self.s, n, &a).map(|r| r.value)
    }
    fn ok(&self, n: &str, a: Value) -> Value {
        self.t(n, a.clone()).unwrap_or_else(|e| panic!("{n} {a}: {e}"))
    }
    fn err(&self, n: &str, a: Value) -> String {
        self.t(n, a).expect_err(n)
    }
    fn param(&self, n: &str) -> Value {
        let p = self.ok("params_set", json!({}));
        p["params"].as_array().unwrap().iter().find(|p| p["name"] == n).cloned().unwrap_or(Value::Null)
    }
    fn feature(&self, id: &str) -> Value {
        let o = self.ok("doc_overview", json!({"full": true}));
        o["components"][0]["features"].as_array().unwrap().iter().find(|f| f["id"] == id || f["name"] == id).cloned().unwrap_or_else(|| panic!("no feature {id}: {o}"))
    }
    fn sketch(&self, s: &str) -> Value {
        self.ok("sketch_get", json!({"sketch": s}))
    }
}
fn near(a: &Value, b: f64) {
    let a = a.as_f64().unwrap_or_else(|| panic!("{a} is not a number"));
    assert!((a - b).abs() < 1e-3 * b.abs().max(1.0), "{a} is not {b}");
}

/// The id of the distance constraint whose 'of' is exactly this entity.
fn dim_of(sk: &Value, e: &str) -> String {
    sk["constraints"].as_object().unwrap().iter().find(|(_, c)| c["type"] == "distance" && c["of"] == json!([e])).map(|(k, _)| k.clone()).unwrap_or_else(|| panic!("no distance on {e}: {sk}"))
}

#[test]
fn renaming_a_parameter_rewrites_expressions_and_undo_takes_it_back() {
    let a = A::new("rename-param");
    a.ok("doc_new", json!({"name": "R"}));
    a.ok("params_set", json!({"set": {"w": 20, "half": "w/2", "big": "if(w>10, w, 1) + w2", "w2": 1}, "notes": {"w": "w is the width"}}));
    a.ok("sketch", json!({"name": "s1", "shapes": [{"type": "rect", "center": [0, 0], "w": "w", "h": 10}]}));
    let r = a.ok("feature_add", json!({"type": "extrude", "name": "Plate", "params": {"profile": "s1", "distance": "w/2"}}));
    let plate = r["id"].as_str().unwrap().to_string();
    a.ok("configure", json!({"action": "save", "name": "wide", "params": {"w": 40}}));
    a.ok("configure", json!({"action": "use", "name": ""}));

    let r = a.ok("params_set", json!({"rename": {"w": "width"}}));
    let rw = r["rewritten_expressions"].as_array().unwrap_or_else(|| panic!("no rewritten_expressions: {r}"));
    assert!(rw.iter().any(|x| x["from"] == "w/2" && x["to"] == "width/2"), "{r}");
    assert_eq!(a.param("half")["expr"], "width/2");
    // only the reference changes: w2 and the spacing stay, the note is text and stays
    assert_eq!(a.param("big")["expr"], "if(width>10, width, 1) + w2");
    assert_eq!(a.param("width")["note"], "w is the width");
    assert!(a.param("w").is_null());
    let f = a.feature(&plate);
    assert_eq!(f["params"]["distance"], "width/2", "{f}");
    // configurations keep their values under the new name
    let c = a.ok("configure", json!({"action": "list"}));
    assert_eq!(c["configurations"][0]["params"]["width"], 40, "{c}");
    // the model still computes
    let m = a.ok("measure", json!({}));
    near(&m["size"][2], 10.0);

    // one undo takes back the rename and every rewrite
    a.ok("undo", json!({}));
    assert_eq!(a.param("half")["expr"], "w/2");
    assert_eq!(a.param("big")["expr"], "if(w>10, w, 1) + w2");
    assert_eq!(a.feature(&plate)["params"]["distance"], "w/2");
    assert_eq!(a.ok("configure", json!({"action": "list"}))["configurations"][0]["params"]["w"], 40);

    assert!(a.err("params_set", json!({"rename": {"w": "half"}})).contains("already"));
    assert!(a.err("params_set", json!({"rename": {"w": "mm"}})).contains("cannot be a parameter name"));
    assert!(a.err("params_set", json!({"rename": {"nope": "x"}})).contains("no parameter 'nope'"));
}

#[test]
fn sketch_dimensions_by_name() {
    let a = A::new("sketch-dims");
    a.ok("doc_new", json!({"name": "D"}));
    let r = a.ok("sketch", json!({"name": "s1", "shapes": [{"type": "polyline", "closed": true, "pts": [[0, 0], [40, 0], [40, 20], [0, 20]]}]}));
    let e: Vec<String> = r["entities"][0]["ids"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().into()).collect();
    let r = a.ok("sketch_edit", json!({"sketch": "s1", "constrain": [
        {"type": "coincident", "of": [format!("{}.a", e[0]), "o"]},
        {"type": "horizontal", "of": [e[0]]},
        {"type": "distance", "of": [e[0]], "value": 30, "name": "width"},
        {"type": "distance", "of": [e[1]], "value": "s1.width*2", "name": "height"}]}));
    assert_eq!(r["fully_defined"], true, "{r}");
    near(&r["regions"][0]["area"], 30.0 * 60.0);
    let sk = a.sketch("s1");
    let (cw, ch) = (dim_of(&sk, &e[0]), dim_of(&sk, &e[1]));
    // other features and parameters see the dimensions too
    a.ok("params_set", json!({"set": {"depth": "s1.height / 4"}}));
    a.ok("feature_add", json!({"type": "extrude", "name": "Block", "params": {"profile": "s1", "distance": "s1.width/3"}}));
    near(&a.ok("measure", json!({}))["size"][2], 10.0);
    // the dimension follows its source when that changes
    let r = a.ok("sketch_edit", json!({"sketch": "s1", "set": {(cw.clone()): {"value": 15}}}));
    near(&r["regions"][0]["area"], 15.0 * 30.0);
    let m = a.ok("measure", json!({}));
    near(&m["size"][2], 5.0);
    near(&m["size"][1], 30.0);
    near(&a.param("depth")["value"], 7.5);

    // renaming the dimension rewrites the expressions that use it
    let r = a.ok("sketch_edit", json!({"sketch": "s1", "set": {(cw.clone()): {"name": "w"}}}));
    let rw = r["rewritten_expressions"].to_string();
    assert!(rw.contains("s1.w*2") && rw.contains("s1.w/3"), "{r}");
    assert_eq!(a.sketch("s1")["constraints"][&ch]["value"], "s1.w*2");
    // renaming the sketch rewrites them again
    let r = a.ok("feature_edit", json!({"feature": "s1", "name": "base"}));
    assert!(r["rewritten_expressions"].to_string().contains("base.w*2"), "{r}");
    assert_eq!(a.param("depth")["expr"], "base.height / 4");
    near(&a.param("depth")["value"], 7.5);
    // undo brings the old names back everywhere
    a.ok("undo", json!({}));
    a.ok("undo", json!({}));
    assert_eq!(a.sketch("s1")["constraints"][&ch]["value"], "s1.width*2");
    assert_eq!(a.param("depth")["expr"], "s1.height / 4");

    // a circle of dimensions is an error that shows the chain
    let er = a.err("sketch_edit", json!({"sketch": "s1", "set": {(cw.clone()): {"value": "s1.height/2"}}}));
    assert!(er.contains("circle") && (er.contains("s1.width -> s1.height") || er.contains("s1.height -> s1.width")), "{er}");
    // names are checked
    assert!(a.err("sketch_edit", json!({"sketch": "s1", "set": {(ch.clone()): {"name": "width"}}})).contains("two dimensions"));
    assert!(a.err("sketch_edit", json!({"sketch": "s1", "set": {(ch.clone()): {"name": "2x"}}})).contains("cannot be a dimension name"));
    let er = a.err("params_set", json!({"set": {"q": "s1.nope"}}));
    assert!(er.contains("no sketch 's1' with a dimension named 'nope'"), "{er}");

    // removing a dimension that expressions use names them
    let r = a.ok("sketch_edit", json!({"sketch": "s1", "remove": [ch.clone()], "force": true}));
    let d = r["dangling_expressions"].to_string();
    assert!(d.contains("s1.height") && d.contains("parameter depth"), "{r}");
}
