//! Checks a solved sketch for what keeps it from closing: open ends, ends that almost meet, lines that are almost
//! horizontal or vertical, curves with no size. The idea follows FreeCAD's `SketchAnalysis`
//! (`src/Mod/Sketcher/App/SketchAnalysis.cpp`: `detectMissingPointOnPointConstraints`, `getOpenVertices`,
//! `autoconstraint`); the code is our own (decisions/0002, decisions/0023).
use crate::sketch::Solved;
use serde::Serialize;
use serde_json::{json, Value};
use tenon_kernel::Curve;

/// Points closer than this are one point (mm).
pub const EPS: f64 = 1e-6;
/// A line within this many degrees of horizontal or vertical is reported in `almost_hv`.
pub const HV_DEG: f64 = 1.0;

#[derive(Clone, Debug, Serialize)]
pub struct Nearest {
    pub point: String,
    pub distance: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Open {
    pub point: String,
    pub at: [f64; 2],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nearest: Option<Nearest>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Near {
    pub a: String,
    pub b: String,
    pub distance: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct AlmostHv {
    pub line: String,
    /// degrees away from `want`
    pub angle: f64,
    /// horizontal or vertical
    pub want: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Degenerate {
    pub entity: String,
    pub why: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Analysis {
    /// the distance under which two ends count as `near`
    pub tol: f64,
    /// ends of curves (not construction) that meet no other curve
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub open: Vec<Open>,
    /// pairs of ends closer than `tol` with no coincident constraint between them
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub near: Vec<Near>,
    /// lines within 1° of horizontal or vertical without that constraint
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub almost_hv: Vec<AlmostHv>,
    /// curves with no length or no radius
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub degenerate: Vec<Degenerate>,
}

impl Analysis {
    pub fn is_empty(&self) -> bool {
        self.open.is_empty() && self.near.is_empty() && self.almost_hv.is_empty() && self.degenerate.is_empty()
    }
    /// `near` pairs that are apart, not only unconstrained.
    pub fn gaps(&self) -> Vec<&Near> {
        self.near.iter().filter(|n| n.distance > EPS).collect()
    }
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn seg_dist(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l = dx * dx + dy * dy;
    let t = if l <= 0.0 { 0.0 } else { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l).clamp(0.0, 1.0) };
    dist(p, [a[0] + t * dx, a[1] + t * dy])
}

/// Distance from a point to a curve and whether it is exact (lines, circles, arcs) or measured on the sampled outline.
fn curve_dist(p: [f64; 2], c: &Curve) -> (f64, bool) {
    match c {
        Curve::Line { a, b } => (seg_dist(p, *a, *b), true),
        Curve::Circle { c, r } => ((dist(p, *c) - r).abs(), true),
        Curve::Arc { c, r, a0, a1 } => {
            let mut t = (p[1] - c[1]).atan2(p[0] - c[0]);
            while t < *a0 {
                t += std::f64::consts::TAU;
            }
            let end = |a: f64| dist(p, [c[0] + r * a.cos(), c[1] + r * a.sin()]);
            (if t <= *a1 { (dist(p, *c) - r).abs() } else { end(*a0).min(end(*a1)) }, true)
        }
        c => (c.sample().windows(2).map(|w| seg_dist(p, w[0], w[1])).fold(f64::INFINITY, f64::min), false),
    }
}

/// Rounds for reports: coordinates to 1e-6, so the numbers read as the user typed them.
fn r6(x: f64) -> f64 {
    let r = (x * 1e6).round() / 1e6;
    if r == 0.0 { 0.0 } else { r }
}

/// A number with three significant digits, for texts: 0.0123, 5.12, 120.
pub fn sig3(x: f64) -> String {
    if x == 0.0 || !x.is_finite() {
        return "0".into();
    }
    let p = 10f64.powi(2 - x.abs().log10().floor() as i32);
    format!("{}", (x * p).round() / p)
}

/// The default `tol`: 1e-3 of the sketch size (the diagonal of what is drawn), but not more than 0.1 mm.
pub fn default_tol(s: &Solved) -> f64 {
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    let mut add = |p: [f64; 2]| {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    };
    for e in s.ents.iter().filter(|e| !e.external) {
        e.points.values().for_each(|p| add(*p));
        e.curves.iter().flat_map(|c| c.sample()).for_each(&mut add);
    }
    let size = if lo[0].is_finite() { dist(lo, hi) } else { 0.0 };
    (size * 1e-3).clamp(EPS, 0.1)
}

/// The id of a point as constraints name it: `e1.a`; a point entity is `e5`.
fn norm(s: &Solved, r: &str) -> String {
    if r.contains('.') || r == "o" {
        return r.to_string();
    }
    match s.ent(r).map(|e| e.ty.as_str()) {
        Some("point") => format!("{r}.p"),
        Some("circle" | "arc" | "ellipse") => format!("{r}.c"),
        _ => r.to_string(),
    }
}

struct Uf(Vec<usize>);
impl Uf {
    fn find(&mut self, i: usize) -> usize {
        let mut i = i;
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }
    fn join(&mut self, a: usize, b: usize) -> bool {
        let (a, b) = (self.find(a), self.find(b));
        self.0[a] = b;
        a != b
    }
}

/// Looks for open ends, ends that nearly meet, almost horizontal or vertical lines and curves with no size.
/// `tol` is the distance under which two ends are `near`; `default_tol` picks one from the sketch size.
pub fn analyse(s: &Solved, tol: f64) -> Analysis {
    let mut out = Analysis { tol: r6(tol), ..Default::default() };
    // ends of curves that bound regions
    struct End {
        id: String,
        ent: usize,
        at: [f64; 2],
    }
    let mut ends: Vec<End> = vec![];
    for (i, e) in s.ents.iter().enumerate() {
        if e.construction || !matches!(e.ty.as_str(), "line" | "arc" | "arc3" | "spline" | "bspline") {
            continue;
        }
        let (Some(a), Some(b)) = (e.points.get("a"), e.points.get("b")) else { continue };
        if dist(*a, *b) <= EPS {
            continue; // a closed spline, or a curve with no size (in `degenerate`)
        }
        for (k, p) in [("a", a), ("b", b)] {
            ends.push(End { id: format!("{}.{k}", e.id), ent: i, at: *p });
        }
    }
    // ends tied by coincident constraints, and ends a constraint puts on a curve
    let mut uf = Uf((0..ends.len()).collect());
    let mut on_curve = vec![false; ends.len()];
    let index = |r: &str| ends.iter().position(|x| x.id == r);
    let mut hv: Vec<(String, &str)> = vec![];
    for c in s.cons.iter().filter(|c| c.active) {
        match c.ty.as_str() {
            "coincident" if c.of.len() == 2 => {
                let (a, b) = (norm(s, &c.of[0]), norm(s, &c.of[1]));
                match (index(&a), index(&b)) {
                    (Some(i), Some(j)) => drop(uf.join(i, j)),
                    (Some(i), None) | (None, Some(i)) => {
                        // on a curve, or on a point that is not an end
                        let other = if index(&a).is_some() { &c.of[1] } else { &c.of[0] };
                        if !other.contains('.') && s.ent(other).is_some_and(|e| !e.construction && e.ty != "point") {
                            on_curve[i] = true;
                        }
                    }
                    _ => {}
                }
            }
            "horizontal" | "vertical" => {
                let pts = c.of.len() == 2 && c.of.iter().all(|r| r.contains('.') || s.ent(r).is_some_and(|e| e.ty == "point"));
                if !pts {
                    c.of.iter().for_each(|l| hv.push((l.clone(), if c.ty == "horizontal" { "horizontal" } else { "vertical" })));
                } else if let [a, b] = &c.of[..] {
                    // the two ends of one line
                    let (ea, eb) = (a.split('.').next().unwrap_or(""), b.split('.').next().unwrap_or(""));
                    if ea == eb {
                        hv.push((ea.to_string(), if c.ty == "horizontal" { "horizontal" } else { "vertical" }));
                    }
                }
            }
            _ => {}
        }
    }
    let fixed = |i: usize| s.ents[i].fixed;
    // open ends: nothing else at the same place, no constraint ties them, they do not lie on another curve
    let curves: Vec<(usize, &Curve)> = s.ents.iter().enumerate().filter(|(_, e)| !e.construction && e.ty != "text").flat_map(|(i, e)| e.curves.iter().map(move |c| (i, c))).collect();
    for (i, e) in ends.iter().enumerate() {
        let mut met = on_curve[i] || ends.iter().enumerate().any(|(j, f)| j != i && f.ent != e.ent && (dist(e.at, f.at) <= EPS || uf.find(i) == uf.find(j)));
        if !met {
            met = curves.iter().any(|(k, c)| {
                if *k == e.ent {
                    return false;
                }
                let (d, exact) = curve_dist(e.at, c);
                d <= if exact { EPS } else { 1e3 * EPS }
            });
        }
        if met {
            continue;
        }
        let nearest = ends.iter().filter(|f| f.ent != e.ent).map(|f| (f, dist(e.at, f.at))).min_by(|a, b| a.1.total_cmp(&b.1));
        out.open.push(Open { point: e.id.clone(), at: [r6(e.at[0]), r6(e.at[1])], nearest: nearest.map(|(f, d)| Nearest { point: f.id.clone(), distance: r6(d) }) });
    }
    // near pairs, closest first; ends that are already one group (by constraints or an earlier pair) are skipped
    let mut pairs: Vec<(usize, usize, f64)> = vec![];
    for i in 0..ends.len() {
        for j in i + 1..ends.len() {
            let d = dist(ends[i].at, ends[j].at);
            if ends[i].ent != ends[j].ent && d <= tol {
                pairs.push((i, j, d));
            }
        }
    }
    pairs.sort_by(|a, b| a.2.total_cmp(&b.2));
    for (i, j, d) in pairs {
        if !uf.join(i, j) {
            continue;
        }
        // in place and both fully defined: a coincident would only repeat what holds
        if d <= EPS && fixed(ends[i].ent) && fixed(ends[j].ent) {
            continue;
        }
        out.near.push(Near { a: ends[i].id.clone(), b: ends[j].id.clone(), distance: r6(d) });
    }
    // lines almost along an axis
    for e in s.ents.iter().filter(|e| e.ty == "line" && !e.external && !e.fixed) {
        let (Some(a), Some(b)) = (e.points.get("a"), e.points.get("b")) else { continue };
        if dist(*a, *b) <= EPS || hv.iter().any(|(l, _)| *l == e.id) {
            continue;
        }
        let deg = (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees().rem_euclid(180.0);
        let off_h = deg.min(180.0 - deg);
        let off_v = (deg - 90.0).abs();
        let (angle, want) = if off_h <= off_v { (off_h, "horizontal") } else { (off_v, "vertical") };
        if angle <= HV_DEG {
            out.almost_hv.push(AlmostHv { line: e.id.clone(), angle: r6(angle), want: want.into() });
        }
    }
    // curves with no size
    for e in s.ents.iter().filter(|e| !e.external) {
        let p = |k: &str| e.points.get(k).copied();
        let why = match e.ty.as_str() {
            "line" => p("a").zip(p("b")).filter(|(a, b)| dist(*a, *b) <= EPS).map(|_| "zero length: its ends coincide".to_string()),
            "circle" => match e.curves.first() {
                Some(Curve::Circle { r, .. }) if *r > EPS => None,
                _ => Some("zero radius".into()),
            },
            "arc" | "arc3" => match e.curves.first() {
                Some(Curve::Arc { r, .. }) if *r <= EPS => Some("zero radius".into()),
                Some(Curve::Arc { .. }) if p("a").zip(p("b")).is_some_and(|(a, b)| dist(a, b) <= EPS) => Some("its ends coincide: the arc is shorter than 1e-6 or a full circle; use a circle".into()),
                Some(Curve::Arc { r, a0, a1, .. }) if r * (a1 - a0) <= EPS => Some("the arc is shorter than 1e-6".into()),
                None => Some("its three points lie on one line".into()),
                _ => None,
            },
            "ellipse" => match e.curves.first() {
                Some(Curve::Ellipse { rx, ry, .. }) if *rx <= EPS || *ry <= EPS => Some("zero radius".into()),
                _ => None,
            },
            "spline" => {
                let v: Vec<[f64; 2]> = e.points.iter().filter(|(k, _)| k.starts_with('p')).map(|(_, v)| *v).collect();
                v.first().filter(|f| v.iter().all(|q| dist(**f, *q) <= EPS)).map(|_| "zero length: all its points coincide".to_string())
            }
            _ => None,
        };
        if let Some(why) = why {
            out.degenerate.push(Degenerate { entity: e.id.clone(), why });
        }
    }
    out
}

/// The constraints `fix` adds: coincident for `near` pairs, horizontal or vertical for `almost_hv`.
/// `what` holds "near" and/or "hv".
pub fn fixes(a: &Analysis, what: &[&str]) -> Vec<Value> {
    let mut out = vec![];
    if what.contains(&"near") {
        out.extend(a.near.iter().map(|n| json!({"type": "coincident", "of": [n.a, n.b]})));
    }
    if what.contains(&"hv") {
        out.extend(a.almost_hv.iter().map(|h| json!({"type": h.want, "of": [h.line]})));
    }
    out
}

/// The error for a sketch that has curves but no closed region: which ends do not meet and what to call.
pub fn no_region_message(sketch: &str, a: &Analysis) -> String {
    let mut parts: Vec<String> = vec![];
    let gaps = a.gaps();
    if !gaps.is_empty() {
        let list: Vec<String> = gaps.iter().take(3).enumerate().map(|(i, g)| if i == 0 { format!("ends {} and {} are {} mm apart", g.a, g.b, sig3(g.distance)) } else { format!("{} and {} {} mm", g.a, g.b, sig3(g.distance)) }).collect();
        let more = if gaps.len() > 3 { format!(" and {} more gap(s)", gaps.len() - 3) } else { String::new() };
        parts.push(format!("{}{more}; call sketch_edit {{sketch:\"{sketch}\", fix:true}} to join them", list.join(", ")));
    }
    // open ends that no near pair covers
    let lone: Vec<&Open> = a.open.iter().filter(|o| !gaps.iter().any(|g| g.a == o.point || g.b == o.point)).collect();
    for o in lone.iter().take(3) {
        let at = format!("[{}, {}]", o.at[0], o.at[1]);
        parts.push(match &o.nearest {
            Some(n) => format!(
                "end {} at {at} meets nothing, the nearest end {} is {} mm away: join them with sketch_edit {{sketch:\"{sketch}\", constrain:[{{type:\"coincident\", of:[\"{}\", \"{}\"]}}]}} or draw the missing curve",
                o.point, n.point, sig3(n.distance), o.point, n.point
            ),
            None => format!("end {} at {at} meets nothing: draw the curves that close the outline", o.point),
        });
    }
    if lone.len() > 3 {
        parts.push(format!("{} more open end(s), see 'analysis' in sketch_get", lone.len() - 3));
    }
    for d in a.degenerate.iter().take(3) {
        parts.push(format!("{} has {}", d.entity, d.why));
    }
    if parts.is_empty() {
        return format!("sketch {sketch} has no closed region: every end meets another curve, so the curves may cross without enclosing an area; check the outline with sketch_get");
    }
    format!("sketch {sketch} has no closed region: {}", parts.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expr::Scope;
    use crate::sketch::{solve, Items, Maker};

    fn lines(pts: &[[f64; 2]]) -> Items {
        pts.windows(2).enumerate().map(|(i, w)| (format!("e{}", i + 1), json!({"type": "line", "a": w[0], "b": w[1]}))).collect()
    }
    fn run(ents: &Items, cons: &Items) -> Solved {
        solve(ents, cons, &Scope::default(), &|_| Err("none".into()), None)
    }

    #[test]
    fn closed_rectangle_is_clean() {
        let sc = Scope::default();
        let mut m = Maker::new(vec![], vec![], &sc, "");
        m.add(&json!({"type": "rect", "corner": [0, 0], "w": 20, "h": 10})).unwrap();
        let s = run(&m.ents, &m.cons);
        let a = analyse(&s, default_tol(&s));
        assert!(a.is_empty(), "{a:?}");
    }

    #[test]
    fn gap_is_near_and_fix_closes_it() {
        let ents = lines(&[[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 10.0], [0.0, 0.01]]);
        let s = run(&ents, &vec![]);
        let tol = default_tol(&s);
        assert!(tol > 0.01 && tol <= 0.1, "{tol}");
        let a = analyse(&s, tol);
        let gaps = a.gaps();
        assert_eq!(gaps.len(), 1, "{a:?}");
        assert_eq!((gaps[0].a.as_str(), gaps[0].b.as_str()), ("e1.a", "e4.b"));
        assert!((gaps[0].distance - 0.01).abs() < 1e-9);
        assert_eq!(a.open.len(), 2);
        assert_eq!(a.open[0].nearest.as_ref().unwrap().distance, 0.01);
        // the joints at the other corners are in place but not constrained: three more pairs at distance 0
        assert_eq!(a.near.len(), 4);
        let msg = no_region_message("s1", &a);
        assert!(msg.contains("ends e1.a and e4.b are 0.01 mm apart") && msg.contains("fix:true"), "{msg}");
        // fix: coincident constraints close the outline
        let cons: Items = fixes(&a, &["near"]).into_iter().enumerate().map(|(i, v)| (format!("c{}", i + 1), v)).collect();
        let s = run(&ents, &cons);
        assert!(s.solved, "{:?}", s.errors);
        let a = analyse(&s, tol);
        assert!(a.open.is_empty() && a.near.is_empty(), "{a:?}");
    }

    #[test]
    fn slanted_line_is_almost_horizontal() {
        let t = 0.5f64.to_radians();
        let ents: Items = vec![("e1".into(), json!({"type": "line", "a": [0, 0], "b": [10.0 * t.cos(), 10.0 * t.sin()]})), ("e2".into(), json!({"type": "line", "a": [0, 0], "b": [1, 10]}))];
        let s = run(&ents, &vec![]);
        let a = analyse(&s, default_tol(&s));
        assert_eq!(a.almost_hv.len(), 1, "{a:?}");
        assert_eq!(a.almost_hv[0].line, "e1");
        assert_eq!(a.almost_hv[0].want, "horizontal");
        assert!((a.almost_hv[0].angle - 0.5).abs() < 1e-6);
        // with the constraint it is gone
        let s = run(&ents, &vec![("c1".into(), json!({"type": "horizontal", "of": ["e1"]}))]);
        assert!(analyse(&s, default_tol(&s)).almost_hv.is_empty());
    }

    #[test]
    fn open_end_and_degenerate() {
        let ents: Items = vec![
            ("e1".into(), json!({"type": "line", "a": [0, 0], "b": [10, 0]})),
            ("e2".into(), json!({"type": "line", "a": [10, 0], "b": [10, 10]})),
            ("e3".into(), json!({"type": "line", "a": [5, 5], "b": [5, 5]})),
            // a T: e4 ends on the middle of e1
            ("e4".into(), json!({"type": "line", "a": [3, 0], "b": [3, -4]})),
        ];
        let s = run(&ents, &vec![]);
        let a = analyse(&s, default_tol(&s));
        let open: Vec<&str> = a.open.iter().map(|o| o.point.as_str()).collect();
        assert!(open.contains(&"e1.a") && open.contains(&"e2.b") && open.contains(&"e4.b") && !open.contains(&"e4.a"), "{open:?}");
        assert!(a.degenerate.iter().any(|d| d.entity == "e3" && d.why.starts_with("zero length")), "{a:?}");
        let msg = no_region_message("s1", &a);
        assert!(msg.contains("meets nothing") && msg.contains("e3 has zero length"), "{msg}");
    }

    #[test]
    fn numbers_for_texts() {
        assert_eq!(sig3(0.0123456), "0.0123");
        assert_eq!(sig3(5.12345), "5.12");
        assert_eq!(sig3(0.02), "0.02");
        assert_eq!(sig3(123.4), "123");
    }
}
