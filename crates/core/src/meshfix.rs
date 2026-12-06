//! Repairs of triangle meshes from scanners and other programs, so that they close into solids: points that should
//! be one are welded, slivers and doubled triangles go, triangles turned the wrong way are turned back, and holes
//! are filled.
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Default, Debug, Clone, PartialEq, serde::Serialize)]
pub struct Fixed {
    /// points merged into others
    pub welded: usize,
    /// slivers and doubled triangles removed
    pub dropped: usize,
    /// triangles turned around
    pub flipped: usize,
    /// holes filled
    pub holes: usize,
    /// every edge has exactly two triangles, running opposite ways
    pub closed: bool,
}

impl Fixed {
    /// What was done, in words, when anything was.
    pub fn said(&self) -> Option<String> {
        let mut l = vec![];
        let mut put = |n: usize, one: &str, many: &str| {
            if n > 0 {
                l.push(format!("{n} {}", if n == 1 { one } else { many }));
            }
        };
        put(self.dropped, "bad triangle removed", "bad triangles removed");
        put(self.flipped, "triangle turned the right way", "triangles turned the right way");
        put(self.holes, "hole filled", "holes filled");
        (!l.is_empty()).then(|| format!("repaired: {}", l.join(", ")))
    }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f64; 3] {
    [(a[0] - b[0]) as f64, (a[1] - b[1]) as f64, (a[2] - b[2]) as f64]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn repair(pos: &[[f32; 3]], idx: &[u32]) -> (Vec<[f32; 3]>, Vec<u32>, Fixed) {
    let mut fx = Fixed::default();
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for p in pos {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let diag = sub(hi, lo).iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-9);
    // --- weld
    let cell = diag * 1e-6;
    let mut grid: HashMap<[i64; 3], u32> = HashMap::new();
    let mut out: Vec<[f32; 3]> = vec![];
    let map: Vec<u32> = pos
        .iter()
        .map(|p| {
            let k = p.map(|v| (v as f64 / cell).round() as i64);
            *grid.entry(k).or_insert_with(|| {
                out.push(*p);
                out.len() as u32 - 1
            })
        })
        .collect();
    fx.welded = pos.len() - out.len();
    // --- slivers and doubles
    let mut seen = HashSet::new();
    let mut tris: Vec<[u32; 3]> = vec![];
    for t in idx.chunks_exact(3) {
        let t = [map[t[0] as usize], map[t[1] as usize], map[t[2] as usize]];
        let n = cross(sub(out[t[1] as usize], out[t[0] as usize]), sub(out[t[2] as usize], out[t[0] as usize]));
        let area2 = n.iter().map(|v| v * v).sum::<f64>().sqrt();
        let mut k = t;
        k.sort_unstable();
        if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] || area2 < diag * diag * 1e-14 || !seen.insert(k) {
            fx.dropped += 1;
            continue;
        }
        tris.push(t);
    }
    let edges = |tris: &[[u32; 3]]| {
        let mut e: HashMap<(u32, u32), Vec<(usize, bool)>> = HashMap::new();
        for (i, t) in tris.iter().enumerate() {
            for k in 0..3 {
                let (u, v) = (t[k], t[(k + 1) % 3]);
                e.entry((u.min(v), u.max(v))).or_default().push((i, u < v));
            }
        }
        e
    };
    // --- one way round: neighbours must run along a shared edge in opposite directions
    let e = edges(&tris);
    let mut nb: Vec<Vec<(usize, bool, bool)>> = vec![vec![]; tris.len()];
    for l in e.values().filter(|l| l.len() == 2) {
        nb[l[0].0].push((l[1].0, l[0].1, l[1].1));
        nb[l[1].0].push((l[0].0, l[1].1, l[0].1));
    }
    let mut flip = vec![false; tris.len()];
    let mut comp = vec![usize::MAX; tris.len()];
    let mut ncomp = 0;
    for s in 0..tris.len() {
        if comp[s] != usize::MAX {
            continue;
        }
        comp[s] = ncomp;
        let mut q = VecDeque::from([s]);
        while let Some(t) = q.pop_front() {
            for (o, dt, dn) in nb[t].clone() {
                if comp[o] == usize::MAX {
                    comp[o] = ncomp;
                    // same direction along the edge after t's own turn: o must turn
                    flip[o] = (dt ^ flip[t]) == dn;
                    q.push_back(o);
                }
            }
        }
        ncomp += 1;
    }
    for (t, f) in tris.iter_mut().zip(&flip) {
        if *f {
            t.swap(1, 2);
        }
    }
    // --- holes: loops of edges with a triangle on one side only, closed by a fan from their middle
    let e = edges(&tris);
    let mut next: HashMap<u32, Vec<u32>> = HashMap::new();
    for ((a, b), l) in &e {
        if l.len() == 1 {
            let (u, v) = if l[0].1 { (*a, *b) } else { (*b, *a) };
            next.entry(u).or_default().push(v);
        }
    }
    let mut used: HashSet<(u32, u32)> = HashSet::new();
    let starts: Vec<u32> = {
        let mut k: Vec<u32> = next.keys().copied().collect();
        k.sort_unstable();
        k
    };
    for s in starts {
        for &first in next[&s].clone().iter() {
            if used.contains(&(s, first)) {
                continue;
            }
            let mut ring = vec![s];
            let (mut u, mut v) = (s, first);
            let mut ok = false;
            for _ in 0..1_000_000 {
                used.insert((u, v));
                if v == s {
                    ok = true;
                    break;
                }
                ring.push(v);
                let Some(w) = next.get(&v).and_then(|l| l.iter().copied().find(|w| !used.contains(&(v, *w)))) else { break };
                u = v;
                v = w;
            }
            if !ok || ring.len() < 3 {
                continue;
            }
            if ring.len() == 3 {
                tris.push([ring[2], ring[1], ring[0]]);
            } else {
                let n = ring.len() as f64;
                let mut c = [0.0f64; 3];
                ring.iter().for_each(|i| (0..3).for_each(|k| c[k] += out[*i as usize][k] as f64 / n));
                out.push(c.map(|v| v as f32));
                let m = out.len() as u32 - 1;
                for k in 0..ring.len() {
                    tris.push([m, ring[(k + 1) % ring.len()], ring[k]]);
                }
            }
            fx.holes += 1;
        }
    }
    // the patches join their neighbours' groups through the ring; groups are taken again for the outward turn
    let e = edges(&tris);
    let mut root: Vec<usize> = (0..tris.len()).collect();
    fn find(r: &mut [usize], mut a: usize) -> usize {
        while r[a] != a {
            r[a] = r[r[a]];
            a = r[a];
        }
        a
    }
    for l in e.values().filter(|l| l.len() == 2) {
        let (a, b) = (find(&mut root, l[0].0), find(&mut root, l[1].0));
        root[a] = b;
    }
    // --- outward: each closed group encloses a positive volume
    let mut vol: HashMap<usize, f64> = HashMap::new();
    for (i, t) in tris.iter().enumerate() {
        let [a, b, c] = t.map(|k| out[k as usize].map(|v| v as f64));
        let v = a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
        *vol.entry(find(&mut root, i)).or_default() += v / 6.0;
    }
    let mut changed: HashMap<usize, (usize, usize)> = HashMap::new();
    for i in 0..tris.len() {
        let r = find(&mut root, i);
        let out_turn = vol[&r] < 0.0;
        if out_turn {
            tris[i].swap(1, 2);
        }
        if i < flip.len() {
            let c = changed.entry(r).or_default();
            c.0 += (flip[i] ^ out_turn) as usize;
            c.1 += 1;
        }
    }
    // a group that was wholly inside out was turned as a whole: count the triangles that disagreed
    fx.flipped = changed.values().map(|(c, n)| (*c).min(n - c)).sum();
    let e = edges(&tris);
    fx.closed = !tris.is_empty() && e.values().all(|l| l.len() == 2 && l[0].1 != l[1].1);
    (out, tris.into_iter().flatten().collect(), fx)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube() -> (Vec<[f32; 3]>, Vec<u32>) {
        let p: Vec<[f32; 3]> = (0..8).map(|i| [(i & 1) as f32, (i >> 1 & 1) as f32, (i >> 2 & 1) as f32]).collect();
        // outward, two triangles per side
        let q = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        let idx = q.iter().flat_map(|f| [f[0], f[1], f[2], f[0], f[2], f[3]]).collect();
        (p, idx)
    }
    fn volume(p: &[[f32; 3]], idx: &[u32]) -> f64 {
        idx.chunks(3).map(|t| { let [a, b, c] = [t[0], t[1], t[2]].map(|k| p[k as usize].map(|v| v as f64)); a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]) }).sum::<f64>() / 6.0
    }

    #[test]
    fn a_good_mesh_stays_as_it_is() {
        let (p, i) = cube();
        let (q, j, f) = repair(&p, &i);
        assert_eq!(f, Fixed { closed: true, ..Default::default() });
        assert_eq!((q.len(), j), (8, i));
    }

    #[test]
    fn a_broken_mesh_is_closed() {
        let (mut p, mut i) = cube();
        // unwelded copies of the points, one triangle turned, one doubled, one missing, one sliver
        let n = p.len() as u32;
        p.extend(p.clone());
        for k in (0..i.len()).step_by(2) {
            i[k] += n;
        }
        i.swap(4, 5);
        i.extend_from_slice(&[i[6], i[7], i[8]]);
        i.drain(30..33);
        i.extend_from_slice(&[0, 1, 1 + n]);
        let (q, j, f) = repair(&p, &i);
        assert!(f.closed, "{f:?}");
        assert_eq!((f.welded, f.dropped, f.flipped, f.holes), (8, 2, 1, 1), "{f:?}");
        assert!((volume(&q, &j) - 1.0).abs() < 1e-6);
        // inside out as a whole: turned back
        let (p, i) = cube();
        let inv: Vec<u32> = i.chunks(3).flat_map(|t| [t[0], t[2], t[1]]).collect();
        let (q, j, f) = repair(&p, &inv);
        assert!(f.closed && (volume(&q, &j) - 1.0).abs() < 1e-6, "{f:?}");
        assert_eq!(f.flipped, 0, "every triangle agrees with its neighbours, the whole is turned");
    }
}
