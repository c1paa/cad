//! Geometric questions with numbers for answers: how thick is the wall, how much room is between the parts,
//! what hangs over for 3D printing. Agents check a result with these instead of guessing from a picture.
use super::*;
use crate::engine::mesh_tol;
use crate::export::{placed_shapes, visible, Vis};
use glam::DVec3;
use tenon_kernel::{Kind, Shape};

fn parts(c: &Cx, a: &Value) -> R<(Arc<Snap>, Vec<Vis>)> {
    let d = c.doc(a)?;
    let s = d.snap();
    let top = comp_id(&s.view, a)?;
    let mut l: Vec<Vis> = visible(&s, &top)
        .into_iter()
        .filter(|v| !v.hidden && v.body.solid())
        .collect();
    if let Some(b) = a["only"].as_array() {
        l.retain(|v| {
            b.iter().filter_map(|x| x.as_str()).any(|x| {
                x == v.body.id
                    || x.eq_ignore_ascii_case(&v.body.name)
                    || x.eq_ignore_ascii_case(&v.name)
                    || s.view.comps[&v.comp].name.eq_ignore_ascii_case(x)
            })
        });
    }
    if l.is_empty() {
        return Err("there is no solid to look at".into());
    }
    Ok((s, l))
}

/// Triangles of a placed solid with the face each one belongs to: (centre, normal, area, face).
fn triangles(s: &Shape, most: usize) -> R<Vec<(DVec3, DVec3, f64, usize)>> {
    let (lin, ang) = mesh_tol(s);
    let m = s.mesh(lin * 2.0, ang * 1.5)?;
    let p = |i: u32| DVec3::from(m.pos[i as usize].map(|x| x as f64));
    let mut out = vec![];
    for f in 0..m.face_start.len().saturating_sub(1) {
        let (a, b) = (m.face_start[f] as usize, m.face_start[f + 1] as usize);
        for t in m.idx[a..b].chunks_exact(3) {
            let (x, y, z) = (p(t[0]), p(t[1]), p(t[2]));
            let n = (y - x).cross(z - x);
            let ar = n.length() / 2.0;
            if ar > 1e-12 {
                out.push(((x + y + z) / 3.0, n.normalize(), ar, f));
            }
        }
    }
    // keep every face represented, then thin out evenly
    if out.len() > most {
        let step = out.len().div_ceil(most);
        let mut seen = std::collections::BTreeSet::new();
        let mut kept = vec![];
        for (i, t) in out.iter().enumerate() {
            if seen.insert(t.3) || i % step == 0 {
                kept.push(*t);
            }
        }
        out = kept;
    }
    Ok(out)
}

/// Thinnest wall of placed solids, probed from `samples` points of their surface.
pub fn min_wall(l: &[Vis], samples: usize) -> R<Option<f64>> {
    let mut best: Option<f64> = None;
    for s in placed_shapes(l)? {
        let eps = (4.0 * mesh_tol(&s).0).max(1e-3);
        for (p, n, _, _) in triangles(&s, samples)? {
            if let Some((d, _, _)) = s.ray(p - n * eps, -n) {
                best = Some(best.map_or(d + eps, |b: f64| b.min(d + eps)));
            }
        }
    }
    Ok(best)
}

fn wall(c: &Cx, a: &Value) -> R<Value> {
    let (_, l) = parts(c, a)?;
    let below = a["below"].as_f64();
    let mut places: Vec<(f64, DVec3, String, String)> = vec![];
    for (v, s) in l.iter().zip(placed_shapes(&l)?) {
        let t = s.topo();
        // a mesh point lies off a curved face by up to the mesh tolerance: start that far inside
        let eps = (4.0 * mesh_tol(&s).0).max(1e-3);
        let probe = |p: DVec3, n: DVec3| -> Option<f64> {
            let (d, _, _) = s.ray(p - n * eps, -n)?;
            Some(d + eps)
        };
        if let Some(at) = a["at"].as_array() {
            // one point: the nearest face gives the direction
            let p = DVec3::new(
                at.first().and_then(|x| x.as_f64()).unwrap_or(0.0),
                at.get(1).and_then(|x| x.as_f64()).unwrap_or(0.0),
                at.get(2).and_then(|x| x.as_f64()).unwrap_or(0.0),
            );
            // the face the point lies on, then the normal of its nearest triangle
            let dot = Shape::sphere(
                &tenon_kernel::Frame {
                    o: p,
                    ..tenon_kernel::Frame::XY
                },
                1e-6,
                "p",
            )?;
            let Some((fi, gap)) = (0..t.faces.len())
                .filter_map(|i| {
                    Shape::distance(&s, Kind::Face, i, &dot, Kind::Body, 0)
                        .ok()
                        .map(|d| (i, d.0))
                })
                .min_by(|x, y| x.1.total_cmp(&y.1))
            else {
                continue;
            };
            if gap > 0.05 {
                continue;
            }
            let tri = triangles(&s, 200000)?;
            let Some(n) = tri
                .iter()
                .filter(|x| x.3 == fi)
                .min_by(|x, y| x.0.distance(p).total_cmp(&y.0.distance(p)))
            else {
                continue;
            };
            if let Some(d) = probe(p, n.1) {
                places.push((
                    d,
                    p,
                    t.faces.get(n.3).map_or(String::new(), |f| f.name.clone()),
                    v.name.clone(),
                ));
            }
            continue;
        }
        for (p, n, _, f) in triangles(&s, a["samples"].as_u64().unwrap_or(1500) as usize)? {
            if let Some(d) = probe(p, n) {
                places.push((
                    d,
                    p,
                    t.faces.get(f).map_or(String::new(), |f| f.name.clone()),
                    v.name.clone(),
                ));
            }
        }
    }
    if places.is_empty() {
        return Err(if a["at"].is_null() {
            "no wall could be measured".into()
        } else {
            "'at' is not on the surface of a solid".into()
        });
    }
    places.sort_by(|x, y| x.0.total_cmp(&y.0));
    let one = |x: &(f64, DVec3, String, String)| json!({"thickness": r4(x.0), "at": v3(x.1), "face": x.2, "part": x.3});
    if !a["at"].is_null() {
        return Ok(one(&places[0]));
    }
    // the thinnest place of each face, thinnest first
    let mut per: Vec<&(f64, DVec3, String, String)> = vec![];
    for x in &places {
        if !per.iter().any(|y| y.2 == x.2 && y.3 == x.3) {
            per.push(x);
        }
    }
    let thin: Vec<Value> = per
        .iter()
        .filter(|x| below.is_none_or(|b| x.0 < b))
        .take(12)
        .map(|x| one(x))
        .collect();
    let mut o = json!({"min": r4(places[0].0), "at": v3(places[0].1), "face": places[0].2, "part": places[0].3, "thinnest_faces": thin, "samples": places.len()});
    if let Some(b) = below {
        o["below"] = json!(b);
        o["ok"] = json!(places[0].0 >= b);
    }
    Ok(o)
}

/// Area that needs support in 3D printing: faces looking down more than `ang` degrees from the vertical, not on the plate.
pub fn overhang_area(l: &[Vis], up: DVec3, ang: f64) -> R<f64> {
    let sh = placed_shapes(l)?;
    let lim = -(ang.to_radians()).sin();
    let floor = sh
        .iter()
        .flat_map(|q| {
            let p = q.props();
            (0..8).map(move |k| {
                DVec3::new(
                    [p.min.x, p.max.x][k & 1],
                    [p.min.y, p.max.y][(k >> 1) & 1],
                    [p.min.z, p.max.z][k >> 2],
                )
                .dot(up)
            })
        })
        .fold(f64::INFINITY, f64::min);
    let mut total = 0.0;
    for s in &sh {
        for (p, n, ar, _) in triangles(s, 200000)? {
            if n.dot(up) < lim && p.dot(up) > floor + 0.05 {
                total += ar;
            }
        }
    }
    Ok(total)
}

/// The smallest gap between bodies that do not touch, up to `below`; None when no two come that close.
pub fn min_gap(l: &[Vis], below: f64) -> R<Option<f64>> {
    let sh = placed_shapes(l)?;
    let bb: Vec<_> = sh.iter().map(|s| s.props()).collect();
    let mut best: Option<f64> = None;
    for i in 0..sh.len() {
        for j in i + 1..sh.len() {
            let g = (bb[i].min - bb[j].max)
                .max(bb[j].min - bb[i].max)
                .max(DVec3::ZERO)
                .length();
            if g > below || best.is_some_and(|b| g >= b) {
                continue;
            }
            if let Ok((d, _, _)) = Shape::distance(&sh[i], Kind::Body, 0, &sh[j], Kind::Body, 0) {
                if d >= 1e-4 && d <= below && best.is_none_or(|b| d < b) {
                    best = Some(d);
                }
            }
        }
    }
    Ok(best)
}

fn clearance(c: &Cx, a: &Value) -> R<Value> {
    let (_, l) = parts(c, a)?;
    if l.len() < 2 {
        return Err("clearance needs at least two parts or bodies".into());
    }
    let below = a["below"].as_f64().unwrap_or(1.0);
    let sh = placed_shapes(&l)?;
    let bb: Vec<_> = sh.iter().map(|s| s.props()).collect();
    let mut pairs = vec![];
    for i in 0..l.len() {
        for j in i + 1..l.len() {
            let gap = (bb[i].min - bb[j].max)
                .max(bb[j].min - bb[i].max)
                .max(DVec3::ZERO)
                .length();
            if gap <= below {
                pairs.push((i, j));
            }
        }
    }
    use rayon::prelude::*;
    let mut r: Vec<(f64, Value)> = pairs
        .par_iter()
        .filter_map(|(i, j)| {
            let (d, p, q) = Shape::distance(&sh[*i], Kind::Body, 0, &sh[*j], Kind::Body, 0).ok()?;
            (d <= below).then(|| (d, json!({"a": l[*i].name, "b": l[*j].name, "gap": r4(d), "between": [v3(p), v3(q)], "touching": d < 1e-4})))
        })
        .collect();
    r.sort_by(|x, y| x.0.total_cmp(&y.0));
    let close: Vec<Value> = r
        .iter()
        .filter(|x| x.0 >= 1e-4)
        .map(|x| x.1.clone())
        .take(30)
        .collect();
    let touching = r.iter().filter(|x| x.0 < 1e-4).count();
    Ok(
        json!({"below": below, "close": close, "touching_pairs": touching, "min_gap": close.first().map(|x| x["gap"].clone()), "note": "pairs that touch or overlap are counted, not listed: check lists overlaps"}),
    )
}

fn overhang(c: &Cx, a: &Value) -> R<Value> {
    let (_, l) = parts(c, a)?;
    let up = match a["up"].as_array() {
        Some(u) => DVec3::new(
            u.first().and_then(|x| x.as_f64()).unwrap_or(0.0),
            u.get(1).and_then(|x| x.as_f64()).unwrap_or(0.0),
            u.get(2).and_then(|x| x.as_f64()).unwrap_or(1.0),
        )
        .normalize_or(DVec3::Z),
        None => DVec3::Z,
    };
    let ang = a["angle"].as_f64().unwrap_or(45.0).clamp(0.0, 89.0);
    // a face needs support when it looks down by more than `ang` from the vertical wall
    let lim = -(ang.to_radians()).sin();
    let mut faces: std::collections::BTreeMap<(String, String), (f64, f64)> = Default::default();
    let (mut total, mut area_all) = (0.0, 0.0);
    let sh = placed_shapes(&l)?;
    // what rests on the build plate needs nothing
    let floor = sh
        .iter()
        .flat_map(|q| {
            let p = q.props();
            (0..8).map(move |k| {
                DVec3::new(
                    [p.min.x, p.max.x][k & 1],
                    [p.min.y, p.max.y][(k >> 1) & 1],
                    [p.min.z, p.max.z][k >> 2],
                )
                .dot(up)
            })
        })
        .fold(f64::INFINITY, f64::min);
    for (v, s) in l.iter().zip(&sh) {
        let t = s.topo();
        for (p, n, ar, f) in triangles(s, 200000)? {
            area_all += ar;
            if n.dot(up) < lim && p.dot(up) > floor + 0.05 {
                total += ar;
                let e = faces
                    .entry((
                        v.name.clone(),
                        t.faces.get(f).map_or(String::new(), |x| x.name.clone()),
                    ))
                    .or_insert((0.0, f64::INFINITY));
                e.0 += ar;
                e.1 = e.1.min(p.dot(up) - floor);
            }
        }
    }
    let mut l: Vec<_> = faces.into_iter().collect();
    l.sort_by(|x, y| y.1 .0.total_cmp(&x.1 .0));
    Ok(json!({
        "angle": ang, "up": v3(up), "area_needing_support": r4(total), "share_of_surface": r4(total / area_all.max(1e-12)),
        "faces": l.iter().take(20).map(|((p, f), (ar, h))| json!({"part": p, "face": f, "area": r4(*ar), "height": r4(*h)})).collect::<Vec<_>>(),
        "ok": total < 1e-6,
    }))
}

fn query(c: &Cx, a: &Value) -> R<Reply> {
    Ok(match a["what"].as_str().unwrap_or("") {
        "wall" => wall(c, a)?,
        "clearance" => clearance(c, a)?,
        "overhang" => overhang(c, a)?,
        x => return Err(format!("unknown question '{x}': wall, clearance, overhang")),
    }
    .into())
}

/// The blank a sheet metal feature is bent from.
fn flat_pattern(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s = d.snap();
    let of = if a["component"].is_null() {
        None
    } else {
        Some(comp_id(&s.view, a)?)
    };
    let f = match a["feature"].as_str() {
        Some(x) => s.view.feature(x, of.as_deref())?.clone(),
        None => {
            let l: Vec<_> = s
                .view
                .comps
                .values()
                .filter(|c| of.as_ref().is_none_or(|o| *o == c.id))
                .flat_map(|c| c.features.iter().filter(|f| f.ty == "sheet_metal"))
                .cloned()
                .collect();
            match l.len() {
                1 => l[0].clone(),
                0 => return Err("there is no sheet metal feature".into()),
                _ => {
                    return Err(format!(
                        "several sheet metal features, say which in 'feature': {}",
                        l.iter()
                            .map(|f| f.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ))
                }
            }
        }
    };
    if f.ty != "sheet_metal" {
        return Err(format!("'{}' is a {}, not sheet metal", f.name, f.ty));
    }
    let st = &s.result(&f.comp)?.state;
    let num = |k: &str| -> R<Option<f64>> {
        f.p.get(k)
            .filter(|v| !v.is_null())
            .map(|v| s.scope.num(v))
            .transpose()
    };
    let t = num("t")?.ok_or("the feature has no thickness")?;
    let w = num("width")?.ok_or("the feature has no width")?;
    let k = st.sketch(f.p.get("profile").and_then(|v| v.as_str()).unwrap_or(""))?;
    let kf = num("k")?.unwrap_or(0.44);
    let mut plan = crate::sheet::from_sketch(
        k,
        t,
        num("r")?.unwrap_or(t),
        kf,
        f.p.get("flip").and_then(|v| v.as_bool()).unwrap_or(false),
    )?;
    // flanges on the two ends of the sheet lengthen the blank; others are not unfolded yet
    let mut elsewhere = vec![];
    let feats = s
        .view
        .comps
        .get(&f.comp)
        .map(|c| c.features.clone())
        .unwrap_or_default();
    for g in feats.iter().filter(|g| g.ty == "flange" && !g.suppressed) {
        let e = g.p.get("edges").map(|v| v.to_string()).unwrap_or_default();
        let has = |k: &str| {
            [&f.id, &f.name]
                .iter()
                .any(|n| e.contains(&format!("{n}.{k}")))
        };
        let (at_start, at_end) = (has("edge_start"), has("edge_end"));
        if !at_start && !at_end {
            if has("") {
                elsewhere.push(g.name.clone());
            }
            continue;
        }
        let gn = |k: &str| -> R<Option<f64>> {
            g.p.get(k)
                .filter(|v| !v.is_null())
                .map(|v| s.scope.num(v))
                .transpose()
        };
        let (len, ang) = (gn("length")?.unwrap_or(0.0), gn("angle")?.unwrap_or(90.0));
        let ba = crate::sheet::allowance(ang, gn("r")?.unwrap_or(t), t, gn("k")?.unwrap_or(kf));
        if at_end {
            plan.bends.push(crate::sheet::Bend {
                angle: ang,
                at: plan.flat + ba / 2.0,
                allowance: ba,
            });
            plan.flat += ba + len;
        }
        if at_start {
            for b in plan.bends.iter_mut() {
                b.at += ba + len;
            }
            plan.bends.insert(
                0,
                crate::sheet::Bend {
                    angle: ang,
                    at: len + ba / 2.0,
                    allowance: ba,
                },
            );
            plan.flat += ba + len;
        }
    }
    let mut o = json!({
        "feature": f.name, "thickness": r4(t), "k_factor": kf,
        "flat_size": [r4(plan.flat), r4(w)],
        "bends": plan.bends.iter().map(|b| json!({"angle": r4(b.angle), "direction": if b.angle > 0.0 { "up" } else { "down" }, "at": r4(b.at), "allowance": r4(b.allowance)})).collect::<Vec<_>>(),
    });
    if !elsewhere.is_empty() {
        o["not_unfolded"] = json!(elsewhere);
        o["note"] = json!("flanges on the sides of the sheet are not in the blank yet; only flanges on its two ends are");
    }
    if let Some(p) = a["path"].as_str() {
        let p = super::docs::expand(p);
        if p.extension().is_none_or(|e| !e.eq_ignore_ascii_case("dxf")) {
            return Err("the flat pattern is written as .dxf".into());
        }
        std::fs::write(&p, crate::sheet::flat_dxf(&plan, w))
            .map_err(|e| format!("{}: {e}", p.display()))?;
        o["file"] = json!(p);
    }
    Ok(o.into())
}

pub static TOOLS: &[Tool] = &[Tool {
    name: "flat_pattern", group: "inspect",
    doc: "Unfolds a sheet metal feature: size of the blank, and each bend with its angle, direction and position along the blank (K-factor of the feature). 'path' writes the blank with its bend lines as DXF for cutting.",
    props: r#"{"doc":null,"component":null,"feature":{"type":"string","description":"sheet metal feature; default the only one"},"path":{"type":"string","description":"write the flat pattern to this .dxf"}}"#,
    required: &[], read: true, run: flat_pattern,
}, Tool {
    name: "query", group: "inspect",
    doc: "Answers geometric questions with numbers. wall: thinnest wall of the solids, or the thickness at one point 'at'; with 'below' lists the faces thinner than that. clearance: smallest gaps between parts of an assembly, up to 'below' mm (default 1). overhang: faces that need support in 3D printing, looking down more than 'angle' (default 45) from the 'up' direction.",
    props: r#"{"doc":null,"component":null,"what":{"type":"string","enum":["wall","clearance","overhang"],"description":"the question"},"at":{"type":"array","items":{"type":"number"},"description":"wall: point on the surface, [x,y,z]"},"below":{"type":"number","description":"wall: report faces thinner than this; clearance: largest gap to report, mm"},"angle":{"type":"number","description":"overhang: degrees from the vertical, default 45"},"up":{"type":"array","items":{"type":"number"},"description":"overhang: build direction, default [0,0,1]"},"only":{"type":"array","items":{"type":"string"},"description":"only these bodies or parts"},"samples":{"type":"integer","description":"wall: points to probe, default 1500"}}"#,
    required: &["what"], read: true, run: query,
}];
