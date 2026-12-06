//! Assemblies: placing instances through joints, and walking the product tree.
use crate::doc::{Component, Instance, Joint, View};
use crate::eval::CompResult;
use crate::expr::Scope;
use glam::{DMat3, DQuat, DVec3};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use tenon_kernel::{Frame, Xf};

pub type Results = HashMap<String, Arc<CompResult>>;

pub fn instance_xf(i: &Instance) -> Xf {
    euler_xf(i.at, i.rot)
}
pub fn euler_xf(at: [f64; 3], r: [f64; 3]) -> Xf {
    let q = DQuat::from_rotation_z(r[2].to_radians())
        * DQuat::from_rotation_y(r[1].to_radians())
        * DQuat::from_rotation_x(r[0].to_radians());
    Xf::from_cols(
        q * DVec3::X,
        q * DVec3::Y,
        q * DVec3::Z,
        DVec3::from_array(at),
    )
}
pub fn xf_euler(x: &Xf) -> ([f64; 3], [f64; 3]) {
    let m = &x.0;
    let sy = -m[8];
    let (rx, ry, rz) = if sy.abs() < 1.0 - 1e-9 {
        (m[9].atan2(m[10]), sy.asin(), m[4].atan2(m[0]))
    } else {
        ((-m[6]).atan2(m[5]), sy.clamp(-1.0, 1.0).asin(), 0.0)
    };
    let c = |v: f64| {
        let r = (v * 1e7).round() / 1e7;
        if r == 0.0 {
            0.0
        } else {
            r
        }
    };
    (
        [c(m[3]), c(m[7]), c(m[11])],
        [c(rx.to_degrees()), c(ry.to_degrees()), c(rz.to_degrees())],
    )
}

/// Degrees of freedom of joint types: which of x, y, z (mm) and rot (deg) may change.
pub fn freedoms(ty: &str) -> &'static [&'static str] {
    match ty {
        "revolute" => &["rot"],
        "slider" => &["z"],
        "cylindrical" => &["rot", "z"],
        "pin_slot" => &["rot", "x"],
        "planar" => &["rot", "x", "y"],
        "ball" => &["rx", "ry", "rot"],
        _ => &[],
    }
}
pub const JOINT_TYPES: [&str; 7] = [
    "rigid",
    "revolute",
    "slider",
    "cylindrical",
    "pin_slot",
    "planar",
    "ball",
];
/// Ties between two joints: the second follows the first.
pub const COUPLINGS: [&str; 4] = ["gear", "belt", "rack", "screw"];

/// The movement of a joint that a coupling uses: a turn for gears and belts, a turn and a slide for racks and screws.
fn coupled_freedom(
    ty: &str,
    free: &[&'static str],
    first: bool,
    want: Option<&str>,
) -> Result<&'static str, String> {
    if let Some(w) = want {
        return free
            .iter()
            .find(|f| **f == w)
            .copied()
            .ok_or_else(|| format!("the joint has no '{w}'; it has {}", free.join(", ")));
    }
    let turn = matches!(ty, "gear" | "belt") || first;
    let pick = if turn {
        free.iter().find(|f| **f == "rot")
    } else {
        free.iter().find(|f| matches!(**f, "z" | "x" | "y"))
    };
    pick.copied().ok_or_else(|| {
        format!(
            "a {ty} coupling needs a joint that {}",
            if turn { "turns" } else { "slides" }
        )
    })
}

/// How much the second joint moves per unit of the first: degrees per degree, or millimetres per degree.
pub fn coupling_factor(ty: &str, p: &Map<String, Value>, scope: &Scope) -> Result<f64, String> {
    let num = |k: &str| {
        p.get(k)
            .filter(|v| !v.is_null())
            .map(|v| scope.num(v).map_err(|e| format!("{k}: {e}")))
            .transpose()
    };
    let pair = |k: &str| -> Result<Option<(f64, f64)>, String> {
        match p.get(k).and_then(|v| v.as_array()).filter(|l| l.len() == 2) {
            Some(l) => Ok(Some((scope.num(&l[0])?, scope.num(&l[1])?))),
            None => Ok(None),
        }
    };
    let f = match (num("ratio")?, ty) {
        (Some(r), "gear") => -r,
        (Some(r), _) => r,
        (None, "gear") => -pair("teeth")?.map_or(Ok(1.0), |(a, b)| if b == 0.0 { Err("teeth: the second gear has none".to_string()) } else { Ok(a / b) })?,
        (None, "belt") => pair("d")?.map_or(Ok(1.0), |(a, b)| if b == 0.0 { Err("d: the second pulley has no size".to_string()) } else { Ok(a / b) })?,
        (None, "rack") => std::f64::consts::PI * num("d")?.ok_or("a rack coupling needs the pitch diameter 'd' of the pinion, or a 'ratio' in mm per degree")? / 360.0,
        (None, "screw") => num("lead")?.ok_or("a screw coupling needs the 'lead' in mm per turn, or a 'ratio' in mm per degree")? / 360.0,
        (None, t) => return Err(format!("unknown coupling '{t}'")),
    };
    Ok(
        if p.get("reverse").and_then(|v| v.as_bool()) == Some(true) {
            -f
        } else {
            f
        },
    )
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Placed {
    pub xf: BTreeMap<String, Xf>,
    /// problem per joint
    pub problems: BTreeMap<String, String>,
    /// solved joint values, for loops
    pub values: BTreeMap<String, BTreeMap<String, f64>>,
    /// remaining freedom per instance: how many joints away from something fixed, usize::MAX when loose
    pub loose: Vec<String>,
}

struct J<'a> {
    j: &'a Joint,
    a: Option<String>,
    b: Option<String>,
    fa: Frame,
    fb: Frame,
    offset: DVec3,
    angle: f64,
    flip: bool,
    free: &'static [&'static str],
    val: BTreeMap<&'static str, f64>,
    lim: BTreeMap<&'static str, (f64, f64)>,
    locked: bool,
}

impl J<'_> {
    /// From frame A to frame B.
    fn motion(&self, v: &BTreeMap<&'static str, f64>) -> Xf {
        let g = |k: &str| v.get(k).copied().unwrap_or(0.0);
        let t = self.offset + DVec3::new(g("x"), g("y"), g("z"));
        let mut x = Xf::translate(t).mul(&Xf::rotate(DVec3::ZERO, DVec3::Z, self.angle + g("rot")));
        if g("rx") != 0.0 || g("ry") != 0.0 {
            x = x
                .mul(&Xf::rotate(DVec3::ZERO, DVec3::X, g("rx")))
                .mul(&Xf::rotate(DVec3::ZERO, DVec3::Y, g("ry")));
        }
        if !self.flip {
            // faces touch: the z axes point against each other
            x = x.mul(&Xf::rotate(DVec3::ZERO, DVec3::X, 180.0));
        }
        x
    }
}

fn side(
    view: &View,
    results: &Results,
    asm: &Component,
    v: &Value,
) -> Result<(Option<String>, Frame), String> {
    let on = v["on"].as_str().unwrap_or("");
    // a point may contain expressions: [0, 0, "height"]
    let r = if v["ref"].is_null() {
        json!("origin")
    } else {
        crate::feature::resolve(&view.scope(), &v["ref"])
    };
    if on.is_empty() {
        let res = results
            .get(&asm.id)
            .ok_or("the assembly is not computed yet")?;
        return Ok((None, res.state.frame_of(&r)?));
    }
    // a path such as i1/i4 reaches into a subassembly
    let mut path = on.split('/');
    let first = path.next().unwrap();
    let find = |c: &Component, s: &str| -> Result<Instance, String> {
        c.instances
            .iter()
            .find(|i| i.id == s || i.name.eq_ignore_ascii_case(s))
            .cloned()
            .ok_or_else(|| format!("no instance '{s}' in '{}'", c.name))
    };
    let top = find(asm, first)?;
    let mut xf = Xf::IDENTITY;
    let mut comp = view.comps.get(&top.comp).ok_or("the component is gone")?;
    for s in path {
        let i = find(comp, s)?;
        let pl = place(view, results, &comp.id);
        xf = xf.mul(pl.xf.get(&i.id).unwrap_or(&Xf::IDENTITY));
        comp = view.comps.get(&i.comp).ok_or("the component is gone")?;
    }
    let res = results
        .get(&comp.id)
        .ok_or("the component is not computed yet")?;
    Ok((Some(top.id), xf.frame_xf(&res.state.frame_of(&r)?)))
}

fn rotvec(x: &Xf) -> DVec3 {
    let m = &x.0;
    let q = DQuat::from_mat3(&DMat3::from_cols(
        DVec3::new(m[0], m[4], m[8]),
        DVec3::new(m[1], m[5], m[9]),
        DVec3::new(m[2], m[6], m[10]),
    ));
    q.to_scaled_axis()
}

/// Places the direct instances of an assembly.
pub fn place(view: &View, results: &Results, asm_id: &str) -> Placed {
    let mut out = Placed::default();
    let Some(asm) = view.comps.get(asm_id) else {
        return out;
    };
    let scope = view.scope();
    let mut js: Vec<J> = vec![];
    for j in asm
        .joints
        .iter()
        .filter(|j| !COUPLINGS.contains(&j.ty.as_str()))
    {
        let r = (|| -> Result<J, String> {
            let (a, fa) = side(
                view,
                results,
                asm,
                &j.p.get("a").cloned().unwrap_or(Value::Null),
            )
            .map_err(|e| format!("first side: {e}"))?;
            let (b, fb) = side(
                view,
                results,
                asm,
                &j.p.get("b").cloned().unwrap_or(Value::Null),
            )
            .map_err(|e| format!("second side: {e}"))?;
            if a == b {
                return Err("both sides belong to the same instance".into());
            }
            build(j, a, b, fa, fb, &scope)
        })();
        match r {
            Ok(x) => js.push(x),
            Err(e) => drop(out.problems.insert(j.id.clone(), e)),
        }
    }
    // couplings: (driver, its freedom, follower, its freedom, factor, offset)
    let mut ties: Vec<(usize, &'static str, usize, &'static str, f64, f64)> = vec![];
    for c in asm
        .joints
        .iter()
        .filter(|j| COUPLINGS.contains(&j.ty.as_str()))
    {
        let r = (|| -> Result<_, String> {
            let find = |k: &str| -> Result<usize, String> {
                let r = c.p.get(k).and_then(|v| v.as_str()).unwrap_or("");
                js.iter()
                    .position(|x| x.j.id == r || x.j.name.eq_ignore_ascii_case(r))
                    .ok_or_else(|| {
                        if asm.joints.iter().any(|x| x.id == r) {
                            format!("joint '{r}' does not hold")
                        } else {
                            format!("no joint '{r}'")
                        }
                    })
            };
            let (a, b) = (find("a")?, find("b")?);
            if a == b {
                return Err("a joint cannot drive itself".into());
            }
            let fa = coupled_freedom(
                &c.ty,
                js[a].free,
                true,
                c.p.get("fa").and_then(|v| v.as_str()),
            )?;
            let fb = coupled_freedom(
                &c.ty,
                js[b].free,
                false,
                c.p.get("fb").and_then(|v| v.as_str()),
            )?;
            let k = coupling_factor(&c.ty, &c.p, &scope)?;
            let off = match c.p.get("offset") {
                Some(v) if !v.is_null() => scope.num(v)?,
                _ => 0.0,
            };
            if ties.iter().any(|t| t.2 == b && t.3 == fb) {
                return Err(format!("'{}' already follows another joint", js[b].j.name));
            }
            Ok((a, fa, b, fb, k, off))
        })();
        match r {
            Ok(t) => ties.push(t),
            Err(e) => drop(out.problems.insert(c.id.clone(), e)),
        }
    }
    // a follower takes its value from its driver, in chains too
    let couple = |vals: &mut Vec<BTreeMap<&'static str, f64>>| {
        for _ in 0..ties.len() {
            for (a, fa, b, fb, k, off) in &ties {
                let v = vals[*a].get(fa).copied().unwrap_or(0.0) * k + off;
                vals[*b].insert(fb, v);
            }
        }
    };
    let base: HashMap<&str, Xf> = asm
        .instances
        .iter()
        .map(|i| (i.id.as_str(), instance_xf(i)))
        .collect();
    // spanning tree from what is fixed
    let mut seen: Vec<String> = asm
        .instances
        .iter()
        .filter(|i| i.fixed)
        .map(|i| i.id.clone())
        .collect();
    let mut tree: Vec<(usize, bool)> = vec![]; // joint, true when it places b from a
    let mut used = vec![false; js.len()];
    let mut queue: Vec<Option<String>> = std::iter::once(None)
        .chain(seen.iter().cloned().map(Some))
        .collect();
    let mut grounded: Vec<String> = seen.clone();
    loop {
        while !queue.is_empty() {
            let cur = queue.remove(0);
            for (k, j) in js.iter().enumerate() {
                if used[k] {
                    continue;
                }
                let next = if j.a == cur {
                    (&j.b, true)
                } else if j.b == cur {
                    (&j.a, false)
                } else {
                    continue;
                };
                match next.0 {
                    Some(n) if !seen.contains(n) => {
                        used[k] = true;
                        tree.push((k, next.1));
                        seen.push(n.clone());
                        grounded.push(n.clone());
                        queue.push(Some(n.clone()));
                    }
                    _ => {}
                }
            }
        }
        // islands that are not tied to anything fixed hang on their first instance
        match asm.instances.iter().find(|i| !seen.contains(&i.id)) {
            Some(i) => {
                out.loose.push(i.id.clone());
                seen.push(i.id.clone());
                queue.push(Some(i.id.clone()));
            }
            None => break,
        }
    }
    let loops: Vec<usize> = (0..js.len()).filter(|k| !used[*k]).collect();
    let chain = |js: &[J], vals: &[BTreeMap<&'static str, f64>]| -> HashMap<String, Xf> {
        let mut vals = vals.to_vec();
        couple(&mut vals);
        let vals = &vals;
        let mut xf: HashMap<String, Xf> = base.iter().map(|(k, v)| (k.to_string(), *v)).collect();
        for (k, fwd) in &tree {
            let j = &js[*k];
            let get = |x: &Option<String>, xf: &HashMap<String, Xf>| {
                x.as_ref()
                    .and_then(|i| xf.get(i).copied())
                    .unwrap_or(Xf::IDENTITY)
            };
            let m = j.motion(&vals[*k]);
            let (fa, fb) = (Xf::from_frame(&j.fa), Xf::from_frame(&j.fb));
            if *fwd {
                let t = get(&j.a, &xf).mul(&fa).mul(&m).mul(&fb.inv());
                xf.insert(j.b.clone().unwrap(), t);
            } else {
                let t = get(&j.b, &xf).mul(&fb).mul(&m.inv()).mul(&fa.inv());
                xf.insert(j.a.clone().unwrap(), t);
            }
        }
        xf
    };
    let mut vals: Vec<BTreeMap<&'static str, f64>> = js.iter().map(|j| j.val.clone()).collect();
    if !loops.is_empty() {
        let vars: Vec<(usize, &'static str)> = tree
            .iter()
            .filter(|(k, _)| !js[*k].locked)
            .flat_map(|(k, _)| js[*k].free.iter().map(move |f| (*k, *f)))
            .filter(|(k, f)| !ties.iter().any(|t| t.2 == *k && t.3 == *f))
            .collect();
        let resid = |js: &[J], vals: &[BTreeMap<&'static str, f64>]| -> Vec<f64> {
            let xf = chain(js, vals);
            let mut r = vec![];
            for k in &loops {
                let j = &js[*k];
                let get = |x: &Option<String>| {
                    x.as_ref()
                        .and_then(|i| xf.get(i).copied())
                        .unwrap_or(Xf::IDENTITY)
                };
                let wa = get(&j.a).mul(&Xf::from_frame(&j.fa));
                let wb = get(&j.b).mul(&Xf::from_frame(&j.fb));
                // what is left between the ideal and the actual pose, seen in frame A without the free motion
                let rel = wa.inv().mul(&wb).mul(&j.motion(&BTreeMap::new()).inv());
                let t = DVec3::new(rel.0[3], rel.0[7], rel.0[11]);
                let free = |f: &str| j.free.contains(&f) && !j.locked;
                let v = |f: &str| {
                    if j.locked {
                        j.val.get(f).copied().unwrap_or(0.0)
                    } else {
                        0.0
                    }
                };
                for (f, c) in [("x", t.x), ("y", t.y), ("z", t.z)] {
                    if !free(f) {
                        r.push(c - v(f));
                    }
                }
                let s = 20.0; // millimetres per radian, to weigh angles against lengths
                if free("rx") {
                    continue;
                }
                if free("rot") {
                    r.push(rel.0[2] * s);
                    r.push(rel.0[6] * s);
                } else {
                    let w = rotvec(&rel.mul(&Xf::rotate(DVec3::ZERO, DVec3::Z, -v("rot"))));
                    r.extend([w.x * s, w.y * s, w.z * s]);
                }
            }
            r
        };
        let norm = |r: &[f64]| r.iter().map(|x| x * x).sum::<f64>();
        let mut r = resid(&js, &vals);
        let mut lam = 1e-3;
        for _ in 0..60 {
            if norm(&r) < 1e-16 || vars.is_empty() {
                break;
            }
            let (m, n) = (r.len(), vars.len());
            let mut jac = vec![0.0; m * n];
            for (c, (k, f)) in vars.iter().enumerate() {
                let h = 1e-5;
                let mut v2 = vals.clone();
                *v2[*k].entry(f).or_default() += h;
                let r2 = resid(&js, &v2);
                for i in 0..m {
                    jac[i * n + c] = (r2[i] - r[i]) / h;
                }
            }
            let mut a = vec![0.0; n * n];
            let mut b = vec![0.0; n];
            for i in 0..m {
                for x in 0..n {
                    b[x] -= jac[i * n + x] * r[i];
                    for y in 0..n {
                        a[x * n + y] += jac[i * n + x] * jac[i * n + y];
                    }
                }
            }
            for i in 0..n {
                a[i * n + i] += lam * a[i * n + i].max(1e-9);
            }
            let Some(dx) = gauss(a, b, n) else { break };
            let mut v2 = vals.clone();
            for (c, (k, f)) in vars.iter().enumerate() {
                let e = v2[*k].entry(f).or_default();
                *e += dx[c];
                if let Some((lo, hi)) = js[*k].lim.get(f) {
                    *e = e.clamp(*lo, *hi);
                }
            }
            let r2 = resid(&js, &v2);
            if norm(&r2) < norm(&r) {
                let done = norm(&r) - norm(&r2) < 1e-20;
                vals = v2;
                r = r2;
                lam = (lam * 0.2).max(1e-9);
                if done {
                    break;
                }
            } else {
                lam *= 10.0;
                if lam > 1e9 {
                    break;
                }
            }
        }
        if norm(&r).sqrt() > 1e-3 {
            for k in &loops {
                out.problems.insert(
                    js[*k].j.id.clone(),
                    format!(
                        "the loop does not close, {:.3} mm are left",
                        norm(&r).sqrt()
                    ),
                );
            }
        }
        for (k, f) in vars {
            let v = vals[k][f];
            if (v - js[k].val.get(f).copied().unwrap_or(0.0)).abs() > 1e-6 {
                out.values
                    .entry(js[k].j.id.clone())
                    .or_default()
                    .insert(f.to_string(), (v * 1e6).round() / 1e6);
            }
        }
    }
    let before = vals.clone();
    couple(&mut vals);
    for (_, _, b, fb, _, _) in &ties {
        let v = vals[*b][fb];
        if (v - before[*b].get(fb).copied().unwrap_or(0.0)).abs() > 1e-6
            || (v - js[*b].val.get(fb).copied().unwrap_or(0.0)).abs() > 1e-6
        {
            out.values
                .entry(js[*b].j.id.clone())
                .or_default()
                .insert(fb.to_string(), (v * 1e6).round() / 1e6);
        }
    }
    let xf = chain(&js, &vals);
    out.loose.retain(|i| !grounded.contains(i));
    out.xf = xf.into_iter().collect();
    out
}

fn build<'a>(
    j: &'a Joint,
    a: Option<String>,
    b: Option<String>,
    fa: Frame,
    fb: Frame,
    scope: &Scope,
) -> Result<J<'a>, String> {
    let null = Value::Null;
    let get = |k: &str| j.p.get(k).unwrap_or(&null);
    let num = |k: &str| -> Result<f64, String> {
        if get(k).is_null() {
            Ok(0.0)
        } else {
            scope.num(get(k)).map_err(|e| format!("{k}: {e}"))
        }
    };
    let offset = match get("offset") {
        Value::Null => DVec3::ZERO,
        v @ Value::Array(_) => {
            crate::feature::nums3(scope, v).map_err(|e| format!("offset: {e}"))?
        }
        v => DVec3::new(0.0, 0.0, scope.num(v)?),
    };
    let free = freedoms(&j.ty);
    let (mut val, mut lim) = (BTreeMap::new(), BTreeMap::new());
    for f in free {
        let mut v = num(f)?;
        if let Some(l) = get("limits")
            .get(*f)
            .and_then(|l| l.as_array())
            .filter(|l| l.len() == 2)
        {
            let lo = if l[0].is_null() {
                f64::NEG_INFINITY
            } else {
                scope.num(&l[0])?
            };
            let hi = if l[1].is_null() {
                f64::INFINITY
            } else {
                scope.num(&l[1])?
            };
            v = v.clamp(lo.min(hi), hi.max(lo));
            lim.insert(*f, (lo.min(hi), hi.max(lo)));
        }
        val.insert(*f, v);
    }
    Ok(J {
        j,
        a,
        b,
        fa,
        fb,
        offset,
        angle: num("angle")?,
        flip: get("flip").as_bool().unwrap_or(false),
        free,
        val,
        lim,
        locked: get("locked").as_bool().unwrap_or(false),
    })
}

fn gauss(mut a: Vec<f64>, mut b: Vec<f64>, n: usize) -> Option<Vec<f64>> {
    for i in 0..n {
        let p = (i..n).max_by(|x, y| a[x * n + i].abs().total_cmp(&a[y * n + i].abs()))?;
        if a[p * n + i].abs() < 1e-18 {
            return None;
        }
        if p != i {
            for k in 0..n {
                a.swap(i * n + k, p * n + k);
            }
            b.swap(i, p);
        }
        for r in i + 1..n {
            let f = a[r * n + i] / a[i * n + i];
            for k in i..n {
                a[r * n + k] -= f * a[i * n + k];
            }
            b[r] -= f * b[i];
        }
    }
    for i in (0..n).rev() {
        for k in i + 1..n {
            b[i] -= a[i * n + k] * b[k];
        }
        b[i] /= a[i * n + i];
    }
    Some(b)
}

/// One visible appearance of a component in the product.
#[derive(Clone, Debug)]
pub struct Occ {
    /// instance ids from the top, joined with '/'; empty for the top component itself
    pub path: String,
    pub comp: String,
    pub xf: Xf,
}

/// All occurrences below a component, itself included.
pub fn occurrences(
    view: &View,
    results: &Results,
    top: &str,
    placed: &HashMap<String, Arc<Placed>>,
) -> Vec<Occ> {
    fn go(
        view: &View,
        results: &Results,
        placed: &HashMap<String, Arc<Placed>>,
        comp: &str,
        path: &str,
        xf: Xf,
        depth: usize,
        out: &mut Vec<Occ>,
    ) {
        out.push(Occ {
            path: path.into(),
            comp: comp.into(),
            xf,
        });
        if depth > 40 {
            return;
        }
        let Some(c) = view.comps.get(comp) else {
            return;
        };
        for i in c.instances.iter().filter(|i| !i.hidden) {
            let t = placed
                .get(comp)
                .and_then(|p| p.xf.get(&i.id).copied())
                .unwrap_or_else(|| instance_xf(i));
            let p = if path.is_empty() {
                i.id.clone()
            } else {
                format!("{path}/{}", i.id)
            };
            go(
                view,
                results,
                placed,
                &i.comp,
                &p,
                xf.mul(&t),
                depth + 1,
                out,
            );
        }
    }
    let mut out = vec![];
    go(view, results, placed, top, "", Xf::IDENTITY, 0, &mut out);
    out
}
