// The geometry of drawing in a sketch: what a shape looks like while it is being drawn, and the shape that is
// sent to the model when it is finished. Pure functions, no state: the sketcher feeds them the clicks and the mouse.
export type P = [number, number];

export const dist = (a: P, b: P) => Math.hypot(a[0] - b[0], a[1] - b[1]);
export const r3 = (v: number) => +v.toFixed(3);
/** How the labels of a shape being drawn show a length in mm and an angle in degrees; the sketcher sets them to the document's units. */
export const fmtUnits = { len: (v: number) => String(r3(v)), ang: (v: number) => r3(v) + "°" };
const L = (v: number) => fmtUnits.len(v), Ag = (v: number) => fmtUnits.ang(v);
export const sub = (a: P, b: P): P => [a[0] - b[0], a[1] - b[1]];
export const addp = (a: P, b: P): P => [a[0] + b[0], a[1] + b[1]];
export const mulp = (a: P, k: number): P => [a[0] * k, a[1] * k];
export const unit = (a: P): P => { const d = Math.hypot(a[0], a[1]) || 1; return [a[0] / d, a[1] / d]; };
export const rad = (d: number) => (d * Math.PI) / 180;
export const deg = (r: number) => (r * 180) / Math.PI;
export const polar = (c: P, r: number, t: number): P => [c[0] + r * Math.cos(t), c[1] + r * Math.sin(t)];
export const arcPts = (c: P, r: number, t0: number, t1: number, n = 48): P[] => Array.from({ length: n + 1 }, (_, i) => polar(c, r, t0 + ((t1 - t0) * i) / n));
export const ring = (c: P, r: number) => arcPts(c, r, 0, 2 * Math.PI, 72);
/** Signed distance of a point from the line a→b, positive on the left. */
export const lineDist = (p: P, a: P, b: P) => { const d = dist(a, b) || 1; return ((b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])) / d; };
const norm180 = (a: number) => { while (a > 180) a -= 360; while (a <= -180) a += 360; return a; };

// ---- splines: the same cubic interpolation as the kernel's (chord-length spacing, free or joined ends), so that
// the line that is drawn is the line that encloses a region.
function gauss(a: number[][]): number[] | null {
  const m = a.length;
  for (let c = 0; c < m; c++) {
    let p = c;
    for (let r = c + 1; r < m; r++) if (Math.abs(a[r][c]) > Math.abs(a[p][c])) p = r;
    if (Math.abs(a[p][c]) < 1e-14) return null;
    [a[c], a[p]] = [a[p], a[c]];
    for (let r = 0; r < m; r++) if (r !== c) { const f = a[r][c] / a[c][c]; for (let k = c; k <= m; k++) a[r][k] -= f * a[c][k]; }
  }
  return a.map((row, i) => row[m] / row[i]);
}
/** Points along the spline through `pts`. Fewer than three points: the points themselves. */
export function splinePath(pts: P[], closed: boolean, per = 14): P[] {
  const p: P[] = [];
  for (const q of pts) if (!p.length || dist(p[p.length - 1], q) > 1e-9) p.push(q);
  if (closed && p.length > 1 && dist(p[0], p[p.length - 1]) <= 1e-9) p.pop();
  const n = p.length;
  if (n < 3) return p;
  const segs = closed ? n : n - 1, t = [0];
  for (let i = 0; i < segs; i++) t.push(t[i] + dist(p[i], p[(i + 1) % n]));
  const h = Array.from({ length: segs }, (_, i) => t[i + 1] - t[i]);
  const m = closed ? n : n - 2, mom = [new Array(n).fill(0), new Array(n).fill(0)];
  for (let c = 0; c < 2; c++) {
    const y = (i: number) => p[((i % n) + n) % n][c], slope = (i: number) => { const s = ((i % segs) + segs) % segs; return (y(s + 1) - y(s)) / h[s]; };
    const a = Array.from({ length: m }, () => new Array(m + 1).fill(0));
    for (let r = 0; r < m; r++) {
      const i = closed ? r : r + 1, hp = h[(i + segs - 1) % segs], hn = h[i % segs];
      const col = (k: number) => (closed ? ((k % n) + n) % n : k >= 1 && k <= n - 2 ? k - 1 : -1);
      for (const [k, w] of [[i - 1, hp], [i, 2 * (hp + hn)], [i + 1, hn]] as [number, number][]) { const q = col(k); if (q >= 0) a[r][q] += w; }
      a[r][m] = 6 * (slope(i) - slope(i - 1));
    }
    const x = gauss(a);
    if (!x) return p;
    x.forEach((v, r) => (mom[c][closed ? r : r + 1] = v));
  }
  const out: P[] = [];
  for (let i = 0; i < segs; i++) {
    const j = i % n, k = (i + 1) % n, b: P[] = [[0, 0], [0, 0], [0, 0], [0, 0]];
    for (let c = 0; c < 2; c++) {
      const y0 = p[j][c], y1 = p[k][c], m0 = mom[c][j], m1 = mom[c][k], hh = h[i], s = (y1 - y0) / hh;
      const d0 = s - (hh * (2 * m0 + m1)) / 6, d1 = s + (hh * (m0 + 2 * m1)) / 6;
      b[0][c] = y0; b[1][c] = y0 + (d0 * hh) / 3; b[2][c] = y1 - (d1 * hh) / 3; b[3][c] = y1;
    }
    for (let s = i ? 1 : 0; s <= per; s++) {
      const u = s / per, v = 1 - u, f = (c: number) => v * v * v * b[0][c] + 3 * v * v * u * b[1][c] + 3 * v * u * u * b[2][c] + u * u * u * b[3][c];
      out.push([f(0), f(1)]);
    }
  }
  return out;
}

// ---- circles and arcs through points
export function circum(a: P, b: P, c: P): { c: P; r: number } | null {
  const d = 2 * (a[0] * (b[1] - c[1]) + b[0] * (c[1] - a[1]) + c[0] * (a[1] - b[1]));
  if (Math.abs(d) < 1e-9) return null;
  const q = (p: P) => p[0] * p[0] + p[1] * p[1];
  const o: P = [(q(a) * (b[1] - c[1]) + q(b) * (c[1] - a[1]) + q(c) * (a[1] - b[1])) / d, (q(a) * (c[0] - b[0]) + q(b) * (a[0] - c[0]) + q(c) * (b[0] - a[0])) / d];
  return { c: o, r: dist(o, a) };
}
/** The arc from a through m to b: its centre, radius, outline from a to b, and whether it is stored a to b. */
export function arcThrough(a: P, m: P, b: P) {
  const k = circum(a, m, b);
  if (!k) return null;
  const cross = (m[0] - a[0]) * (b[1] - a[1]) - (m[1] - a[1]) * (b[0] - a[0]);
  const ta = Math.atan2(a[1] - k.c[1], a[0] - k.c[0]), tb = Math.atan2(b[1] - k.c[1], b[0] - k.c[0]);
  const up = (x: number, from: number) => { while (x <= from + 1e-9) x += 2 * Math.PI; return x; };
  const pts = cross > 0 ? arcPts(k.c, k.r, ta, up(tb, ta)) : arcPts(k.c, k.r, tb, up(ta, tb)).reverse();
  return { ...k, pts, ccw: cross > 0 };
}

// ---- the sector between two lines, for angle dimensions
export type Ray = { p: P; d: P };
export const AXIS_X: Ray = { p: [0, 0], d: [1, 0] };
export function meetRays(a: Ray, b: Ray): P | null {
  const den = a.d[0] * b.d[1] - a.d[1] * b.d[0];
  if (Math.abs(den) < 1e-9) return null;
  const t = ((b.p[0] - a.p[0]) * b.d[1] - (b.p[1] - a.p[1]) * b.d[0]) / den;
  return [a.p[0] + a.d[0] * t, a.p[1] + a.d[1] * t];
}
/** Of the four sectors that two lines make, the one that contains `at`: its corner, bounding angles and size. */
export function angleSector(a: Ray, b: Ray, at: P) {
  const V = meetRays(a, b);
  if (!V) return null;
  const T = 2 * Math.PI, ang = [a.d, mulp(a.d, -1), b.d, mulp(b.d, -1)].map(d => (Math.atan2(d[1], d[0]) + T) % T).sort((x, y) => x - y);
  const phi = (Math.atan2(at[1] - V[1], at[0] - V[0]) + T) % T;
  for (let i = 0; i < 4; i++) {
    const lo = ang[i], hi = i < 3 ? ang[i + 1] : ang[0] + T, q = phi >= lo ? phi : phi + T;
    if (q >= lo && q < hi) return { V, t0: lo, t1: hi, deg: deg(hi - lo) };
  }
  return { V, t0: ang[0], t1: ang[1], deg: deg(ang[1] - ang[0]) };
}

// ---- what can be typed while a shape is drawn
/** The numbers one can type for the step the tool is at (n points are placed). */
export function fieldsOf(tool: string, n: number): [string, string][] {
  const L: [string, string] = ["len", "Length"], A: [string, string] = ["ang", "Angle"], N: [string, string] = ["n", "Sides"];
  switch (tool) {
    case "line": return n === 1 ? [L, A] : [];
    case "rect": case "crect": return n === 1 ? [["w", "Width"], ["h", "Height"]] : [];
    case "rect3": return n === 1 ? [L, A] : n === 2 ? [["h", "Height"]] : [];
    case "circle": case "circle2": return n === 1 ? [["d", "Diameter"]] : [];
    case "polygon": return n === 1 ? [["d", "Diameter"], N, A] : [];
    case "polygonf": return n === 1 ? [["af", "Across flats"], N, A] : [];
    case "slot": case "cslot": return n === 1 ? [L, A] : n === 2 ? [["w", "Width"]] : [];
    case "arcc": return n === 1 ? [["r", "Radius"], A] : n === 2 ? [["sweep", "Sweep"]] : [];
    case "patl": return n === 1 ? [["count", "Count"], ["dist", "Spacing"], A] : [];
    case "patc": return n === 1 ? [["count", "Count"], ["sweep", "Angle"]] : [];
  }
  return [];
}
/** How many points finish the shape. */
export const NEED: Record<string, number> = { line: 2, rect: 2, crect: 2, rect3: 3, circle: 2, circle2: 2, circle3: 3, arc: 3, tarc: 2, arcc: 3, polygon: 2, polygonf: 2, slot: 3, cslot: 3, spoint: 1, text: 1, patl: 2, patc: 2 };
export const DRAW = [...Object.keys(NEED), "spline"];

export type Typed = Record<string, number | undefined>;
/** The pointer's place with what was typed laid over it: a typed length keeps the direction of the mouse. */
export function eff(tool: string, l: P[], c: P, ty: Typed): P {
  const n = l.length, a = l[n - 1];
  if (!a || !Object.values(ty).some(x => x != null)) return c;
  const ang0 = Math.atan2(c[1] - a[1], c[0] - a[0]), d0 = dist(a, c), th = ty.ang != null ? rad(ty.ang) : ang0;
  const pol = (len: number, t: number) => polar(a, len, t);
  const width = (w: number) => { const [p, q] = [l[0], l[1]], s = lineDist(c, p, q) < 0 ? -1 : 1, u = unit(sub(q, p)); return addp(q, mulp([-u[1], u[0]], s * w)); };
  switch (tool) {
    case "line": return ty.len != null || ty.ang != null ? pol(ty.len ?? d0, th) : c;
    case "rect": case "crect": {
      const k = tool === "crect" ? 0.5 : 1, sx = c[0] < a[0] ? -1 : 1, sy = c[1] < a[1] ? -1 : 1;
      return [a[0] + sx * (ty.w != null ? ty.w * k : Math.abs(c[0] - a[0])), a[1] + sy * (ty.h != null ? ty.h * k : Math.abs(c[1] - a[1]))];
    }
    case "circle": return ty.d != null ? pol(ty.d / 2, ang0) : c;
    case "circle2": return ty.d != null ? pol(ty.d, ang0) : c;
    case "polygon": return ty.d != null || ty.ang != null ? pol(ty.d != null ? ty.d / 2 : d0, th) : c;
    case "polygonf": return ty.af != null || ty.ang != null ? pol(ty.af != null ? ty.af / 2 : d0, th) : c;
    case "rect3": return n === 1 ? (ty.len != null || ty.ang != null ? pol(ty.len ?? d0, th) : c) : n === 2 && ty.h != null ? width(ty.h) : c;
    case "slot": return n === 1 ? (ty.len != null || ty.ang != null ? pol(ty.len ?? d0, th) : c) : n === 2 && ty.w != null ? width(ty.w / 2) : c;
    case "cslot": return n === 1 ? (ty.len != null || ty.ang != null ? pol((ty.len ?? 2 * d0) / 2, th) : c) : n === 2 && ty.w != null ? width(ty.w / 2) : c;
    case "arcc":
      if (n === 1) return ty.r != null || ty.ang != null ? pol(ty.r ?? d0, th) : c;
      return n === 2 && ty.sweep != null ? polar(l[0], dist(l[0], l[1]), Math.atan2(l[1][1] - l[0][1], l[1][0] - l[0][0]) + rad(ty.sweep)) : c;
    case "patl": return ty.dist != null || ty.ang != null ? pol(ty.dist ?? d0, th) : c;
  }
  return c;
}

/** The numbers of the shape as it is now, shown in the boxes that nothing was typed into. */
export function liveOf(tool: string, q: P[], sides: number, count: number): Record<string, number> {
  const n = q.length, a = q[0], c = q[n - 1], d = dist(a, c), o: Record<string, number> = {};
  const ang = (p: P, t: P) => r3(deg(Math.atan2(t[1] - p[1], t[0] - p[0])));
  switch (tool) {
    case "line": o.len = r3(d); o.ang = ang(a, c); break;
    case "rect": o.w = r3(Math.abs(c[0] - a[0])); o.h = r3(Math.abs(c[1] - a[1])); break;
    case "crect": o.w = r3(2 * Math.abs(c[0] - a[0])); o.h = r3(2 * Math.abs(c[1] - a[1])); break;
    case "rect3": if (n === 2) { o.len = r3(d); o.ang = ang(a, c); } else o.h = r3(Math.abs(lineDist(c, q[0], q[1]))); break;
    case "circle": o.d = r3(2 * d); break;
    case "circle2": o.d = r3(d); break;
    case "polygon": o.d = r3(2 * d); o.n = sides; o.ang = ang(a, c); break;
    case "polygonf": o.af = r3(2 * d); o.n = sides; o.ang = ang(a, c); break;
    case "slot": if (n === 2) { o.len = r3(d); o.ang = ang(a, c); } else o.w = r3(2 * Math.abs(lineDist(c, q[0], q[1]))); break;
    case "cslot": if (n === 2) { o.len = r3(2 * d); o.ang = ang(a, c); } else o.w = r3(2 * Math.abs(lineDist(c, mulp(sub(mulp(q[0], 2), q[1]), 1), q[1]))); break;
    case "arcc": if (n === 2) { o.r = r3(d); o.ang = ang(a, c); } else { const t0 = Math.atan2(q[1][1] - a[1], q[1][0] - a[0]), t1 = Math.atan2(c[1] - a[1], c[0] - a[0]); o.sweep = r3(norm180(deg(t1 - t0))); } break;
    case "patl": o.count = count; o.dist = r3(d); o.ang = ang(a, c); break;
    case "patc": o.count = count; o.sweep = 360; break;
  }
  return o;
}

export interface Built {
  /** outlines of the shape in the sketch plane */
  paths: P[][];
  /** guide lines, drawn dashed */
  guides?: P[][];
  /** a shape for `sketch_edit.add` */
  shape?: any;
  /** a pattern for `sketch_edit.pattern` */
  pattern?: any;
  /** constraints for what was snapped to or typed, given the ids of the new entities */
  link?: (ids: string[]) => any[];
  label?: string;
}
export interface BuildOpts { sides: number; count: number; ty: Typed; alt: boolean; sel: string[]; ents: any[] }
/** Ties a new point to what it was snapped to: a point or a curve (coincident) or the middle of a line (midpoint).
 * The middle of an arc only keeps the point on the arc: the solver has no midpoint of an arc yet. */
const tie = (ref: string, s: any) => (s?.mid === "line" ? [{ type: "midpoint", of: [ref, s.ref] }] : s?.ref ? [{ type: "coincident", of: [ref, s.ref] }] : []);
const onCircle = (id: string, ss: any[]) => ss.filter(s => s?.ref && s.pt && !s.mid && s.ref !== "o").map(s => ({ type: "coincident", of: [s.ref, id] }));
const rectPath = (c: P[]): P[] => [...c, c[0]];

/** The direction a curve has when it leaves through its end `ref` (e3.b: on from the end of a line). */
export function leaving(ents: any[], ref: string): P | null {
  const [id, k] = ref.split("."), e = ents.find(x => x.id === id);
  if (!e || (k !== "a" && k !== "b")) return null;
  const p = e.points;
  if (e.type === "line") { const d = k === "b" ? sub(p.b, p.a) : sub(p.a, p.b); return Math.hypot(d[0], d[1]) < 1e-9 ? null : unit(d); }
  if (e.type === "arc") { const r = sub(p[k], p.c), t: P = [-r[1], r[0]]; return unit(k === "b" ? t : mulp(t, -1)); }
  return null;
}

// ---- snaps while drawing (decisions/0016): pure geometry, the sketcher decides when to use them
/** How close to a tangent the pointer has to point for the shape to go on tangentially, in degrees. */
export const TANGENT_TOL = 8;
/** How close to an axis a line has to be to become horizontal or vertical, in degrees. */
export const HV_TOL = 3;
/** The step of the direction with Shift held, in degrees. */
export const ANGLE_STEP = 15;
/** The angle between two directions, 0 to 180 degrees. */
export const angleBetween = (u: P, v: P) => { const a = unit(u), b = unit(v); return deg(Math.acos(Math.max(-1, Math.min(1, a[0] * b[0] + a[1] * b[1])))); };
/** The middle of a line or of an arc along its curve, or null for other entities. Arcs run counter-clockwise from a to b. */
export function midOf(e: any): P | null {
  const p = e?.points;
  if (!p) return null;
  if (e.type === "line") return mulp(addp(p.a, p.b), 0.5);
  if (e.type === "arc") {
    const r = dist(p.c, p.a), t0 = Math.atan2(p.a[1] - p.c[1], p.a[0] - p.c[0]);
    let t1 = Math.atan2(p.b[1] - p.c[1], p.b[0] - p.c[0]);
    while (t1 <= t0 + 1e-12) t1 += 2 * Math.PI;
    return polar(p.c, r, (t0 + t1) / 2);
  }
  return null;
}
/** The pointer laid onto the ray from `a` along `d` when it points within `tol` degrees of it, else null. */
export function alongTangent(a: P, d: P, c: P, tol = TANGENT_TOL): P | null {
  const v = sub(c, a), len = v[0] * d[0] + v[1] * d[1];
  if (Math.hypot(v[0], v[1]) < 1e-9 || angleBetween(v, d) > tol) return null;
  return addp(a, mulp(unit(d), len));
}
/** The direction from `a` to the pointer rounded to `step` degrees, at the same distance; `hv` when it lands on an axis. */
export function stepAngle(a: P, c: P, step = ANGLE_STEP): { p: P; deg: number; hv?: "horizontal" | "vertical" } {
  const v = sub(c, a), len = Math.hypot(v[0], v[1]), g = Math.round(deg(Math.atan2(v[1], v[0])) / step) * step, k = ((g % 180) + 180) % 180;
  const t = rad(g), p: P = [a[0] + len * Math.cos(t), a[1] + len * Math.sin(t)];
  // land exactly on the axis, without the last bits that cos and sin leave
  if (k === 0) p[1] = a[1]; else if (k === 90) p[0] = a[0];
  return { p, deg: norm180(g), ...(k === 0 ? { hv: "horizontal" as const } : k === 90 ? { hv: "vertical" as const } : {}) };
}
/** Horizontal or vertical when the segment a→c lies within `tol` degrees of an axis. */
export function nearAxis(a: P, c: P, tol = HV_TOL): "horizontal" | "vertical" | null {
  const dx = Math.abs(c[0] - a[0]), dy = Math.abs(c[1] - a[1]);
  if (dx < 1e-12 && dy < 1e-12) return null;
  const t = deg(Math.atan2(dy, dx));
  return t <= tol ? "horizontal" : t >= 90 - tol ? "vertical" : null;
}
/** The direction in which the arc through a, m and b leaves a (towards m). */
export function arcStartDir(a: P, m: P, b: P): P | null {
  const k = circum(a, m, b);
  if (!k) return null;
  const r = sub(a, k.c), ccw = (m[0] - a[0]) * (b[1] - a[1]) - (m[1] - a[1]) * (b[0] - a[0]) > 0, t: P = [-r[1], r[0]];
  return unit(ccw ? t : mulp(t, -1));
}
/** The middle of the arc that leaves `a` in direction `d` and ends at `b`, or null when b lies on that line. */
export function tangentArcMid(a: P, d: P, b: P): P | null {
  const u = unit(d), nrm: P = [-u[1], u[0]], ch = sub(b, a), k = ch[0] * nrm[0] + ch[1] * nrm[1], L2 = ch[0] * ch[0] + ch[1] * ch[1];
  if (L2 < 1e-18 || Math.abs(k) < 1e-9 * Math.sqrt(L2)) return null;
  const ctr = addp(a, mulp(nrm, L2 / (2 * k))), r = L2 / (2 * Math.abs(k)), m = sub(mulp(addp(a, b), 0.5), ctr);
  const out = Math.hypot(m[0], m[1]) < 1e-9 * r ? u : mulp(unit(m), ch[0] * u[0] + ch[1] * u[1] >= 0 ? 1 : -1);
  return addp(ctr, mulp(out, r));
}

/** A shape from the points clicked so far (the last one is the pointer) and the snaps that went with them. */
export function build(tool: string, q: P[], sn: any[], o: BuildOpts): Built | null {
  const n = q.length, a = q[0], c = q[n - 1], T = o.ty;
  const typedAny = Object.entries(T).some(([k, v]) => v != null && k !== "n" && k !== "count");
  const dims = (typedAny && !sn[0]?.ref) || o.alt, typedDim = typedAny && !dims;
  if (!a || (n < 2 && tool !== "patc")) return null; // nothing to show before a second point exists
  switch (tool) {
    case "line": {
      if (n < 2) return null;
      const d = dist(a, c), label = `${L(d)}  ∠${Ag(deg(Math.atan2(c[1] - a[1], c[0] - a[0])))}`;
      if (d < 1e-6) return { paths: [] };
      return { paths: [[a, c]], label, shape: { type: "line", a, b: c }, link: ids => [...tie(ids[0] + ".a", sn[0]), ...tie(ids[0] + ".b", sn[1]), ...(sn[1]?.hv ? [{ type: sn[1].hv, of: [ids[0]] }] : []), ...(sn[1]?.tan ? [{ type: "tangent", of: [ids[0], sn[1].tan] }] : []), ...(T.len != null ? [{ type: "distance", of: [ids[0]], value: T.len }] : []), ...(T.ang != null ? [{ type: "angle", of: [ids[0]], value: Math.abs(norm180(T.ang)) }] : [])] };
    }
    case "rect": case "crect": {
      if (n < 2) return null;
      const m = tool === "crect" ? 2 : 1, w = Math.abs(c[0] - a[0]) * m, h = Math.abs(c[1] - a[1]) * m, label = `${L(w)} × ${L(h)}`;
      const x0 = tool === "crect" ? a[0] - w / 2 : Math.min(a[0], c[0]), y0 = tool === "crect" ? a[1] - h / 2 : Math.min(a[1], c[1]);
      const paths = [rectPath([[x0, y0], [x0 + w, y0], [x0 + w, y0 + h], [x0, y0 + h]])];
      if (w < 1e-6 || h < 1e-6) return { paths, label };
      const size = typedDim ? (ids: string[]) => [...(T.w != null ? [{ type: "distance", of: [ids[3], ids[1]], value: T.w }] : []), ...(T.h != null ? [{ type: "distance", of: [ids[0], ids[2]], value: T.h }] : [])] : () => [];
      if (tool === "crect") return { paths, label, shape: { type: "rect", center: a, w: r3(w), h: r3(h), dims }, link: ids => [...(sn[0]?.ref === "o" ? [{ type: "symmetric", of: [ids[3], ids[1], "y"] }, { type: "symmetric", of: [ids[0], ids[2], "x"] }] : []), ...size(ids)] };
      const corner = (p: P, ids: string[]) => { const left = Math.abs(p[0] - x0) < 1e-9, low = Math.abs(p[1] - y0) < 1e-9; return ids[low ? (left ? 0 : 1) : left ? 3 : 2] + ".a"; };
      return { paths, label, shape: { type: "rect", corner: [x0, y0], w: r3(w), h: r3(h), dims }, link: ids => [...tie(corner(a, ids), sn[0]?.pt || sn[0]?.mid ? sn[0] : null), ...tie(corner(c, ids), sn[1]?.pt || sn[1]?.mid ? sn[1] : null), ...size(ids)] };
    }
    case "rect3": {
      if (n === 2) return { paths: [[a, c]], label: L(dist(a, c)) };
      const b = q[1], len = dist(a, b);
      if (len < 1e-6) return { paths: [] };
      const u = unit(sub(b, a)), nr: P = [-u[1], u[0]], s = lineDist(c, a, b), h = Math.abs(s), org = s >= 0 ? a : addp(a, mulp(nr, s));
      const k = [org, addp(org, mulp(u, len)), addp(addp(org, mulp(u, len)), mulp(nr, h)), addp(org, mulp(nr, h))];
      if (h < 1e-6) return { paths: [[a, b]] };
      return { paths: [rectPath(k)], label: `${L(len)} × ${L(h)}`, shape: { type: "rect", corner: org, w: r3(len), h: r3(h), angle: r3(deg(Math.atan2(u[1], u[0]))), dims } };
    }
    case "circle": case "circle2": {
      if (n < 2) return null;
      const k = tool === "circle" ? { c: a, r: dist(a, c) } : { c: mulp(addp(a, c), 0.5) as P, r: dist(a, c) / 2 };
      const paths = [ring(k.c, k.r)], label = `⌀${L(2 * k.r)}`;
      if (k.r < 1e-6) return { paths };
      return { paths, label, shape: { type: "circle", center: k.c, d: r3(2 * k.r), dims }, link: ids => [...(tool === "circle" ? [...tie(ids[0] + ".c", sn[0]), ...onCircle(ids[0], [sn[1]])] : onCircle(ids[0], [sn[0], sn[1]])), ...(typedDim && T.d != null ? [{ type: "diameter", of: [ids[0]], value: T.d }] : [])] };
    }
    case "circle3": {
      if (n === 2) return { paths: [[a, c]] };
      const k = circum(a, q[1], c);
      if (!k) return { paths: [[a, q[1]], [q[1], c]] };
      return { paths: [ring(k.c, k.r)], label: `⌀${L(2 * k.r)}`, shape: { type: "circle", center: k.c, d: r3(2 * k.r), dims: false }, link: ids => onCircle(ids[0], [sn[0], sn[1], sn[2]]) };
    }
    case "polygon": case "polygonf": {
      if (n < 2) return null;
      const r = dist(a, c), th = Math.atan2(c[1] - a[1], c[0] - a[0]), N = o.sides, flats = tool === "polygonf";
      const rv = flats ? r / Math.cos(Math.PI / N) : r, t0 = flats ? th + Math.PI / N : th;
      const v = Array.from({ length: N }, (_, i) => polar(a, rv, t0 + (2 * Math.PI * i) / N));
      const paths = [rectPath(v)], label = flats ? `AF ${L(2 * r)} · ${N}` : `⌀${L(2 * r)} · ${N}`;
      if (r < 1e-6) return { paths };
      const angle = norm180(deg(th + Math.PI / 2 + (flats ? 0 : Math.PI / N)));
      const shape = { type: "polygon", center: a, n: N, angle: r3(angle), dims, ...(flats ? { af: r3(2 * r) } : { d: r3(2 * r) }) };
      return { paths, label, guides: [ring(a, r)], shape, link: ids => [...tie(ids[N] + ".c", sn[0]), ...(typedDim && (T.d != null || T.af != null) && !flats ? [{ type: "diameter", of: [ids[N]], value: T.d }] : [])] };
    }
    case "arc": {
      if (n === 2) return { paths: [[a, c]] };
      const b = q[1], A = arcThrough(a, c, b);
      if (!A) return { paths: [[a, b], [b, c]] };
      const cr = (c[0] - a[0]) * (b[1] - a[1]) - (c[1] - a[1]) * (b[0] - a[0]), [p, e] = cr > 0 ? [".a", ".b"] : [".b", ".a"];
      return { paths: [A.pts], label: `R${L(A.r)}`, shape: { type: "arc", a, b, mid: c }, link: ids => [...tie(ids[0] + p, sn[0]), ...tie(ids[0] + e, sn[1]), ...(sn[2]?.tan ? [{ type: "tangent", of: [ids[0], sn[2].tan] }] : [])] };
    }
    case "tarc": {
      // goes on from the end of a line or an arc in the direction it had there, as in Onshape
      const d = sn[0]?.ref ? leaving(o.ents, sn[0].ref) : null;
      if (!d) return { paths: [[a, c]] };
      const nrm: P = [-d[1], d[0]], ch = sub(c, a), k = ch[0] * nrm[0] + ch[1] * nrm[1], L2 = ch[0] * ch[0] + ch[1] * ch[1];
      if (L2 < 1e-12 || Math.abs(k) < 1e-9 * Math.sqrt(L2)) return { paths: [[a, c]] };
      const ctr = addp(a, mulp(nrm, L2 / (2 * k))), r = L2 / (2 * Math.abs(k)), ccw = k > 0;
      const t0 = Math.atan2(a[1] - ctr[1], a[0] - ctr[0]);
      let t1 = Math.atan2(c[1] - ctr[1], c[0] - ctr[0]);
      if (ccw) while (t1 <= t0) t1 += 2 * Math.PI; else while (t1 >= t0) t1 -= 2 * Math.PI;
      const [s0, e0] = ccw ? [".a", ".b"] : [".b", ".a"], owner = sn[0].ref.split(".")[0];
      return { paths: [arcPts(ctr, r, t0, t1)], label: `R${L(r)}  ${Ag(deg(Math.abs(t1 - t0)))}`, shape: { type: "arc", c: ctr, a: ccw ? a : c, b: ccw ? c : a }, link: ids => [...tie(ids[0] + s0, sn[0]), { type: "tangent", of: [ids[0], owner] }, ...tie(ids[0] + e0, sn[1])] };
    }
    case "arcc": {
      if (n === 2) { const r = dist(a, c); return { paths: [[a, c]], guides: [ring(a, r)], label: `R${L(r)}` }; }
      const s = q[1], r = dist(a, s);
      if (r < 1e-6) return { paths: [] };
      const t0 = Math.atan2(s[1] - a[1], s[0] - a[0]), rel = ((Math.atan2(c[1] - a[1], c[0] - a[0]) - t0 + 3 * Math.PI) % (2 * Math.PI)) - Math.PI, e = polar(a, r, t0 + rel);
      const [pa, pb] = rel >= 0 ? [s, e] : [e, s];
      return { paths: [arcPts(a, r, Math.min(t0, t0 + rel), Math.max(t0, t0 + rel)), [a, s], [a, e]], label: `R${L(r)}  ${Ag(deg(Math.abs(rel)))}`, shape: { type: "arc", c: a, a: pa, b: pb }, link: ids => [...tie(ids[0] + ".c", sn[0]), ...tie(ids[0] + (rel >= 0 ? ".a" : ".b"), sn[1])] };
    }
    case "slot": case "cslot": {
      if (n === 2) return { paths: tool === "slot" ? [[a, c]] : [[mulp(sub(mulp(a, 2), c), 1), c]], label: L(tool === "slot" ? dist(a, c) : 2 * dist(a, c)) };
      const p0 = tool === "slot" ? a : (sub(mulp(a, 2), q[1]) as P), p1 = q[1], r = Math.abs(lineDist(c, p0, p1));
      if (dist(p0, p1) < 1e-6 || r < 1e-6) return { paths: [[p0, p1]] };
      const th = Math.atan2(p1[1] - p0[1], p1[0] - p0[0]);
      const path: P[] = [polar(p0, r, th - Math.PI / 2), ...arcPts(p1, r, th - Math.PI / 2, th + Math.PI / 2, 20), ...arcPts(p0, r, th + Math.PI / 2, th + (3 * Math.PI) / 2, 20)];
      path.push(path[0]);
      return { paths: [path], guides: [[p0, p1]], label: `${L(dist(p0, p1))} × ${L(2 * r)}`, shape: { type: "slot", a: p0, b: p1, w: r3(2 * r), dims }, link: ids => [...(tool === "slot" ? [...tie(ids[3] + ".c", sn[0]), ...tie(ids[1] + ".c", sn[1])] : []), ...(sn[1]?.hv && !dims ? [{ type: sn[1].hv, of: [ids[4]] }] : [])] };
    }
    case "patl": {
      if (n < 2 || !o.sel.length) return null;
      const d = sub(c, a), cnt = o.count;
      if (dist(a, c) < 1e-6) return { paths: [] };
      const paths = o.ents.filter(e => o.sel.includes(e.id)).flatMap(e => e.lines.flatMap((l: P[]) => Array.from({ length: cnt - 1 }, (_, k) => l.map(p => addp(p, mulp(d, k + 1))))));
      return { paths, guides: [[a, c]], label: `${cnt} × ${L(dist(a, c))}`, pattern: { kind: "linear", entities: o.sel, count: cnt, dx: r3(d[0]), dy: r3(d[1]) } };
    }
    case "patc": {
      if (!o.sel.length) return null;
      const cnt = o.count, sweep = T.sweep ?? 360, full = Math.abs(Math.abs(sweep) - 360) < 1e-9, step = rad(full ? sweep / cnt : sweep / (cnt - 1));
      const paths = o.ents.filter(e => o.sel.includes(e.id)).flatMap(e => e.lines.flatMap((l: P[]) => Array.from({ length: cnt - 1 }, (_, k) => { const t = step * (k + 1), cs = Math.cos(t), sn2 = Math.sin(t); return l.map(p => [a[0] + (p[0] - a[0]) * cs - (p[1] - a[1]) * sn2, a[1] + (p[0] - a[0]) * sn2 + (p[1] - a[1]) * cs] as P); })));
      return { paths, label: `${cnt} × ${Ag(sweep)}`, pattern: { kind: "circular", entities: o.sel, count: cnt, angle: sweep, center: sn[0]?.ref } };
    }
  }
  return null;
}
