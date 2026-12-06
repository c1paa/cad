//! Models in words: what an agent would otherwise have to look up in pictures and long lists. A part becomes its size,
//! history, holes, flat faces, rounds, thinnest wall; an assembly its parts, where they stand and how they move.
use crate::doc::{Component, Feature};
use crate::engine::Snap;
use crate::export::{material_density, visible};
use crate::geo::Body;
use crate::tri::Tris;
use glam::DVec3;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt::Write;
use tenon_kernel::{Frame, Shape, Topology};

type R<T> = Result<T, String>;

/// A number as short as it can be.
pub fn n(v: f64) -> String {
    let d = if v.abs() >= 1000.0 {
        1.0
    } else if v.abs() >= 100.0 {
        10.0
    } else {
        100.0
    };
    let r = (v * d).round() / d;
    if r == 0.0 {
        "0".into()
    } else {
        r.to_string()
    }
}
fn p3(p: DVec3) -> String {
    format!("({}, {}, {})", n(p.x), n(p.y), n(p.z))
}
fn size(s: DVec3) -> String {
    format!("{} x {} x {}", n(s.x), n(s.y), n(s.z))
}
/// +X, -Z or the vector
fn dir(d: DVec3) -> String {
    for (a, k) in [(DVec3::X, "X"), (DVec3::Y, "Y"), (DVec3::Z, "Z")] {
        if d.dot(a) > 0.99999 {
            return format!("+{k}");
        }
        if d.dot(a) < -0.99999 {
            return format!("-{k}");
        }
    }
    p3(d)
}
fn axis(d: DVec3) -> String {
    let s = dir(d);
    if s.len() == 2 {
        s[1..].into()
    } else {
        s
    }
}
/// Points as a person would say them: (±30, ±15), or on a circle.
fn places(l: &[DVec3], ax: DVec3) -> String {
    let (u, w) = if ax.z.abs() > 0.9 {
        (DVec3::X, DVec3::Y)
    } else if ax.y.abs() > 0.9 {
        (DVec3::X, DVec3::Z)
    } else if ax.x.abs() > 0.9 {
        (DVec3::Y, DVec3::Z)
    } else {
        (DVec3::ZERO, DVec3::ZERO)
    };
    if u == DVec3::ZERO {
        return l
            .iter()
            .take(8)
            .map(|p| p3(*p))
            .collect::<Vec<_>>()
            .join(" ");
    }
    let q: Vec<(f64, f64)> = l.iter().map(|p| (p.dot(u), p.dot(w))).collect();
    let k = if ax.z.abs() > 0.9 {
        "xy"
    } else if ax.y.abs() > 0.9 {
        "xz"
    } else {
        "yz"
    };
    if q.len() == 4 || q.len() == 2 {
        let (a, b) = (q[0].0.abs(), q[0].1.abs());
        let all = q
            .iter()
            .all(|p| (p.0.abs() - a).abs() < 1e-3 && (p.1.abs() - b).abs() < 1e-3);
        let has = |x: f64, y: f64| {
            q.iter()
                .any(|p| (p.0 - x).abs() < 1e-3 && (p.1 - y).abs() < 1e-3)
        };
        if all
            && q.len() == 4
            && a > 1e-3
            && b > 1e-3
            && has(a, b)
            && has(-a, b)
            && has(a, -b)
            && has(-a, -b)
        {
            return format!("{k} (±{}, ±{})", n(a), n(b));
        }
    }
    if q.len() > 3 {
        let c = (
            q.iter().map(|p| p.0).sum::<f64>() / q.len() as f64,
            q.iter().map(|p| p.1).sum::<f64>() / q.len() as f64,
        );
        let r = (q[0].0 - c.0).hypot(q[0].1 - c.1);
        if r > 1e-3
            && q.iter()
                .all(|p| ((p.0 - c.0).hypot(p.1 - c.1) - r).abs() < 1e-3)
        {
            let mut a: Vec<f64> = q
                .iter()
                .map(|p| (p.1 - c.1).atan2(p.0 - c.0).to_degrees().rem_euclid(360.0))
                .collect();
            a.sort_by(f64::total_cmp);
            let st = 360.0 / a.len() as f64;
            if a.windows(2).all(|w| (w[1] - w[0] - st).abs() < 0.01) {
                return format!(
                    "{k} on a d{} circle around ({}, {}), first at {}°",
                    n(2.0 * r),
                    n(c.0),
                    n(c.1),
                    n(a[0])
                );
            }
        }
    }
    let t: Vec<String> = q
        .iter()
        .take(12)
        .map(|p| format!("({}, {})", n(p.0), n(p.1)))
        .collect();
    format!(
        "{k} {}{}",
        t.join(" "),
        if q.len() > 12 {
            format!(" and {} more", q.len() - 12)
        } else {
            String::new()
        }
    )
}

/// Names such as f3.h1.wall, f3.h2.wall become f3.h1..h4.wall
fn names(l: &[String]) -> String {
    let mut l: Vec<&String> = l.iter().collect();
    l.sort_by_key(|s| (s.len(), s.to_string()));
    l.dedup();
    if l.len() == 1 {
        return l[0].clone();
    }
    let digits =
        |s: &str, from: usize| s[from..].chars().take_while(|c| c.is_ascii_digit()).count();
    let (a, b) = (l[0].as_str(), l[l.len() - 1].as_str());
    let mut i = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    while i > 0 && a.as_bytes()[i - 1].is_ascii_digit() {
        i -= 1;
    }
    let (da, db) = (digits(a, i), digits(b, i));
    if da > 0 && db > 0 && a[i + da..] == b[i + db..] {
        let (x, y): (u32, u32) = (
            a[i..i + da].parse().unwrap_or(0),
            b[i..i + db].parse().unwrap_or(0),
        );
        if y >= x
            && (y - x + 1) as usize == l.len()
            && l.iter()
                .all(|s| s.starts_with(&a[..i]) && s.ends_with(&a[i + da..]))
        {
            return format!("{}{x}..{y}{}", &a[..i], &a[i + da..]);
        }
    }
    let t: Vec<&str> = l.iter().take(5).map(|s| s.as_str()).collect();
    format!(
        "{}{}",
        t.join(" "),
        if l.len() > 5 {
            format!(" +{}", l.len() - 5)
        } else {
            String::new()
        }
    )
}

struct Round {
    inner: bool,
    /// full turn
    full: bool,
    r: f64,
    r2: f64,
    cone: bool,
    z: (f64, f64),
    name: String,
}
/// Cylinders and cones on one line.
struct Stack {
    o: DVec3,
    d: DVec3,
    l: Vec<Round>,
}

fn stacks(t: &Topology) -> Vec<Stack> {
    let mut out: Vec<Stack> = vec![];
    for f in &t.faces {
        let (true, Some(mut d), Some(o)) =
            (f.kind == "cylinder" || f.kind == "cone", f.axis, f.origin)
        else {
            continue;
        };
        // one sign for every line
        let k = if d.x.abs() > 1e-6 {
            d.x
        } else if d.y.abs() > 1e-6 {
            d.y
        } else {
            d.z
        };
        if k < 0.0 {
            d = -d;
        }
        let foot = o - d * o.dot(d);
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut rl, mut rh) = (0.0, 0.0);
        for e in &f.edges {
            let e = &t.edges[*e];
            for p in [e.start, e.mid, e.end] {
                let z = p.dot(d);
                let r = (p - foot - d * z).length();
                if z < lo {
                    (lo, rl) = (z, r);
                }
                if z > hi {
                    (hi, rh) = (z, r);
                }
            }
        }
        if !lo.is_finite() {
            continue;
        }
        let h = hi - lo;
        let cone = f.kind == "cone";
        let rad = f.radius.unwrap_or(0.0);
        let side = if cone {
            std::f64::consts::PI * (rl + rh) * (h * h + (rl - rh) * (rl - rh)).sqrt()
        } else {
            2.0 * std::f64::consts::PI * rad * h
        };
        let r = Round {
            inner: f.inner,
            full: side > 0.0 && f.area / side > 0.9,
            r: if cone { rl } else { rad },
            r2: if cone { rh } else { rad },
            cone,
            z: (lo, hi),
            name: f.name.clone(),
        };
        match out.iter_mut().find(|s| {
            s.d.dot(d) > 0.999999
                && s.o.distance(foot) < 1e-3
                && s.l[0].inner == r.inner
                && (s.l[0].full == r.full || cone)
        }) {
            Some(s) => s.l.push(r),
            None => out.push(Stack {
                o: foot,
                d,
                l: vec![r],
            }),
        }
    }
    for s in &mut out {
        s.l.sort_by(|a, b| a.z.0.total_cmp(&b.z.0).then(a.z.1.total_cmp(&b.z.1)));
    }
    out
}

fn value(v: &Value, snap: &Snap, c: &Component) -> Option<String> {
    match v {
        Value::Number(x) => Some(n(x.as_f64()?)),
        Value::String(s) => Some(match snap.scope_of(&c.id).num(v) {
            Ok(x) if s.parse::<f64>().is_err() => format!("{s}(={})", n(x)),
            _ if s.len() < 40 => s.clone(),
            _ => "…".into(),
        }),
        Value::Bool(b) => Some(b.to_string()),
        Value::Array(a) if a.len() <= 3 && a.iter().all(|x| x.is_number() || x.is_string()) => {
            Some(format!(
                "[{}]",
                a.iter()
                    .filter_map(|x| value(x, snap, c))
                    .collect::<Vec<_>>()
                    .join(",")
            ))
        }
        Value::Array(a) => Some(format!("{} items", a.len())),
        Value::Object(_) => Some("{…}".into()),
        Value::Null => None,
    }
}

fn step(f: &Feature, snap: &Snap, c: &Component) -> String {
    let mut s = format!("{} {}", f.id, f.name);
    if f.ty == "sketch" {
        let mut k: BTreeMap<&str, usize> = BTreeMap::new();
        f.ents
            .iter()
            .filter(|e| e.1["construction"] != true)
            .for_each(|e| *k.entry(e.1["type"].as_str().unwrap_or("?")).or_default() += 1);
        let on =
            f.p.get("plane")
                .and_then(|v| value(v, snap, c))
                .unwrap_or_else(|| "XY".into());
        let _ = write!(
            s,
            " on {on}: {}",
            k.iter()
                .map(|(t, n)| if *n == 1 {
                    t.to_string()
                } else {
                    format!("{n} {t}s")
                })
                .collect::<Vec<_>>()
                .join(", ")
        );
    } else {
        let l: Vec<String> =
            f.p.iter()
                .filter_map(|(k, v)| {
                    Some(if k == "args" {
                        format!(
                            "args {}",
                            v.as_object()?
                                .iter()
                                .filter_map(|(a, b)| Some(format!("{a}={}", value(b, snap, c)?)))
                                .collect::<Vec<_>>()
                                .join(" ")
                        )
                    } else {
                        format!("{k}={}", value(v, snap, c)?)
                    })
                })
                .collect();
        let _ = write!(s, " ({})", l.join(" "));
    }
    if f.suppressed {
        s += " SUPPRESSED";
    }
    if let Some(st) = snap
        .results
        .get(&c.id)
        .and_then(|r| r.status.iter().find(|s| s.id == f.id))
        .filter(|s| !s.messages.is_empty())
    {
        let _ = write!(s, " {}: {}", st.state.to_uppercase(), st.messages[0]);
    }
    s
}

fn mirrored(t: &Topology, c: DVec3, ax: usize, tol: f64) -> bool {
    t.faces.iter().all(|f| {
        let mut p = f.center;
        p[ax] = 2.0 * c[ax] - p[ax];
        t.faces.iter().any(|g| {
            g.kind == f.kind
                && (g.area - f.area).abs() < 1e-3 * f.area.max(1.0)
                && g.center.distance(p) < tol
        })
    })
}

fn body(o: &mut String, b: &Body, full: bool) {
    let t = b.shape.topo();
    let p = b.shape.props();
    // flat faces by direction, the largest first
    let mut flat: BTreeMap<String, Vec<(f64, f64, String)>> = BTreeMap::new();
    for f in t.faces.iter().filter(|f| f.kind == "plane") {
        flat.entry(dir(f.normal)).or_default().push((
            f.area,
            f.center.dot(f.normal),
            f.name.clone(),
        ));
    }
    let total: f64 = p.area;
    let most = if full { 200 } else { 4 };
    for (d, l) in flat.iter_mut() {
        l.sort_by(|a, b| b.0.total_cmp(&a.0));
        // small faces matter only when somebody asks for everything
        let big = l
            .iter()
            .filter(|x| full || x.0 > 0.004 * total)
            .count()
            .clamp(1, most);
        if !full && l[0].0 < 0.004 * total {
            continue;
        }
        let k = if d.len() == 2 {
            format!("{}=", d[1..].to_lowercase())
        } else {
            "at ".into()
        };
        let sg = if d.starts_with('-') && d.len() == 2 {
            -1.0
        } else {
            1.0
        };
        let t: Vec<String> = l
            .iter()
            .take(big)
            .map(|x| format!("{k}{} {} {}mm²", n(x.1 * sg), x.2, n(x.0)))
            .collect();
        let _ = writeln!(
            o,
            "  flat {d}: {}{}",
            t.join("; "),
            if l.len() > big {
                format!("; {} smaller", l.len() - big)
            } else {
                String::new()
            }
        );
    }
    // holes and shafts that look alike are told once
    let mut groups: BTreeMap<String, (Vec<DVec3>, Vec<String>, DVec3)> = BTreeMap::new();
    let mut part: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for s in stacks(&t) {
        if !s.l[0].full {
            for r in s.l.iter().filter(|r| !r.cone) {
                part.entry(format!(
                    "{} r{} along {}",
                    if r.inner { "hollow" } else { "round" },
                    n(r.r),
                    axis(s.d)
                ))
                .or_default()
                .push(r.name.clone());
            }
            continue;
        }
        let (z0, z1) = (
            s.l.first().unwrap().z.0,
            s.l.iter().map(|r| r.z.1).fold(f64::NEG_INFINITY, f64::max),
        );
        let free = |z: f64| !b.shape.contains(s.o + s.d * z);
        let k = axis(s.d).to_lowercase();
        let seg: Vec<String> =
            s.l.iter()
                .map(|r| {
                    format!(
                        "{}{} {k} {}..{}",
                        if r.cone { "cone d" } else { "d" },
                        if r.cone {
                            format!("{}-{}", n(2.0 * r.r), n(2.0 * r.r2))
                        } else {
                            n(2.0 * r.r)
                        },
                        n(r.z.0),
                        n(r.z.1)
                    )
                })
                .collect();
        let what = if s.l[0].inner {
            match (free(z0 - 0.02), free(z1 + 0.02)) {
                (true, true) => "through hole",
                (false, false) => "inner space",
                _ => "blind hole",
            }
        } else {
            "shaft or boss"
        };
        let e = groups
            .entry(format!("{what} {}", seg.join(", ")))
            .or_insert((vec![], vec![], s.d));
        e.0.push(s.o);
        e.1.extend(
            s.l.iter()
                .filter(|r| !r.cone)
                .take(1)
                .map(|r| r.name.clone()),
        );
    }
    for (k, (at, nm, d)) in &groups {
        let _ = writeln!(
            o,
            "  {}{k} at {}; {}",
            if at.len() > 1 {
                format!("{}x ", at.len())
            } else {
                String::new()
            },
            places(at, *d),
            names(nm)
        );
    }
    for (k, nm) in &part {
        let _ = writeln!(
            o,
            "  {}{k}; {}",
            if nm.len() > 1 {
                format!("{}x ", nm.len())
            } else {
                String::new()
            },
            names(nm)
        );
    }
    let mut rest: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for f in t
        .faces
        .iter()
        .filter(|f| !["plane", "cylinder", "cone"].contains(&f.kind.as_str()))
    {
        rest.entry(&f.kind).or_default().push(f.name.clone());
    }
    for (k, nm) in &rest {
        let _ = writeln!(
            o,
            "  {} {k} face{}; {}",
            nm.len(),
            if nm.len() > 1 { "s" } else { "" },
            names(nm)
        );
    }
    let c = (p.min + p.max) / 2.0;
    let tol = 1e-3 * (p.max - p.min).length().max(1.0);
    let sym: Vec<&str> = (0..3)
        .filter(|a| t.faces.len() < 400 && mirrored(&t, c, *a, tol))
        .map(|a| ["X", "Y", "Z"][a])
        .collect();
    if !sym.is_empty() {
        let _ = writeln!(o, "  symmetric in {}", sym.join(", "));
    }
    let (l, a) = crate::engine::mesh_tol(&b.shape);
    if let Some((d, at, f)) = Tris::from_shape(&b.shape, l, a)
        .ok()
        .and_then(|t| t.thinnest(3000))
    {
        let _ = writeln!(
            o,
            "  thinnest wall {} at {} under {}",
            n(d),
            p3(at),
            t.faces.get(f.1 as usize).map_or("?", |f| &f.name)
        );
    }
}

/// Outlines in a plane, as points in plane coordinates.
fn cut(snap: &Snap, top: &str, f: &Frame, label: &str) -> R<String> {
    let mut o = format!(
        "section {label}, coordinates in the plane (u along {}, v along {}):\n",
        dir(f.x),
        dir(f.y)
    );
    let mut any = false;
    for v in visible(snap, top).into_iter().filter(|v| !v.hidden) {
        let l = v.body.shape.transform(&v.xf)?.section(f, 0.02)?;
        type Seg = (Vec<(f64, f64)>, Option<f64>);
        let mut segs: Vec<Seg> = l
            .iter()
            .map(|d| match d.t.as_str() {
                "circle" => (vec![(d.p[0], d.p[1])], Some(d.p[2])),
                "arc" => {
                    let at = |a: f64| (d.p[0] + d.p[2] * a.cos(), d.p[1] + d.p[2] * a.sin());
                    (vec![at(d.p[3]), at(d.p[4])], Some(d.p[2]))
                }
                _ => {
                    let q: Vec<(f64, f64)> = d.p.chunks_exact(2).map(|c| (c[0], c[1])).collect();
                    (
                        if q.len() > 6 {
                            let k = (q.len() / 5).max(1);
                            q.iter().step_by(k).chain(q.last()).cloned().collect()
                        } else {
                            q
                        },
                        None,
                    )
                }
            })
            .collect();
        if segs.is_empty() {
            continue;
        }
        any = true;
        let _ = writeln!(o, "{}:", v.name);
        let circ: Vec<Seg> = segs.extract_if(.., |s| s.0.len() == 1).collect();
        for (c, r) in &circ {
            let _ = writeln!(
                o,
                "  circle d{} at ({}, {})",
                n(2.0 * r.unwrap_or(0.0)),
                n(c[0].0),
                n(c[0].1)
            );
        }
        let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1) < 0.01;
        while let Some(s) = segs.pop() {
            let mut t = format!("({}, {})", n(s.0[0].0), n(s.0[0].1));
            let mut cur = s;
            let first = cur.0[0];
            let mut count = 0;
            loop {
                for q in &cur.0[1..] {
                    let _ = write!(
                        t,
                        "{}({}, {})",
                        cur.1.map_or(" ".into(), |r| format!(" arc r{} to ", n(r))),
                        n(q.0),
                        n(q.1)
                    );
                }
                count += 1;
                let end = *cur.0.last().unwrap();
                if near(end, first) || count > 400 {
                    break;
                }
                let Some(i) = segs
                    .iter()
                    .position(|s| near(s.0[0], end) || near(*s.0.last().unwrap(), end))
                else {
                    break;
                };
                cur = segs.swap_remove(i);
                if !near(cur.0[0], end) {
                    cur.0.reverse();
                }
            }
            let t = if t.len() > 1500 {
                let mut k = 1500;
                while !t.is_char_boundary(k) {
                    k -= 1;
                }
                format!("{}… ({count} pieces)", &t[..k])
            } else {
                t
            };
            let _ = writeln!(o, "  outline {t}");
        }
    }
    if any {
        Ok(o)
    } else {
        Err("the plane cuts no visible body".into())
    }
}

pub fn component(snap: &Snap, id: &str, full: bool) -> R<String> {
    let c = snap.view.comps.get(id).ok_or("no such component")?;
    let mut o = String::new();
    let l: Vec<_> = visible(snap, id)
        .into_iter()
        .filter(|v| !v.hidden)
        .collect();
    let (mut lo, mut hi, mut vol, mut mass, mut known) = (
        DVec3::INFINITY,
        DVec3::NEG_INFINITY,
        0.0,
        0.0,
        !l.is_empty(),
    );
    for v in &l {
        let p = if v.xf.is_identity() {
            v.body.shape.props()
        } else {
            v.body.shape.transform(&v.xf)?.props()
        };
        (lo, hi) = (lo.min(p.min), hi.max(p.max));
        vol += p.volume;
        let m = &snap.view.comps[&v.comp].material;
        match material_density(m).filter(|_| !m.is_empty()) {
            Some(d) => mass += p.volume * d / 1000.0,
            None => known = false,
        }
    }
    let name = if id == crate::doc::ROOT {
        &snap.view.name
    } else {
        &c.name
    };
    let _ = write!(o, "{name} ({id})");
    if l.is_empty() {
        o += ": no visible bodies yet\n";
    } else {
        let _ = writeln!(
            o,
            ": {}, x {}..{} y {}..{} z {}..{}, volume {} cm³{}{}",
            size(hi - lo),
            n(lo.x),
            n(hi.x),
            n(lo.y),
            n(hi.y),
            n(lo.z),
            n(hi.z),
            n(vol / 1000.0),
            if known {
                format!(", mass {} g", n(mass))
            } else {
                String::new()
            },
            if c.material.is_empty() {
                String::new()
            } else {
                format!(", {}", c.material)
            }
        );
    }
    if id == crate::doc::ROOT && !snap.view.configs.is_empty() {
        let _ = writeln!(
            o,
            "configurations: {} (active: {})",
            snap.view
                .configs
                .iter()
                .filter_map(|x| x["name"].as_str())
                .collect::<Vec<_>>()
                .join(", "),
            if snap.view.config.is_empty() {
                "none"
            } else {
                &snap.view.config
            }
        );
    }
    if id == crate::doc::ROOT && !snap.view.params.is_empty() {
        let _ = writeln!(
            o,
            "parameters: {}",
            snap.view
                .params
                .iter()
                .map(|p| format!(
                    "{}={}",
                    p.name,
                    match snap.scope.vals.get(&p.name) {
                        Some(Ok(v)) if p.expr.parse::<f64>().is_ok() => n(*v),
                        Some(Ok(v)) => format!("{}(={})", p.expr, n(*v)),
                        _ => format!("{} ERROR", p.expr),
                    }
                ))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    extras(snap, c, &mut o);
    if !c.features.is_empty() {
        let _ = writeln!(
            o,
            "history: {}",
            c.features
                .iter()
                .map(|f| step(f, snap, c))
                .collect::<Vec<_>>()
                .join(" > ")
        );
    }
    if let Some(r) = snap.results.get(id) {
        for b in r.state.bodies.iter().take(12) {
            let p = b.shape.props();
            let _ = writeln!(
                o,
                "body {} {}: {}, {} faces{}",
                b.id,
                c.bodies
                    .get(&b.id)
                    .and_then(|m| m["name"].as_str())
                    .unwrap_or(&b.name),
                size(p.max - p.min),
                b.shape.face_count(),
                if b.mesh {
                    ", a mesh"
                } else if b.surface {
                    ", a surface"
                } else {
                    ""
                }
            );
            if !b.mesh {
                body(&mut o, b, full);
            }
        }
    }
    if !c.instances.is_empty() {
        let pl = snap.placed.get(id);
        let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
        c.instances
            .iter()
            .for_each(|i| *kinds.entry(&i.comp).or_default() += 1);
        let _ = writeln!(o, "{} parts of {} kinds:", c.instances.len(), kinds.len());
        let mut shown: Vec<&str> = vec![];
        for i in &c.instances {
            let k = &snap.view.comps[&i.comp];
            let x = pl
                .and_then(|p| p.xf.get(&i.id).copied())
                .unwrap_or_else(|| crate::asm::instance_xf(i));
            let (at, rot) = crate::asm::xf_euler(&x);
            let _ = write!(o, "  {} {}", i.id, i.name);
            if !shown.contains(&i.comp.as_str()) {
                shown.push(&i.comp);
                let s = visible(snap, &i.comp)
                    .iter()
                    .filter_map(|v| v.body.shape.transform(&v.xf).ok())
                    .map(|s| s.props())
                    .fold(None, |a: Option<(DVec3, DVec3)>, p| {
                        Some(a.map_or((p.min, p.max), |a| (a.0.min(p.min), a.1.max(p.max))))
                    });
                let _ = write!(
                    o,
                    " [{}{}{}{}]",
                    i.comp,
                    s.map_or(String::new(), |s| format!(", {}", size(s.1 - s.0))),
                    if k.material.is_empty() {
                        String::new()
                    } else {
                        format!(", {}", k.material)
                    },
                    if k.instances.is_empty() {
                        String::new()
                    } else {
                        format!(", assembly of {}", k.instances.len())
                    }
                );
            } else {
                let _ = write!(o, " [{}]", i.comp);
            }
            let _ = write!(o, " at {}", p3(DVec3::from_array(at)));
            if rot.iter().any(|r| r.abs() > 1e-4) {
                let _ = write!(o, " turned ({}, {}, {})°", n(rot[0]), n(rot[1]), n(rot[2]));
            }
            o += if i.fixed { " fixed" } else { "" };
            o += if i.hidden { " hidden" } else { "" };
            o.push('\n');
        }
        let nm = |v: &Value| {
            v["on"]
                .as_str()
                .and_then(|r| snap.view.instance(r.split('/').next().unwrap_or("")).ok())
                .map_or_else(|| "assembly".to_string(), |i| i.name.clone())
        };
        for j in &c.joints {
            let _ = write!(
                o,
                "  joint {} {}: {} {} - {}",
                j.id,
                j.name,
                j.ty,
                nm(&j.p.get("a").cloned().unwrap_or_default()),
                nm(&j.p.get("b").cloned().unwrap_or_default())
            );
            for k in crate::asm::freedoms(&j.ty) {
                if let Some(v) = j.p.get(*k).and_then(|v| value(v, snap, c)) {
                    let _ = write!(o, " {k}={v}");
                }
            }
            if let Some(p) = pl.and_then(|p| p.problems.get(&j.id)) {
                let _ = write!(o, " PROBLEM: {p}");
            }
            o.push('\n');
        }
        if let Some(p) = pl.filter(|p| !p.loose.is_empty() && !c.joints.is_empty()) {
            let _ = writeln!(
                o,
                "  not tied to anything fixed: {}",
                p.loose
                    .iter()
                    .filter_map(|i| snap.view.instance(i).ok())
                    .map(|i| i.name.clone())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }
    Ok(o)
}

/// Things that other modules add to a component.
fn extras(_: &Snap, c: &Component, o: &mut String) {
    if !c.note.is_empty() {
        let _ = writeln!(o, "note: {}", c.note);
    }
    if c.link.is_object() {
        let _ = writeln!(
            o,
            "linked from {} ({}){}: edit it there",
            c.link["file"].as_str().unwrap_or("?"),
            c.link["comp"].as_str().unwrap_or("root"),
            c.link["config"]
                .as_str()
                .map_or(String::new(), |x| format!(", configuration {x}"))
        );
    }
}

pub fn section(snap: &Snap, id: &str, plane: &Value, offset: f64) -> R<String> {
    let st = &snap.result(id)?.state;
    let f = st.plane(plane)?.offset(offset);
    cut(
        snap,
        id,
        &f,
        &format!(
            "{}{}",
            plane.as_str().unwrap_or("plane"),
            if offset != 0.0 {
                format!(" at {}", n(offset))
            } else {
                String::new()
            }
        ),
    )
}

/// What a change did, in one line.
pub fn change(a: Option<&Shape>, b: &Shape) -> String {
    let q = b.props();
    match a.map(|s| s.props()) {
        None => format!("{}, {} cm³", size(q.max - q.min), n(q.volume / 1000.0)),
        Some(p) => {
            let d = (q.volume - p.volume) / 1000.0;
            format!(
                "{}{}, {} cm³ ({}{})",
                size(q.max - q.min),
                if (p.max - p.min).distance(q.max - q.min) > 1e-3 {
                    format!(" (was {})", size(p.max - p.min))
                } else {
                    String::new()
                },
                n(q.volume / 1000.0),
                if d >= 0.0 { "+" } else { "" },
                n(d)
            )
        }
    }
}
