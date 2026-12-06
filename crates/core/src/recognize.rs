//! Turning a plain solid back into features: fillets, holes, then a base made of extrusions or a revolve.
//!
//! The solid is undressed step by step with the healing operations of the kernel. What was taken off is put
//! back as parametric features, and the result is only accepted when it equals the original.
use crate::engine::{Doc, Engine};
use crate::import::Build;
use crate::replay::{near, round, Replay};
use crate::sketch::{Items, Maker};
use crate::tools::{r4, set};
use glam::DVec3;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
use tenon_kernel::{Draw2, Frame, Shape};

type R<T> = Result<T, String>;

struct Hole {
    at: DVec3,
    /// into the material
    dir: DVec3,
    p: Value,
    /// cylinders and cones that fill it again: from, radius, to, radius
    plugs: Vec<[f64; 4]>,
}

struct Blend {
    r: f64,
    /// names of the two faces that the rounding connected
    pair: (String, String),
    mid: DVec3,
}

pub fn run(e: &Arc<Engine>, d: &Arc<Doc>, comp: &str, a: &Value, by: &str) -> R<Value> {
    let s = d.snap();
    let c = s.view.comps.get(comp).ok_or("no such component")?;
    let f = match a["feature"].as_str() {
        Some(n) => s.view.feature(n, Some(comp))?.clone(),
        None => c
            .features
            .iter()
            .find(|f| f.ty == "import")
            .cloned()
            .ok_or("the component has no imported geometry")?,
    };
    if f.ty != "import" {
        return Err(format!("'{}' is not imported geometry", f.name));
    }
    if c.features.last().map(|x| &x.id) != Some(&f.id) {
        return Err("features were added after the import already: they refer to its faces, so it cannot be replaced".into());
    }
    let r = e.state_at(d, comp, &f.id, false)?;
    let mine: Vec<&crate::geo::Body> = r.state.bodies.iter().filter(|b| b.by == f.id).collect();
    if mine.len() != 1 || mine[0].mesh {
        return Err(format!(
            "recognition needs one solid, this import has {}",
            if mine.iter().any(|b| b.mesh) {
                "a mesh".to_string()
            } else {
                mine.len().to_string()
            }
        ));
    }
    let solid = mine[0].shape.clone();
    let plan = undress(&solid);
    let found =
        json!({"fillets": plan.blends.len(), "holes": plan.holes.len(), "base": plan.base_kind});
    if a["dry_run"].as_bool() == Some(true) {
        return Ok(json!({ "found": found }));
    }
    let others: Vec<String> = c
        .features
        .iter()
        .filter(|x| x.id != f.id)
        .map(|x| x.id.clone())
        .collect();
    if !others.is_empty() && others.iter().any(|_| r.state.bodies.len() > 1) {
        return Err(
            "the component has other bodies: put the import into a component of its own".into(),
        );
    }
    let (out, ..) = e.edit(d, &format!("recognize {}", f.name), by, |st, v| {
        let sc = v.scope();
        let mut b = Build::new(st);
        let mut tries = vec![];
        // everything, then without roundings, then holes only on the undressed body
        for (fil, base) in [(true, true), (false, true), (true, false), (false, false)] {
            if !fil && plan.blends.is_empty() && base {
                continue;
            }
            let mut r = Replay::new(comp, &sc);
            match rebuild(&plan, &solid, &mut r, &mut b, fil, base, &f.name) {
                Ok(()) if r.matches(&solid) && near(r.st.bodies.iter().map(|b| b.shape.props().area).sum(), solid.props().area) => {
                    let kinds: Vec<String> = r.feats.iter().map(|f| f.ty.clone()).collect();
                    if kinds.iter().all(|k| k == "import") {
                        break;
                    }
                    b.set(&f.id, "_del", json!(true));
                    let notes = r.notes.clone();
                    r.store(&mut b);
                    let full = kinds.iter().all(|k| k != "import");
                    return Ok((b.sets, json!({"found": found, "features": kinds, "complete": full, "matches_original": true, "volume": r4(solid.props().volume), "notes": notes,
                        "summary": format!("{} features replace the imported solid{}", kinds.len(), if full { "" } else { "; a simplified body without history is left as the base" })})));
                }
                Ok(()) => {
                    let (p, q) = (r.volume(), solid.props());
                    tries.push(format!("the rebuilt solid differs from the original: volume {} instead of {}, area {} instead of {}", r4(p), r4(q.volume), r4(r.st.bodies.iter().map(|b| b.shape.props().area).sum()), r4(q.area)));
                }
                Err(m) => tries.push(m),
            }
        }
        tries.dedup();
        let _ = set;
        Ok((vec![], json!({"found": found, "features": [], "complete": false, "matches_original": true, "notes": tries, "summary": "nothing was changed: the shape could not be rebuilt exactly. Press Pull and Delete Face still work on it"})))
    })?;
    Ok(out)
}

struct Plan {
    /// the solid without holes and roundings
    core: Shape,
    holes: Vec<Hole>,
    /// body with holes but without roundings, and the roundings, outermost last
    blends: Vec<Blend>,
    base_kind: &'static str,
}

fn undress(s: &Shape) -> Plan {
    let mut cur = s.with_names("i");
    let mut blends = vec![];
    // roundings: cylinders, tori and balls that run smoothly into their neighbours
    for _ in 0..4 {
        let t = cur.topo();
        let soft: Vec<usize> = (0..t.faces.len())
            .filter(|i| {
                let f = &t.faces[*i];
                matches!(f.kind.as_str(), "cylinder" | "torus" | "sphere")
                    && f.edges
                        .iter()
                        .filter(|e| {
                            t.edges[**e].convexity == "smooth" && t.edges[**e].faces.len() == 2
                        })
                        .count()
                        >= 2
            })
            .collect();
        if soft.is_empty() {
            break;
        }
        let Ok(n) = cur.delete_faces(&soft) else {
            break;
        };
        if n.check().is_some() || n.solid_count() != 1 {
            break;
        }
        let nt = n.topo();
        let mut found = vec![];
        for i in &soft {
            let f = &t.faces[*i];
            if f.kind != "cylinder" && f.kind != "torus" {
                continue; // corners come back by themselves
            }
            // the two long neighbours
            let mut nb: Vec<(f64, usize)> = f
                .edges
                .iter()
                .filter(|e| t.edges[**e].convexity == "smooth")
                .filter_map(|e| {
                    t.edges[*e]
                        .faces
                        .iter()
                        .find(|g| *g != i)
                        .map(|g| (t.edges[*e].length, *g))
                })
                .filter(|x| !soft.contains(&x.1))
                .collect();
            nb.sort_by(|a, b| b.0.total_cmp(&a.0));
            nb.dedup_by_key(|x| x.1);
            if nb.len() >= 2 {
                let r = if f.kind == "torus" {
                    f.radius2
                } else {
                    f.radius
                };
                found.push(Blend {
                    r: r.unwrap_or(0.0),
                    pair: (t.faces[nb[0].1].name.clone(), t.faces[nb[1].1].name.clone()),
                    mid: f.center,
                });
            }
        }
        let _ = nt;
        blends.extend(found);
        cur = n;
    }
    // holes: inner cylinders that go all the way round
    let mut holes = vec![];
    let t = cur.topo();
    let full = |i: usize| {
        let f = &t.faces[i];
        f.inner
            && f.kind == "cylinder"
            && f.edges
                .iter()
                .filter(|e| t.edges[**e].kind == "circle")
                .count()
                >= 2
    };
    let mut done: Vec<usize> = vec![];
    let mut gone: Vec<usize> = vec![];
    for i in (0..t.faces.len()).filter(|i| full(*i)) {
        if done.contains(&i) {
            continue;
        }
        let (o, ax) = (t.faces[i].origin.unwrap(), t.faces[i].axis.unwrap());
        // everything around the same axis that belongs to the same bore
        let mut g = vec![i];
        let mut k = 0;
        while k < g.len() {
            for e in &t.faces[g[k]].edges {
                if t.edges[*e].kind != "circle" {
                    continue;
                }
                for n in &t.edges[*e].faces {
                    if g.contains(n) {
                        continue;
                    }
                    let f = &t.faces[*n];
                    let coax = f.axis.is_some_and(|a| a.cross(ax).length() < 1e-6)
                        && f.origin.is_some_and(|p| (p - o).cross(ax).length() < 1e-5);
                    let inner_round = (f.kind == "cylinder" || f.kind == "cone") && f.inner && coax;
                    // a seat or a flat bottom has no other edges than circles around the axis
                    let seat = f.kind == "plane"
                        && f.normal.cross(ax).length() < 1e-6
                        && f.edges.iter().all(|e| {
                            let e = &t.edges[*e];
                            e.kind == "seam"
                                || (e.kind == "circle"
                                    && e.origin.is_some_and(|p| (p - o).cross(ax).length() < 1e-5))
                        })
                        && f.edges.iter().all(|e| {
                            t.edges[*e].faces.iter().all(|q| {
                                q == n || {
                                    let q = &t.faces[*q];
                                    q.inner && q.axis.is_some_and(|a| a.cross(ax).length() < 1e-6)
                                }
                            })
                        });
                    if inner_round || seat {
                        g.push(*n);
                    }
                }
            }
            k += 1;
        }
        done.extend(&g);
        if let Some(h) = read_hole(&t, &g, o, ax) {
            holes.push(h);
            gone.extend(g);
        }
    }
    if !gone.is_empty() {
        // one union with plugs is much faster than healing hole by hole
        let plug = || -> R<Shape> {
            let mut l = vec![];
            for h in &holes {
                for [z0, r0, z1, r1] in &h.plugs {
                    l.push(Shape::cylinder(
                        &Frame::from_normal(h.at + h.dir * *z0, h.dir),
                        *r0,
                        *r1,
                        z1 - z0,
                        "plug",
                    )?);
                }
            }
            Shape::boolean(tenon_kernel::BoolOp::Join, &[cur.clone()], &l, true)
        };
        let good = |n: &Shape| {
            n.check().is_none()
                && n.solid_count() == 1
                && !n.topo().faces.iter().any(|f| f.name.starts_with("plug"))
        };
        match plug()
            .ok()
            .filter(good)
            .map_or_else(|| cur.delete_faces(&gone), Ok)
        {
            Ok(n) if n.check().is_none() && n.solid_count() == 1 => cur = n,
            _ => holes.clear(),
        }
    }
    let base_kind = if layers(&cur).is_some() {
        "extrusions"
    } else if turned(&cur).is_some() {
        "revolve"
    } else {
        "geometry"
    };
    Plan {
        core: cur,
        holes,
        blends,
        base_kind,
    }
}

fn read_hole(t: &tenon_kernel::Topology, g: &[usize], o: DVec3, ax: DVec3) -> Option<Hole> {
    // circles along the axis, each with its radius
    let h = |p: DVec3| (p - o).dot(ax);
    let mut open = vec![]; // circles that touch faces outside of the bore
    for i in g {
        for e in &t.faces[*i].edges {
            let e = &t.edges[*e];
            if e.kind == "circle" && e.faces.iter().any(|f| !g.contains(f)) {
                open.push((
                    h(e.origin?),
                    e.radius?,
                    e.faces.iter().find(|f| !g.contains(f)).copied()?,
                ));
            }
        }
    }
    // it has to start on a flat face
    open.retain(|x| t.faces[x.2].kind == "plane" && t.faces[x.2].normal.cross(ax).length() < 1e-6);
    if open.is_empty() || open.len() > 2 {
        return None;
    }
    let through = open.len() == 2;
    open.sort_by(|a, b| b.1.total_cmp(&a.1)); // the wide end is the entry
    let (h0, _, face) = open[0];
    let n = t.faces[face].normal;
    let dir = -n;
    let depth = |p: f64| (p - h0) * dir.dot(ax);
    let mut cyl: Vec<(f64, f64, f64)> = vec![]; // from, to, radius
    let mut cones: Vec<(f64, f64, f64)> = vec![]; // from, to, half angle
    for i in g {
        let f = &t.faces[*i];
        let z: Vec<f64> = f
            .edges
            .iter()
            .filter(|e| t.edges[**e].kind == "circle")
            .map(|e| depth(h(t.edges[*e].origin.unwrap())))
            .collect();
        let (a, b) = (
            z.iter().cloned().fold(f64::INFINITY, f64::min),
            z.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
        );
        match f.kind.as_str() {
            "cylinder" => cyl.push((a, b, f.radius?)),
            "cone" => cones.push((a, b, f.radius2?.abs())),
            _ => {}
        }
    }
    cyl.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut plugs: Vec<[f64; 4]> = cyl.iter().map(|c| [c.0, c.2, c.1, c.2]).collect();
    for i in g.iter().filter(|i| t.faces[**i].kind == "cone") {
        let mut e: Vec<(f64, f64)> = t.faces[*i]
            .edges
            .iter()
            .filter(|e| t.edges[**e].kind == "circle")
            .map(|e| {
                (
                    depth(h(t.edges[*e].origin.unwrap())),
                    t.edges[*e].radius.unwrap_or(0.0),
                )
            })
            .collect();
        e.sort_by(|a, b| a.0.total_cmp(&b.0));
        match e.len() {
            2 => plugs.push([e[0].0, e[0].1, e[1].0, e[1].1]),
            1 => plugs.push([
                e[0].0,
                e[0].1,
                e[0].0 + e[0].1 / t.faces[*i].radius2?.abs().to_radians().tan(),
                0.0,
            ]),
            _ => {}
        }
    }
    let last = *cyl.last()?;
    if through && cones.iter().any(|c| c.0 > 1e-6) {
        return None; // a drill tip that just breaks through is no plain hole
    }
    let mut p = json!({"d": round(2.0 * last.2)});
    if !through {
        p["depth"] = json!(round(last.1));
        let tip = cones.iter().find(|c| c.0 > last.1 - 1e-6);
        p["tip"] = json!(tip.map_or(180.0, |c| round(2.0 * c.2)));
    }
    let sink = cones.iter().find(|c| c.0 < 1e-6);
    match (cyl.len(), sink) {
        (1, None) => {}
        (2, None) if cyl[0].2 > last.2 => {
            p["kind"] = json!("counterbore");
            p["head_d"] = json!(round(2.0 * cyl[0].2));
            p["head_depth"] = json!(round(cyl[0].1));
        }
        (1, Some(_)) => {
            p["kind"] = json!("countersink");
            p["head_d"] = json!(round(2.0 * open[0].1));
            p["head_angle"] = json!(round(2.0 * sink.unwrap().2));
        }
        _ => return None,
    }
    Some(Hole {
        at: o + ax * h0,
        dir,
        p,
        plugs,
    })
}

/// Heights along a direction at which the cross-section changes, when the solid is made of straight layers.
fn layers(s: &Shape) -> Option<(DVec3, Vec<f64>)> {
    let t = s.topo();
    let mut dirs: Vec<DVec3> = vec![];
    for f in t.faces.iter().filter(|f| f.kind == "plane") {
        let n = if f.normal.z < -1e-9
            || (f.normal.z.abs() < 1e-9
                && (f.normal.y < -1e-9 || (f.normal.y.abs() < 1e-9 && f.normal.x < 0.0)))
        {
            -f.normal
        } else {
            f.normal
        };
        if !dirs.iter().any(|d| d.cross(n).length() < 1e-6) {
            dirs.push(n);
        }
    }
    let mut best: Option<(usize, DVec3, Vec<f64>)> = None;
    for d in dirs {
        let ok = t.faces.iter().all(|f| match f.kind.as_str() {
            "plane" => f.normal.cross(d).length() < 1e-6 || f.normal.dot(d).abs() < 1e-6,
            "cylinder" => f.axis.is_some_and(|a| a.cross(d).length() < 1e-6),
            "extruded" | "spline" => f.normal.dot(d).abs() < 1e-6,
            _ => false,
        });
        if !ok {
            continue;
        }
        let mut h: Vec<f64> = t
            .faces
            .iter()
            .filter(|f| f.kind == "plane" && f.normal.cross(d).length() < 1e-6)
            .map(|f| f.center.dot(d))
            .collect();
        h.sort_by(f64::total_cmp);
        h.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
        if h.len() >= 2
            && h.len() <= 9
            && best
                .as_ref()
                .is_none_or(|b| h.len() < b.0 || (h.len() == b.0 && d.z.abs() > b.1.z.abs() + 1e-9))
        {
            best = Some((h.len(), d, h));
        }
    }
    best.map(|b| (b.1, b.2))
}

/// Axis of a turned part.
fn turned(s: &Shape) -> Option<(DVec3, DVec3)> {
    let t = s.topo();
    let a = t
        .faces
        .iter()
        .find(|f| matches!(f.kind.as_str(), "cylinder" | "cone" | "torus"))?;
    let (o, d) = (a.origin?, a.axis?);
    let on = |p: DVec3| (p - o).cross(d).length() < 1e-5;
    t.faces
        .iter()
        .all(|f| match f.kind.as_str() {
            "plane" => {
                f.normal.cross(d).length() < 1e-6
                    && f.edges
                        .iter()
                        .all(|e| t.edges[*e].origin.is_some_and(on) && t.edges[*e].kind == "circle")
            }
            "cylinder" | "cone" | "torus" => {
                f.axis.is_some_and(|x| x.cross(d).length() < 1e-6)
                    && f.origin.is_some_and(on)
                    && f.edges
                        .iter()
                        .all(|e| matches!(t.edges[*e].kind.as_str(), "circle" | "seam"))
            }
            "sphere" => f.origin.is_some_and(on),
            _ => false,
        })
        .then_some((o, d))
}

/// Section curves as a sketch with the constraints that are plain to see.
fn outline(p: &[Draw2], sc: &crate::expr::Scope) -> (Items, Items) {
    let mut m = Maker::new(vec![], vec![], sc, "");
    let xy = |x: f64, y: f64| json!([round(x), round(y)]);
    let lines: Vec<&Draw2> = p.iter().filter(|d| d.t == "line").collect();
    // a rectangle along the axes gets width, height and position
    let straight = lines
        .iter()
        .all(|d| (d.p[0] - d.p[2]).abs() < 1e-6 || (d.p[1] - d.p[3]).abs() < 1e-6);
    let mut rest: Vec<&Draw2> = p.iter().collect();
    if lines.len() == 4 && straight {
        let xs: Vec<f64> = lines.iter().flat_map(|d| [d.p[0], d.p[2]]).collect();
        let ys: Vec<f64> = lines.iter().flat_map(|d| [d.p[1], d.p[3]]).collect();
        let (x0, x1, y0, y1) = (
            xs.iter().cloned().fold(f64::INFINITY, f64::min),
            xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
            ys.iter().cloned().fold(f64::INFINITY, f64::min),
            ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
        );
        let per: f64 = lines
            .iter()
            .map(|d| (d.p[0] - d.p[2]).hypot(d.p[1] - d.p[3]))
            .sum();
        if (per - 2.0 * (x1 - x0 + y1 - y0)).abs() < 1e-5 && m.add(&json!({"type": "rect", "center": [round((x0 + x1) / 2.0), round((y0 + y1) / 2.0)], "w": round(x1 - x0), "h": round(y1 - y0)})).is_ok() {
            rest.retain(|d| d.t != "line");
        }
    }
    let mut ends: Vec<([f64; 2], String)> = vec![];
    let mut joints = vec![];
    for d in rest {
        match d.t.as_str() {
            "circle" => drop(m.add(
                &json!({"type": "circle", "center": xy(d.p[0], d.p[1]), "d": round(2.0 * d.p[2])}),
            )),
            "line" => {
                let e = m
                    .ent(json!({"type": "line", "a": xy(d.p[0], d.p[1]), "b": xy(d.p[2], d.p[3])}));
                if (d.p[1] - d.p[3]).abs() < 1e-6 {
                    m.con("horizontal", &[&e], None);
                } else if (d.p[0] - d.p[2]).abs() < 1e-6 {
                    m.con("vertical", &[&e], None);
                }
                joints.push(([d.p[0], d.p[1]], format!("{e}.a")));
                joints.push(([d.p[2], d.p[3]], format!("{e}.b")));
            }
            "arc" => {
                let at = |t: f64| [d.p[0] + d.p[2] * t.cos(), d.p[1] + d.p[2] * t.sin()];
                let (a, b) = (at(d.p[3]), at(d.p[4]));
                let e = m.ent(json!({"type": "arc", "c": xy(d.p[0], d.p[1]), "a": xy(a[0], a[1]), "b": xy(b[0], b[1])}));
                joints.push((a, format!("{e}.a")));
                joints.push((b, format!("{e}.b")));
                m.con("radius", &[&e], Some(&json!(round(d.p[2]))));
            }
            _ => {
                let pts: Vec<Value> = d.p.chunks(2).map(|c| xy(c[0], c[1])).collect();
                m.ent(json!({"type": "spline", "pts": pts}));
            }
        }
    }
    for (p, r) in joints {
        match ends
            .iter()
            .find(|(q, _)| (p[0] - q[0]).hypot(p[1] - q[1]) < 1e-5)
            .cloned()
        {
            Some((_, q)) => drop(m.con("coincident", &[&q, &r], None)),
            None => ends.push((p, r)),
        }
    }
    (m.ents, m.cons)
}

fn rebuild(
    pl: &Plan,
    orig: &Shape,
    r: &mut Replay,
    b: &mut Build,
    fillets: bool,
    base: bool,
    name: &str,
) -> R<()> {
    // the body under the roundings is needed to find their edges again
    let with_blends = fillets && !pl.blends.is_empty();
    if !fillets && !pl.blends.is_empty() && base {
        return Err("the roundings could not be put back".into());
    }
    let sc = r.scope.clone();
    let mut kind = if base { pl.base_kind } else { "geometry" };
    if kind == "extrusions" {
        let (d, h) = layers(&pl.core).unwrap();
        let f0 = [Frame::XY, Frame::XZ, Frame::YZ]
            .into_iter()
            .find(|f| f.z.cross(d).length() < 1e-9)
            .unwrap_or_else(|| Frame::from_normal(DVec3::ZERO, d));
        let sg = f0.z.dot(d); // the XZ plane looks the other way
        let mut z: Vec<f64> = h.iter().map(|h| h * sg).collect();
        z.sort_by(f64::total_cmp);
        let mut n = 0;
        for w in z.windows(2) {
            let cut = pl.core.section(&f0.offset((w[0] + w[1]) / 2.0), 1e-3)?;
            if cut.is_empty() {
                continue;
            }
            n += 1;
            let (ents, cons) = outline(&cut, &sc);
            let p = r.plane_for(&f0.offset(w[0]), false);
            let k = r.sketch(b, &format!("Outline {n}"), p, ents, cons)?;
            r.add(b, "extrude", &if n == 1 { "Base".to_string() } else { format!("Step {n}") }, json!({"profile": k, "distance": round(w[1] - w[0]), "op": if n == 1 { "new" } else { "join" }}), vec![], vec![])?;
        }
        if r.st.bodies.len() != 1 {
            return Err("the layers do not join into one body".into());
        }
    } else if kind == "revolve" {
        let (o, d) = turned(&pl.core).unwrap();
        let side = if d.cross(DVec3::Y).length() > 0.5 {
            DVec3::Y
        } else {
            DVec3::X
        };
        let x = (side.cross(d)).normalize();
        let o = o - d * o.dot(d);
        let f = Frame {
            o,
            x,
            y: d,
            z: x.cross(d),
        };
        let cut = pl.core.section(&f, 1e-3)?;
        // one half of the section, closed along the axis
        let mut half: Vec<Draw2> = vec![];
        for c in cut {
            match c.t.as_str() {
                "line" => {
                    let (mut a, mut b2) = ([c.p[0], c.p[1]], [c.p[2], c.p[3]]);
                    if a[0] < -1e-9 && b2[0] < 1e-9
                        || b2[0] < -1e-9 && a[0] < 1e-9
                        || (a[0].abs() < 1e-9 && b2[0].abs() < 1e-9)
                    {
                        continue;
                    }
                    for (p, q) in [(0, 1), (1, 0)] {
                        let (u, v) = if p == 0 { (a, b2) } else { (b2, a) };
                        let _ = q;
                        if u[0] < -1e-9 {
                            let t = u[0] / (u[0] - v[0]);
                            let m = [0.0, u[1] + (v[1] - u[1]) * t];
                            if p == 0 {
                                a = m
                            } else {
                                b2 = m
                            }
                        }
                    }
                    half.push(Draw2 {
                        p: vec![a[0], a[1], b2[0], b2[1]],
                        ..c
                    });
                }
                "arc" if c.p[0] + c.p[2] * ((c.p[3] + c.p[4]) / 2.0).cos() > 1e-9 => half.push(c),
                "arc" => {}
                _ => {
                    return Err("the section has curves that cannot be turned into a sketch".into())
                }
            }
        }
        let mut ax: Vec<f64> = half
            .iter()
            .filter(|c| c.t == "line")
            .flat_map(|c| [[c.p[0], c.p[1]], [c.p[2], c.p[3]]])
            .filter(|p| p[0].abs() < 1e-7)
            .map(|p| p[1])
            .collect();
        ax.sort_by(f64::total_cmp);
        ax.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        for c in ax.chunks(2).filter(|c| c.len() == 2) {
            half.push(Draw2 {
                k: "section".into(),
                t: "line".into(),
                p: vec![0.0, c[0], 0.0, c[1]],
            });
        }
        let (ents, cons) = outline(&half, &sc);
        let p = r.plane_for(&f, false);
        let k = r.sketch(b, "Half section", p, ents, cons)?;
        let axis = [("X", DVec3::X), ("Y", DVec3::Y), ("Z", DVec3::Z)]
            .iter()
            .find(|a| d.cross(a.1).length() < 1e-9 && o.length() < 1e-9)
            .map(|a| json!(a.0))
            .unwrap_or_else(|| json!(format!("{k}.y")));
        r.add(
            b,
            "revolve",
            "Base",
            json!({"profile": k, "axis": axis, "op": "new"}),
            vec![],
            vec![],
        )?;
    } else {
        kind = "geometry";
        let _ = kind;
        r.replace_all(b, &format!("{name} base"), &pl.core, "simplified original")?;
        r.notes.clear();
    }
    if !near(r.volume(), pl.core.props().volume) {
        return Err("the base does not come out like the original".into());
    }
    // equal holes on one face are one feature
    let mut g: BTreeMap<String, Vec<&Hole>> = BTreeMap::new();
    for h in &pl.holes {
        let k = format!(
            "{} {:.5} {:.5?}",
            h.p,
            h.at.dot(h.dir),
            h.dir.to_array().map(|v| if v == 0.0 { 0.0 } else { v })
        );
        g.entry(k).or_default().push(h);
    }
    for (i, l) in g.values().enumerate() {
        let n = -l[0].dir;
        let on =
            r.st.bodies
                .iter()
                .flat_map(|b| b.shape.topo().faces.clone())
                .filter(|f| {
                    f.kind == "plane"
                        && f.normal.dot(n) > 0.99999
                        && (f.center - l[0].at).dot(n).abs() < 1e-4
                })
                .max_by(|a, b| a.area.total_cmp(&b.area))
                .map(|f| json!({"ref": f.name, "at": crate::tools::v3(f.center)}))
                .ok_or("the face of a hole was not found")?;
        let f = r.st.plane(&on)?;
        let mut p = l[0].p.clone();
        p["on"] = on;
        p["at"] = json!(l
            .iter()
            .map(|h| {
                let q = f.to2d(h.at);
                [round(q.0), round(q.1)]
            })
            .collect::<Vec<_>>());
        r.add(
            b,
            "hole",
            &if l.len() > 1 {
                format!("Holes {}", i + 1)
            } else {
                format!("Hole {}", i + 1)
            },
            p,
            vec![],
            vec![],
        )?;
    }
    if with_blends {
        // edges of the sharp body: find them where the roundings were, by radius
        let mut g: BTreeMap<i64, Vec<&Blend>> = BTreeMap::new();
        for x in &pl.blends {
            g.entry((x.r * 1e4).round() as i64).or_default().push(x);
        }
        for (k, l) in g.iter().rev() {
            let rad = *k as f64 / 1e4;
            let mut es: Vec<Value> = vec![];
            for x in l {
                let mut best: Option<(f64, Value, String)> = None;
                for bd in &r.st.bodies {
                    for e in bd
                        .shape
                        .topo()
                        .edges
                        .iter()
                        .filter(|e| !e.name.is_empty() && e.convexity != "smooth")
                    {
                        // distance from the rounding to the edge it replaced
                        let d = if e.kind == "line" {
                            let u = e.end - e.start;
                            let t = ((x.mid - e.start).dot(u) / u.length_squared()).clamp(0.0, 1.0);
                            (e.start + u * t).distance(x.mid)
                        } else if let (Some(o), Some(ax), Some(rr)) = (e.origin, e.dir, e.radius) {
                            let v = x.mid - o;
                            let h = v.dot(ax);
                            let q = (v - ax * h).length();
                            if q < 1e-6 {
                                h.hypot(rr)
                            } else {
                                h.hypot(q - rr)
                            }
                        } else {
                            e.mid.distance(x.mid)
                        };
                        if best.as_ref().is_none_or(|b| d < b.0) {
                            best = Some((
                                d,
                                json!({"ref": e.name, "at": crate::tools::v3(e.mid)}),
                                e.name.clone(),
                            ));
                        }
                    }
                }
                let (d, v, n) = best.ok_or("an edge was not found")?;
                if d > rad * 1.6 + 0.05 {
                    return Err("the edge of a rounding was not found".into());
                }
                if !es.iter().any(|q| q["ref"] == n.as_str()) {
                    es.push(v);
                }
            }
            let _ = &l[0].pair;
            r.add(
                b,
                "fillet",
                &format!("Fillet R{}", round(rad)),
                json!({"edges": es, "r": round(rad)}),
                vec![],
                vec![],
            )?;
        }
    }
    let _ = orig;
    Ok(())
}
