//! Splitting a curve in two, rotating and scaling entities, with their constraints (decisions/0046).
//!
//! The ideas come from FreeCAD's sketcher (`src/Mod/Sketcher/App/SketchObject.cpp`: `split`, and the rotate and
//! scale handlers that copy constraints); the code is our own (decisions/0002).
use super::*;

const TAU: f64 = std::f64::consts::TAU;

/// The references of a constraint, whether `of` is a list or one string.
fn refs(c: &Value) -> Vec<String> {
    match &c["of"] {
        Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        Value::String(s) => vec![s.clone()],
        _ => vec![],
    }
}
fn base(r: &str) -> &str {
    r.split('.').next().unwrap_or(r)
}
fn dist(p: [f64; 2], q: [f64; 2]) -> f64 {
    (p[0] - q[0]).hypot(p[1] - q[1])
}
/// The point keys of an entity type that rotate and scale move.
fn point_keys(ty: &str) -> Option<&'static [&'static str]> {
    Some(match ty {
        "line" => &["a", "b"],
        "circle" => &["c"],
        "arc" => &["c", "a", "b"],
        "arc3" => &["a", "m", "b"],
        "ellipse" => &["c", "m"],
        "point" => &["p"],
        "spline" | "bspline" => &[],
        _ => return None,
    })
}
fn round9(v: f64) -> f64 {
    let r = (v * 1e9).round() / 1e9;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}

/// A rotation by an angle or a scaling by a factor, about a centre.
#[derive(Clone, Copy)]
enum Move {
    Rotate(f64),
    Scale(f64),
}

impl<'a> Maker<'a> {
    /// The place of a point reference, or of a whole entity: the centre of an arc or circle, the middle of a line.
    fn place_of(&self, r: &str) -> Option<[f64; 2]> {
        if r.contains('.') || r == "o" {
            return self.ref_xy(r).ok();
        }
        let v = self.ent_of(r).ok()?;
        match v["type"].as_str()? {
            "line" => {
                let (a, b) = (self.xy(&v["a"], "a").ok()?, self.xy(&v["b"], "b").ok()?);
                Some([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0])
            }
            "point" => self.xy(&v["p"], "p").ok(),
            _ => self.xy(&v["c"], "c").ok(),
        }
    }

    /// Splits a line, an arc or a circle at the point of it nearest to `at` (decisions/0046). The first half keeps the id;
    /// a circle becomes two arcs. Returns both ids.
    pub fn split(&mut self, id: &str, at: [f64; 2]) -> Result<Vec<String>, String> {
        let v = self.ent_of(id)?;
        let ty = v["type"].as_str().unwrap_or("").to_string();
        let n = match ty.as_str() {
            "line" => self.split_line(id, &v, at)?,
            "arc" => self.split_arc(id, &v, at)?,
            "circle" => self.split_circle(id, &v, at)?,
            t => return Err(format!("'{id}' is a {t}: split takes lines, arcs and circles")),
        };
        Ok(vec![id.to_string(), n])
    }

    /// Ends that moved to the second half follow it; `fix` and `block` of the whole hold both halves.
    fn split_common(&mut self, id: &str, n: &str, moved_ends: &[(&str, &str)]) {
        for (_, c) in self.cons.iter_mut() {
            let ty = c["type"].as_str().unwrap_or("").to_string();
            if let Some(o) = c["of"].as_array_mut() {
                for r in o.iter_mut() {
                    for (from, to) in moved_ends {
                        if *r == format!("{id}.{from}").as_str() {
                            *r = json!(format!("{n}.{to}"));
                        }
                    }
                }
                if matches!(ty.as_str(), "fix" | "block") && o.iter().any(|r| *r == id) {
                    o.push(json!(n));
                }
            }
        }
    }

    /// Which half a constraint on the whole curve goes to: `first` decides from a place on the curve.
    fn split_whole(&mut self, id: &str, n: &str, first: &dyn Fn(&Self, [f64; 2]) -> bool, touch: &dyn Fn(&Self, &str) -> Option<[f64; 2]>) {
        let mut changes: Vec<(usize, Value)> = vec![];
        let mut notes = vec![];
        for (i, (cid, c)) in self.cons.iter().enumerate() {
            let o = refs(c);
            if !o.iter().any(|r| r == id) {
                continue;
            }
            let ty = c["type"].as_str().unwrap_or("");
            let other = o.iter().find(|r| *r != id).cloned();
            let to_second = |c: &Value| {
                let mut c = c.clone();
                c["of"] = json!(o.iter().map(|r| if r == id { n.to_string() } else { r.clone() }).collect::<Vec<_>>());
                c
            };
            match ty {
                // a length of the whole: it measures the first half now, and holds nothing
                "distance" | "distance_x" | "distance_y" if o.len() == 1 => {
                    if c["driven"] != true {
                        let mut c = c.clone();
                        c["driven"] = json!(true);
                        changes.push((i, c));
                        notes.push(format!("{cid} ({ty} of {id}) is a reference dimension now: {id} was split into {id} and {n}; give the halves lengths with 'constrain' if they need them"));
                    }
                }
                "midpoint" if o.len() == 2 => {
                    let p = other.unwrap_or_default();
                    let mut c = c.clone();
                    c["of"] = json!([p, format!("{id}.a"), format!("{n}.b")]);
                    changes.push((i, c));
                }
                "coincident" | "tangent" | "equal" => {
                    let Some(r) = other else { continue };
                    let place = if ty == "coincident" && (r.contains('.') || r == "o" || self.ent_of(&r).is_ok_and(|v| v["type"] == "point")) {
                        self.place_of(&r)
                    } else if ty == "tangent" {
                        touch(self, &r)
                    } else if ty == "equal" {
                        self.place_of(&r)
                    } else {
                        None
                    };
                    if let Some(p) = place {
                        if !first(self, p) {
                            changes.push((i, to_second(c)));
                            if ty == "equal" && self.ent_of(id).is_ok_and(|v| v["type"] == "line") {
                                notes.push(format!("{cid} (equal) now holds {n}, the half of {id} nearer to {r}"));
                            }
                        } else if ty == "equal" && self.ent_of(id).is_ok_and(|v| v["type"] == "line") {
                            notes.push(format!("{cid} (equal) now holds {id}, the half nearer to {r}"));
                        }
                    }
                }
                _ => {}
            }
        }
        for (i, c) in changes {
            self.cons[i].1 = c;
        }
        self.notes.extend(notes);
    }

    fn split_line(&mut self, id: &str, v: &Value, at: [f64; 2]) -> Result<String, String> {
        let (a, b) = (self.xy(&v["a"], "a")?, self.xy(&v["b"], "b")?);
        let d = [b[0] - a[0], b[1] - a[1]];
        let l2 = (d[0] * d[0] + d[1] * d[1]).max(1e-18);
        let par = |q: [f64; 2]| ((q[0] - a[0]) * d[0] + (q[1] - a[1]) * d[1]) / l2;
        let t = par(at);
        let len = l2.sqrt();
        if t * len < 1e-6 || (1.0 - t) * len < 1e-6 {
            return Err(format!("[{}, {}] is at or beyond an end of {id}: split at a point inside it", at[0], at[1]));
        }
        let q = [a[0] + d[0] * t, a[1] + d[1] * t];
        let mut nv = v.clone();
        nv["a"] = json!(q);
        if let Some(m) = nv.as_object_mut() {
            m.remove("group");
        }
        let n = self.ent(nv);
        if let Some(g) = v.get("group") {
            self.ents.last_mut().unwrap().1["group"] = g.clone();
        }
        self.ents.iter_mut().find(|e| e.0 == id).unwrap().1["b"] = json!(q);
        self.split_common(id, &n, &[("b", "b")]);
        let first = move |_: &Self, p: [f64; 2]| par(p) < t;
        let touch = |m: &Self, r: &str| -> Option<[f64; 2]> {
            // a circle touches a line at the foot of its centre
            let c = m.ent_of(r).ok().filter(|w| matches!(w["type"].as_str(), Some("circle" | "arc")))?;
            let c = m.xy(&c["c"], "c").ok()?;
            let s = par(c);
            Some([a[0] + d[0] * s, a[1] + d[1] * s])
        };
        self.split_whole(id, &n, &first, &touch);
        self.symmetric_pairs(id, &n, a);
        self.con("coincident", &[&format!("{id}.b"), &format!("{n}.a")], None);
        self.con("coincident", &[&format!("{n}.b"), id], None);
        Ok(n)
    }

    /// `symmetric` of a split line with another line pairs ends: it becomes two point symmetries with the same ends.
    fn symmetric_pairs(&mut self, id: &str, n: &str, a: [f64; 2]) {
        let mut add = vec![];
        let mut gone = vec![];
        for (cid, c) in &self.cons {
            let o = refs(c);
            if c["type"] != "symmetric" || o.len() != 3 || !(o[0] == id || o[1] == id) || o[2] == id {
                continue;
            }
            let m = if o[0] == id { &o[1] } else { &o[0] };
            let (Ok(w), Ok((p, q))) = (self.ent_of(m), self.axis_pts(&o[2])) else { continue };
            let (Ok(ma), Ok(mb)) = (self.xy(&w["a"], "a"), self.xy(&w["b"], "b")) else { continue };
            let mir = |x: [f64; 2]| {
                let dd = [q[0] - p[0], q[1] - p[1]];
                let t = ((x[0] - p[0]) * dd[0] + (x[1] - p[1]) * dd[1]) / (dd[0] * dd[0] + dd[1] * dd[1]).max(1e-18);
                [2.0 * (p[0] + dd[0] * t) - x[0], 2.0 * (p[1] + dd[1] * t) - x[1]]
            };
            let (x, y) = if dist(mir(a), ma) <= dist(mir(a), mb) { ("a", "b") } else { ("b", "a") };
            gone.push(cid.clone());
            add.push(([format!("{id}.a"), format!("{m}.{x}"), o[2].clone()], [format!("{n}.b"), format!("{m}.{y}"), o[2].clone()]));
        }
        self.cons.retain(|c| !gone.contains(&c.0));
        for (p, q) in add {
            self.con("symmetric", &[&p[0], &p[1], &p[2]], None);
            self.con("symmetric", &[&q[0], &q[1], &q[2]], None);
        }
    }

    /// Where on a circle about `c` another curve touches it: towards a line's foot, along the line of centres.
    fn circle_touch(&self, c: [f64; 2], r: f64, other: &str) -> Option<[f64; 2]> {
        let w = self.ent_of(other).ok()?;
        let dir = match w["type"].as_str()? {
            "line" => {
                let (a, b) = (self.xy(&w["a"], "a").ok()?, self.xy(&w["b"], "b").ok()?);
                let d = [b[0] - a[0], b[1] - a[1]];
                let s = ((c[0] - a[0]) * d[0] + (c[1] - a[1]) * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-18);
                [a[0] + d[0] * s - c[0], a[1] + d[1] * s - c[1]]
            }
            "circle" | "arc" => {
                let c2 = self.xy(&w["c"], "c").ok()?;
                let r2 = if w["type"] == "circle" { self.num(&w["r"], "r").ok()? } else { dist(c2, self.xy(&w["a"], "a").ok()?) };
                let dd = dist(c, c2);
                let outside = (dd - r - r2).abs() <= (dd - (r - r2).abs()).abs();
                if outside || r >= r2 {
                    [c2[0] - c[0], c2[1] - c[1]]
                } else {
                    [c[0] - c2[0], c[1] - c2[1]]
                }
            }
            _ => return None,
        };
        let l = dir[0].hypot(dir[1]);
        (l > 1e-12).then(|| [c[0] + dir[0] / l * r, c[1] + dir[1] / l * r])
    }

    fn split_arc(&mut self, id: &str, v: &Value, at: [f64; 2]) -> Result<String, String> {
        let (c, a, b) = (self.xy(&v["c"], "c")?, self.xy(&v["a"], "a")?, self.xy(&v["b"], "b")?);
        let Curve::Arc { r, a0, a1, .. } = arc_from(c, a, b) else { unreachable!() };
        let ang = |p: [f64; 2]| ((p[1] - c[1]).atan2(p[0] - c[0]) - a0).rem_euclid(TAU);
        let t = ang(at);
        if t * r < 1e-6 || (a1 - a0 - t) * r < 1e-6 {
            return Err(format!("[{}, {}] is at or beyond an end of {id}: split at a point inside it", at[0], at[1]));
        }
        let q = [c[0] + r * (a0 + t).cos(), c[1] + r * (a0 + t).sin()];
        let mut nv = v.clone();
        nv["a"] = json!(q);
        let n = self.ent(nv);
        self.ents.iter_mut().find(|e| e.0 == id).unwrap().1["b"] = json!(q);
        self.split_common(id, &n, &[("b", "b")]);
        // past the end of the arc counts for the nearer end
        let span = a1 - a0;
        let first = move |_: &Self, p: [f64; 2]| {
            let s = ang(p);
            if s <= span {
                s < t
            } else {
                s - span > TAU - s
            }
        };
        let touch = move |m: &Self, o: &str| m.circle_touch(c, r, o);
        self.split_whole(id, &n, &first, &touch);
        self.con("coincident", &[&format!("{id}.b"), &format!("{n}.a")], None);
        self.con("coincident", &[&format!("{id}.c"), &format!("{n}.c")], None);
        Ok(n)
    }

    fn split_circle(&mut self, id: &str, v: &Value, at: [f64; 2]) -> Result<String, String> {
        let c = self.xy(&v["c"], "c")?;
        let r = self.num(&v["r"], "r")?;
        let t0 = (at[1] - c[1]).atan2(at[0] - c[0]);
        let p = |t: f64| json!([c[0] + r * t.cos(), c[1] + r * t.sin()]);
        let (q1, q2) = (p(t0), p(t0 + std::f64::consts::PI));
        let mut av = v.clone();
        if let Some(m) = av.as_object_mut() {
            m.remove("r");
        }
        av["type"] = json!("arc");
        av["a"] = q1.clone();
        av["b"] = q2.clone();
        let mut nv = av.clone();
        nv["a"] = q2;
        nv["b"] = q1;
        self.ents.iter_mut().find(|e| e.0 == id).unwrap().1 = av;
        let n = self.ent(nv);
        if let Some(g) = v.get("group") {
            self.ents.last_mut().unwrap().1["group"] = g.clone();
        }
        self.split_common(id, &n, &[]);
        let first = move |_: &Self, p: [f64; 2]| ((p[1] - c[1]).atan2(p[0] - c[0]) - t0).rem_euclid(TAU) < std::f64::consts::PI;
        let touch = move |m: &Self, o: &str| m.circle_touch(c, r, o);
        self.split_whole(id, &n, &first, &touch);
        // a radius given by an expression keeps holding the first arc; a number was free and stays free
        if !v["r"].is_number() {
            self.con("radius", &[id], Some(&v["r"]));
        }
        self.con("coincident", &[&format!("{id}.c"), &format!("{n}.c")], None);
        self.con("coincident", &[&format!("{id}.b"), &format!("{n}.a")], None);
        self.con("coincident", &[&format!("{n}.b"), &format!("{id}.a")], None);
        Ok(n)
    }

    // --- rotate and scale ----------------------------------------------------------------------------------------

    /// Rotates entities by `angle` degrees (counter-clockwise) about `center`, or rotated copies of them.
    pub fn rotate(&mut self, ids: &[String], center: &Value, angle: f64, copy: bool) -> Result<Vec<String>, String> {
        if angle.abs() < 1e-12 {
            return Err("'angle' is 0: nothing would turn".into());
        }
        self.transform(ids, center, Move::Rotate(angle), copy)
    }

    /// Scales entities by `factor` about `center`, or scaled copies of them.
    pub fn scale(&mut self, ids: &[String], center: &Value, factor: f64, copy: bool) -> Result<Vec<String>, String> {
        if !(factor > 1e-9) || !factor.is_finite() {
            return Err(format!("'factor' must be positive, got {factor}; mirror flips entities"));
        }
        self.transform(ids, center, Move::Scale(factor), copy)
    }

    /// Entity ids, with a shape id (`g3` or `g:g3`) standing for all its entities.
    fn selection(&self, ids: &[String]) -> Result<Vec<String>, String> {
        let mut out: Vec<String> = vec![];
        for id in ids {
            let g = id.strip_prefix("g:").unwrap_or(id);
            let of_group: Vec<String> = self.ents.iter().filter(|e| e.1["group"]["id"] == g).map(|e| e.0.clone()).collect();
            if !of_group.is_empty() {
                out.extend(of_group);
            } else {
                self.ent_of(id)?;
                out.push(id.clone());
            }
        }
        out.dedup();
        let mut seen = vec![];
        out.retain(|x| if seen.contains(x) { false } else { seen.push(x.clone()); true });
        if out.is_empty() {
            return Err("'entities' is empty: give ids of entities or of a shape (g3)".into());
        }
        Ok(out)
    }

    fn transform(&mut self, ids: &[String], center: &Value, mv: Move, copy: bool) -> Result<Vec<String>, String> {
        let op = match mv {
            Move::Rotate(_) => "rotate",
            Move::Scale(_) => "scale",
        };
        let (cref, c) = match center {
            Value::String(s) => (Some(s.clone()), self.ref_xy(s)?),
            Value::Array(_) => (None, self.xy(center, "center")?),
            _ => return Err(format!("'{op}' needs 'center': a point id (o, e3, e1.c) or [x, y]")),
        };
        let sel = self.selection(ids)?;
        let f = move |p: [f64; 2]| -> [f64; 2] {
            let (x, y) = (p[0] - c[0], p[1] - c[1]);
            match mv {
                Move::Rotate(a) => {
                    let (s, k) = a.to_radians().sin_cos();
                    [round9(c[0] + x * k - y * s), round9(c[1] + x * s + y * k)]
                }
                Move::Scale(k) => [round9(c[0] + x * k), round9(c[1] + y * k)],
            }
        };
        // the moved values of the entities, and where their points go
        let mut moved: Vec<(String, Value)> = vec![];
        let mut targets: Vec<(String, [f64; 2])> = vec![];
        for id in &sel {
            let v = self.ent_of(id)?;
            let ty = v["type"].as_str().unwrap_or("");
            let keys = point_keys(ty).ok_or_else(|| format!("'{id}' is a {ty}: {op} takes lines, arcs, circles, ellipses, points and splines"))?;
            let num_xy = |w: &Value, k: &str| -> Result<[f64; 2], String> {
                match w.as_array().map(|a| a.iter().map(|x| x.as_f64()).collect::<Vec<_>>()) {
                    Some(a) if a.len() == 2 && a.iter().all(|x| x.is_some()) => Ok([a[0].unwrap(), a[1].unwrap()]),
                    _ => Err(format!("{id}.{k} is set by an expression: {op} moves numbers only; set its coordinates to numbers, or change what drives them")),
                }
            };
            let mut n = v.clone();
            // an arc of an ellipse has ends as well
            let ends: &[&str] = if ty == "ellipse" && !v["a"].is_null() { &["a", "b"] } else { &[] };
            for k in keys.iter().chain(ends) {
                let p = f(num_xy(&v[*k], k)?);
                n[*k] = json!(p);
                targets.push((format!("{id}.{k}"), p));
            }
            if ty == "spline" || ty == "bspline" {
                // the points of a spline, the poles of a B-spline (they are its points `p0`, ... in the solver)
                let key = if ty == "spline" { "pts" } else { "poles" };
                let l = v[key].as_array().ok_or_else(|| format!("a {ty} needs '{key}'"))?;
                let mut pts = vec![];
                for (i, q) in l.iter().enumerate() {
                    let p = f(num_xy(q, &format!("{key}[{i}]"))?);
                    if ty == "bspline" {
                        targets.push((format!("{id}.p{i}"), p));
                    }
                    pts.push(json!(p));
                }
                n[key] = Value::Array(pts);
            }
            if let Move::Scale(k) = mv {
                for r in ["r", "rb"] {
                    match &v[r] {
                        Value::Number(x) => n[r] = json!(round9(x.as_f64().unwrap_or(0.0) * k)),
                        Value::Null => {}
                        x => self.notes.push(format!("{id}.{r} = {x} is an expression and was not scaled")),
                    }
                }
            }
            moved.push((id.clone(), n));
        }
        let inside = |r: &str| sel.iter().any(|s| s == base(r)) || cref.as_deref() == Some(r);
        // constraints on the selection: inside ones move with it, the rest tie it to what stays
        let mut internal: Vec<(String, Value)> = vec![];
        let mut external: Vec<String> = vec![];
        for (cid, c) in &self.cons {
            let mut o = refs(c);
            if !o.iter().any(|r| sel.iter().any(|s| s == base(r))) {
                continue;
            }
            let ty = c["type"].as_str().unwrap_or("");
            if matches!(ty, "fix" | "block") {
                if !copy {
                    internal.push((cid.clone(), c.clone()));
                }
                continue;
            }
            // a distance of one point is measured from the origin
            if matches!(ty, "distance" | "distance_x" | "distance_y") && o.len() == 1 && !self.ents.iter().any(|e| e.0 == o[0] && e.1["type"] == "line") {
                o.push("o".into());
            }
            if o.iter().all(|r| inside(r)) {
                internal.push((cid.clone(), c.clone()));
            } else {
                external.push(cid.clone());
            }
        }
        // what the move does to the constraints inside
        let measured = |pts: &[(String, Value)], r: &str| -> Option<[f64; 2]> {
            let (e, k) = r.split_once('.').unwrap_or((r, "p"));
            let v = &pts.iter().find(|x| x.0 == e)?.1;
            let k = if v["type"] == "point" { "p" } else { k };
            Some([v[k][0].as_f64()?, v[k][1].as_f64()?])
        };
        let line_dir = |pts: &[(String, Value)], l: &str| -> Option<f64> {
            let (a, b) = (measured(pts, &format!("{l}.a"))?, measured(pts, &format!("{l}.b"))?);
            Some((b[1] - a[1]).atan2(b[0] - a[0]).to_degrees())
        };
        let is_line = |r: &str| moved.iter().any(|x| x.0 == r && x.1["type"] == "line");
        let mut adapted: Vec<(Option<String>, Value)> = vec![];
        let mut notes = vec![];
        let mut holders = external.clone();
        match mv {
            Move::Scale(k) => {
                for (cid, c) in &internal {
                    let mut c = c.clone();
                    if matches!(c["type"].as_str(), Some("distance" | "distance_x" | "distance_y" | "radius" | "diameter")) {
                        match &c["value"] {
                            Value::Number(x) => c["value"] = json!(round9(x.as_f64().unwrap_or(0.0) * k)),
                            Value::Null => {}
                            x => {
                                notes.push(format!("{cid} = {x} is an expression and was not scaled; scale it yourself with 'set'"));
                                holders.push(cid.clone());
                            }
                        }
                    }
                    adapted.push((Some(cid.clone()), c));
                }
            }
            Move::Rotate(a) => {
                let quarter = (a / 90.0).round();
                let right = (a - quarter * 90.0).abs() < 1e-9;
                let swap = right && (quarter as i64).rem_euclid(2) == 1;
                // horizontal and vertical lines turn: one of them gets an angle, the others follow it
                let mut lead: Option<(String, bool)> = None; // the line and whether it was horizontal
                for (cid, c) in &internal {
                    let mut c = c.clone();
                    let ty = c["type"].as_str().unwrap_or("").to_string();
                    let o = refs(&c);
                    match ty.as_str() {
                        "horizontal" | "vertical" if right => {
                            if swap {
                                c["type"] = json!(if ty == "horizontal" { "vertical" } else { "horizontal" });
                            }
                            adapted.push((Some(cid.clone()), c));
                        }
                        "horizontal" | "vertical" if o.iter().all(|r| is_line(r)) => {
                            let h = ty == "horizontal";
                            let mut rest = o.clone();
                            if lead.is_none() {
                                let l = rest.remove(0);
                                let d = line_dir(&moved, &l).unwrap_or(0.0);
                                let mut an = json!({"type": "angle", "of": [l], "value": round9(norm180(d).abs())});
                                if c.get("active").is_some() {
                                    an["active"] = c["active"].clone();
                                }
                                adapted.push((None, an));
                                lead = Some((l, h));
                            }
                            let (l0, h0) = lead.clone().unwrap();
                            rest.retain(|r| *r != l0);
                            if !rest.is_empty() {
                                let mut of = vec![l0];
                                of.extend(rest);
                                c["type"] = json!(if h == h0 { "parallel" } else { "perpendicular" });
                                c["of"] = json!(of);
                                adapted.push((Some(cid.clone()), c));
                            }
                            notes.push(format!("{cid} ({ty}) turned with the entities: it is an angle of {} and lines parallel or perpendicular to it now", lead.as_ref().unwrap().0));
                        }
                        "horizontal" | "vertical" => notes.push(format!("{cid} ({ty} of two points) was removed: the points no longer lie along an axis")),
                        "distance_x" | "distance_y" if swap => {
                            c["type"] = json!(if ty == "distance_x" { "distance_y" } else { "distance_x" });
                            adapted.push((Some(cid.clone()), c));
                        }
                        "distance_x" | "distance_y" if right => adapted.push((Some(cid.clone()), c)),
                        "distance_x" | "distance_y" => {
                            let mut ends = o.clone();
                            if ends.len() == 1 && !is_line(&ends[0]) {
                                ends.insert(0, "o".into());
                            }
                            let pq = if ends.len() == 1 { (measured(&moved, &format!("{}.a", ends[0])), measured(&moved, &format!("{}.b", ends[0]))) } else { (if ends[0] == "o" { Some([0.0, 0.0]) } else { measured(&moved, &ends[0]).or_else(|| self.ref_xy(&ends[0]).ok()) }, measured(&moved, &ends[1]).or_else(|| self.ref_xy(&ends[1]).ok())) };
                            match (pq, c["value"].is_number()) {
                                ((Some(p), Some(q)), true) => {
                                    c["type"] = json!("distance");
                                    c["value"] = json!(round9(dist(p, q)));
                                    if ends.len() == 2 {
                                        c["of"] = json!(ends);
                                    }
                                    notes.push(format!("{cid} ({ty}) measures the whole distance now: after turning it is no longer along an axis"));
                                    adapted.push((Some(cid.clone()), c));
                                }
                                _ => notes.push(format!("{cid} ({ty}) was removed: after turning it is no longer along an axis")),
                            }
                        }
                        "angle" if o.len() == 1 => match (&c["value"], line_dir(&moved, &o[0])) {
                            (Value::Number(_), Some(d)) => {
                                c["value"] = json!(round9(norm180(d).abs()));
                                if let Some(m) = c.as_object_mut() {
                                    m.shift_remove("sense");
                                }
                                adapted.push((Some(cid.clone()), c));
                            }
                            (x, _) => {
                                notes.push(format!("{cid} = {x} is an expression and was not turned; change it with 'set'"));
                                holders.push(cid.clone());
                                adapted.push((Some(cid.clone()), c));
                            }
                        },
                        _ => adapted.push((Some(cid.clone()), c)),
                    }
                }
            }
        }
        self.notes.extend(notes);
        let internal_ids: Vec<String> = internal.iter().map(|x| x.0.clone()).collect();
        if !copy {
            for (id, n) in moved {
                self.ents.iter_mut().find(|e| e.0 == id).unwrap().1 = n;
            }
            // constraints keep their ids where they can
            self.cons.retain(|c| !internal_ids.contains(&c.0) || adapted.iter().any(|a| a.0.as_ref() == Some(&c.0)));
            for (cid, c) in adapted {
                match cid {
                    Some(cid) => self.cons.iter_mut().find(|x| x.0 == cid).unwrap().1 = c,
                    None => {
                        let id = format!("c{}{}", self.next_c, self.tag);
                        self.next_c += 1;
                        self.cons.push((id, c));
                    }
                }
            }
            self.targets.extend(targets);
            self.holders = holders;
            self.held_by = op.into();
            return Ok(sel);
        }
        // copies: new ids, a new shape id for each shape, the inside constraints between the copies
        let mut map: Vec<(String, String)> = vec![];
        let mut groups: Vec<(String, String)> = vec![];
        let mut out = vec![];
        for (id, mut n) in moved {
            if let Some(m) = n.as_object_mut() {
                m.remove("fixed");
            }
            if let Some(g) = n["group"]["id"].as_str().map(String::from) {
                let ng = match groups.iter().find(|x| x.0 == g) {
                    Some(x) => x.1.clone(),
                    None => {
                        let ng = format!("g{}{}", self.next_e, self.tag);
                        groups.push((g, ng.clone()));
                        ng
                    }
                };
                n["group"]["id"] = json!(ng);
            }
            let nid = self.ent(n);
            map.push((id, nid.clone()));
            out.push(nid);
        }
        let remap = |r: &str| -> String {
            let (e, k) = r.split_once('.').map_or((r, None), |(e, k)| (e, Some(k)));
            match map.iter().find(|x| x.0 == e) {
                Some(x) => k.map_or(x.1.clone(), |k| format!("{}.{k}", x.1)),
                None => r.to_string(),
            }
        };
        for (_, mut c) in adapted {
            let of: Vec<String> = refs(&c).iter().map(|r| remap(r)).collect();
            c["of"] = json!(of);
            if let Some(m) = c.as_object_mut() {
                m.shift_remove("name");
            }
            let id = format!("c{}{}", self.next_c, self.tag);
            self.next_c += 1;
            self.cons.push((id, c));
        }
        Ok(out)
    }

    /// After an in-place rotate or scale: what holds the entities back from where the move put them, as an error.
    pub fn pulled_back(&self, r: &Solved) -> Option<String> {
        if self.targets.is_empty() {
            return None;
        }
        let off = self.targets.iter().any(|(k, p)| r.point(k).is_none_or(|q| dist(*p, q) > 1e-6 * (1.0 + p[0].abs().max(p[1].abs()))));
        if r.solved && !off {
            return None;
        }
        let op = &self.held_by;
        let why = if self.holders.is_empty() {
            "the sketch does not solve there".to_string()
        } else {
            let list: Vec<String> = self.holders.iter().map(|id| {
                let c = self.cons.iter().find(|c| c.0 == *id).map(|c| format!("{} {}", c.1["type"].as_str().unwrap_or("?"), refs(&c.1).join(" "))).unwrap_or_default();
                format!("{id} ({c})")
            }).collect();
            format!("these constraints tie them to what stays: {}", list.join(", "))
        };
        let first = self.holders.first().cloned().unwrap_or_else(|| "c1".into());
        Some(format!("{op} was not made, the entities would not stay where it puts them: {why}. Switch them off with set:{{{first}:{{active:false}}}}, remove them, or {op} a copy with copy:true"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solved(m: &Maker) -> Solved {
        solve(&m.ents, &m.cons, m.scope, &|_| Err("".into()), None)
    }
    fn ok(r: &Solved) {
        assert!(r.solved && r.cons.iter().all(|c| c.problem.is_none()), "{:?} {:?}", r.errors, r.cons.iter().filter(|c| c.problem.is_some()).map(|c| (&c.id, &c.problem)).collect::<Vec<_>>());
    }

    #[test]
    fn a_split_line_keeps_its_direction_and_its_length_is_a_reference() {
        let sc = Scope::default();
        let mut m = Maker::new(vec![], vec![], &sc, "");
        let l = m.add(&json!({"type": "line", "a": [0, 0], "b": [10, 0]})).unwrap()[0].clone();
        m.con("horizontal", &[&l], None);
        let d = m.con("distance", &[&l], Some(&json!(10)));
        m.con("coincident", &[&format!("{l}.a"), "o"], None);
        assert_eq!(solved(&m).dof, 0);
        let h = m.split(&l, [4.0, 1.0]).unwrap();
        assert_eq!(h[0], l);
        let r = solved(&m);
        ok(&r);
        let (e, n) = (r.ent(&h[0]).unwrap(), r.ent(&h[1]).unwrap());
        assert!((e.points["b"][0] - 4.0).abs() < 1e-9 && e.points["b"][1].abs() < 1e-9, "{:?}", e.points);
        assert!((n.points["b"][0] - 10.0).abs() < 1e-9 && n.points["b"][1].abs() < 1e-9, "{:?}", n.points);
        assert!(r.cons.iter().find(|c| c.id == d).unwrap().driven && m.notes.iter().any(|x| x.contains(&d)));
        // the halves are horizontal: drag the far end up, it stays level
        assert_eq!(r.dof, 2, "the split point and the far end along the line");
        let r = solve(&m.ents, &m.cons, &sc, &|_| Err("".into()), Some((&format!("{}.b", h[1]), [20.0, 5.0])));
        let n = r.ent(&h[1]).unwrap();
        assert!(n.points["b"][1].abs() < 1e-6 && n.points["a"][1].abs() < 1e-6, "{:?}", n.points);
        assert!(m.split(&l, [0.0, 0.0]).is_err());
    }

    #[test]
    fn a_split_circle_keeps_its_tangent_on_the_right_arc() {
        let sc = Scope::default();
        let mut m = Maker::new(vec![], vec![], &sc, "");
        let l = m.add(&json!({"type": "line", "a": [-10, 5], "b": [10, 5]})).unwrap()[0].clone();
        let c = m.add(&json!({"type": "circle", "center": [0, 0], "r": 5, "dims": false})).unwrap()[0].clone();
        let t = m.con("tangent", &[&l, &c], None);
        let before = solved(&m).dof;
        // split along the x axis: the line touches the upper arc, which runs counter-clockwise from [5, 0]
        let h = m.split(&c, [6.0, 0.0]).unwrap();
        let r = solved(&m);
        ok(&r);
        assert_eq!(r.dof, before + 2, "two split points");
        let tc = r.cons.iter().find(|x| x.id == t).unwrap();
        assert_eq!(tc.of, vec![l.clone(), h[0].clone()]);
        let up = r.ent(&h[0]).unwrap();
        assert_eq!(up.ty, "arc");
        assert!((up.points["a"][0] - 5.0).abs() < 1e-9 && (up.points["b"][0] + 5.0).abs() < 1e-9, "{:?}", up.points);
        // split at the bottom: the tangent goes to the other arc
        let mut m2 = Maker::new(vec![], vec![], &sc, "");
        let l = m2.add(&json!({"type": "line", "a": [-10, 5], "b": [10, 5]})).unwrap()[0].clone();
        let c = m2.add(&json!({"type": "circle", "center": [0, 0], "r": 5, "dims": false})).unwrap()[0].clone();
        let t = m2.con("tangent", &[&l, &c], None);
        let h = m2.split(&c, [-6.0, 0.0]).unwrap();
        let r = solved(&m2);
        ok(&r);
        assert_eq!(r.cons.iter().find(|x| x.id == t).unwrap().of, vec![l, h[1].clone()]);
    }

    #[test]
    fn a_split_arc_moves_its_end_constraints() {
        let sc = Scope::default();
        let mut m = Maker::new(vec![], vec![], &sc, "");
        let a = m.add(&json!({"type": "arc", "c": [0, 0], "a": [5, 0], "b": [-5, 0]})).unwrap()[0].clone();
        let l = m.add(&json!({"type": "line", "a": [-5, 0], "b": [-5, -10]})).unwrap()[0].clone();
        let k = m.con("coincident", &[&format!("{a}.b"), &format!("{l}.a")], None);
        m.con("radius", &[&a], Some(&json!(5)));
        let before = solved(&m).dof;
        let h = m.split(&a, [0.0, 7.0]).unwrap();
        let r = solved(&m);
        ok(&r);
        assert_eq!(r.dof, before + 1);
        assert_eq!(r.cons.iter().find(|x| x.id == k).unwrap().of, vec![format!("{}.b", h[1]), format!("{l}.a")]);
    }

    #[test]
    fn a_rectangle_rotated_into_a_copy_keeps_its_shape() {
        let sc = Scope::default();
        let mut m = Maker::new(vec![], vec![], &sc, "");
        let ids = m.add(&json!({"type": "rect", "corner": [0, 0], "w": 40, "h": 20})).unwrap();
        assert_eq!(solved(&m).dof, 0);
        let n = m.rotate(&ids, &json!([0, 0]), 30.0, true).unwrap();
        assert_eq!(n.len(), ids.len());
        let r = solved(&m);
        ok(&r);
        // the pin at the origin is not copied: the copy is free to move, not to turn or change size
        assert_eq!(r.dof, 2, "{:?}", m.cons);
        // about the origin as a point, the pin goes with the copy: it stays at the origin too
        m.rotate(&ids, &json!("o"), 60.0, true).unwrap();
        let r = solved(&m);
        ok(&r);
        assert_eq!(r.dof, 2);
        let e = r.ent(&n[0]).unwrap();
        let d = e.points["b"];
        assert!((d[0] - 40.0 * 30f64.to_radians().cos()).abs() < 1e-6 && (d[1] - 40.0 * 30f64.to_radians().sin()).abs() < 1e-6, "{:?}", e.points);
        let g0 = r.ent(&ids[0]).unwrap().group.as_ref().unwrap()["id"].clone();
        let g1 = e.group.as_ref().unwrap()["id"].clone();
        assert_ne!(g0, g1);
        // in place about its corner: the pin at the origin still holds
        let mut m2 = Maker::new(vec![], vec![], &sc, "");
        let ids = m2.add(&json!({"type": "rect", "corner": [0, 0], "w": 40, "h": 20})).unwrap();
        m2.rotate(&ids, &json!([0, 0]), 30.0, false).unwrap();
        let r = solved(&m2);
        ok(&r);
        assert_eq!(r.dof, 0);
        assert!(m2.pulled_back(&r).is_none());
        // about another point it is held back by the pin, and the error names it
        let mut m3 = Maker::new(vec![], vec![], &sc, "");
        let ids = m3.add(&json!({"type": "rect", "corner": [0, 0], "w": 40, "h": 20})).unwrap();
        m3.rotate(&ids, &json!([20, 10]), 30.0, false).unwrap();
        let r = solved(&m3);
        let e = m3.pulled_back(&r).unwrap();
        assert!(e.contains("coincident") && e.contains("copy:true"), "{e}");
    }

    #[test]
    fn scaling_multiplies_sizes() {
        let sc = Scope::new(&[("w".to_string(), "10".to_string())]);
        let mut m = Maker::new(vec![], vec![], &sc, "");
        let c = m.add(&json!({"type": "circle", "center": [10, 0], "r": 5})).unwrap()[0].clone();
        let l = m.add(&json!({"type": "line", "a": [0, 10], "b": [10, 10]})).unwrap()[0].clone();
        let dl = m.con("distance", &[&l], Some(&json!("w")));
        let n = m.scale(&[c.clone(), l.clone()], &json!("o"), 2.0, true).unwrap();
        let r = solved(&m);
        ok(&r);
        let cc = r.ent(&n[0]).unwrap();
        assert!((cc.points["c"][0] - 20.0).abs() < 1e-6);
        let rad = r.cons.iter().find(|x| x.ty == "radius" && x.of == vec![n[0].clone()]).unwrap();
        assert!((rad.value.unwrap() - 10.0).abs() < 1e-9);
        assert!(m.notes.iter().any(|x| x.contains(&dl)), "{:?}", m.notes);
    }

    #[test]
    fn a_kept_corner_holds_its_dimension() {
        let sc = Scope::default();
        let mut m = Maker::new(vec![], vec![], &sc, "");
        let l1 = m.add(&json!({"type": "line", "a": [0, 0], "b": [20, 0]})).unwrap()[0].clone();
        let l2 = m.add(&json!({"type": "line", "a": [20, 0], "b": [20, 10]})).unwrap()[0].clone();
        m.con("coincident", &[&format!("{l1}.b"), &format!("{l2}.a")], None);
        m.con("coincident", &[&format!("{l1}.a"), "o"], None);
        m.con("horizontal", &[&l1], None);
        m.con("vertical", &[&l2], None);
        let dx = m.con("distance_x", &["o", &format!("{l1}.b")], Some(&json!(20)));
        m.con("distance", &[&l2], Some(&json!(10)));
        assert_eq!(solved(&m).dof, 0);
        m.fillet_at(&l1, &l2, &json!(3), true, true).unwrap();
        let r = solved(&m);
        ok(&r);
        let x = r.cons.iter().find(|c| c.id == dx).unwrap();
        let p = r.point(&x.of[1]).unwrap();
        assert!((p[0] - 20.0).abs() < 1e-6 && p[1].abs() < 1e-6, "{:?}", x.of);
        assert_eq!(r.ent(&x.of[1]).unwrap().ty, "point");
        // without dimensions on it the corner is kept too
        let mut m = Maker::new(vec![], vec![], &sc, "");
        let l1 = m.add(&json!({"type": "line", "a": [0, 0], "b": [20, 0]})).unwrap()[0].clone();
        let l2 = m.add(&json!({"type": "line", "a": [20, 0], "b": [20, 10]})).unwrap()[0].clone();
        m.con("coincident", &[&format!("{l1}.b"), &format!("{l2}.a")], None);
        let n = m.ents.len();
        m.fillet_at(&l1, &l2, &json!(3), true, true).unwrap();
        assert_eq!(m.ents.len(), n + 2);
        ok(&solved(&m));
    }

    #[test]
    fn an_arc_of_an_ellipse_turns_with_its_ends() {
        let sc = Scope::default();
        let ents = vec![("e1".to_string(), json!({"type": "ellipse", "c": [0, 0], "m": [10, 0], "rb": 5, "a": [10, 0], "b": [0, 5]}))];
        let mut m = Maker::new(ents, vec![], &sc, "");
        let n = m.rotate(&["e1".to_string()], &json!([0, 0]), 90.0, true).unwrap();
        let r = solved(&m);
        ok(&r);
        let e = r.ent(&n[0]).unwrap();
        let near = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).hypot(p[1] - q[1]) < 1e-6;
        assert!(near(e.points["m"], [0., 10.]) && near(e.points["a"], [0., 10.]) && near(e.points["b"], [-5., 0.]), "{:?}", e.points);
    }

    #[test]
    fn a_bspline_turns_and_grows_by_its_poles() {
        let sc = Scope::default();
        let ents = vec![("e1".to_string(), json!({"type": "bspline", "degree": 2, "poles": [[1, 0], [2, 2], [4, 0]], "knots": [0, 0, 0, 1, 1, 1], "free_poles": true}))];
        let mut m = Maker::new(ents, vec![], &sc, "");
        m.rotate(&["e1".to_string()], &json!([0, 0]), 90.0, false).unwrap();
        let n = m.scale(&["e1".to_string()], &json!([0, 0]), 2.0, true).unwrap();
        let r = solved(&m);
        ok(&r);
        let near = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).hypot(p[1] - q[1]) < 1e-6;
        let (e, c) = (r.ent("e1").unwrap(), r.ent(&n[0]).unwrap());
        assert!(near(e.points["p1"], [-2., 2.]) && near(e.points["b"], [0., 4.]), "{:?}", e.points);
        assert!(near(c.points["p1"], [-4., 4.]) && near(c.points["a"], [0., 2.]), "{:?}", c.points);
    }
}
