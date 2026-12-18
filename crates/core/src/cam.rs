//! 2.5D milling from the model: facing, pockets, profiles and drilling, written out as G-code for GRBL,
//! LinuxCNC or Fanuc. A flat end mill works down in levels; the kernel gives the closed paths of its centre
//! at each level (sections of the part, kept a tool radius away), and this module orders and links them.
use crate::engine::Snap;
use crate::geo::State;
use glam::DVec3;
use serde_json::{json, Value};
use std::fmt::Write;
use tenon_kernel::{Frame, Ring, Shape};

type R<T> = Result<T, String>;

const KINDS: &str = "face, pocket, profile, drill";
pub const POSTS: &[&str] = &["grbl", "linuxcnc", "fanuc"];

pub struct Setup {
    pub stock_min: DVec3,
    pub stock_max: DVec3,
    /// work zero in model coordinates
    pub origin: DVec3,
    pub origin_name: String,
    /// rapid moves between operations happen this high (model z)
    pub clearance: f64,
    pub post: String,
    /// mm/min, for the time estimate
    pub rapid: f64,
}

#[derive(Clone, Debug)]
pub struct Op {
    pub kind: String,
    pub name: String,
    /// tool diameter
    pub d: f64,
    pub stepdown: f64,
    /// mm between rings
    pub stepover: f64,
    pub feed: f64,
    pub plunge: f64,
    pub rpm: f64,
    /// left on the walls for a finishing pass
    pub leave: f64,
    pub faces: Value,
    /// profile: how far below the part to go; drill: extra past a through hole
    pub below: f64,
    pub peck: f64,
}

#[derive(Clone, Copy, Debug)]
pub enum Step {
    Rapid(DVec3),
    Cut(DVec3, f64),
    /// a hole: x, y, bottom; drilled from `top` (the hole's top), pecking when peck > 0
    Drill {
        at: DVec3,
        top: f64,
        peck: f64,
        feed: f64,
    },
}

pub struct OpOut {
    pub op: Op,
    pub tool: usize,
    pub steps: Vec<Step>,
    pub note: Option<String>,
}

fn num(s: &Snap, a: &Value, k: &str, def: f64) -> R<f64> {
    if a[k].is_null() {
        Ok(def)
    } else {
        s.scope.num(&a[k]).map_err(|e| format!("{k}: {e}"))
    }
}

pub fn ops_of(s: &Snap, l: &Value) -> R<Vec<Op>> {
    let l = l
        .as_array()
        .filter(|l| !l.is_empty())
        .ok_or("'ops' is a list of operations: [{type: face | pocket | profile | drill, ...}]")?;
    let mut out = vec![];
    for (i, a) in l.iter().enumerate() {
        let at = |e: String| format!("operation {}: {e}", i + 1);
        let kind = a["type"].as_str().unwrap_or("").to_string();
        if !KINDS.split(", ").any(|k| k == kind) {
            return Err(at(format!("'type' is one of {KINDS}")));
        }
        let d = num(s, a, "tool", if kind == "drill" { 0.0 } else { 6.0 }).map_err(at)?;
        if kind != "drill" && d <= 0.0 {
            return Err(at("the tool diameter must be greater than zero".into()));
        }
        let op = Op {
            name: a["name"]
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| format!("{kind} {}", i + 1)),
            d,
            stepdown: num(s, a, "stepdown", (d / 2.0).max(0.5)).map_err(at)?,
            stepover: num(s, a, "stepover", d * 0.4).map_err(at)?,
            feed: num(s, a, "feed", if kind == "drill" { 150.0 } else { 800.0 }).map_err(at)?,
            plunge: num(s, a, "plunge", 250.0).map_err(at)?,
            rpm: num(s, a, "rpm", 12000.0).map_err(at)?,
            leave: num(s, a, "leave", 0.0).map_err(at)?,
            below: num(s, a, "below", if kind == "drill" { -1.0 } else { 0.0 }).map_err(at)?,
            peck: num(s, a, "peck", 0.0).map_err(at)?,
            faces: a["faces"].clone(),
            kind,
        };
        if op.stepdown <= 0.0
            || op.feed <= 0.0
            || op.plunge <= 0.0
            || (op.kind != "drill" && (op.stepover <= 0.0 || op.stepover > op.d + 1e-9))
        {
            return Err(at("stepdown, feed and plunge must be positive, stepover between 0 and the tool diameter".into()));
        }
        out.push(op);
    }
    Ok(out)
}

/// Stock and zero: `{stock: {margin: n | [x, y, top]} | {min, max}, origin: top_corner | top_center | bottom_corner | [x,y,z], post, clearance}`.
pub fn setup_of(s: &Snap, a: &Value, pmin: DVec3, pmax: DVec3) -> R<Setup> {
    let st = &a["stock"];
    let (lo, hi) = if !st["min"].is_null() {
        (
            crate::feature::nums3(&s.scope, &st["min"])?,
            crate::feature::nums3(&s.scope, &st["max"])?,
        )
    } else {
        let m = &st["margin"];
        let (side, top) = match m {
            Value::Null => (DVec3::ZERO, 1.0),
            Value::Array(_) => {
                let v = crate::feature::nums3(&s.scope, m)?;
                (DVec3::new(v.x, v.y, 0.0), v.z)
            }
            _ => {
                let v = s.scope.num(m)?;
                (DVec3::new(v, v, 0.0), v)
            }
        };
        (pmin - side, pmax + side + DVec3::Z * top)
    };
    if lo.cmpgt(pmin + 1e-6).any() || hi.cmplt(pmax - 1e-6).any() {
        return Err("the stock must hold the whole part".into());
    }
    let (origin, name) = match &a["origin"] {
        Value::Array(_) => (
            crate::feature::nums3(&s.scope, &a["origin"])?,
            "the given point".to_string(),
        ),
        v => match v.as_str().unwrap_or("top_corner") {
            "top_corner" => (
                DVec3::new(lo.x, lo.y, hi.z),
                "the low x, low y corner of the stock top".into(),
            ),
            "top_center" => (
                DVec3::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0, hi.z),
                "the middle of the stock top".into(),
            ),
            "bottom_corner" => (lo, "the low corner of the stock bottom".into()),
            o => {
                return Err(format!(
                    "origin '{o}': top_corner, top_center, bottom_corner or [x,y,z]"
                ))
            }
        },
    };
    let post = a["post"].as_str().unwrap_or("grbl").to_lowercase();
    if !POSTS.contains(&post.as_str()) {
        return Err(format!("post '{post}': {}", POSTS.join(", ")));
    }
    Ok(Setup {
        stock_min: lo,
        stock_max: hi,
        origin,
        origin_name: name,
        clearance: hi.z + num(s, a, "clearance", 5.0)?,
        post,
        rapid: num(s, a, "rapid", 3000.0)?,
    })
}

fn levels(top: f64, bot: f64, step: f64) -> Vec<f64> {
    if top - bot < 1e-6 {
        return vec![];
    }
    let n = ((top - bot) / step - 1e-9).ceil().max(1.0) as usize;
    (1..=n)
        .map(|i| top - (top - bot) * i as f64 / n as f64)
        .collect()
}

fn pts(r: &Ring, z: f64) -> Vec<DVec3> {
    r.p.chunks(2).map(|c| DVec3::new(c[0], c[1], z)).collect()
}

/// Runs the rings of one level: each starts at its point nearest to where the tool is, links that are short
/// (across cut material) stay down, others go up to `safe` and plunge again from `above`.
fn run_rings(
    out: &mut Vec<Step>,
    pos: &mut Option<DVec3>,
    rings: Vec<Vec<DVec3>>,
    z: f64,
    above: f64,
    safe: f64,
    link: f64,
    op: &Op,
) {
    for mut ring in rings {
        let from = pos.unwrap_or(ring[0]);
        let i = (0..ring.len())
            .min_by(|a, b| {
                ring[*a]
                    .truncate()
                    .distance(from.truncate())
                    .total_cmp(&ring[*b].truncate().distance(from.truncate()))
            })
            .unwrap_or(0);
        ring.rotate_left(i);
        let start = ring[0];
        let down = pos.is_some_and(|p| {
            (p.z - z).abs() < 1e-9 && p.truncate().distance(start.truncate()) <= link
        });
        if down {
            out.push(Step::Cut(start, op.feed));
        } else {
            if pos.is_some() {
                out.push(Step::Rapid(DVec3::new(
                    pos.unwrap().x,
                    pos.unwrap().y,
                    safe,
                )));
            }
            out.push(Step::Rapid(DVec3::new(start.x, start.y, safe)));
            if above < safe - 1e-9 {
                out.push(Step::Rapid(DVec3::new(start.x, start.y, above)));
            }
            out.push(Step::Cut(start, op.plunge));
        }
        for p in ring.iter().skip(1) {
            out.push(Step::Cut(*p, op.feed));
        }
        out.push(Step::Cut(start, op.feed));
        *pos = Some(start);
    }
}

fn clear(
    part: &Shape,
    bound: &Shape,
    top: f64,
    bot: f64,
    op: &Op,
    safe: f64,
    outside_in: bool,
) -> R<Vec<Step>> {
    let mut out = vec![];
    let mut pos = None;
    let mut prev = top;
    for z in levels(top, bot, op.stepdown) {
        let mut rings = part.cam_rings(
            Some(bound),
            z + 1e-3,
            z,
            op.d / 2.0 + op.leave,
            op.stepover,
            false,
            0.005,
        )?;
        // pockets from the middle outwards; facing from outside the stock inwards, so the tool never plunges into it
        rings.sort_by(|a, b| {
            a.g.cmp(&b.g).then(if outside_in {
                a.k.cmp(&b.k)
            } else {
                b.k.cmp(&a.k)
            })
        });
        let l: Vec<Vec<DVec3>> = rings.iter().map(|r| pts(r, z)).collect();
        run_rings(
            &mut out,
            &mut pos,
            l,
            z,
            prev + 1.0,
            safe,
            op.stepover * 1.5 + 1e-6,
            op,
        );
        prev = z;
    }
    if let Some(p) = pos {
        out.push(Step::Rapid(DVec3::new(p.x, p.y, safe)));
    }
    Ok(out)
}

fn profile(part: &Shape, pmin: f64, top: f64, bot: f64, op: &Op, safe: f64) -> R<Vec<Step>> {
    let mut out = vec![];
    let mut pos = None;
    let mut prev = top;
    for z in levels(top, bot, op.stepdown) {
        let zs = (z + 1e-3).max(pmin + 1e-3);
        let rings = part.cam_rings(None, zs, z, op.d / 2.0 + op.leave, 0.0, true, 0.005)?;
        // climb milling around the outside: clockwise
        let l: Vec<Vec<DVec3>> = rings
            .iter()
            .map(|r| pts(r, z).into_iter().rev().collect())
            .collect();
        run_rings(&mut out, &mut pos, l, z, prev + 1.0, safe, 0.0, op);
        prev = z;
    }
    if let Some(p) = pos {
        out.push(Step::Rapid(DVec3::new(p.x, p.y, safe)));
    }
    Ok(out)
}

/// A vertical round hole: centre, diameter, top and bottom.
#[derive(Clone, Copy, Debug)]
pub struct Hole {
    pub at: DVec3,
    pub d: f64,
    pub top: f64,
    pub bot: f64,
}

// A bend or an open slot also has an inward-facing cylindrical surface. Require
// a full circular rim (OCCT reports trimmed circles as arcs) and a clear, axial
// approach for the tool. A missing proof is not an invitation to drill.
fn clear_drill_column(st: &State, o: DVec3, r: f64, bottom: f64) -> R<bool> {
    let tol = 1e-5_f64.min(r * 0.01);
    let solids: Vec<_> = st.bodies.iter().filter(|b| b.solid() && !b.reference).filter(|b| {
        let p = b.shape.props();
        p.max.z > bottom + tol && p.min.x < o.x + r && p.max.x > o.x - r
            && p.min.y < o.y + r && p.max.y > o.y - r
    }).collect();
    let top = solids.iter().map(|b| b.shape.props().max.z).fold(bottom, f64::max);
    if top - bottom <= tol { return Ok(false); }
    // Stop just short of the bottom and wall: touching the designed boundary
    // is intended; any overlapping solid above it (including another body) is not.
    let base = DVec3::new(o.x, o.y, bottom + tol);
    let probe = Shape::cylinder(&Frame::from_normal(base, DVec3::Z), r - tol, r - tol, top - bottom, "approach")?;
    for b in solids {
        let common = Shape::boolean(tenon_kernel::BoolOp::Intersect, std::slice::from_ref(&b.shape), std::slice::from_ref(&probe), false)?;
        if common.solid_count() != 0 { return Ok(false); }
    }
    Ok(true)
}

pub fn holes(st: &State, faces: &Value) -> R<Vec<Hole>> {
    let picked: Option<Vec<(usize, usize)>> = if faces.is_null() {
        None
    } else {
        Some(st.faces(faces)?.iter().map(|a| (a.body, a.idx)).collect())
    };
    let mut out: Vec<Hole> = vec![];
    for (b, body) in st
        .bodies
        .iter()
        .enumerate()
        .filter(|(_, b)| b.solid() && !b.reference)
    {
        let t = body.shape.topo();
        for (i, f) in t.faces.iter().enumerate() {
            if picked.as_ref().is_some_and(|l| !l.contains(&(b, i))) {
                continue;
            }
            let (Some(ax), Some(o), Some(r)) = (f.axis, f.origin, f.radius) else {
                continue;
            };
            if f.kind != "cylinder" || !f.inner || ax.truncate().length() > 1e-6 {
                continue;
            }
            let closed_rim = f.edges.iter().map(|e| &t.edges[*e]).any(|e| {
                e.kind == "circle" && e.radius.is_some_and(|er| (er - r).abs() < 1e-5)
                    && e.origin.is_some_and(|c| c.truncate().distance(o.truncate()) < 1e-5)
                    && e.dir.is_some_and(|d| d.truncate().length() < 1e-6)
            });
            if !closed_rim { continue; }
            let zs: Vec<f64> = f
                .edges
                .iter()
                .flat_map(|e| [t.edges[*e].start.z, t.edges[*e].end.z, t.edges[*e].mid.z])
                .collect();
            let (top, bot) = (
                zs.iter().cloned().fold(f64::MIN, f64::max),
                zs.iter().cloned().fold(f64::MAX, f64::min),
            );
            if !clear_drill_column(st, o, r, bot)? { continue; }
            let at = DVec3::new(o.x, o.y, bot);
            // a hole made of several faces (split by a seam or a cross hole): one hole
            if let Some(h) = out.iter_mut().find(|h| {
                h.at.truncate().distance(at.truncate()) < 1e-3 && (h.d - 2.0 * r).abs() < 1e-3
            }) {
                h.top = h.top.max(top);
                h.bot = h.bot.min(bot);
                h.at.z = h.bot;
                continue;
            }
            out.push(Hole {
                at,
                d: 2.0 * r,
                top,
                bot,
            });
        }
    }
    if picked.is_some() && out.is_empty() {
        return Err("none of the selected faces is a vertical round hole accessible from above".into());
    }
    out.sort_by(|a, b| a.at.y.total_cmp(&b.at.y).then(a.at.x.total_cmp(&b.at.x)));
    Ok(out)
}

/// Works out the paths of every operation. Drilling without a tool size makes one operation per hole size.
pub fn run(st: &State, setup: &Setup, ops: &[Op]) -> R<(Vec<OpOut>, Vec<String>)> {
    let solids: Vec<Shape> = st
        .bodies
        .iter()
        .filter(|b| b.solid() && !b.reference)
        .map(|b| b.shape.clone())
        .collect();
    if solids.is_empty() {
        return Err("there is no solid to machine in this component".into());
    }
    let part = if solids.len() == 1 {
        solids[0].clone()
    } else {
        Shape::compound(&solids)?
    };
    let p = part.props();
    let (pmin, pmax) = (p.min, p.max);
    let (lo, hi) = (setup.stock_min, setup.stock_max);
    let safe = setup.clearance;
    let mut outs: Vec<OpOut> = vec![];
    let mut warn = vec![];
    let mut tools: Vec<f64> = vec![];
    let mut tool_no = |d: f64| match tools.iter().position(|x| (x - d).abs() < 1e-6) {
        Some(i) => i + 1,
        None => {
            tools.push(d);
            tools.len()
        }
    };
    for op in ops {
        let at = |e: String| format!("{}: {e}", op.name);
        match op.kind.as_str() {
            "face" => {
                // the first ring runs just outside the stock
                let grow = DVec3::new(op.d, op.d, 0.0);
                let size = hi - lo + grow * 2.0 + DVec3::Z * 2.0;
                let bound = Shape::cuboid(
                    &Frame::from_zx(lo - grow - DVec3::Z, DVec3::Z, DVec3::X),
                    size,
                    "stock",
                )?;
                let steps = clear(
                    &part,
                    &bound,
                    hi.z,
                    pmax.z,
                    &Op {
                        leave: 0.0,
                        ..op.clone()
                    },
                    safe,
                    true,
                )
                .map_err(at)?;
                let note = steps
                    .is_empty()
                    .then(|| "the stock top is level with the part: nothing to face".to_string());
                outs.push(OpOut {
                    op: op.clone(),
                    tool: tool_no(op.d),
                    steps,
                    note,
                });
            }
            "pocket" => {
                if op.faces.is_null() {
                    return Err(at("pick the floor faces of the pockets in 'faces'".into()));
                }
                let mut steps = vec![];
                for a in st.faces(&op.faces).map_err(at)? {
                    let t = st.topo(a.body);
                    let f = &t.faces[a.idx];
                    if f.kind != "plane" || f.normal.z < 0.999 {
                        return Err(at(format!(
                            "'{}' is not a floor: a flat face looking up",
                            f.name
                        )));
                    }
                    let bound = st.bodies[a.body].shape.face(a.idx)?.prism(
                        DVec3::Z * (hi.z - f.center.z + 5.0),
                        0.0,
                        "pocket",
                    )?;
                    let s = clear(&part, &bound, hi.z, f.center.z, op, safe, false).map_err(at)?;
                    if s.is_empty() {
                        warn.push(format!(
                            "{}: the tool of {} mm does not fit into '{}'",
                            op.name, op.d, f.name
                        ));
                    }
                    steps.extend(s);
                }
                outs.push(OpOut {
                    op: op.clone(),
                    tool: tool_no(op.d),
                    steps,
                    note: None,
                });
            }
            "profile" => {
                let steps = profile(&part, pmin.z, hi.z, pmin.z - op.below.max(0.0), op, safe)
                    .map_err(at)?;
                outs.push(OpOut {
                    op: op.clone(),
                    tool: tool_no(op.d),
                    steps,
                    note: None,
                });
            }
            "drill" => {
                let all = holes(st, &op.faces).map_err(at)?;
                if all.is_empty() {
                    warn.push(format!("{}: there are no vertical holes with a closed rim and a clear approach from above", op.name));
                    continue;
                }
                let mut sizes: Vec<f64> = vec![];
                for h in &all {
                    if (op.d <= 0.0 || (h.d - op.d).abs() < 0.05)
                        && !sizes.iter().any(|x| (x - h.d).abs() < 1e-3)
                    {
                        sizes.push(h.d);
                    }
                }
                if sizes.is_empty() {
                    return Err(at(format!(
                        "no hole is {} mm; the holes are {}",
                        op.d,
                        all.iter()
                            .map(|h| format!("{:.2}", h.d))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )));
                }
                for d in sizes {
                    let tool = if op.d > 0.0 { op.d } else { d };
                    let mut steps = vec![];
                    for h in all.iter().filter(|h| (h.d - d).abs() < 1e-3) {
                        // through holes: past the bottom by the drill's tip
                        let through = (h.bot - pmin.z).abs() < 1e-3;
                        let extra = if op.below >= 0.0 {
                            op.below
                        } else if through {
                            0.3 * tool
                        } else {
                            0.0
                        };
                        steps.push(Step::Drill {
                            at: DVec3::new(h.at.x, h.at.y, h.bot - extra),
                            top: h.top.min(hi.z),
                            peck: op.peck,
                            feed: op.feed,
                        });
                    }
                    let mut o = op.clone();
                    o.d = tool;
                    if op.d <= 0.0 {
                        o.name = format!("{} ⌀{}", op.name, crate::draw::num(d));
                    }
                    outs.push(OpOut {
                        tool: tool_no(tool),
                        op: o,
                        steps,
                        note: None,
                    });
                }
            }
            _ => unreachable!(),
        }
    }
    Ok((outs, warn))
}

/// Every step as straight moves, drilling cycles included: for the preview, lengths and time.
pub fn moves(steps: &[Step], safe: f64) -> Vec<(bool, DVec3, f64)> {
    let mut out = vec![];
    for s in steps {
        match *s {
            Step::Rapid(p) => out.push((true, p, 0.0)),
            Step::Cut(p, f) => out.push((false, p, f)),
            Step::Drill {
                at,
                top,
                peck,
                feed,
            } => {
                let r = top + 1.0;
                out.push((true, DVec3::new(at.x, at.y, safe), 0.0));
                out.push((true, DVec3::new(at.x, at.y, r), 0.0));
                let mut z = top;
                loop {
                    let next = if peck > 0.0 {
                        (z - peck).max(at.z)
                    } else {
                        at.z
                    };
                    if z < top {
                        out.push((true, DVec3::new(at.x, at.y, z + 0.2), 0.0));
                    }
                    out.push((false, DVec3::new(at.x, at.y, next), feed));
                    if next <= at.z + 1e-9 {
                        break;
                    }
                    out.push((true, DVec3::new(at.x, at.y, r), 0.0));
                    z = next;
                }
                out.push((true, DVec3::new(at.x, at.y, safe), 0.0));
            }
        }
    }
    out
}

pub struct Stats {
    pub cut: f64,
    pub rapid: f64,
    /// minutes
    pub time: f64,
}

pub fn stats(steps: &[Step], start: DVec3, setup: &Setup) -> Stats {
    let mut st = Stats {
        cut: 0.0,
        rapid: 0.0,
        time: 0.0,
    };
    let mut p = start;
    for (rapid, q, f) in moves(steps, setup.clearance) {
        let l = p.distance(q);
        if rapid {
            st.rapid += l;
            st.time += l / setup.rapid;
        } else {
            st.cut += l;
            st.time += l / f.max(1.0);
        }
        p = q;
    }
    st
}

fn n(v: f64) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".into()
    } else {
        s.into()
    }
}

/// The program as G-code for the setup's controller.
pub fn gcode(name: &str, setup: &Setup, outs: &[OpOut]) -> String {
    let post = setup.post.as_str();
    let cycles = post != "grbl";
    let o = setup.origin;
    let mut g = String::new();
    if post == "fanuc" {
        let _ = writeln!(g, "%\nO1000 ({})", name.to_uppercase());
    } else {
        let _ = writeln!(g, "({name})");
    }
    let _ = writeln!(g, "(made by Tenon, mm; zero at {})", setup.origin_name);
    let _ = writeln!(
        g,
        "(stock {} x {} x {})",
        n(setup.stock_max.x - setup.stock_min.x),
        n(setup.stock_max.y - setup.stock_min.y),
        n(setup.stock_max.z - setup.stock_min.z)
    );
    let _ = writeln!(
        g,
        "{}",
        if cycles {
            "G21 G90 G17 G94 G40 G49 G80"
        } else {
            "G21 G90 G17 G94"
        }
    );
    let safe = setup.clearance - o.z;
    let mut tool = 0;
    let (mut last, mut mode, mut feed) = (DVec3::splat(f64::NAN), -1, -1.0);
    let emit = |g: &mut String,
                rapid: bool,
                p: DVec3,
                f: f64,
                last: &mut DVec3,
                mode: &mut i32,
                feed: &mut f64| {
        let q = p - o;
        let mut l = String::new();
        let m = if rapid { 0 } else { 1 };
        if *mode != m {
            l += if rapid { "G0" } else { "G1" };
            *mode = m;
        }
        for (k, a, b) in [("X", q.x, last.x), ("Y", q.y, last.y), ("Z", q.z, last.z)] {
            if b.is_nan() || n(a) != n(b) {
                if !l.is_empty() {
                    l.push(' ');
                }
                l += &format!("{k}{}", n(a));
            }
        }
        if !rapid && (f - *feed).abs() > 1e-9 {
            l += &format!(" F{}", n(f));
            *feed = f;
        }
        if !l.is_empty() && l != "G0" && l != "G1" {
            let _ = writeln!(g, "{l}");
        }
        *last = q;
    };
    for out in outs {
        if out.steps.is_empty() {
            continue;
        }
        let op = &out.op;
        let _ = writeln!(g, "({}: {}, tool {} mm)", op.name, op.kind, n(op.d));
        if out.tool != tool {
            let what = if op.kind == "drill" {
                "drill"
            } else {
                "flat end mill"
            };
            match post {
                "grbl" => {
                    if tool != 0 {
                        let _ = writeln!(g, "M5\nG0 Z{}", n(safe));
                    }
                    let _ = writeln!(
                        g,
                        "M0 (T{}: {} mm {what}; set the tool length, then go on)",
                        out.tool,
                        n(op.d)
                    );
                }
                _ => {
                    let _ = writeln!(
                        g,
                        "M5\nG0 Z{}\nT{} M6 ({} mm {what})\nG43 H{}",
                        n(safe),
                        out.tool,
                        n(op.d),
                        out.tool
                    );
                }
            }
            let lifted = post != "grbl" || tool != 0;
            tool = out.tool;
            mode = if lifted { 0 } else { -1 };
            last = DVec3::new(f64::NAN, f64::NAN, if lifted { safe } else { f64::NAN });
        }
        let _ = writeln!(g, "S{} M3", n(op.rpm));
        if last.z.is_nan() || (last.z - safe).abs() > 1e-9 {
            let _ = writeln!(g, "G0 Z{}", n(safe));
            last.z = safe;
            mode = 0;
        }
        let mut in_cycle = false;
        for s in &out.steps {
            match *s {
                Step::Drill {
                    at,
                    top,
                    peck,
                    feed: f,
                } if cycles => {
                    let q = at - o;
                    let r = top + 1.0 - o.z;
                    if !in_cycle {
                        emit(
                            &mut g,
                            true,
                            DVec3::new(at.x, at.y, setup.clearance),
                            0.0,
                            &mut last,
                            &mut mode,
                            &mut feed,
                        );
                        let c = if peck > 0.0 {
                            format!(
                                "G98 G83 X{} Y{} Z{} R{} Q{} F{}",
                                n(q.x),
                                n(q.y),
                                n(q.z),
                                n(r),
                                n(peck),
                                n(f)
                            )
                        } else {
                            format!(
                                "G98 G81 X{} Y{} Z{} R{} F{}",
                                n(q.x),
                                n(q.y),
                                n(q.z),
                                n(r),
                                n(f)
                            )
                        };
                        let _ = writeln!(g, "{c}");
                        in_cycle = true;
                    } else {
                        let _ = writeln!(g, "X{} Y{} Z{} R{}", n(q.x), n(q.y), n(q.z), n(r));
                    }
                    last = DVec3::new(q.x, q.y, safe);
                    feed = f;
                }
                Step::Drill { .. } => {
                    for (rapid, p, f) in moves(std::slice::from_ref(s), setup.clearance) {
                        emit(&mut g, rapid, p, f, &mut last, &mut mode, &mut feed);
                    }
                }
                Step::Rapid(p) => emit(&mut g, true, p, 0.0, &mut last, &mut mode, &mut feed),
                Step::Cut(p, f) => emit(&mut g, false, p, f, &mut last, &mut mode, &mut feed),
            }
        }
        if in_cycle {
            let _ = writeln!(g, "G80");
            mode = -1;
        }
    }
    let _ = writeln!(g, "M5\nG0 Z{}\nM30", n(safe));
    if post == "fanuc" {
        g += "%\n";
    }
    g
}

/// Paths for the window: chains of cutting moves and of rapid moves, x y z flat.
pub fn preview(outs: &[OpOut], setup: &Setup) -> Value {
    let mut cut: Vec<Vec<f64>> = vec![];
    let mut rapid: Vec<Vec<f64>> = vec![];
    let r = |v: f64| (v * 1000.0).round() / 1000.0;
    for o in outs {
        let mut prev: Option<(bool, DVec3)> = None;
        for (fast, p, _) in moves(&o.steps, setup.clearance) {
            let into = if fast { &mut rapid } else { &mut cut };
            match prev {
                Some((k, _)) if k == fast => {
                    into.last_mut().unwrap().extend([r(p.x), r(p.y), r(p.z)])
                }
                Some((_, q)) => into.push(vec![r(q.x), r(q.y), r(q.z), r(p.x), r(p.y), r(p.z)]),
                None => into.push(vec![r(p.x), r(p.y), r(p.z)]),
            }
            prev = Some((fast, p));
        }
    }
    json!({"cut": cut, "rapid": rapid})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_split_the_depth_evenly() {
        assert_eq!(levels(10.0, 4.0, 2.0), vec![8.0, 6.0, 4.0]);
        assert_eq!(levels(10.0, 5.0, 2.0).len(), 3);
        assert!(levels(5.0, 5.0, 1.0).is_empty());
    }

    #[test]
    fn numbers_are_short() {
        assert_eq!(n(1.5), "1.5");
        assert_eq!(n(-0.0001), "0");
        assert_eq!(n(2.0), "2");
        assert_eq!(n(0.12345), "0.123");
    }
}
