//! History keys of edges and vertices (decisions/0019): an edge swept out by a sketch vertex is named after it,
//! and the name survives booleans and fillets.
use glam::DVec3;
use std::f64::consts::PI;
use tenon_kernel::{BoolOp, Curve, Frame, Shape};

/// A "D": the line e1 from (-10,0) to (10,0) and the arc e2 over it. Both side edges lie between f2.e1 and f2.e2.
fn d_shape() -> Shape {
    let curves = vec![("e1".to_string(), Curve::Line { a: [-10., 0.], b: [10., 0.] }), ("e2".to_string(), Curve::Arc { c: [0., 0.], r: 10., a0: 0., a1: PI })];
    let (p, _) = Shape::regions(&Frame::XY, &curves).unwrap();
    p.prism(DVec3::new(0., 0., 5.), 0.0, "f2").unwrap()
}

fn hist_at(s: &Shape, h: &str) -> Vec<DVec3> {
    s.topo().edges.iter().filter(|e| e.hist.as_deref() == Some(h)).map(|e| e.mid).collect()
}

#[test]
fn edges_swept_by_sketch_vertices_have_history_keys() {
    tenon_kernel::init();
    let s = d_shape();
    let t = s.topo();
    let same: Vec<_> = t.edges.iter().filter(|e| e.name.starts_with("f2.e1|f2.e2")).collect();
    assert_eq!(same.len(), 2, "{:?}", t.edges.iter().map(|e| (&e.name, &e.hist)).collect::<Vec<_>>());
    // the line starts at (-10,0): its start vertex is e1.a
    let a = hist_at(&s, "f2.e1.a");
    let b = hist_at(&s, "f2.e1.b");
    assert_eq!((a.len(), b.len()), (1, 1));
    assert!((a[0] - DVec3::new(-10., 0., 2.5)).length() < 1e-6, "{a:?}");
    assert!((b[0] - DVec3::new(10., 0., 2.5)).length() < 1e-6, "{b:?}");
    let v: Vec<_> = t.verts.iter().filter_map(|v| v.hist.clone().map(|h| (h, v.pos))).collect();
    assert!(v.iter().any(|(h, p)| h == "f2.e1.a@start" && (*p - DVec3::new(-10., 0., 0.)).length() < 1e-6), "{v:?}");
    assert!(v.iter().any(|(h, p)| h == "f2.e1.a@end" && (*p - DVec3::new(-10., 0., 5.)).length() < 1e-6), "{v:?}");
}

#[test]
fn history_keys_survive_booleans_and_fillets() {
    tenon_kernel::init();
    let s = d_shape();
    // a box cut from the arc side keeps both side edges
    let bx = Shape::cuboid(&Frame { o: DVec3::new(-3., 5., -1.), ..Frame::XY }, DVec3::new(6., 10., 10.), "f3").unwrap();
    let c = Shape::boolean(BoolOp::Cut, &[s], &[bx], true).unwrap();
    assert_eq!(hist_at(&c, "f2.e1.a").len(), 1);
    assert_eq!(hist_at(&c, "f2.e1.b").len(), 1);
    // fillet one of them: the other keeps its key, the rounded one is gone
    let i = c.topo().edges.iter().position(|e| e.hist.as_deref() == Some("f2.e1.b")).unwrap();
    let f = c.fillet(&[(i, 1.0, 1.0)], "f4").unwrap();
    assert_eq!(hist_at(&f, "f2.e1.a").len(), 1);
    assert_eq!(hist_at(&f, "f2.e1.b").len(), 0);
    // a moved copy keeps them too
    let m = f.transform(&tenon_kernel::Xf::translate(DVec3::new(0., 0., 7.))).unwrap();
    assert!((hist_at(&m, "f2.e1.a")[0] - DVec3::new(-10., 0., 9.5)).length() < 1e-6);
}

#[test]
fn revolved_and_swept_edges_have_history_keys() {
    tenon_kernel::init();
    // a rectangle in XZ revolved about Z: its corners sweep circles
    let fr = Frame { o: DVec3::ZERO, x: DVec3::X, y: DVec3::Z, z: -DVec3::Y };
    let curves = vec![
        ("e1".to_string(), Curve::Line { a: [5., 0.], b: [8., 0.] }),
        ("e2".to_string(), Curve::Line { a: [8., 0.], b: [8., 4.] }),
        ("e3".to_string(), Curve::Line { a: [8., 4.], b: [5., 4.] }),
        ("e4".to_string(), Curve::Line { a: [5., 4.], b: [5., 0.] }),
    ];
    let (p, _) = Shape::regions(&fr, &curves).unwrap();
    let r = p.revolve(DVec3::ZERO, DVec3::Z, 360.0, "f2").unwrap();
    let c = r.topo().edges.iter().filter(|e| e.hist.as_deref() == Some("f2.e1.b")).map(|e| e.radius).collect::<Vec<_>>();
    assert_eq!(c.len(), 1, "{:?}", r.topo().edges.iter().map(|e| (&e.name, &e.hist)).collect::<Vec<_>>());
    assert!((c[0].unwrap() - 8.0).abs() < 1e-6);
    // the same rectangle swept along a straight path up Z
    let path = Shape::wires(&Frame { o: DVec3::new(5., 0., 0.), x: DVec3::X, y: DVec3::Z, z: -DVec3::Y }, &[("p".to_string(), Curve::Line { a: [0., 0.], b: [0., 10.] })]).unwrap();
    let flat = vec![
        ("e1".to_string(), Curve::Line { a: [5., 0.], b: [8., 0.] }),
        ("e2".to_string(), Curve::Line { a: [8., 0.], b: [8., 4.] }),
        ("e3".to_string(), Curve::Line { a: [8., 4.], b: [5., 4.] }),
        ("e4".to_string(), Curve::Line { a: [5., 4.], b: [5., 0.] }),
    ];
    let (p, _) = Shape::regions(&Frame::XY, &flat).unwrap();
    let s = p.sweep(&path, 0, "f3").unwrap();
    let keys: Vec<_> = s.topo().edges.iter().filter_map(|e| e.hist.clone()).collect();
    assert!(["f3.e1.a", "f3.e1.b", "f3.e2.b", "f3.e3.b"].iter().all(|k| keys.iter().filter(|x| x == k).count() == 1), "{keys:?}");
}
