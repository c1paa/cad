//! Motion studies: drive a joint or a parameter through a range, see where every part goes and what runs into what.
use crate::asm::{self, Placed};
use crate::doc::View;
use crate::engine::Snap;
use crate::tri::Tris;
use glam::DVec3;
use rayon::prelude::*;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use tenon_kernel::{BoolOp, Shape, Xf};

type R<T> = Result<T, String>;

/// What is driven.
#[derive(Clone, Debug)]
pub enum Drive {
    Joint {
        id: String,
        name: String,
        free: &'static str,
    },
    Param {
        name: String,
    },
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub drive: Drive,
    pub from: f64,
    pub to: f64,
    pub steps: usize,
}

/// Two parts that share space at some steps.
#[derive(Clone, Debug)]
pub struct Hit {
    pub a: String,
    pub b: String,
    pub steps: Vec<usize>,
    pub volume: f64,
    pub at: DVec3,
}

pub struct Run {
    pub plan: Plan,
    pub values: Vec<f64>,
    /// world placement of every occurrence path, per step
    pub frames: Vec<BTreeMap<String, Xf>>,
    pub names: BTreeMap<String, String>,
    pub hits: Vec<Hit>,
    /// joints that do not hold at some step
    pub problems: Vec<(usize, String)>,
    /// pairs that were watched for collisions
    pub watched: usize,
}

/// Reads {joint, freedom, param, from, to, steps} against a model.
pub fn plan(v: &View, p: &Value) -> R<Plan> {
    let steps = p["steps"].as_u64().unwrap_or(24).clamp(1, 360) as usize;
    let sc = v.scope();
    let num = |k: &str| -> R<Option<f64>> {
        if p[k].is_null() {
            Ok(None)
        } else {
            sc.num(&p[k]).map(Some).map_err(|e| format!("{k}: {e}"))
        }
    };
    if let Some(n) = p["param"].as_str() {
        let pr = v.params.iter().find(|x| x.name == n).ok_or_else(|| {
            format!(
                "no parameter '{n}'. Parameters: {}",
                v.params
                    .iter()
                    .map(|x| x.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })?;
        let now = sc.num(&json!(pr.expr)).unwrap_or(0.0);
        let (from, to) = (
            num("from")?.unwrap_or(now),
            num("to")?.ok_or("give 'to': where the parameter should go")?,
        );
        return Ok(Plan {
            drive: Drive::Param { name: n.into() },
            from,
            to,
            steps,
        });
    }
    let r = p["joint"]
        .as_str()
        .ok_or("give the 'joint' to drive, or a 'param'")?;
    let all: Vec<_> = v
        .comps
        .values()
        .flat_map(|c| &c.joints)
        .filter(|j| !asm::COUPLINGS.contains(&j.ty.as_str()))
        .collect();
    let j = all
        .iter()
        .find(|j| j.id == r || j.name.eq_ignore_ascii_case(r))
        .ok_or_else(|| {
            format!(
                "no joint '{r}'. Joints: {}",
                all.iter()
                    .map(|j| format!("{} ({})", j.name, j.ty))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })?;
    let free = asm::freedoms(&j.ty);
    let f = match p["freedom"].as_str() {
        Some(f) => free
            .iter()
            .copied()
            .find(|x| *x == f)
            .ok_or_else(|| format!("'{}' has no '{f}'; it has {}", j.name, free.join(", ")))?,
        None => *free
            .first()
            .ok_or_else(|| format!("'{}' is rigid: nothing moves", j.name))?,
    };
    let lim =
        j.p.get("limits")
            .and_then(|l| l.get(f))
            .and_then(|l| l.as_array())
            .filter(|l| l.len() == 2)
            .map(|l| (sc.num(&l[0]).ok(), sc.num(&l[1]).ok()));
    let now =
        j.p.get(f)
            .filter(|x| !x.is_null())
            .map_or(Ok(0.0), |x| sc.num(x))?;
    let turn = matches!(f, "rot" | "rx" | "ry");
    let from = num("from")?
        .or(lim.and_then(|l| l.0))
        .unwrap_or(if turn { 0.0 } else { now });
    let to = match num("to")?.or(lim.and_then(|l| l.1)) {
        Some(t) => t,
        None if turn => from + 360.0,
        None => return Err(format!("give 'to': how far '{}' slides", j.name)),
    };
    Ok(Plan {
        drive: Drive::Joint {
            id: j.id.clone(),
            name: j.name.clone(),
            free: f,
        },
        from,
        to,
        steps,
    })
}

/// The model with the driven value set.
fn at(v: &View, d: &Drive, x: f64) -> View {
    let mut v = v.clone();
    match d {
        Drive::Joint { id, free, .. } => {
            for c in v.comps.values_mut() {
                for j in c.joints.iter_mut().filter(|j| j.id == *id) {
                    j.p.insert(free.to_string(), json!(x));
                    // the loop solver must not move what is driven
                    j.p.insert("locked".into(), json!(true));
                    j.p.remove("limits");
                }
            }
        }
        Drive::Param { name } => {
            if let Some(p) = v.params.iter_mut().find(|p| p.name == *name) {
                p.expr = format!("{x}");
            }
        }
    }
    v
}

/// Placements of all assemblies for one value.
pub fn pose(snap: &Snap, p: &Plan, x: f64) -> (View, HashMap<String, Arc<Placed>>) {
    let v = at(&snap.view, &p.drive, x);
    let placed = v
        .comps
        .values()
        .filter(|c| !c.instances.is_empty())
        .map(|c| (c.id.clone(), Arc::new(asm::place(&v, &snap.results, &c.id))))
        .collect();
    (v, placed)
}

pub fn value(p: &Plan, k: usize) -> f64 {
    if p.steps == 0 {
        p.from
    } else {
        p.from + (p.to - p.from) * k as f64 / p.steps as f64
    }
}

/// Steps through the motion. With `check`, parts that move against each other are tested for overlap.
pub fn run(snap: &Snap, top: &str, p: &Plan, check: bool, min_volume: f64) -> R<Run> {
    let mut frames = vec![];
    let mut problems = vec![];
    let values: Vec<f64> = (0..=p.steps).map(|k| value(p, k)).collect();
    let mut occ_comp: BTreeMap<String, String> = BTreeMap::new();
    for (k, x) in values.iter().enumerate() {
        let (v, placed) = pose(snap, p, *x);
        for pl in placed.values() {
            for (j, e) in &pl.problems {
                let n = v
                    .comps
                    .values()
                    .flat_map(|c| &c.joints)
                    .find(|x| x.id == *j)
                    .map_or(j.clone(), |x| x.name.clone());
                problems.push((k, format!("{n}: {e}")));
            }
        }
        let occ = asm::occurrences(&v, &snap.results, top, &placed);
        frames.push(
            occ.iter()
                .map(|o| (o.path.clone(), o.xf))
                .collect::<BTreeMap<_, _>>(),
        );
        if k == 0 {
            occ_comp = occ
                .iter()
                .map(|o| (o.path.clone(), o.comp.clone()))
                .collect();
        }
    }
    let names: BTreeMap<String, String> = occ_comp
        .keys()
        .map(|path| {
            let n = if path.is_empty() {
                snap.view
                    .comps
                    .get(top)
                    .map_or(String::new(), |c| c.name.clone())
            } else {
                path.split('/')
                    .map(|i| {
                        snap.view
                            .instance(i)
                            .map(|x| x.name.clone())
                            .unwrap_or_else(|_| i.to_string())
                    })
                    .collect::<Vec<_>>()
                    .join("/")
            };
            (path.clone(), n)
        })
        .collect();
    let mut hits = vec![];
    let mut watched = 0;
    if check {
        // parts with solid bodies
        let parts: Vec<(&String, &String)> = occ_comp
            .iter()
            .filter(|(_, c)| {
                snap.results
                    .get(*c)
                    .is_some_and(|r| r.state.bodies.iter().any(|b| b.solid()))
            })
            .collect();
        let mut pairs = vec![];
        for i in 0..parts.len() {
            for j in i + 1..parts.len() {
                let (a, b) = (parts[i].0, parts[j].0);
                // only pairs that move against each other
                let rel =
                    |f: &BTreeMap<String, Xf>| f.get(a).zip(f.get(b)).map(|(x, y)| x.inv().mul(y));
                let r0 = rel(&frames[0]);
                let moves = frames.iter().any(|f| match (rel(f), r0) {
                    (Some(x), Some(y)) => {
                        x.0.iter()
                            .zip(y.0.iter())
                            .any(|(p, q)| (p - q).abs() > 1e-7)
                    }
                    _ => false,
                });
                if moves {
                    pairs.push((a.clone(), b.clone()));
                }
            }
        }
        watched = pairs.len();
        let shapes = |path: &str| -> Vec<Shape> {
            snap.results.get(&occ_comp[path]).map_or(vec![], |r| {
                r.state
                    .bodies
                    .iter()
                    .filter(|b| b.solid())
                    .map(|b| b.shape.clone())
                    .collect()
            })
        };
        let mut tris: HashMap<String, Vec<(Shape, Tris)>> = HashMap::new();
        for (a, b) in &pairs {
            for x in [a, b] {
                if !tris.contains_key(x) {
                    let l = shapes(x)
                        .into_iter()
                        .filter_map(|s| {
                            let p = s.props();
                            let size = (p.max - p.min).length();
                            Tris::from_shape(&s, (size * 2e-3).clamp(0.01, 0.5), 0.35)
                                .ok()
                                .map(|t| (s, t))
                        })
                        .collect();
                    tris.insert(x.clone(), l);
                }
            }
        }
        hits = pairs
            .par_iter()
            .filter_map(|(a, b)| {
                let mut h = Hit {
                    a: names[a].clone(),
                    b: names[b].clone(),
                    steps: vec![],
                    volume: 0.0,
                    at: DVec3::ZERO,
                };
                for (k, f) in frames.iter().enumerate() {
                    let (Some(xa), Some(xb)) = (f.get(a), f.get(b)) else {
                        continue;
                    };
                    let rel = xa.inv().mul(xb);
                    for (sa, ta) in &tris[a] {
                        for (sb, tb) in &tris[b] {
                            let near = ta.distance(tb, &rel, 0.02).is_some()
                                || ta.collides(tb, &rel).is_some();
                            if !near {
                                continue;
                            }
                            // touching is fine; sharing space is not
                            let (Ok(wa), Ok(wb)) = (sa.transform(xa), sb.transform(xb)) else {
                                continue;
                            };
                            let Ok(x) = Shape::boolean(BoolOp::Intersect, &[wa], &[wb], false)
                            else {
                                continue;
                            };
                            if x.solid_count() == 0 {
                                continue;
                            }
                            let pr = x.props();
                            if pr.volume > min_volume {
                                if h.steps.last() != Some(&k) {
                                    h.steps.push(k);
                                }
                                if pr.volume > h.volume {
                                    h.volume = pr.volume;
                                    h.at = pr.com;
                                }
                            }
                        }
                    }
                }
                (!h.steps.is_empty()).then_some(h)
            })
            .collect();
        hits.sort_by(|x, y| {
            x.steps[0]
                .cmp(&y.steps[0])
                .then(y.volume.total_cmp(&x.volume))
        });
    }
    problems.dedup_by(|a, b| a.1 == b.1);
    Ok(Run {
        plan: p.clone(),
        values,
        frames,
        names,
        hits,
        problems,
        watched,
    })
}

fn ranges(steps: &[usize]) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = vec![];
    for s in steps {
        match out.last_mut() {
            Some(r) if r.1 + 1 == *s => r.1 = *s,
            _ => out.push((*s, *s)),
        }
    }
    out
}

fn num(x: f64) -> String {
    let r = (x * 1000.0).round() / 1000.0;
    if r == r.trunc() {
        format!("{}", r as i64)
    } else {
        format!("{r}")
    }
}

/// The run in a few lines: what was driven, how far the parts travel, what collides where.
pub fn words(r: &Run) -> String {
    let p = &r.plan;
    let (what, unit) = match &p.drive {
        Drive::Joint { name, free, .. } => (
            format!("{name} {free}"),
            if matches!(*free, "rot" | "rx" | "ry") {
                "°"
            } else {
                " mm"
            },
        ),
        Drive::Param { name } => (name.clone(), ""),
    };
    let mut s = format!(
        "{what} from {}{unit} to {}{unit} in {} steps\n",
        num(p.from),
        num(p.to),
        p.steps
    );
    // how far each part goes
    let mut moved = vec![];
    for (path, name) in &r.names {
        if path.is_empty() {
            continue;
        }
        let pts: Vec<DVec3> = r
            .frames
            .iter()
            .filter_map(|f| f.get(path))
            .map(|x| x.pt(DVec3::ZERO))
            .collect();
        let turns: f64 = r
            .frames
            .windows(2)
            .filter_map(|w| Some(w[0].get(path)?.inv().mul(w[1].get(path)?)))
            .map(|x| {
                ((x.0[0] + x.0[5] + x.0[10] - 1.0) / 2.0)
                    .clamp(-1.0, 1.0)
                    .acos()
                    .to_degrees()
            })
            .sum();
        let path_len: f64 = pts.windows(2).map(|w| (w[1] - w[0]).length()).sum();
        if path_len > 1e-6 || turns > 1e-6 {
            let lo = pts.iter().fold(DVec3::splat(f64::MAX), |a, b| a.min(*b));
            let hi = pts.iter().fold(DVec3::splat(f64::MIN), |a, b| a.max(*b));
            let span = hi - lo;
            let mut t = format!("  {name}:");
            if path_len > 1e-6 {
                t += &format!(
                    " its origin travels {} mm, within {} x {} x {}",
                    num(path_len),
                    num(span.x),
                    num(span.y),
                    num(span.z)
                );
            }
            if turns > 1e-6 {
                t += &format!(
                    "{} turns {}° in all",
                    if path_len > 1e-6 { ";" } else { "" },
                    num(turns)
                );
            }
            moved.push(t);
        }
    }
    if moved.is_empty() {
        s += "nothing moves: is the driven joint tied to the parts, and is something grounded?\n";
    } else {
        s += &format!("moves:\n{}\n", moved.join("\n"));
    }
    if !r.problems.is_empty() {
        s += "joints that do not hold:\n";
        for (k, e) in r.problems.iter().take(8) {
            s += &format!("  step {k} ({}{unit}): {e}\n", num(r.values[*k]));
        }
    }
    if r.watched > 0 {
        if r.hits.is_empty() {
            s += &format!(
                "no collisions among {} pairs that move against each other\n",
                r.watched
            );
        } else {
            s += "collisions:\n";
            for h in &r.hits {
                let at: Vec<String> = ranges(&h.steps)
                    .iter()
                    .map(|(a, b)| {
                        if a == b {
                            format!("{}{unit}", num(r.values[*a]))
                        } else {
                            format!("{}..{}{unit}", num(r.values[*a]), num(r.values[*b]))
                        }
                    })
                    .collect();
                s += &format!(
                    "  {} and {} at {}: up to {} mm³ near ({}, {}, {})\n",
                    h.a,
                    h.b,
                    at.join(", "),
                    num(h.volume),
                    num(h.at.x),
                    num(h.at.y),
                    num(h.at.z)
                );
            }
        }
    }
    s
}

/// Frames as the viewers take them: {path: 12 numbers} per step.
pub fn frames_json(r: &Run) -> Value {
    let q = |x: f64| (x * 1e6).round() / 1e6;
    json!(r
        .frames
        .iter()
        .map(|f| f
            .iter()
            .map(|(k, x)| (k.clone(), json!(x.0.map(q))))
            .collect::<serde_json::Map<_, _>>())
        .collect::<Vec<_>>())
}

/// Motions kept in the document, for a component, ready for a viewer.
pub fn kept(snap: &Snap, top: &str) -> Vec<Value> {
    snap.view
        .motions
        .iter()
        .filter(|m| m["p"]["component"].as_str().unwrap_or(crate::doc::ROOT) == top || (top == crate::doc::ROOT && m["p"]["component"].is_null()))
        .filter_map(|m| {
            let p = plan(&snap.view, &m["p"]).ok()?;
            let r = run(snap, top, &p, false, 0.0).ok()?;
            Some(json!({"name": m["name"], "seconds": m["p"]["seconds"].as_f64().unwrap_or(4.0), "values": r.values, "frames": frames_json(&r)}))
        })
        .collect()
}
