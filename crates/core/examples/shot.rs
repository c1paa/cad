// cargo run -p tenon-core --example shot -- out.png [plugin] [json args]
use serde_json::{json, Value};
use tenon_core::render::*;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = std::env::temp_dir().join("tenon-shot");
    let e = tenon_core::engine::Engine::new(dir);
    let d = e.insert_doc(tenon_core::doc::Store::new("shot", "aa"), None);
    let plugin = a.get(2).cloned().unwrap_or("spur_gear".into());
    let args: Value = a.get(3).map(|s| serde_json::from_str(s).unwrap()).unwrap_or(json!({}));
    let (_, s) = e
        .edit(&d, "x", "me", |_, _| {
            let v: Vec<(String, String, Value)> = vec![("f1", "kind", json!("feature")), ("f1", "component", json!("root")), ("f1", "type", json!("custom")), ("f1", "name", json!("p")), ("f1", "pos", json!("1")), ("f1", "p.plugin", json!(plugin)), ("f1", "p.args", args)].into_iter().map(|(a, b, c)| (a.into(), b.into(), c)).collect();
            Ok((v, ()))
        })
        .unwrap();
    let r = &s.results["root"];
    println!("{:?}", r.status);
    let items: Vec<Item> = r.state.bodies.iter().enumerate().map(|(i, b)| Item { shape: b.shape.clone(), xf: Default::default(), color: auto_color(i), name: b.name.clone(), hot_faces: vec![], hot_edges: vec![], ghost: false }).collect();
    let t = std::time::Instant::now();
    let l = [("iso", Labels::None), ("front", Labels::None), ("top", Labels::Bodies), ("iso", Labels::Faces)].iter().map(|(v, l)| view(&items, &json!(v), &Opts { w: 480, h: 360, labels: *l, focus: None, zoom: 1.0, title: true }).unwrap().0).collect();
    let p = Image::grid(l).png();
    println!("{:?} {} bytes", t.elapsed(), p.len());
    std::fs::write(&a[1], p).unwrap();
}
