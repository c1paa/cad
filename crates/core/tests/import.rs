//! Importing histories. The sample files are made here, in the layout of the real programs.
use serde_json::{json, Value};
use std::f64::consts::PI;
use std::io::Write;
use tenon_core::engine::Engine;
use tenon_core::tools::{call, Session};

struct A {
    e: std::sync::Arc<Engine>,
    s: std::sync::Arc<Session>,
    dir: std::path::PathBuf,
}
impl A {
    fn new(n: &str) -> A {
        let dir = std::env::temp_dir().join(format!("tenon-imp-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        A { e: Engine::new(dir.join("home")), s: Session::new("t"), dir }
    }
    fn ok(&self, n: &str, a: Value) -> Value {
        call(&self.e, &self.s, n, &a).map(|r| r.value).unwrap_or_else(|e| panic!("{n} {a}: {e}"))
    }
    fn types(&self) -> Vec<String> {
        self.ok("doc_overview", json!({"full": true}))["components"][0]["features"].as_array().unwrap().iter().map(|f| f["type"].as_str().unwrap().to_string()).collect()
    }
    fn vol(&self) -> f64 {
        self.ok("measure", json!({}))["volume_mm3"].as_f64().unwrap()
    }
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-3 * b.abs(), "{a} is not {b}");
}

#[test]
fn freecad_part_design() {
    let a = A::new("fc");
    // reference shapes as FreeCAD would store them
    a.ok("doc_new", json!({"name": "ref"}));
    a.ok("sketch", json!({"name": "S", "shapes": [{"type": "rect", "corner": [0, 0], "w": 40, "h": 20}]}));
    a.ok("feature_add", json!({"type": "extrude", "name": "P", "params": {"profile": "S", "distance": 10}}));
    a.ok("export_file", json!({"path": a.dir.join("Pad.brep")}));
    a.ok("sketch", json!({"name": "C", "plane": "XY", "offset": 10, "shapes": [{"type": "circle", "center": [10, 10], "d": 8}]}));
    a.ok("feature_add", json!({"type": "extrude", "params": {"profile": "C", "distance": 4, "op": "cut"}}));
    a.ok("export_file", json!({"path": a.dir.join("Pocket.brep")}));
    // the edge number is an index into the stored shape
    let es = a.ok("find_geometry", json!({"query": {"edges": {"parallel": "Z", "nearest": [0, 0, 5]}}}))["found"][0].clone();
    a.ok("feature_add", json!({"type": "fillet", "params": {"edges": es["ref"], "r": 3}}));
    a.ok("export_file", json!({"path": a.dir.join("Fillet.brep")}));
    let want = a.vol();
    let rd = |n: &str| std::fs::read(a.dir.join(n)).unwrap();
    let sh = tenon_kernel::Shape::from_brep(&rd("Pocket.brep")).unwrap();
    let idx = sh.topo().edges.iter().position(|e| e.kind == "line" && e.mid.length() < 5.01).unwrap() + 1;
    let line = |x0: f64, y0: f64, x1: f64, y1: f64| format!("<Geometry type=\"Part::GeomLineSegment\"><LineSegment StartX=\"{x0}\" StartY=\"{y0}\" StartZ=\"0\" EndX=\"{x1}\" EndY=\"{y1}\" EndZ=\"0\"/><Construction value=\"0\"/></Geometry>");
    let con = |t: i32, v: f64, f: i32, fp: i32, s: i32, sp: i32| format!("<Constrain Name=\"\" Type=\"{t}\" Value=\"{v}\" First=\"{f}\" FirstPos=\"{fp}\" Second=\"{s}\" SecondPos=\"{sp}\" Third=\"-2000\" ThirdPos=\"0\" IsDriving=\"1\" IsActive=\"1\"/>");
    let prop = |n: &str, x: &str| format!("<Property name=\"{n}\" type=\"x\">{x}</Property>");
    let f = |v: f64| format!("<Float value=\"{v}\"/>");
    let obj = |n: &str, p: &[String]| format!("<Object name=\"{n}\"><Properties>{}</Properties></Object>", p.join(""));
    let shape = |n: &str| prop("Shape", &format!("<Part file=\"{n}.brp\"/>"));
    let place = |z: f64| prop("Placement", &format!("<PropertyPlacement Px=\"0\" Py=\"0\" Pz=\"{z}\" Q0=\"0\" Q1=\"0\" Q2=\"0\" Q3=\"1\"/>"));
    let xml = format!(
        "<?xml version='1.0'?><Document><Objects>{}</Objects><ObjectData>{}{}{}{}{}{}{}</ObjectData></Document>",
        [("Spreadsheet::Sheet", "Sheet"), ("PartDesign::Body", "Body"), ("Sketcher::SketchObject", "Sketch"), ("PartDesign::Pad", "Pad"), ("Sketcher::SketchObject", "Sketch001"), ("PartDesign::Pocket", "Pocket"), ("PartDesign::Fillet", "Fillet")].map(|(t, n)| format!("<Object type=\"{t}\" name=\"{n}\"/>")).join(""),
        obj("Sheet", &[prop("cells", "<Cells><Cell address=\"A1\" content=\"=40mm\" alias=\"width\"/></Cells>")]),
        obj("Body", &[prop("Group", "<LinkList count=\"5\"><Link value=\"Sketch\"/><Link value=\"Pad\"/><Link value=\"Sketch001\"/><Link value=\"Pocket\"/><Link value=\"Fillet\"/></LinkList>"), prop("Tip", "<Link value=\"Fillet\"/>"), shape("Fillet")]),
        obj("Sketch", &[
            prop("Geometry", &format!("<GeometryList>{}{}{}{}</GeometryList>", line(0., 0., 40., 0.), line(40., 0., 40., 20.), line(40., 20., 0., 20.), line(0., 20., 0., 0.))),
            prop("Constraints", &format!("<ConstraintList>{}</ConstraintList>", [con(1, 0., 0, 2, 1, 1), con(1, 0., 1, 2, 2, 1), con(1, 0., 2, 2, 3, 1), con(1, 0., 3, 2, 0, 1), con(2, 0., 0, 0, -2000, 0), con(2, 0., 2, 0, -2000, 0), con(3, 0., 1, 0, -2000, 0), con(3, 0., 3, 0, -2000, 0), con(1, 0., 0, 1, -1, 1), con(7, 40., 0, 1, 0, 2), con(8, 20., 1, 1, 1, 2), con(7, 30., 2, 1, 2, 2).replace("IsActive=\"1\"", "IsActive=\"0\"")].join(""))),
            prop("ExpressionEngine", "<ExpressionEngine count=\"1\"><Expression path=\"Constraints[9]\" expression=\"Sheet.width\"/></ExpressionEngine>"),
            place(0.0),
        ]),
        obj("Pad", &[prop("Profile", "<LinkSub value=\"Sketch\" count=\"0\"/>"), prop("Type", "<Integer value=\"0\"/>"), prop("Length", &f(10.)), shape("Pad")]),
        obj("Sketch001", &[prop("Geometry", "<GeometryList><Geometry type=\"Part::GeomCircle\"><Circle CenterX=\"10\" CenterY=\"10\" CenterZ=\"0\" NormalX=\"0\" NormalY=\"0\" NormalZ=\"1\" AngleXU=\"0\" Radius=\"4\"/></Geometry></GeometryList>"), prop("Constraints", &format!("<ConstraintList>{}</ConstraintList>", con(11, 4., 0, 0, -2000, 0))), prop("AttachmentSupport", "<LinkSubList count=\"1\"><Link obj=\"Pad\" sub=\"Face6\"/></LinkSubList>"), place(10.0)]),
        obj("Pocket", &[prop("Profile", "<LinkSub value=\"Sketch001\" count=\"0\"/>"), prop("Type", "<Integer value=\"0\"/>"), prop("Length", &f(4.)), shape("Pocket")]),
        obj("Fillet", &[prop("Base", &format!("<LinkSub value=\"Pocket\" count=\"1\"><Sub value=\"Edge{idx}\"/></LinkSub>")), prop("Radius", &f(3.)), shape("Fillet")]),
    );
    let p = a.dir.join("part.FCStd");
    let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
    let o = zip::write::SimpleFileOptions::default();
    z.start_file("Document.xml", o).unwrap();
    z.write_all(xml.as_bytes()).unwrap();
    for n in ["Pad", "Pocket", "Fillet"] {
        z.start_file(format!("{n}.brp"), o).unwrap();
        z.write_all(&rd(&format!("{n}.brep"))).unwrap();
    }
    z.finish().unwrap();
    let r = a.ok("import_file", json!({"path": p, "new_doc": true}));
    assert_eq!((r["replaced_by_geometry"].clone(), r["parameters"].clone(), r["components"][0]["matches_original"].clone()), (json!(0), json!(1), json!(true)), "{r}");
    assert_eq!(a.types(), ["sketch", "extrude", "sketch", "extrude", "fillet"]);
    near(a.vol(), want);
    // a constraint switched off in FreeCAD comes over switched off, and it does not fight the 40 mm (decisions/0034)
    let g = a.ok("sketch_get", json!({"sketch": "Sketch"}));
    let off: Vec<&Value> = g["constraints"].as_object().unwrap().values().filter(|c| c["active"] == false).collect();
    assert!(off.len() == 1 && off[0]["type"] == "distance_x" && off[0]["value"] == 30.0, "{g}");
    // it is alive: the spreadsheet value drives the part, the pocket follows the top face
    a.ok("params_set", json!({"set": {"width": 60}}));
    near(a.vol(), want + 20.0 * 20.0 * 10.0);
    a.ok("feature_edit", json!({"feature": "Pad", "params": {"distance": 15}}));
    near(a.vol(), 60.0 * 20.0 * 15.0 - PI * 16.0 * 4.0 - (9.0 - PI * 9.0 / 4.0) * 15.0);
}

/// An ellipse with its axes and foci, and an arc of an ellipse that a line leaves along its tangent (decisions/0047).
#[test]
fn freecad_ellipses() {
    let a = A::new("fce");
    let g = |t: &str, x: String| format!("<Geometry type=\"Part::Geom{t}\">{x}<Construction value=\"{}\"/></Geometry>", (t != "Ellipse" && t != "ArcOfEllipse") as i32);
    let line = |x0: f64, y0: f64, x1: f64, y1: f64| g("LineSegment", format!("<LineSegment StartX=\"{x0}\" StartY=\"{y0}\" StartZ=\"0\" EndX=\"{x1}\" EndY=\"{y1}\" EndZ=\"0\"/>"));
    let point = |x: f64| g("Point", format!("<GeomPoint X=\"{x}\" Y=\"0\" Z=\"0\"/>"));
    let geo = [
        g("Ellipse", "<Ellipse CenterX=\"0\" CenterY=\"0\" CenterZ=\"0\" NormalX=\"0\" NormalY=\"0\" NormalZ=\"1\" MajorRadius=\"10\" MinorRadius=\"6\" AngleXU=\"0\"/>".into()),
        line(-10., 0., 10., 0.),
        line(0., -6., 0., 6.),
        point(8.),
        point(-8.),
        g("ArcOfEllipse", format!("<ArcOfEllipse CenterX=\"30\" CenterY=\"0\" CenterZ=\"0\" NormalX=\"0\" NormalY=\"0\" NormalZ=\"1\" MajorRadius=\"5\" MinorRadius=\"3\" AngleXU=\"0\" StartAngle=\"0\" EndAngle=\"{}\"/>", PI / 2.0)),
        line(35., 0., 35., -10.).replace("value=\"1\"", "value=\"0\""),
    ];
    let con = |t: i32, f: i32, fp: i32, s: i32, sp: i32, ia: i32| format!("<Constrain Name=\"\" Type=\"{t}\" InternalAlignmentType=\"{ia}\" Value=\"0\" First=\"{f}\" FirstPos=\"{fp}\" Second=\"{s}\" SecondPos=\"{sp}\" Third=\"-2000\" ThirdPos=\"0\" IsDriving=\"1\" IsActive=\"1\"/>");
    let cons = [con(15, 1, 0, 0, 0, 1), con(15, 2, 0, 0, 0, 2), con(15, 3, 1, 0, 0, 3), con(15, 4, 1, 0, 0, 4), con(5, 5, 1, 6, 1, 0)];
    let prop = |n: &str, x: &str| format!("<Property name=\"{n}\" type=\"x\">{x}</Property>");
    let xml = format!(
        "<?xml version='1.0'?><Document><Objects><Object type=\"Sketcher::SketchObject\" name=\"Sketch\"/></Objects><ObjectData><Object name=\"Sketch\"><Properties>{}{}{}</Properties></Object></ObjectData></Document>",
        prop("Geometry", &format!("<GeometryList>{}</GeometryList>", geo.join(""))),
        prop("Constraints", &format!("<ConstraintList>{}</ConstraintList>", cons.join(""))),
        prop("Placement", "<PropertyPlacement Px=\"0\" Py=\"0\" Pz=\"0\" Q0=\"0\" Q1=\"0\" Q2=\"0\" Q3=\"1\"/>"),
    );
    let p = a.dir.join("ellipses.FCStd");
    let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
    z.start_file("Document.xml", zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(xml.as_bytes()).unwrap();
    z.finish().unwrap();
    let r = a.ok("import_file", json!({"path": p, "new_doc": true}));
    assert!(r["lost_constraints"].as_object().is_none_or(|l| l.is_empty()), "{r}");
    let s = a.ok("sketch_get", json!({"sketch": "Sketch"}));
    let types: Vec<&str> = s["constraints"].as_object().unwrap().values().filter_map(|c| c["type"].as_str()).collect();
    assert_eq!(types, ["major_axis", "minor_axis", "focus", "focus", "coincident", "tangent"], "{s}");
    assert!(s["constraints"].as_object().unwrap().values().all(|c| c["problem"].is_null()), "{s}");
    assert_eq!((s["entities"]["e6"]["a"].clone(), s["entities"]["e6"]["b"].clone()), (json!([35.0, 0.0]), json!([30.0, 3.0])), "{s}");
    // the ellipse grows: the axes and foci follow
    let r = a.ok("sketch_edit", json!({"sketch": "Sketch", "drag": {"point": "e1.m", "to": [13, 0]}}));
    assert!(r["errors"].as_array().is_none_or(|e| e.is_empty()), "{r}");
    let s = a.ok("sketch_get", json!({"sketch": "Sketch"}));
    let xy = |e: &str, k: &str| [s["entities"][e][k][0].as_f64().unwrap(), s["entities"][e][k][1].as_f64().unwrap()];
    let d = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).hypot(p[1] - q[1]);
    let (c, m, rb) = (xy("e1", "c"), xy("e1", "m"), s["entities"]["e1"]["rb"].as_f64().unwrap());
    let (major, focus) = (d(c, m), d(c, xy("e4", "p")));
    assert!(major > 10.5 && (focus - (major * major - rb * rb).sqrt()).abs() < 1e-5, "{major} {focus} {rb} {s}");
    assert!(d(xy("e2", "b"), m) < 1e-6, "{s}");
}

/// A B-spline with its poles on construction circles, a weight and a line along its start (decisions/0048).
#[test]
fn freecad_bspline_poles() {
    let a = A::new("fcb");
    let poles = [[0., 0.], [3., 4.], [7., 5.], [10., 1.], [14., 2.]];
    let g = |t: &str, x: String, c: bool| format!("<Geometry type=\"Part::Geom{t}\">{x}<Construction value=\"{}\"/></Geometry>", c as i32);
    let mut geo = vec![g(
        "BSplineCurve",
        format!(
            "<BSplineCurve PolesCount=\"5\" KnotsCount=\"3\" Degree=\"3\" IsPeriodic=\"0\">{}<Knot Value=\"0\" Mult=\"4\"/><Knot Value=\"0.5\" Mult=\"1\"/><Knot Value=\"1\" Mult=\"4\"/></BSplineCurve>",
            poles.iter().map(|p| format!("<Pole X=\"{}\" Y=\"{}\" Z=\"0\" Weight=\"1\"/>", p[0], p[1])).collect::<String>()
        ),
        false,
    )];
    for p in poles {
        geo.push(g("Circle", format!("<Circle CenterX=\"{}\" CenterY=\"{}\" CenterZ=\"0\" NormalX=\"0\" NormalY=\"0\" NormalZ=\"1\" Radius=\"1\"/>", p[0], p[1]), true));
    }
    geo.push(g("LineSegment", "<LineSegment StartX=\"-3\" StartY=\"-4\" StartZ=\"0\" EndX=\"0\" EndY=\"0\" EndZ=\"0\"/>".into(), false));
    let con = |t: i32, f: i32, fp: i32, s: i32, sp: i32, ia: i32, k: i32| format!("<Constrain Name=\"\" Type=\"{t}\" InternalAlignmentType=\"{ia}\" InternalAlignmentIndex=\"{k}\" Value=\"1\" First=\"{f}\" FirstPos=\"{fp}\" Second=\"{s}\" SecondPos=\"{sp}\" Third=\"-2000\" ThirdPos=\"0\" IsDriving=\"1\" IsActive=\"1\"/>");
    let mut cons: Vec<String> = (0..5).map(|k| con(15, k + 1, 3, 0, 0, 9, k)).collect();
    cons.push(con(19, 1, 0, -2000, 0, 0, -1));
    cons.push(con(5, 6, 2, 0, 1, 0, -1));
    let prop = |n: &str, x: &str| format!("<Property name=\"{n}\" type=\"x\">{x}</Property>");
    let xml = format!(
        "<?xml version='1.0'?><Document><Objects><Object type=\"Sketcher::SketchObject\" name=\"Sketch\"/></Objects><ObjectData><Object name=\"Sketch\"><Properties>{}{}{}</Properties></Object></ObjectData></Document>",
        prop("Geometry", &format!("<GeometryList>{}</GeometryList>", geo.join(""))),
        prop("Constraints", &format!("<ConstraintList>{}</ConstraintList>", cons.join(""))),
        prop("Placement", "<PropertyPlacement Px=\"0\" Py=\"0\" Pz=\"0\" Q0=\"0\" Q1=\"0\" Q2=\"0\" Q3=\"1\"/>"),
    );
    let p = a.dir.join("bspline.FCStd");
    let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
    z.start_file("Document.xml", zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(xml.as_bytes()).unwrap();
    z.finish().unwrap();
    let r = a.ok("import_file", json!({"path": p, "new_doc": true}));
    assert!(r["lost_constraints"].as_object().is_none_or(|l| l.is_empty()), "{r}");
    assert!(r["notes"].to_string().contains("1 weight constraints are kept as fixed weights"), "{r}");
    let s = a.ok("sketch_get", json!({"sketch": "Sketch"}));
    let types: Vec<&str> = s["constraints"].as_object().unwrap().values().filter_map(|c| c["type"].as_str()).collect();
    assert_eq!(types, ["coincident", "coincident", "coincident", "coincident", "coincident", "coincident", "tangent"], "{s}");
    assert!(s["constraints"].as_object().unwrap().values().all(|c| c["problem"].is_null()), "{s}");
    assert_eq!(s["entities"]["e1"]["free_poles"], json!(true), "{s}");
    // the circle of the second pole is dragged: the pole follows, and the line turns to stay along the first leg
    let r = a.ok("sketch_edit", json!({"sketch": "Sketch", "drag": {"point": "e3.c", "to": [1, 5]}}));
    assert!(r["errors"].as_array().is_none_or(|e| e.is_empty()), "{r}");
    let s = a.ok("sketch_get", json!({"sketch": "Sketch"}));
    let xy = |v: &Value| [v[0].as_f64().unwrap(), v[1].as_f64().unwrap()];
    let (p0, p1, c) = (xy(&s["entities"]["e1"]["poles"][0]), xy(&s["entities"]["e1"]["poles"][1]), xy(&s["entities"]["e3"]["c"]));
    assert!((p1[0] - c[0]).hypot(p1[1] - c[1]) < 1e-6 && p1[0] < 2.5, "{s}");
    let (la, lb) = (xy(&s["entities"]["e7"]["a"]), xy(&s["entities"]["e7"]["b"]));
    let (u, w) = ([lb[0] - la[0], lb[1] - la[1]], [p1[0] - p0[0], p1[1] - p0[1]]);
    assert!((u[0] * w[1] - u[1] * w[0]).abs() / (u[0].hypot(u[1]) * w[0].hypot(w[1])) < 1e-6, "{s}");
}

#[test]
fn fusion_timeline() {
    let a = A::new("f3");
    let p = |x: f64, y: f64| json!({"type": "Point3D", "x": x, "y": y, "z": 0.0});
    let v = |x: f64, y: f64, z: f64| json!({"x": x, "y": y, "z": z});
    let xf = |z: f64| json!({"origin": v(0., 0., z), "x_axis": v(1., 0., 0.), "y_axis": v(0., 1., 0.), "z_axis": v(0., 0., 1.)});
    let q = |x: f64, e: &str| json!({"value": x, "expression": e});
    let steps: Vec<Value> = ["s1", "e1", "s2", "e2", "p1", "f1", "x1"].iter().map(|e| json!({ "entity": e })).collect();
    let l = |a: &str, b: &str| json!({"type": "SketchLine", "construction_geom": false, "start_point": a, "end_point": b});
    let f = json!({
        "tenon_fusion": 1, "parameters": [{"name": "wide", "expression": "60 mm", "comment": "width of the plate"}, {"name": "n", "expression": "6"}],
        "components": [{"id": "c1", "name": "Flange", "properties": {"volume": 0.0},
            "timeline": steps,
            "entities": {
                "s1": {"name": "Sketch1", "type": "Sketch", "transform": xf(0.), "points": {"a": p(-3., -3.), "b": p(3., -3.), "c": p(3., 3.), "d": p(-3., 3.)},
                    "curves": {"l1": l("a", "b"), "l2": l("b", "c"), "l3": l("c", "d"), "l4": l("d", "a")},
                    "constraints": {"1": {"type": "HorizontalConstraint", "line": "l1"}, "2": {"type": "HorizontalConstraint", "line": "l3"}, "3": {"type": "VerticalConstraint", "line": "l2"}, "4": {"type": "VerticalConstraint", "line": "l4"}},
                    "dimensions": {"1": {"type": "SketchLinearDimension", "orientation": "HorizontalDimensionOrientation", "entity_one": "a", "entity_two": "b", "is_driving": true, "parameter": q(6.0, "wide")}},
                    "profiles": {"p": {"loops": [{"is_outer": true, "profile_curves": [{"curve": "l1"}, {"curve": "l2"}, {"curve": "l3"}, {"curve": "l4"}]}], "properties": {"area": 36.0, "centroid": p(0., 0.)}}}},
                "e1": {"name": "Extrude1", "type": "ExtrudeFeature", "operation": "NewBodyFeatureOperation", "profiles": [{"sketch": "s1", "profile": "p"}], "extent_type": "OneSideFeatureExtentType", "extent_one": {"type": "DistanceExtentDefinition", "distance": q(1.0, "10 mm"), "taper_angle": q(0.0, "0 deg")}, "volume_after": 36.0},
                "s2": {"name": "Sketch2", "type": "Sketch", "transform": xf(1.), "reference_plane": {"type": "BRepFace"}, "points": {"m": p(2., 0.)}, "curves": {"k": {"type": "SketchCircle", "center_point": "m", "radius": 0.25}}, "constraints": {}, "dimensions": {"d": {"type": "SketchDiameterDimension", "entity": "k", "is_driving": true, "parameter": q(0.5, "5 mm")}},
                    "profiles": {"p": {"loops": [{"is_outer": true, "profile_curves": [{"curve": "k"}]}], "properties": {"area": PI * 0.0625, "centroid": p(2., 0.)}}}},
                "e2": {"name": "Hole", "type": "ExtrudeFeature", "operation": "CutFeatureOperation", "profiles": [{"sketch": "s2", "profile": "p"}], "extent_type": "OneSideFeatureExtentType", "extent_one": {"type": "ThroughAllExtentDefinition"}, "volume_after": 36.0 - PI * 0.0625},
                "p1": {"name": "Pattern", "type": "CircularPatternFeature", "features": ["Hole"], "axis": {"origin": v(0., 0., 0.), "direction": v(0., 0., 1.)}, "quantity": q(6.0, "n"), "total_angle": q(2.0 * PI, "360 deg"), "volume_after": 36.0 - 6.0 * PI * 0.0625},
                "f1": {"name": "Fillet1", "type": "FilletFeature", "edge_sets": [{"edges": [{"point": v(3., 3., 0.5), "length": 1.0}], "radius": q(0.5, "5 mm")}]},
                "x1": {"name": "Emboss1", "type": "EmbossFeature"}
            }}]
    });
    std::fs::write(a.dir.join("flange.json"), f.to_string()).unwrap();
    let r = a.ok("import_file", json!({"path": a.dir.join("flange.json"), "new_doc": true}));
    assert_eq!(a.types(), ["sketch", "extrude", "sketch", "extrude", "pattern_circular", "fillet"], "{r}");
    assert!(r["notes"].to_string().contains("Emboss1"), "what is lost is told: {r}");
    let hole = PI * 6.25 * 10.0;
    let corner = (25.0 - PI * 25.0 / 4.0) * 10.0;
    near(a.vol(), 36000.0 - 6.0 * hole - corner);
    a.ok("params_set", json!({"set": {"n": 4}}));
    near(a.vol(), 36000.0 - 4.0 * hole - corner);
}

#[test]
fn onshape_features() {
    let a = A::new("os");
    let qt = |id: &str, e: &str| json!({"btType": "BTMParameterQuantity-147", "parameterId": id, "expression": e, "value": 0.0, "units": ""});
    let en = |id: &str, v: &str| json!({"btType": "BTMParameterEnum-145", "parameterId": id, "value": v});
    let st = |id: &str, v: &str| json!({"btType": "BTMParameterString-149", "parameterId": id, "value": v});
    let reg = |f: &str| json!({"btType": "BTMParameterQueryList-148", "parameterId": "entities", "queries": [{"btType": "BTMIndividualSketchRegionQuery-140", "featureId": f, "queryString": format!("query = qSketchRegion(id + \"{f}\", true);"), "deterministicIds": ["JGC"]}]});
    let pl = |id: &str| json!({"btType": "BTMParameterQueryList-148", "parameterId": "sketchPlane", "queries": [{"btType": "BTMIndividualQuery-138", "deterministicIds": [id]}]});
    let line = |id: &str, x: f64, y: f64, dx: f64, dy: f64, l: f64| json!({"btType": "BTMSketchCurveSegment-155", "entityId": id, "startPointId": format!("{id}.start"), "endPointId": format!("{id}.end"), "startParam": 0.0, "endParam": l, "geometry": {"btType": "BTCurveGeometryLine-117", "pntX": x, "pntY": y, "dirX": dx, "dirY": dy}});
    let con = |t: &str, p: Vec<Value>| json!({"btType": "BTMSketchConstraint-2", "constraintType": t, "parameters": p});
    let co = |x: &str, y: &str| con("COINCIDENT", vec![st("localFirst", x), st("localSecond", y)]);
    let f = json!({"btType": "BTFeatureListResponse-2457", "features": [
        {"btType": "BTMFeature-134", "featureType": "assignVariable", "featureId": "Fvar", "name": "#w", "parameters": [st("name", "w"), qt("lengthValue", "2 in")]},
        {"btType": "BTMSketch-151", "featureType": "newSketch", "featureId": "FaaaaaaaaaaS", "name": "Sketch 1", "parameters": [pl("JDC")],
            "entities": [line("b", 0., 0., 1., 0., 0.05), line("r", 0.05, 0., 0., 1., 0.03), line("t", 0.05, 0.03, -1., 0., 0.05), line("l", 0., 0.03, 0., -1., 0.03)],
            "constraints": [co("b.end", "r.start"), co("r.end", "t.start"), co("t.end", "l.start"), co("l.end", "b.start"), con("HORIZONTAL", vec![st("localFirst", "b")]), con("HORIZONTAL", vec![st("localFirst", "t")]), con("VERTICAL", vec![st("localFirst", "r")]), con("VERTICAL", vec![st("localFirst", "l")]),
                con("LENGTH", vec![st("localFirst", "b"), qt("length", "#w - 0.8 mm")]), con("LENGTH", vec![st("localFirst", "r"), qt("length", "30 mm")])]},
        {"btType": "BTMFeature-134", "featureType": "extrude", "featureId": "FaaaaaaaaaaE", "name": "Extrude 1", "parameters": [reg("FaaaaaaaaaaS"), en("bodyType", "SOLID"), en("operationType", "NEW"), en("endBound", "BLIND"), qt("depth", "10 mm")]},
        {"btType": "BTMSketch-151", "featureType": "newSketch", "featureId": "FaaaaaaaaaaC", "name": "Sketch 2", "parameters": [pl("JHD")], "constraints": [],
            "entities": [{"btType": "BTMSketchCurve-4", "entityId": "c", "centerId": "c.center", "geometry": {"btType": "BTCurveGeometryCircle-115", "radius": 0.004, "xCenter": 0.02, "yCenter": 0.015, "xDir": 1.0, "yDir": 0.0, "clockwise": false}}]},
        {"btType": "BTMFeature-134", "featureType": "extrude", "featureId": "FaaaaaaaaaaR", "name": "Extrude 2", "parameters": [reg("FaaaaaaaaaaC"), en("operationType", "REMOVE"), en("endBound", "THROUGH_ALL")]},
        {"btType": "BTMFeature-134", "featureType": "fillet", "featureId": "FaaaaaaaaaaF", "name": "Fillet 1", "parameters": [{"btType": "BTMParameterQueryList-148", "parameterId": "entities", "queries": [{"btType": "BTMIndividualQuery-138", "deterministicIds": ["JX1"]}]}, qt("radius", "5 mm")]}],
        "planes": {"FaaaaaaaaaaC": {"origin": [0.0, 0.0, 0.01], "x": [1, 0, 0], "normal": [0, 0, 1]}},
        "details": {"FaaaaaaaaaaF": {"bodies": [{"edges": [{"id": "JX1", "geometry": {"midPoint": [0.0, 0.0, 0.005], "length": 0.01}, "curve": {"type": "line"}}]}]}},
        "volume": (50.0 * 30.0 * 10.0 - PI * 160.0 - (25.0 - PI * 25.0 / 4.0) * 10.0) * 1e-9});
    std::fs::write(a.dir.join("part.json"), f.to_string()).unwrap();
    let r = a.ok("import_file", json!({"path": a.dir.join("part.json"), "new_doc": true}));
    assert_eq!(a.types(), ["sketch", "extrude", "sketch", "extrude", "fillet"], "{r}");
    assert_eq!(r["components"][0]["matches_original"], true, "{r}");
    a.ok("params_set", json!({"set": {"w": "60.8 mm"}}));
    near(a.vol(), 60.0 * 300.0 - PI * 160.0 - (25.0 - PI * 25.0 / 4.0) * 10.0);
}

#[test]
fn features_from_plain_geometry() {
    let a = A::new("rec");
    let round = |name: &str, build: &dyn Fn(&A)| -> (Vec<String>, Value) {
        a.ok("doc_new", json!({"name": name}));
        build(&a);
        let p = a.dir.join(format!("{name}.step"));
        a.ok("export_file", json!({"path": p}));
        a.ok("import_file", json!({"path": p, "new_doc": true}));
        let v = a.vol();
        let r = a.ok("recognize_features", json!({}));
        near(a.vol(), v);
        (a.types(), r)
    };
    let (t, r) = round("plate", &|a| {
        a.ok("sketch", json!({"name": "S", "shapes": [{"type": "rect", "center": [5, 0], "w": 60, "h": 40}]}));
        a.ok("feature_add", json!({"type": "extrude", "name": "E", "params": {"profile": "S", "distance": 8}}));
        a.ok("feature_add", json!({"type": "hole", "params": {"on": {"faces": {"normal": "Z"}}, "at": [[25, 12], [-15, 12], [25, -12], [-15, -12]], "screw": "M5", "kind": "counterbore"}}));
        a.ok("feature_add", json!({"type": "hole", "params": {"on": {"faces": {"normal": "Z"}}, "at": [[5, 0]], "d": 10, "depth": 4}}));
        a.ok("feature_add", json!({"type": "fillet", "params": {"edges": {"parallel": "Z", "convex": true}, "r": 5}}));
    });
    assert_eq!(r["complete"], true, "{r}");
    assert_eq!(t, ["sketch", "extrude", "hole", "hole", "fillet"], "{r}");
    // the rebuilt history works
    let o = a.ok("doc_overview", json!({"full": true}));
    let h = o["components"][0]["features"].as_array().unwrap().iter().find(|f| f["params"]["kind"] == "counterbore").unwrap().clone();
    assert_eq!(h["params"]["at"].as_array().unwrap().len(), 4);
    a.ok("feature_edit", json!({"feature": h["id"], "params": {"d": 6}}));
    let (t, r) = round("step", &|a| {
        a.ok("feature_add", json!({"type": "box", "params": {"size": [60, 40, 10]}}));
        a.ok("feature_add", json!({"type": "box", "params": {"size": [20, 40, 25], "at": [20, 0, 0]}}));
    });
    // seen from the side it is one L-shaped profile
    assert_eq!((t, r["complete"].clone()), (vec!["sketch".to_string(), "extrude".into()], json!(true)), "{r}");
    let (t, r) = round("boss", &|a| {
        a.ok("feature_add", json!({"type": "box", "params": {"size": [60, 40, 10]}}));
        a.ok("feature_add", json!({"type": "cylinder", "params": {"d": 20, "h": 30}}));
    });
    assert_eq!((t, r["complete"].clone()), (vec!["sketch".to_string(), "extrude".into(), "sketch".into(), "extrude".into()], json!(true)), "{r}");
    let (t, r) = round("shaft", &|a| {
        a.ok("sketch", json!({"name": "S", "plane": "XZ", "shapes": [{"type": "polyline", "closed": true, "pts": [[0, 0], [10, 0], [10, 20], [6, 24], [6, 50], [0, 50]]}]}));
        a.ok("feature_add", json!({"type": "revolve", "params": {"profile": "S", "axis": "Z"}}));
    });
    assert_eq!((t, r["complete"].clone()), (vec!["sketch".to_string(), "revolve".into()], json!(true)), "{r}");
}
