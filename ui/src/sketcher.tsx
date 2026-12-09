// Sketch mode: an overlay in the plane of the sketch. Geometry lives in the document; every finished shape or
// constraint is one tool call, dragging is solved by the server without touching the document.
import { signal, useSignal, useSignalEffect } from "@preact/signals";
import { useEffect, useRef } from "preact/hooks";
import * as api from "./api";
import { finishSketch, hint, sketchBox, vp } from "./commands";
import { t } from "./i18n";
import * as S from "./store";
import { camTick } from "./viewport";
import { addp, alongTangent, arcStartDir, AXIS_X, angleBetween, angleSector, arcPts, build, DRAW, deg, dist, eff, fieldsOf, leaving, liveOf, meetRays, midOf, mulp, NEED, nearAxis, polar, r3, type P, type Ray, splinePath, stepAngle, sub, TANGENT_TOL, tangentArcMid, type Typed, unit, fmtUnits } from "./sketchmath";
import * as U from "./units";

export const skSel = signal<string[]>([]);
const live = signal<any>(null); // solved state while dragging
const boxSel = signal<{ a: [number, number]; b: [number, number] } | null>(null); // a selection box, in pixels of the view
const pts = signal<P[]>([]); // clicks of the running tool
const snaps = signal<any[]>([]);
const cur = signal<{ p: P; snap: any } | null>(null);
const editing = signal<{ id: string | null; x: number; y: number; make?: any; value: string; dim?: "length" | "angle" } | null>(null);
/** Numbers typed while a shape is drawn: field -> text, and which field the next digit goes to. */
const typed = signal<{ v: Record<string, string>; i: number }>({ v: {}, i: 0 });
const polySides = signal(6), patCount = signal(3), ringCount = signal(6), keepCorner = signal(false);
/** the constraint with a problem under the pointer: its whole group lights up, the one to remove stands out */
const conHover = signal<string | null>(null);
/** constraints that depend on the given one (the solver's groups) and which of them it suggests removing */
function linked(v: any, id: string) {
  const ids = new Set<string>([id]);
  for (const g of (v.groups ?? []) as string[][]) if (g.includes(id)) g.forEach(x => ids.add(x));
  return { ids, pick: new Set<string>(((v.suggest ?? []) as string[]).filter(x => ids.has(x))) };
}
/** A dimension that is being dragged to a new place. */
const dimDrag = signal<{ id: string; at: P } | null>(null);

const view = () => live.value ?? (S.sketching.value && (S.override.value?.state?.sketches ?? S.comp.value?.sketches)?.[S.sketching.value.id]);
const frame = () => (S.override.value?.state?.sketches ?? S.comp.value?.sketches)?.[S.sketching.value!.id]?.frame;
const R = (p: P): P => [r3(p[0]), r3(p[1])];
/** Which unit a field typed while drawing is in: counts have none. */
const dimOf = (k: string): U.Dim | null => (k === "n" || k === "count" ? null : k === "ang" ? "angle" : "length");
const nums = (): Typed => Object.fromEntries(Object.entries(typed.value.v).map(([k, s]) => [k, s === "" || s === "-" || s === "." || isNaN(+s) ? undefined : dimOf(k) ? U.fromUnit(s, dimOf(k)!)! : +s]));
/** A size of the sketch in the document's units, as its labels show it. */
const lenTxt = (v: number) => String(+U.toUnit(v).toFixed(U.decimals()));
const angTxt = (v: number) => String(+U.toUnit(v, "angle").toFixed(U.decimals())) + (U.angUnit() === "deg" ? "°" : " rad");
fmtUnits.len = lenTxt;
fmtUnits.ang = angTxt;
const sidesNow = () => { const n = nums().n; return n != null && n >= 3 && n <= 64 ? Math.round(n) : polySides.value; };
const countNow = (tool: string) => { const n = nums().count; return n != null && n >= 2 && n <= 200 ? Math.round(n) : tool === "patl" ? patCount.value : ringCount.value; };
const noTyping = () => { typed.value = { v: {}, i: 0 }; };

export async function edit(args: any, label?: string, quiet = false) {
  const r = await S.run("sketch_edit", { sketch: S.sketching.value!.id, label, ...args }, quiet);
  await S.refresh();
  await syncOverride();
  live.value = null;
  return r;
}
/** A sketch before the end of the history is shown from the model as it was there: fetch that again after a change. */
let syncing: Promise<void> | null = null;
export function syncOverride(): Promise<void> {
  const k = S.sketching.peek(), o = S.override.peek(), c = S.comp.peek();
  if (!k || !o || !c) return Promise.resolve();
  const p = (async () => {
    try {
      const r = await api.post("/api/state_at", { doc: S.docId.value, component: c.id, feature: k.id, before: false });
      if (S.sketching.peek()?.id === k.id && S.override.peek()) S.override.value = { comp: c.id, state: r };
    } catch { /* the sketch went away meanwhile */ }
  })();
  syncing = p;
  return p.finally(() => { if (syncing === p) syncing = null; });
}

/** Constraint tools: how many picks they need, and whether they take curves rather than points. As in Onshape,
 * a constraint applies at once to what is selected, or the tool stays on and applies each time enough is picked. */
const CONS: Record<string, { n: number; curves?: boolean; hint: string }> = {
  coincident: { n: 2, hint: "Pick two points, or a point and a curve" },
  hv: { n: 1, hint: "Pick a line or two points" },
  parallel: { n: 2, curves: true, hint: "Pick two lines" },
  perpendicular: { n: 2, curves: true, hint: "Pick two lines" },
  collinear: { n: 2, curves: true, hint: "Pick two lines" },
  tangent: { n: 2, curves: true, hint: "Pick a line or arc and a circle or arc" },
  equal: { n: 2, curves: true, hint: "Pick two lines, or two circles or arcs" },
  concentric: { n: 2, curves: true, hint: "Pick two circles or arcs" },
  midpoint: { n: 2, hint: "Pick a point and a line" },
  symmetric: { n: 3, hint: "Pick two points or curves, then the line of symmetry" },
  fix: { n: 1, hint: "Pick what to fix" },
  block: { n: 1, curves: true, hint: "Pick what to block: it keeps its place and size, and moves only with its shape" },
};
export const isConstraintTool = (tool: string) => tool in CONS;
const HINTS: Record<string, string[]> = {
  line: ["Pick the first point", "Pick the next point, Esc to stop"], rect: ["Pick the first corner", "Pick the opposite corner"], crect: ["Pick the centre", "Pick a corner"],
  rect3: ["Pick the first corner", "Pick the second corner of the side", "Pick the width"], circle: ["Pick the centre", "Pick a point on it"], circle2: ["Pick one end of the diameter", "Pick the other end"],
  circle3: ["Pick the first point", "Pick the second point", "Pick the third point"], arc: ["Pick the first point", "Pick the end", "Pick a point in between"], tarc: ["Pick the end of a line or arc", "Pick where the arc ends"], arcc: ["Pick the centre", "Pick the start", "Pick the end"],
  polygon: ["Pick the centre", "Pick a corner: the mouse turns the polygon"], polygonf: ["Pick the centre", "Pick the middle of a side: the mouse turns the polygon"],
  slot: ["Pick the first centre", "Pick the second centre", "Pick the width"], cslot: ["Pick the centre", "Pick an end", "Pick the width"], spline: ["Pick the first point", "Click on, Enter or double-click to finish"],
  spoint: ["Pick where it goes"], text: ["Pick where it goes"], sfillet: ["Pick two lines that share a corner"], schamfer: ["Pick two lines that share a corner"], extend: ["Click a line near the end to lengthen"],
  trim: ["Click the piece to remove"], ssplit: ["Click a line, arc or circle where to split it"], srotate: ["Click the centre to rotate about"], sscale: ["Click the centre to scale from"], project: ["Pick an edge of the model"], sintersect: ["Pick the body to cut with the sketch plane"], dimension: ["Select geometry to dimension"],
  patl: ["Pick where the row starts", "Pick the distance between copies, Enter to repeat"], patc: ["Pick the centre: a point or the origin", "Click or press Enter to repeat"],
};
function stageHint(tool: string, n: number) {
  const h = HINTS[tool]?.[Math.min(n, (HINTS[tool]?.length ?? 1) - 1)];
  const f = fieldsOf(tool, n).length;
  return h ? t(h) + (f > 1 ? "  ·  " + t("type a size, Tab for the next") : f ? "  ·  " + t("type a size") : "") : "";
}
export function setTool(tool: string) {
  if (tool.startsWith("pat") && !entsOf(skSel.value).length) { S.toast(t("Select what to repeat, then choose the pattern")); tool = "select"; }
  S.sketching.value = { ...S.sketching.value!, tool };
  pts.value = []; snaps.value = []; boxSel.value = null; noTyping();
  if (CONS[tool]) { hint.value = t(CONS[tool].hint); return; } // what is selected stays: it is the first pick
  hint.value = stageHint(tool, 0);
  if (tool !== "select" && !tool.startsWith("pat") && tool !== "srotate" && tool !== "sscale") skSel.value = [];
}

/** Applies a constraint to what is selected. */
export async function constrain(type: string) {
  const s = skSel.value.filter(x => !view()?.constraints.some((c: any) => c.id === x)), v = view();
  if (!v) return;
  skSel.value = s;
  if (!enough(v, type, s)) { setTool(type); return; }
  const c = constraintsFor(v, type, s);
  if (!c.length) return;
  if (await edit({ constrain: c }, t(type))) skSel.value = [];
}
/** Whether the picks make a whole constraint of this type. */
function enough(v: any, type: string, s: string[]): boolean {
  const e = (id: string) => v.entities.find((x: any) => x.id === id), isLine = (r: string) => r === "x" || r === "y" || e(r)?.type === "line";
  const pt = (r: string) => r === "o" || r.includes(".") || e(r)?.type === "point";
  if (type === "hv") return (s.length === 1 && isLine(s[0])) || (s.length >= 2 && (s.every(pt) || s.every(isLine)));
  if (type === "midpoint") return s.some(pt) && s.some(x => isLine(x));
  if (type === "symmetric") return s.length >= 3 && isLine(s[s.length - 1]);
  return s.length >= (CONS[type]?.n ?? 1);
}
function constraintsFor(v: any, type: string, s: string[]): any[] {
  const e = (id: string) => v.entities.find((x: any) => x.id === id);
  const isPt = (r: string) => r === "o" || r.includes(".") || e(r)?.type === "point";
  let c: any[];
  if (type === "hv") {
    c = s.length === 2 && s.every(isPt) ? [{ ...hv(v, s), of: s }] : s.filter(x => e(x)?.type === "line").map(x => { const p = e(x).points; return { type: Math.abs(p.a[0] - p.b[0]) > Math.abs(p.a[1] - p.b[1]) ? "horizontal" : "vertical", of: [x] }; });
  } else if (type === "fix") c = [{ type, of: s }];
  else if (type === "block") c = [{ type, of: [...new Set(s.filter(x => x !== "o" && x !== "x" && x !== "y").map(x => x.split(".")[0]))] }];
  else if (type === "symmetric") c = [{ type, of: s.slice(0, 3) }];
  else if (type === "midpoint") { const p = s.find(isPt)!, l = s.find(x => x !== p)!; c = [{ type, of: [p, l] }]; }
  else c = type === "equal" || type === "parallel" || type === "perpendicular" || type === "collinear" ? [{ type, of: s }] : s.length > 2 ? s.slice(1).map(x => ({ type, of: [s[0], x] })) : [{ type, of: s }];
  return c;
}
/** The shape (slot, polygon, rectangle) that an entity or one of its points belongs to. */
const groupOf = (v: any, r?: string | null): string | null => (r ? v?.entities.find((x: any) => x.id === r.split(".")[0])?.group?.id ?? null : null);
const groupEnts = (v: any, g: string): string[] => v.entities.filter((x: any) => x.group?.id === g).map((x: any) => x.id);
const ptOf = (v: any, r: string): P => { if (r === "o") return [0, 0]; const [id, k] = r.split("."); const e = v.entities.find((x: any) => x.id === id); return e?.points[k ?? "p"] ?? e?.points.c ?? [0, 0]; };
const hv = (v: any, s: string[]) => { const a = ptOf(v, s[0]), b = ptOf(v, s[1]); return { type: Math.abs(a[0] - b[0]) > Math.abs(a[1] - b[1]) ? "horizontal" : "vertical" }; };

/** Dimension that fits the selection best. `at` is where the pointer is: it decides which way to measure. */
function dimensionFor(v: any, s: string[], at: P): any | null {
  const e = (id: string) => v.entities.find((x: any) => x.id === id);
  const isPt = (r: string) => r === "o" || r.includes(".") || e(r)?.type === "point";
  if (s.length === 1) {
    const x = e(s[0]);
    if (x?.type === "line") return smart("distance", s, x.points.a, x.points.b, at);
    if (x?.type === "circle") return { type: "diameter", of: s, value: r3(2 * radius(x)) };
    if (x?.type === "arc") return { type: "radius", of: s, value: r3(radius(x)) };
    return null;
  }
  if (s.length === 2) {
    const [a, b] = s.map(e);
    if (s.every(isPt)) return smart("distance", s, ptOf(v, s[0]), ptOf(v, s[1]), at);
    if (a?.type === "line" && b?.type === "line") {
      const u = dir(a), w = dir(b), cr = Math.abs(u[0] * w[1] - u[1] * w[0]);
      if (cr < 0.01) return { type: "distance", of: s, value: r3(side(b.points.a, a)) };
      const sec = angleSector({ p: a.points.a, d: u }, { p: b.points.a, d: w }, at);
      return { type: "angle", of: s, value: r3(sec ? sec.deg : (Math.acos(Math.max(-1, Math.min(1, Math.abs(u[0] * w[0] + u[1] * w[1])))) * 180) / Math.PI) };
    }
    const l = a?.type === "line" ? a : b?.type === "line" ? b : null, o = l === a ? s[1] : s[0];
    if (l) return { type: "distance", of: [isPt(o) ? o : o + ".c", l.id], value: r3(side(ptOf(v, isPt(o) ? o : o + ".c"), l)) };
    const q = s.map(x => (isPt(x) ? x : x + ".c"));
    return smart("distance", q, ptOf(v, q[0]), ptOf(v, q[1]), at);
  }
  return null;
}
function smart(type: string, of: string[], a: P, b: P, at: P) {
  // beside the pair: vertical distance; above or below: horizontal; otherwise along the line
  const x0 = Math.min(a[0], b[0]), x1 = Math.max(a[0], b[0]), y0 = Math.min(a[1], b[1]), y1 = Math.max(a[1], b[1]), slant = x1 - x0 > 1e-6 && y1 - y0 > 1e-6;
  if (slant && (at[0] < x0 || at[0] > x1) && at[1] > y0 && at[1] < y1) return { type: "distance_y", of, value: r3(y1 - y0) };
  if (slant && (at[1] < y0 || at[1] > y1) && at[0] > x0 && at[0] < x1) return { type: "distance_x", of, value: r3(x1 - x0) };
  return { type, of, value: r3(dist(a, b)) };
}
const radius = (e: any) => { const l = e.lines[0], c = e.points.c; return dist(l[0], c); };
const dir = (l: any): P => { const a = l.points.a, b = l.points.b, d = dist(a, b) || 1; return [(b[0] - a[0]) / d, (b[1] - a[1]) / d]; };
const side = (p: P, l: any) => { const u = dir(l), a = l.points.a; return Math.abs(u[0] * (p[1] - a[1]) - u[1] * (p[0] - a[0])); };

function segDist(p: P, a: P, b: P): [number, P] {
  const d: P = [b[0] - a[0], b[1] - a[1]], l = d[0] * d[0] + d[1] * d[1];
  const k = l ? Math.max(0, Math.min(1, ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l)) : 0, q: P = [a[0] + d[0] * k, a[1] + d[1] * k];
  return [dist(p, q), q];
}

/** A pole of a B-spline (`e5.p0`, ...): shown and picked only while the spline or one of its poles is selected (decisions/0048). */
const isPole = (e: any, k: string) => e.type === "bspline" && /^p\d+$/.test(k);
const polesShown = (e: any) => e.type === "bspline" && skSel.value.some(r => r === e.id || r.startsWith(`${e.id}.p`));
/** The poles of a B-spline in their order. */
const polesOf = (e: any): P[] => Object.keys(e.points).filter(k => isPole(e, k)).sort((a, b) => +a.slice(1) - +b.slice(1)).map(k => e.points[k]);

/** Nearest thing to the pointer: a point first (with `mids`, also the middle of a line or an arc), then a curve. */
function near(p: P, tol: number, skip?: string, curves = false, mids = false): any {
  const v = view();
  let best: any = null;
  const take = (d: number, o: any) => { if (d < tol && (!best || d < best.d)) best = { d, ...o }; };
  if (!curves) take(dist(p, [0, 0]), { ref: "o", p: [0, 0], pt: true });
  if (!curves) for (const e of v.entities) for (const [k, q] of Object.entries(e.points) as [string, P][]) {
    const ref = e.type === "point" ? e.id : `${e.id}.${k}`;
    if (ref !== skip && !(e.type === "spline" && (k === "a" || k === "b")) && !(isPole(e, k) && !polesShown(e)) && k !== "at" && k !== "m") take(dist(p, q), { ref, p: q, pt: true });
  }
  if (mids && !curves) for (const e of v.entities) { const m = midOf(e); if (m && e.id !== skip?.split(".")[0]) take(dist(p, m), { ref: e.id, p: m, mid: e.type }); }
  if (best) return best;
  for (const e of v.entities) for (const l of e.lines) for (let i = 0; i + 1 < l.length; i++) {
    if (skip && e.id === skip.split(".")[0]) continue;
    const [d, q] = segDist(p, l[i], l[i + 1]);
    take(d, { ref: e.id, p: q, ent: e });
  }
  return best;
}

const rayOf = (l: any): Ray => ({ p: l.points.a, d: dir(l) });
/** The place of the pointer in the plane of the sketch, from an event on the sketch layer. */
function toPlane(e: { clientX: number; clientY: number }, svg: SVGSVGElement): P {
  const r = svg.getBoundingClientRect(), f = frame(), w = vp.value;
  return f && w ? w.onPlane(f, e.clientX - r.left, e.clientY - r.top) ?? [0, 0] : [0, 0];
}

export function SketchLayer() {
  const svg = useRef<SVGSVGElement>(null), down = useRef<any>(null), space = useSignal(false), act = useRef<any>({});
  useEffect(() => {
    const f = frame(), v = vp.value;
    if (!f || !v) return;
    v.gridFrame = f;
    v.lookAt(f, true, sketchBox(v, S.sketching.value!.id));
    setTool(S.sketching.value!.tool);
    return () => { v.gridFrame = { o: [0, 0, 0], x: [1, 0, 0], y: [0, 1, 0], z: [0, 0, 1] }; v.invalidate(); skSel.value = []; live.value = null; pts.value = []; editing.value = null; noTyping(); dimDrag.value = null; hint.value = ""; };
  }, []);
  // any change of the document (undo and redo too, or someone else's work) shows at once, also in an earlier sketch
  const seen = useRef<any>(null);
  useSignalEffect(() => { const d = S.doc.value; if (!down.current) live.value = null; if (seen.current && d !== seen.current && !syncing) syncOverride(); seen.current = d; });
  camTick.value;
  const k = S.sketching.value, v = view(), f = frame(), w = vp.value;
  if (!k || !v || !f || !w) return null;
  const at = (p: P): P => w.project([0, 1, 2].map(i => f.o[i] + f.x[i] * p[0] + f.y[i] * p[1]) as any);
  const tool = k.tool, cons = CONS[tool], draw = !cons && DRAW.includes(tool);
  const xy = (e: MouseEvent): P => { const r = svg.current!.getBoundingClientRect(); return w.onPlane(f, e.clientX - r.left, e.clientY - r.top) ?? [0, 0]; };
  const path = (l: P[]) => l.map((p, i) => { const q = at(p); return (i ? "L" : "M") + q[0].toFixed(1) + " " + q[1].toFixed(1); }).join("");
  const tol = 9 * w.scale;

  /** Where a click would put the next point and what it would be tied to (decisions/0016): an existing point, the
   * middle of a line or an arc, a tangent going on from the end of an arc, a curve, a 15° step with Shift, the axes,
   * the grid. Ctrl or Cmd turns all of them off, Alt the tangent; typed numbers keep the direction snaps out. */
  const snapTo = (e: { clientX: number; clientY: number; metaKey: boolean; ctrlKey: boolean; shiftKey: boolean; altKey: boolean }): { p: P; snap: any } => {
    const p = xy(e as MouseEvent), n = pts.value.length, l = pts.value[n - 1], q = R(p);
    if (e.metaKey || e.ctrlKey) return { p: q, snap: null };
    const s = near(p, tol, undefined, false, !tool.startsWith("pat") && tool !== "tarc");
    if (s?.pt || s?.mid) return { p: s.p, snap: s };
    const typing = Object.entries(nums()).some(([k2, x]) => x != null && k2 !== "n" && k2 !== "count");
    // the first side of a line, a slot or a 3-point rectangle: the ones whose direction a click decides
    const side = l && !typing && (tool === "line" || (n === 1 && (tool === "rect3" || tool === "slot" || tool === "cslot")));
    if (side && e.shiftKey) {
      const a = stepAngle(l, p), hv = tool !== "rect3" && a.hv;
      return { p: R(a.p), snap: { step: a.deg, ...(hv ? { hv } : {}) } };
    }
    if (l && !typing && !e.altKey) {
      const t0 = tangentStart();
      if (t0 && tool === "line" && t0.owner.type === "arc") {
        const at2 = alongTangent(l, t0.d, p);
        if (at2) return { p: R(at2), snap: { tan: t0.owner.id, guide: [l, addp(l, mulp(t0.d, Math.max(dist(l, p), tol * 4)))] } };
      }
      if (t0 && tool === "arc" && n === 2) {
        const dir0 = arcStartDir(pts.value[0], p, pts.value[1]), m = tangentArcMid(pts.value[0], t0.d, pts.value[1]);
        if (dir0 && m && angleBetween(dir0, t0.d) <= TANGENT_TOL) return { p: R(m), snap: { tan: t0.owner.id } };
      }
    }
    if (s) return { p: s.p, snap: s };
    const g = Math.pow(10, Math.floor(Math.log10(w.half / 4))) / 2; // half a grid step
    const round: P = [r3(Math.round(p[0] / g) * g), r3(Math.round(p[1] / g) * g)];
    if (side && tool !== "rect3") {
      const hv = nearAxis(l, p) ?? (Math.abs(p[1] - l[1]) < tol * 0.5 ? "horizontal" : Math.abs(p[0] - l[0]) < tol * 0.5 ? "vertical" : null);
      if (hv === "horizontal") return { p: [round[0], l[1]], snap: { hv } };
      if (hv === "vertical") return { p: [l[0], round[1]], snap: { hv } };
    }
    // a spline follows the pointer smoothly: stepping to a grid would make the whole curve jump
    return { p: tool !== "spline" && dist(round, p) < tol * 0.8 ? round : q, snap: null };
  };
  /** The end of a line or an arc that the shape being drawn starts from, and the direction it leaves there. */
  const tangentStart = () => {
    const r = snaps.value[0]?.ref;
    if (!r || !snaps.value[0]?.pt || !/\.(a|b)$/.test(r)) return null;
    const owner = v.entities.find((x: any) => x.id === r.split(".")[0]), d = owner && (owner.type === "line" || owner.type === "arc") ? leaving(v.entities, r) : null;
    return d ? { owner, d } : null;
  };
  const cst = k.construction ? { construction: true } : {};
  const opts = (alt = false) => ({ sides: sidesNow(), count: countNow(tool), ty: nums(), alt, sel: entsOf(skSel.value), ents: v.entities });
  /** The points of the shape so far with the pointer last: typed numbers decide where that last point lies. */
  const placed = (c: { p: P; snap: any }) => {
    const l = pts.value, p = l.length ? eff(tool, l, c.p, nums()) : c.p;
    return { q: [...l, p], sn: [...snaps.value, p === c.p ? c.snap : null] };
  };

  /** A click, or Enter: the next point, or the finished shape. */
  async function finish(c: { p: P; snap: any }, alt = false) {
    const { q, sn } = placed(c), n = q.length;
    const keep = () => { pts.value = q; snaps.value = sn; noTyping(); hint.value = stageHint(tool, n); };
    const done = async (shape: any, link?: (ids: string[]) => any[]) => {
      pts.value = []; snaps.value = []; noTyping();
      // the shape and what ties it to its neighbours are one change, so that one undo takes back both;
      // $1.n names the n-th entity the shape makes
      const q = link ? link(Array.from({ length: 64 }, (_, i) => `$1.${i + 1}`)) : [], label = t("Draw") + ": " + shape.type, add = [{ ...shape, ...cst }];
      let r = q.length ? await edit({ add, constrain: q }, label, true) : null;
      if (!r) r = await edit({ add }, label);
      return r?.added?.[0] as string[] | undefined;
    };
    const first = () => { hint.value = stageHint(tool, 0); };
    if (tool === "spline") { if (n > 3 && !typed.value.v.x && dist(c.p, pts.value[0]) < tol && pts.value.length > 2) return finishSpline(true); keep(); hint.value = t(HINTS.spline[1]); return; }
    if (tool === "spoint") { await done({ type: "point", p: c.p, dims: false }, ids => (c.snap?.ref ? [{ type: c.snap.mid === "line" ? "midpoint" : "coincident", of: [ids[0], c.snap.ref] }] : [])); return first(); }
    if (tool === "text") { const p = c.p, size = r3(w!.half / 10); S.dialog.value = { kind: "ask", title: t("Text"), label: t("Text"), value: "", ok: async (x: string) => { if (x) await done({ type: "text", text: x, at: p, size }); } }; return; }
    if (n < NEED[tool]) { if (tool === "line" && dist(q[0], q[n - 1]) < 1e-6 && n > 1) return; return keep(); }
    const b = build(tool, q, sn, opts(alt));
    if (b?.pattern) {
      const p = b.pattern;
      if (p.kind === "circular" && !p.center) { S.toast(t("Pick a point or the origin as the centre")); pts.value = []; snaps.value = []; return; }
      if (p.kind === "linear") patCount.value = p.count; else ringCount.value = p.count;
      pts.value = []; snaps.value = []; noTyping();
      if (await edit({ pattern: p }, t("Pattern"))) { skSel.value = []; setTool("select"); }
      return;
    }
    if (!b?.shape) return;
    if (tool === "polygon" || tool === "polygonf") polySides.value = opts().sides;
    const ids = await done(b.shape, b.link);
    if (tool === "line") {
      // lines go on from where the last one ended, unless that was an existing point
      if (ids && !sn[n - 1]?.pt) { pts.value = [q[n - 1]]; snaps.value = [{ ref: ids[0] + ".b", pt: true }]; hint.value = stageHint(tool, 1); } else first();
    } else first();
  }
  const finishSpline = async (closed = false) => {
    const l = pts.value.filter((p, i) => !i || dist(p, pts.value[i - 1]) > 1e-9);
    if (l.length < 2) return;
    pts.value = []; snaps.value = []; noTyping();
    const cl = closed || (dist(l[0], l[l.length - 1]) < tol && l.length > 3);
    await edit({ add: [{ type: "spline", pts: cl && dist(l[0], l[l.length - 1]) < tol ? l.slice(0, -1) : l, closed: cl, ...cst }] }, t("Spline"));
    hint.value = stageHint("spline", 0);
  };
  act.current = { finish, finishSpline, cur: () => cur.value };

  async function askDim(d: any, p: P) {
    const q = at(p);
    editing.value = { id: null, x: q[0], y: q[1], make: { ...d, at: R(p) }, dim: d.type === "angle" ? "angle" : "length", value: d.value == null ? "" : String(+U.toUnit(d.value, d.type === "angle" ? "angle" : "length").toFixed(Math.max(U.decimals(), 3))) };
  }
  const pickAt = (e: MouseEvent) => (cons?.curves ? near(xy(e), tol, undefined, true) : near(xy(e), tol));

  function onDown(e: PointerEvent) {
    if (e.button !== 0 || e.altKey && tool === "select") return; // the view turns
    e.stopPropagation();
    editing.value = null;
    (e.currentTarget as Element).setPointerCapture(e.pointerId);
    const s = pickAt(e), r = svg.current!.getBoundingClientRect();
    busyDrag.current.store = undefined; busyDrag.current.gAt = xy(e);
    down.current = { x: e.clientX, y: e.clientY, s, moved: false, p: xy(e), px: [e.clientX - r.left, e.clientY - r.top], box: (tool === "select" || cons) && (!s || s.ref === "o") };
  }
  function onMove(e: PointerEvent) {
    const d = down.current;
    if (d?.box) {
      if (!d.moved && Math.hypot(e.clientX - d.x, e.clientY - d.y) < 4) return;
      d.moved = true;
      const r = svg.current!.getBoundingClientRect();
      boxSel.value = { a: d.px, b: [e.clientX - r.left, e.clientY - r.top] };
      return;
    }
    if (d && tool === "select" && d.s && d.s.ref !== "o") {
      if (!d.moved && Math.hypot(e.clientX - d.x, e.clientY - d.y) < 4) return;
      d.moved = true;
      // as in Onshape: a point goes where the pointer is, a line slides sideways, the edge of a circle or an arc
      // changes its size; everything tied to them follows, solved again at every move
      let ref = d.s.ref, off: P = [0, 0];
      if (!d.s.pt && d.s.ent?.group?.id && !d.s.ent.construction) {
        // the outline of a slot, a polygon or a rectangle: the whole shape goes with the pointer, unchanged
        ref = "g:" + d.s.ent.group.id;
        const p = xy(e), to = R(p);
        drag(ref, to);
        d.last = { ref, to, from: d.p };
        return;
      }
      if (!d.s.pt) {
        const en = d.s.ent;
        if (en.type === "line" || en.type === "circle" || en.type === "arc") ref = en.id;
        else { ref = en.type === "ellipse" ? en.id + ".c" : en.type === "text" ? en.id + ".at" : en.points.a ? en.id + ".a" : null; if (!ref) return; off = [ptOf(v, ref)[0] - d.p[0], ptOf(v, ref)[1] - d.p[1]]; }
      }
      d.off ??= off;
      const p = xy(e), to = R([p[0] + d.off[0], p[1] + d.off[1]]);
      drag(ref, to);
      d.last = { ref, to };
      return;
    }
    cur.value = draw ? snapTo(e) : { p: xy(e), snap: pickAt(e) };
    if (tool === "project") S.hover.value = modelEdge(e);
    if (tool === "sintersect") S.hover.value = modelEdge(e, x => x === "face" || x === "body");
  }
  const modelEdge = (e: MouseEvent, ok: (x: string) => boolean = x => x === "edge" || x === "vertex") => { const r = svg.current!.getBoundingClientRect(); return w.pick(e.clientX - r.left, e.clientY - r.top, ok); };
  async function onUp(e: PointerEvent) {
    const d = down.current;
    down.current = null;
    if (!d) return;
    if (d.box && d.moved) { const b = boxSel.value; boxSel.value = null; if (b) selectInBox(b, e.shiftKey || e.metaKey || e.ctrlKey); return; }
    if (d.moved) { if (d.last) await dropDrag(d.last); return; }
    if (Math.hypot(e.clientX - d.x, e.clientY - d.y) > 5) return;
    if (draw) return finish(snapTo(e), e.altKey);
    const s = d.s, p = xy(e);
    if (tool === "select") { skSel.value = !s ? [] : e.shiftKey || e.metaKey || skSel.value.length ? (skSel.value.includes(s.ref) ? skSel.value.filter(x => x !== s.ref) : [...skSel.value, s.ref]) : [s.ref]; return; }
    if (cons) {
      if (!s) { skSel.value = []; return; }
      const l = skSel.value.includes(s.ref) ? skSel.value.filter(x => x !== s.ref) : [...skSel.value, s.ref];
      skSel.value = l;
      if (enough(v, tool, l)) {
        const c = constraintsFor(v, tool, l);
        skSel.value = [];
        if (c.length) await edit({ constrain: c }, t(tool));
      }
      return;
    }
    if (tool === "dimension") {
      const sel = skSel.value, first = sel.length ? v.entities.find((x: any) => x.id === sel[0].split(".")[0]) : null;
      // another thing than the one already chosen (or its own ends) is the second half of the dimension
      const more = s && !sel.includes(s.ref) && sel.length < 2 && (!sel.length || !first || first.type === "point" || sel[0].includes(".") || !(s.ref === first.id || s.ref.split(".")[0] === first.id));
      if (more) { skSel.value = [...sel, s.ref]; hint.value = t("Move to where it goes, click to place"); return; }
      const dm = dimensionFor(v, sel, p);
      if (dm) await askDim(dm, p); else if (!s) skSel.value = [];
      return;
    }
    if (tool === "sfillet") {
      if (!s?.ent || s.ent.type !== "line") return;
      const l = [...skSel.value.filter(x => x !== s.ref), s.ref];
      if (l.length < 2) { skSel.value = l; return; }
      skSel.value = [];
      // a dialog of our own: the native window has no prompt()
      S.dialog.value = { kind: "ask", title: t("Fillet"), label: t("Radius"), value: "3", check: t("Keep corner"), checked: keepCorner.value, ok: (r: string, k: boolean) => { keepCorner.value = k; return r && edit({ fillet: [{ lines: l, r: isNaN(+r) ? r : +r, ...(k ? { keep_corner: true } : {}) }] }, t("Fillet")); } };
      return;
    }
    if (tool === "schamfer") {
      if (!s?.ent || s.ent.type !== "line") return;
      const l = [...skSel.value.filter(x => x !== s.ref), s.ref];
      if (l.length < 2) { skSel.value = l; return; }
      skSel.value = [];
      S.dialog.value = { kind: "ask", title: t("Chamfer"), label: t("Distance"), value: "2", ok: (d: string) => d && edit({ chamfer: [{ lines: l, d: isNaN(+d) ? d : +d }] }, t("Chamfer")) };
      return;
    }
    if (tool === "extend" && s?.ent) { await edit({ extend: { entity: s.ref, at: R(p) } }, t("Extend")); return; }
    if (tool === "project") { const m = modelEdge(e); S.hover.value = null; if (m) await edit({ add: [{ type: "ref", ref: S.asRef(m), construction: false }] }, t("Project")); return; }
    if (tool === "sintersect") { const m = modelEdge(e, x => x === "face" || x === "body"); S.hover.value = null; if (m) await edit({ add: [{ type: "ref", ref: m.body ?? S.asRef(m), mode: "intersection" }] }, t("Intersection with body")); return; }
    if (tool === "trim" && s?.ent) await edit({ trim: { entity: s.ref, at: R(p) } }, t("Trim"));
    if (tool === "ssplit" && s?.ent) { if (["line", "arc", "circle"].includes(s.ent.type)) await edit({ split: { entity: s.ent.id, at: R(p) } }, t("Split")); return; }
    if (tool === "srotate" || tool === "sscale") {
      // the centre: a point under the pointer, or the place clicked; then the angle or factor from the keyboard
      const l = entsOf(skSel.value), center = s && (s.ref.includes(".") || s.ref === "o" || s.ent?.type === "point") ? s.ref : R(p), rot = tool === "srotate";
      if (!l.length) { setTool("select"); return; }
      S.dialog.value = { kind: "ask", title: t(rot ? "Rotate" : "Scale"), label: t(rot ? "Angle" : "Factor"), value: rot ? "90" : "2", check: t("Copy"), checked: false, ok: async (x: string, copy: boolean) => {
        if (!x) return;
        const n = isNaN(+x) ? x : +x;
        if (await edit({ [rot ? "rotate" : "scale"]: { entities: l, center, [rot ? "angle" : "factor"]: n, ...(copy ? { copy: true } : {}) } }, t(rot ? "Rotate" : "Scale"))) { skSel.value = []; setTool("select"); }
      } };
    }
  }
  /** What is selected by a box: dragged to the right, what lies wholly inside; to the left, whatever it touches. */
  function selectInBox(b: { a: [number, number]; b: [number, number] }, add: boolean) {
    const [x0, x1, y0, y1] = [Math.min(b.a[0], b.b[0]), Math.max(b.a[0], b.b[0]), Math.min(b.a[1], b.b[1]), Math.max(b.a[1], b.b[1])], window = b.b[0] >= b.a[0];
    const ins = (q: P) => { const s = at(q); return s[0] >= x0 && s[0] <= x1 && s[1] >= y0 && s[1] <= y1; };
    const cut = (p: P, q: P) => {
      const a = at(p), c = at(q);
      if (ins(p) || ins(q)) return true;
      // a segment through the box crosses one of its sides
      const hit = (p1: number[], p2: number[], q1: number[], q2: number[]) => { const d = (p2[0] - p1[0]) * (q2[1] - q1[1]) - (p2[1] - p1[1]) * (q2[0] - q1[0]); if (!d) return false; const u = ((q1[0] - p1[0]) * (q2[1] - q1[1]) - (q1[1] - p1[1]) * (q2[0] - q1[0])) / d, w = ((q1[0] - p1[0]) * (p2[1] - p1[1]) - (q1[1] - p1[1]) * (p2[0] - p1[0])) / d; return u >= 0 && u <= 1 && w >= 0 && w <= 1; };
      const sides = [[[x0, y0], [x1, y0]], [[x1, y0], [x1, y1]], [[x1, y1], [x0, y1]], [[x0, y1], [x0, y0]]];
      return sides.some(([m, n]) => hit(a, c, m, n));
    };
    const got: string[] = [];
    for (const e of v.entities) {
      const lines: P[][] = e.lines.length ? e.lines : Object.values(e.points).map(q => [q as P]);
      const ok = window ? lines.every(l => l.every(ins)) : lines.some(l => (l.length === 1 ? ins(l[0]) : l.some((q, i) => i > 0 && cut(l[i - 1], q))));
      if (ok) got.push(e.id);
    }
    skSel.value = add ? [...skSel.value, ...got.filter(x => !skSel.value.includes(x))] : got;
    if (cons && enough(v, tool, skSel.value)) { const c = constraintsFor(v, tool, skSel.value); skSel.value = []; if (c.length) edit({ constrain: c }, t(tool)); }
  }

  /** The end of a drag keeps what was shown: the last solved positions are written, so nothing jumps. */
  async function dropDrag(last: { ref: string; to: P; from?: P }) {
    const b = busyDrag.current;
    while (b.on) await new Promise(r => setTimeout(r, 15));
    const ft = S.comp.value!.features.find(x => x.id === k!.id)!, old = Object.fromEntries(ft.entities ?? []), got = b.store as Record<string, any> | undefined;
    b.store = undefined;
    const set: Record<string, any> = {};
    if (got) for (const [id, x] of Object.entries(got)) { if (!old[id]) continue; const ch: any = {}; for (const [f, val] of Object.entries(x)) if (JSON.stringify(old[id][f]) !== JSON.stringify(val)) ch[f] = val; if (Object.keys(ch).length) set[id] = ch; }
    if (Object.keys(set).length && (await edit({ set }, t("Move"), true))) return;
    const to = last.from && last.ref.startsWith("g:") ? R([last.to[0] - last.from[0], last.to[1] - last.from[1]]) : last.to;
    await edit({ drag: { point: last.ref, to } }, t("Move"));
  }
  const busyDrag = useRef<any>({});
  function drag(ref: string, to: P) {
    const b = busyDrag.current;
    b.next = { ref, to };
    if (b.on) return;
    b.on = true;
    (async () => {
      const ft = S.comp.value!.features.find(x => x.id === k!.id)!;
      let ents = b.store ?? Object.fromEntries(ft.entities ?? []);
      const cns = Object.fromEntries(ft.constraints ?? []);
      while (b.next) {
        const n = b.next; b.next = null;
        // a whole shape is moved by how far the pointer went since the positions that are sent
        const g = n.ref.startsWith("g:"), to = g ? R([n.to[0] - b.gAt[0], n.to[1] - b.gAt[1]]) : n.to;
        try { const r = await api.post("/api/solve", { doc: S.docId.value, sketch: k!.id, entities: ents, constraints: cns, drag: { point: n.ref, to } }); if (r.solved) { ents = { ...ents, ...r.store }; b.store = ents; if (g) b.gAt = n.to; } if (r.held) hint.value = t("Blocked: drag its whole shape, or disable the block"); if (down.current) live.value = { ...r, frame: f }; } catch { /* the next move tries again */ }
      }
      b.on = false;
    })();
  }

  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if ((e.target as HTMLElement).matches?.("input, textarea, select")) return;
      if (S.menu.value) return;
      const tl = S.sketching.value!.tool, fl = fieldsOf(tl, pts.value.length), plain = !e.metaKey && !e.ctrlKey && !e.altKey;
      if (e.key === "Escape") {
        if (typed.value.v && Object.keys(typed.value.v).length) noTyping();
        else if (pts.value.length) { pts.value = []; snaps.value = []; setTool(S.sketching.value!.tool); }
        else if (tl === "dimension" && skSel.value.length) skSel.value = [];
        else if (S.sketching.value!.tool !== "select") setTool("select"); else if (skSel.value.length) skSel.value = []; else finishSketch();
        e.stopPropagation(); return;
      }
      if (fl.length && plain && tl !== "spline") {
        const ty = typed.value, i = Math.min(ty.i, fl.length - 1), name = fl[i][0];
        if (/^[0-9.\-]$/.test(e.key)) { typed.value = { ...ty, i, v: { ...ty.v, [name]: (ty.v[name] ?? "") + e.key } }; e.preventDefault(); e.stopPropagation(); return; }
        if (e.key === "Backspace" && ty.v[name] != null) { const s = ty.v[name].slice(0, -1), v2 = { ...ty.v }; if (s) v2[name] = s; else delete v2[name]; typed.value = { ...ty, v: v2 }; e.preventDefault(); e.stopPropagation(); return; }
        if (e.key === "Tab") { typed.value = { ...ty, i: (i + (e.shiftKey ? -1 : 1) + fl.length) % fl.length }; e.preventDefault(); e.stopPropagation(); return; }
        if (e.key === "Enter" && act.current.cur()) { act.current.finish(act.current.cur()); e.preventDefault(); e.stopPropagation(); return; }
        if ((e.key === "ArrowUp" || e.key === "ArrowDown") && fl.some(x => x[0] === "n" || x[0] === "count")) {
          const d = e.key === "ArrowUp" ? 1 : -1, v2 = { ...ty.v };
          delete v2.n; delete v2.count;
          if (tl.startsWith("polygon")) polySides.value = Math.max(3, Math.min(64, sidesNow() + d));
          else if (tl === "patl") patCount.value = Math.max(2, Math.min(200, countNow(tl) + d)); else ringCount.value = Math.max(2, Math.min(200, countNow(tl) + d));
          typed.value = { ...ty, v: v2 }; e.preventDefault(); e.stopPropagation(); return;
        }
      }
      if (e.key === "Enter" && pts.value.length && tl === "spline") act.current.finishSpline();
      else if (e.key === "Enter" && pts.value.length && DRAW.includes(tl) && act.current.cur()) act.current.finish(act.current.cur());
      else if ((e.key === "Delete" || e.key === "Backspace") && skSel.value.length) { const l = skSel.value.map(x => x.split(".")[0]); skSel.value = []; edit({ remove: [...new Set(l)].filter(x => x !== "o") }, t("Delete")); e.stopPropagation(); }
      else if (e.key === "x" && !e.metaKey) toggleConstruction();
    };
    addEventListener("keydown", key, true);
    return () => removeEventListener("keydown", key, true);
  }, []);

  // ---- drawing
  // selected and hovered things must stand out from everything else: their own colours (not shared with construction
  // lines), thicker strokes and a soft halo underneath
  const C = { def: "var(--text)", free: "var(--blue)", cst: "#8f98a8", ext: "#9a5fd0", sel: "#ff8a1f", hov: "#5aa9ff" };
  const hovRef = tool !== "select" && draw ? null : cur.value?.snap?.ref;
  // pointing at the outline of a slot or a polygon shows the whole shape: dragging it moves it as one
  const hovGroup = tool === "select" && cur.value?.snap && !cur.value.snap.pt && !cur.value.snap.ent?.construction ? groupOf(v, hovRef) : null;
  const isHov = (e: any) => hovRef === e.id || (hovGroup != null && e.group?.id === hovGroup);
  const rub = () => {
    const c = cur.value;
    if (!c || !draw) return null;
    const { q, sn } = placed(c), end = q[q.length - 1], n = pts.value.length, o = opts();
    const b = tool === "spline" ? { paths: [splinePath(q, false)], label: "" } : build(tool, q, sn, o), p = at(end);
    const fl = fieldsOf(tool, n), lv = fl.length ? liveOf(tool, q, o.sides, o.count) : {};
    const last = sn[sn.length - 1], hasSnap = last?.ref, cue = snapCue(last);
    return {
      svg: (
        <g>
          {b?.guides?.map(g => <path d={path(g)} fill="none" stroke={C.sel} stroke-width="1" stroke-opacity=".55" stroke-dasharray="5 4" />)}
          {b?.paths.map(d => <path d={path(d)} fill="none" stroke={C.sel} stroke-width="1.8" stroke-linejoin="round" />)}
          {pts.value.map(a => { const z = at(a); return <circle cx={z[0]} cy={z[1]} r="3" fill={C.sel} />; })}
          {last?.guide && <path d={path(last.guide)} fill="none" stroke={C.sel} stroke-width="1" stroke-opacity=".55" stroke-dasharray="5 4" />}
          {last?.mid ? <path d={`M${p[0]} ${p[1] - 6.5}L${p[0] + 6} ${p[1] + 4}L${p[0] - 6} ${p[1] + 4}Z`} fill="none" stroke={C.sel} stroke-width="1.5" />
            : hasSnap ? <rect x={p[0] - 5} y={p[1] - 5} width="10" height="10" fill="none" stroke={C.sel} stroke-width="1.5" /> : <circle cx={p[0]} cy={p[1]} r="2.5" fill={C.sel} />}
          {cue && <text class="skcue" x={p[0] + 10} y={p[1] + 20} fill={C.sel}><tspan font-weight="700">{cue.glyph}</tspan>{cue.text && " " + cue.text}</text>}
          {!fl.length && b?.label && <text x={p[0] + 12} y={p[1] - 10} fill="var(--text)">{b.label}</text>}
        </g>
      ),
      html: fl.length > 0 && (
        <div class="skfields" style={{ left: p[0] + 16 + "px", top: p[1] + 14 + "px" }}>
          {fl.map(([name, label], i) => { const tv = typed.value.v[name], on = Math.min(typed.value.i, fl.length - 1) === i; return <div class={"skf" + (on ? " on" : "")}><span>{t(label)}</span><b class={tv != null ? "typed" : ""}>{tv ?? (lv[name] != null ? (dimOf(name) ? String(+U.toUnit(lv[name], dimOf(name)!).toFixed(U.decimals())) : String(lv[name])) : "")}{on && <i />}</b></div>; })}
        </div>
      ),
    };
  };
  const o = at([0, 0]), ax = at([w.half * 4, 0]), ay = at([0, w.half * 4]);
  // the dimension that the pointer carries until it is put down
  // where the labels were put: the model does not recompute for it, so the places are read from what is stored
  const places = new Map<string, P>(((S.comp.value?.features.find(x => x.id === k.id) as any)?.constraints ?? []).filter((x: any) => x[1]?.at).map((x: any) => [x[0], x[1].at]));
  const rubber = rub(), sel = skSel.value, ghost = tool === "dimension" && !editing.value && sel.length && cur.value ? dimensionFor(v, sel, cur.value.p) : null;
  return (
    <>
      <svg class="sk" ref={svg} onPointerDown={onDown} onPointerMove={onMove} onPointerUp={onUp} onDblClick={() => { if (tool === "spline") return finishSpline(); const g = tool === "select" ? groupOf(v, cur.value?.snap?.ref) : null; if (g) skSel.value = groupEnts(v, g); }} style={{ cursor: draw || tool === "dimension" ? "crosshair" : "default" }}>
        <path d={`M${o}L${ax}`} stroke="#cf4a4a" stroke-opacity=".5" /><path d={`M${o}L${ay}`} stroke="#3e9b57" stroke-opacity=".5" />
        {(v.region_mesh ?? []).map((m: any) => m && <path fill="var(--blue)" fill-opacity=".09" d={Array.from({ length: m.i.length / 3 }, (_, n) => path([0, 1, 2].map(q => [m.p[2 * m.i[3 * n + q]], m.p[2 * m.i[3 * n + q] + 1]] as P)) + "Z").join("")} />)}
        {v.entities.map((e: any) => {
          const on = skSel.value.includes(e.id), hv = !on && isHov(e);
          return (on || hv) && e.lines.map((l: P[]) => <path d={path(l)} fill="none" stroke={on ? C.sel : C.hov} stroke-opacity={on ? 0.35 : 0.3} stroke-width={on ? 10 : 8} stroke-linecap="round" stroke-linejoin="round" />);
        })}
        {v.entities.map((e: any) => {
          const on = skSel.value.includes(e.id), hv = isHov(e), c = on ? C.sel : hv ? C.hov : e.external ? C.ext : e.construction ? C.cst : e.fixed ? C.def : C.free;
          return e.lines.map((l: P[]) => <path d={path(l)} fill="none" stroke={c} stroke-width={on ? 3 : hv ? 2.6 : 1.7} stroke-dasharray={e.construction ? "6 4" : undefined} stroke-linecap="round" />);
        })}
        {v.entities.filter(polesShown).map((e: any) => <path d={path(polesOf(e))} fill="none" stroke={C.cst} stroke-width="1.2" stroke-dasharray="4 3" />)}
        {v.entities.flatMap((e: any) => (e.lines.length > 8 ? [] : Object.entries(e.points)).filter(([n]) => n !== "at" && !(e.type === "spline" && (n === "a" || n === "b")) && !(isPole(e, n) && !polesShown(e))).map(([n, p]: any) => { const ref = e.type === "point" ? e.id : `${e.id}.${n}`, q = at(p), on = skSel.value.includes(ref) || (e.type === "point" && skSel.value.includes(e.id)), hv = hovRef === ref; return <g>{(on || hv) && <circle cx={q[0]} cy={q[1]} r={on ? 9 : 8} fill={on ? C.sel : C.hov} fill-opacity=".3" />}<circle cx={q[0]} cy={q[1]} r={on || hv ? 5 : n === "c" ? 2 : 2.8} fill={on ? C.sel : hv ? C.hov : e.fixed ? C.def : C.free} stroke={on ? "var(--pane-solid)" : undefined} stroke-width="1.2" /></g>; }))}
        {(v.analysis?.open ?? []).map((e: any) => { const q = at(e.at); return <g class="skopen"><circle cx={q[0]} cy={q[1]} r="8" fill="none" stroke="var(--warn)" stroke-width="2" /><path d={`M${q[0] - 4} ${q[1] - 4}L${q[0] + 4} ${q[1] + 4}M${q[0] + 4} ${q[1] - 4}L${q[0] - 4} ${q[1] + 4}`} stroke="var(--warn)" stroke-width="1.6" /><title>{t("Open end") + " " + e.point}</title></g>; })}
        <circle cx={o[0]} cy={o[1]} r={hovRef === "o" || skSel.value.includes("o") ? 5 : 3.5} fill={skSel.value.includes("o") ? C.sel : "var(--pane-solid)"} stroke="var(--text)" stroke-width="1.4" />
        {v.constraints.map((c: any) => <Dim c={c} v={v} at={at} scale={w.scale} places={places} />)}
        {v.entities.filter((e: any) => e.group?.shape === "polygon" && e.group.role === "vertices").map((e: any) => <Sides e={e} at={at} />)}
        {ghost && cur.value && <Dim c={{ id: "ghost", ...ghost, at: R(cur.value.p) }} v={v} at={at} scale={w.scale} ghost />}
        {tool === "dimension" && sel.filter(r => r.includes(".") || r === "o" || v.entities.find((x: any) => x.id === r)?.type === "point").map(r => { const q = at(ptOf(v, r)); return <circle cx={q[0]} cy={q[1]} r="5.5" fill="none" stroke={C.sel} stroke-width="2" />; })}
        {rubber?.svg}
        {boxSel.value && (() => { const b = boxSel.value!, cross = b.b[0] < b.a[0]; return <rect x={Math.min(b.a[0], b.b[0])} y={Math.min(b.a[1], b.b[1])} width={Math.abs(b.b[0] - b.a[0])} height={Math.abs(b.b[1] - b.a[1])} fill={cross ? "var(--ok)" : "var(--blue)"} fill-opacity=".1" stroke={cross ? "var(--ok)" : "var(--blue)"} stroke-width="1.5" stroke-dasharray={cross ? "6 4" : undefined} />; })()}
      </svg>
      {rubber?.html}
      {editing.value && <DimInput />}
      {space.value}
    </>
  );
}

/** What the cursor shows about the constraint a click will add: its glyph and name, or the angle of a Shift step. */
function snapCue(s: any): { glyph: string; text: string } | null {
  if (!s) return null;
  if (s.tan) return { glyph: GLYPH.tangent, text: t("tangent") };
  if (s.mid) return { glyph: GLYPH.midpoint, text: t(s.mid === "line" ? "midpoint" : "On the arc") };
  if (s.hv) return { glyph: GLYPH[s.hv], text: t(s.hv) };
  if (s.step != null) return { glyph: "∠", text: `${s.step}°` };
  if (s.ref) return { glyph: s.pt ? "●" : "◌", text: t(s.pt ? "coincident" : "On curve") };
  return null;
}

const GLYPH: Record<string, string> = { horizontal: "—", vertical: "|", parallel: "∥", perpendicular: "⊥", tangent: "⌒", equal: "=", concentric: "◎", midpoint: "△", symmetric: "⋈", collinear: "⟍", fix: "⚓", block: "" };
/** A switched-off constraint (`active: false`) is drawn grey and dashed: kept, but left out of the solve. */
const OFF = "#8f98a8";
/** Switches a constraint off without removing it, or back on (null removes the field: on is the default). */
export async function toggleActive(id: string) {
  const c = view()?.constraints.find((x: any) => x.id === id);
  if (!c) return;
  await edit({ set: { [id]: { active: c.active === false ? null : false } } }, t(c.active === false ? "Enable constraint" : "Disable constraint"));
}
/** The menu of a constraint: switch it off or on, or delete it. */
function conMenu(ev: MouseEvent, c: any) {
  ev.preventDefault(); ev.stopPropagation();
  skSel.value = [c.id];
  S.menu.value = { x: ev.clientX, y: ev.clientY, items: [
    { label: t(c.active === false ? "Enable" : "Disable"), icon: c.active === false ? "eye" : "eyeoff", run: () => toggleActive(c.id) },
    { label: t("Delete"), icon: "close", run: () => { skSel.value = []; edit({ remove: [c.id] }, t("Delete")); } },
  ] };
}
/** A padlock drawn on a blocked entity. */
function Lock({ q, col, sel }: { q: P; col: string; sel: boolean }) {
  const [x, y] = [q[0] + 8, q[1] + 6];
  return <g><path d={`M${x} ${y + 4}h9v7h-${9}z`} fill={sel ? "#ff8a1f" : col} fill-opacity=".85" /><path d={`M${x + 1.8} ${y + 4}v-2.2a2.7 2.7 0 015.4 0v2.2`} fill="none" stroke={sel ? "#ff8a1f" : col} stroke-width="1.5" /></g>;
}

// ---- dimensions: drawn as on a drawing, with extension lines and arrows, and dragged to where they read best
let dimGrab: { id: string; x: number; y: number; moved: boolean } | null = null;
function dimDown(ev: PointerEvent, c: any) {
  if (ev.button !== 0) return;
  ev.stopPropagation();
  skSel.value = [c.id];
  (ev.currentTarget as Element).setPointerCapture(ev.pointerId);
  dimGrab = { id: c.id, x: ev.clientX, y: ev.clientY, moved: false };
}
function dimMove(ev: PointerEvent) {
  const g = dimGrab;
  if (!g) return;
  if (!g.moved && Math.hypot(ev.clientX - g.x, ev.clientY - g.y) < 4) return;
  g.moved = true;
  const svg = (ev.currentTarget as SVGElement).ownerSVGElement;
  if (svg) dimDrag.value = { id: g.id, at: toPlane(ev, svg) };
}
async function dimUp(ev: PointerEvent) {
  const g = dimGrab;
  dimGrab = null;
  if (!g) return;
  ev.stopPropagation();
  const d = dimDrag.value;
  if (g.moved && d) await edit({ set: { [g.id]: { at: R(d.at) } } }, t("Move dimension"));
  dimDrag.value = null;
}

function Dim({ c, v, at, scale, ghost, places }: { c: any; v: any; at: (p: P) => P; scale: number; ghost?: boolean; places?: Map<string, P> }) {
  const e = (id: string) => v.entities.find((x: any) => x.id === id), bad = c.problem && !c.problem.startsWith("redundant");
  const hg = conHover.value ? linked(v, conHover.value) : null, inG = !ghost && !!hg?.ids.has(c.id), pick = inG && hg!.pick.has(c.id);
  const off = c.active === false && !ghost;
  const col = pick ? "var(--err)" : inG ? "#5aa9ff" : bad ? "var(--err)" : c.problem ? "var(--warn)" : off ? OFF : "var(--dim)";
  const dash = off ? "4 3" : undefined, menuOf = ghost ? {} : { onContextMenu: (ev: MouseEvent) => conMenu(ev, c) };
  const hover = c.problem && !ghost ? { onPointerEnter: () => (conHover.value = c.id), onPointerLeave: () => { if (conHover.value === c.id) conHover.value = null; } } : {};
  const of: string[] = c.of, en = of.map(x => e(x.split(".")[0]));
  if (c.hidden || of.some((x, i) => x !== "o" && x !== "x" && x !== "y" && !en[i])) return null;
  const mid = (r: string): P => { const x = e(r); if (!x || r.includes(".") || r === "o") return ptOf(v, r); if (x.type === "line") return [(x.points.a[0] + x.points.b[0]) / 2, (x.points.a[1] + x.points.b[1]) / 2]; return x.lines[0]?.[Math.floor(x.lines[0].length / 5)] ?? x.points.c ?? ptOf(v, r); };
  const isDim = ["distance", "distance_x", "distance_y", "radius", "diameter", "angle"].includes(c.type);
  if (!isDim) {
    const g = GLYPH[c.type];
    if (g == null) return null;
    const tip = (c.problem ?? "") + (off ? (c.problem ? " · " : "") + t("switched off: right-click to enable") : "");
    if (c.type === "block") return <g style={{ cursor: "pointer", pointerEvents: "auto", opacity: off ? 0.55 : 1 }} {...hover} {...menuOf} onPointerDown={ev => { ev.stopPropagation(); skSel.value = [c.id]; }}>{tip && <title>{tip}</title>}{of.slice(0, 4).map(r => <Lock q={at(mid(r))} col={col} sel={skSel.value.includes(c.id)} />)}</g>;
    return <g>{of.filter(r => r !== "x" && r !== "y" && r !== "o").slice(0, 4).map((r, i) => { const q = at(mid(r)); return <text x={q[0] + 7} y={q[1] + 15 + (c.type.charCodeAt(0) % 3) * 4} fill={col} fill-opacity={inG ? 1 : off ? 0.55 : 0.75} font-weight={inG ? 700 : undefined} text-decoration={off ? "line-through" : undefined} style={{ fontSize: pick ? "13px" : "11px", cursor: "pointer", pointerEvents: "auto" }} {...hover} {...menuOf} onPointerDown={ev => { ev.stopPropagation(); skSel.value = [c.id]; }}>{tip && <title>{tip}</title>}{skSel.value.includes(c.id) ? <tspan fill="#ff8a1f" font-weight="700">{g}</tspan> : g}{i < 0 ? "" : ""}</text>; })}</g>;
  }
  const dd = dimDrag.value, here: P | undefined = dd && dd.id === c.id ? dd.at : places?.get(c.id) ?? c.at;
  const val = c.value == null ? "?" : c.type === "angle" ? angTxt(c.value).replace("°", "") : lenTxt(c.value), expr = typeof c.expr === "string" && isNaN(+c.expr) ? "ƒ " : "";
  const gap = 26 * scale;
  let segs: P[][] = [], ext: P[][] = [], arrows: [P, P][] = [], lab: P, shown = val;
  if (c.type === "radius" || c.type === "diameter") {
    const x = en[0], ctr: P = x.points.c, r = dist(x.lines[0][0], ctr), m: P = here ?? [ctr[0] + (r + gap) * 0.72, ctr[1] + (r + gap) * 0.72];
    const u = unit(sub(m, ctr)), out = dist(ctr, m) > r, edge = addp(ctr, mulp(u, r));
    if (c.type === "diameter") { const far = sub(ctr, mulp(u, r)); segs = [[far, out ? m : edge]]; arrows = [[edge, far], [far, edge]]; }
    else { segs = [[ctr, out ? m : edge]]; arrows = [[edge, ctr]]; }
    lab = m;
  } else if (c.type === "angle") {
    const ray = (r: string): Ray | null => (r === "x" ? AXIS_X : en[of.indexOf(r)]?.type === "line" ? rayOf(en[of.indexOf(r)]) : null);
    const a = ray(of[0]), b = of[1] ? ray(of[1]) : AXIS_X, V = a && b ? meetRays(a, b) : null;
    if (a && b && V) {
      const bis = unit(addp(a.d, mulp(b.d, a.d[0] * b.d[0] + a.d[1] * b.d[1] >= 0 ? 1 : -1))), rho0 = Math.max(gap * 1.6, 12 * scale);
      const place: P = here ?? addp(V, mulp(bis, rho0)), sec = angleSector(a, b, place)!, rho = Math.max(dist(V, place), 10 * scale);
      const arc = arcPts(V, rho, sec.t0, sec.t1, 28);
      segs = [arc]; arrows = [[arc[0], arc[3]], [arc[28], arc[25]]]; lab = here ?? polar(V, rho, (sec.t0 + sec.t1) / 2);
      // the lines are carried to the arc where they stop short of it
      ext = [sec.t0, sec.t1].map(t0 => [V, polar(V, rho, t0)] as P[]).filter(l => !of.every(r => { const x = e(r); return x && x.lines[0] && x.lines[0].some((q: P) => dist(q, l[1]) < rho * 0.05 || dist(V, q) > rho * 0.9); }));
      if (ghost) shown = angTxt(sec.deg).replace("°", "");
    } else { lab = here ?? [mid(of[0])[0] + gap * 0.6, mid(of[0])[1] + gap * 0.6]; segs = [[mid(of[0]), lab]]; }
  } else {
    const L = of.map((r, i) => (r === "x" || r === "y" ? null : !r.includes(".") && en[i]?.type === "line" ? en[i] : null));
    let p: P, q: P;
    if (of.length === 1 && L[0]) { p = L[0].points.a; q = L[0].points.b; }
    else if (of.length === 1) { p = [0, 0]; q = ptOf(v, of[0]); }
    else if (L[0] || L[1]) {
      // between two lines the dimension starts at the far end of the second one, so it sits beside the shape and not across it
      const l = L[0] ?? L[1], u = dir(l), along = (z: P) => (z[0] - l.points.a[0]) * u[0] + (z[1] - l.points.a[1]) * u[1];
      const o: P = L[0] && L[1] ? [L[1].points.a, L[1].points.b].reduce((x: P, z: P) => (along(z) > along(x) + 1e-9 ? z : x)) : ptOf(v, L[0] ? of[1] : of[0]), s0 = along(o);
      p = [l.points.a[0] + u[0] * s0, l.points.a[1] + u[1] * s0]; q = o;
    } else { p = ptOf(v, of[0]); q = ptOf(v, of[1]); }
    const n: P = c.type === "distance_x" ? [0, 1] : c.type === "distance_y" ? [1, 0] : (() => { const d = dist(p, q) || 1; return [-(q[1] - p[1]) / d, (q[0] - p[0]) / d] as P; })();
    const m: P = [(p[0] + q[0]) / 2, (p[1] + q[1]) / 2];
    // default place: outwards from the middle of the shape the dimension belongs to (what touches its entities), else of the drawing
    const near = (() => {
      const pts = [p, q], own = en.filter(Boolean), touch = (x: any) => own.includes(x) || Object.values(x.points ?? {}).some((z: any) => own.some((y: any) => Object.values(y.points ?? {}).some((w: any) => dist(w, z) < 1e-6)) || pts.some(w => dist(w, z) < 1e-6));
      return v.entities.filter(touch);
    })();
    const mine = near.flatMap((x: any) => x.lines.flat()), all = near.length > 1 ? mine : v.entities.flatMap((x: any) => x.lines.flat()), cx = all.reduce((s: number, z: P) => s + z[0], 0) / (all.length || 1), cy = all.reduce((s: number, z: P) => s + z[1], 0) / (all.length || 1);
    const sg = (m[0] - cx) * n[0] + (m[1] - cy) * n[1] >= 0 ? 1 : -1;
    // and clear of that shape, so a dimension from the origin does not run through it
    const side = mine.map((z: P) => (z[0] - m[0]) * n[0] + (z[1] - m[1]) * n[1]), clear = sg > 0 ? Math.max(0, ...side) : -Math.min(0, ...side);
    const h = here ? (here[0] - m[0]) * n[0] + (here[1] - m[1]) * n[1] : sg * (clear + gap * (of.some(r => r === "o" || r === "x" || r === "y") ? 2 : 1));
    const pr = (z: P): P => { const k = h - ((z[0] - m[0]) * n[0] + (z[1] - m[1]) * n[1]); return [z[0] + n[0] * k, z[1] + n[1] * k]; };
    const a = pr(p), b = pr(q), A = at(a), B = at(b), tight = Math.hypot(A[0] - B[0], A[1] - B[1]) < 34, u = unit(sub(b, a)), k = 13 * scale;
    // room for the arrows: inside the extension lines, or outside pointing in when it is tight
    if (tight) { segs = [[sub(a, mulp(u, 2 * k)), addp(b, mulp(u, 2 * k))]]; arrows = [[a, sub(a, mulp(u, k))], [b, addp(b, mulp(u, k))]]; }
    else { segs = [[a, b]]; arrows = [[a, b], [b, a]]; }
    ext = [[p, a], [q, b]].map(([s, z]) => [s, addp(z, mulp(unit(sub(z, s)), 3 * scale))] as P[]);
    lab = [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
  }
  const txt = (off ? "(" : "") + expr + (c.type === "diameter" ? "⌀" : c.type === "radius" ? "R" : "") + shown + (c.type === "angle" && U.angUnit() === "deg" ? "°" : "") + (off ? ")" : "");
  const Q = at(lab), on = skSel.value.includes(c.id), w = txt.length * 6.6 + 8, kc = ghost ? "var(--accent)" : on ? "#ff8a1f" : col;
  const arrow = ([tip, from]: [P, P]) => {
    const T = at(tip), F = at(from), d = Math.hypot(T[0] - F[0], T[1] - F[1]) || 1, ux = (T[0] - F[0]) / d, uy = (T[1] - F[1]) / d, L = 9.5, Wd = 3.2;
    return <path d={`M${T[0]} ${T[1]}L${T[0] - ux * L - uy * Wd} ${T[1] - uy * L + ux * Wd}L${T[0] - ux * L + uy * Wd} ${T[1] - uy * L - ux * Wd}Z`} fill={kc} fill-opacity=".9" />;
  };
  return (
    <g class="dim" style={{ pointerEvents: ghost ? "none" : "auto", opacity: ghost ? 0.85 : 1 }} {...hover} {...menuOf} onPointerDown={ghost ? undefined : ev => dimDown(ev, c)} onPointerMove={ghost ? undefined : dimMove} onPointerUp={ghost ? undefined : dimUp} onDblClick={ghost ? undefined : () => { editing.value = { id: c.id, x: Q[0], y: Q[1], dim: c.type === "angle" ? "angle" : "length", value: typeof c.expr === "number" ? String(+U.toUnit(c.expr, c.type === "angle" ? "angle" : "length").toFixed(Math.max(U.decimals(), 3))) : String(c.expr ?? "") }; }}>
      {ext.map(l => <path d={`M${at(l[0])}L${at(l[1])}`} stroke={kc} stroke-opacity=".45" stroke-dasharray={dash} />)}
      {segs.map(l => <><path d={l.map((q, i) => (i ? "L" : "M") + at(q).join(" ")).join("")} stroke="transparent" stroke-width="12" fill="none" /><path d={l.map((q, i) => (i ? "L" : "M") + at(q).join(" ")).join("")} stroke={kc} stroke-opacity=".85" stroke-dasharray={dash} fill="none" /></>)}
      {arrows.map(arrow)}
      {(c.problem || off) && !ghost && <title>{(c.problem ?? "") + (off ? (c.problem ? " · " : "") + t("switched off: right-click to enable") : "")}</title>}
      <rect x={Q[0] - w / 2} y={Q[1] - 9} width={w} height="18" rx="4" fill="var(--pane-solid)" fill-opacity=".92" stroke={kc} stroke-opacity={on || ghost || inG ? 1 : 0.25} stroke-width={pick ? 2.5 : inG ? 1.6 : 1} />
      <text x={Q[0]} y={Q[1] + 4.2} text-anchor="middle" fill={kc}>{txt}</text>
    </g>
  );
}

/** The number of sides of a polygon, shown and changed like a dimension (as in Onshape). */
function Sides({ e, at }: { e: any; at: (p: P) => P }) {
  const c: P = e.points.c, r = radius(e), Q = at([c[0], c[1] + r * 0.38]), n = e.group.n, id = "sides:" + e.group.id, on = editing.value?.id === id;
  const open = (ev: Event) => { ev.stopPropagation(); editing.value = { id, x: Q[0], y: Q[1], value: String(n) }; };
  return (
    <g class="dim" style={{ pointerEvents: "auto", cursor: "pointer" }} onPointerDown={ev => ev.stopPropagation()} onDblClick={open}>
      <title>{t("Number of sides: double-click to change")}</title>
      <rect x={Q[0] - 17} y={Q[1] - 9} width="34" height="18" rx="4" fill="var(--pane-solid)" fill-opacity=".92" stroke={on ? "#ff8a1f" : "var(--dim)"} stroke-opacity=".5" />
      <text x={Q[0]} y={Q[1] + 4} text-anchor="middle" fill="var(--text)" style={{ fontSize: "11.5px" }}>⬡ {n}</text>
    </g>
  );
}

function DimInput() {
  const e = editing.value!, r = useRef<HTMLInputElement>(null);
  useEffect(() => { r.current?.focus(); r.current?.select(); }, [e.id, e.x]);
  const ok = async () => {
    // a bare number is in the document's units; the solver gets mm or degrees, an expression goes as written
    const t0 = r.current!.value.trim(), v = U.fromUnit(t0, e.dim ?? "length") ?? t0;
    if (t0 === "") { editing.value = null; return; }
    if (e.id?.startsWith("sides:")) {
      const n = Math.round(+t0);
      if (!(n >= 3 && n <= 64)) { S.toast(t("A polygon has 3 to 64 sides")); return; }
      if (await edit({ sides: { shape: e.id.slice(6), n } }, t("Sides"))) editing.value = null;
      return;
    }
    let x = e.id ? await edit({ set: { [e.id]: { value: v } } }, t("Dimension")) : await edit({ constrain: [{ ...e.make, value: v }] }, t("Dimension"), true);
    // what is held already can still be measured: as a reference dimension, which shows the size and does not drive it
    if (!x && !e.id) { x = await edit({ constrain: [{ ...e.make, driven: true }] }, t("Dimension")); if (x) S.toast(t("That size is fixed already: shown as a reference")); }
    if (x) { editing.value = null; skSel.value = []; hint.value = S.sketching.value?.tool === "dimension" ? t("Select geometry to dimension") : ""; }
  };
  return <input ref={r} class="dimin" style={{ left: e.x + "px", top: e.y + "px" }} defaultValue={e.value} onKeyDown={x => { x.stopPropagation(); if (x.key === "Enter") ok(); if (x.key === "Escape") editing.value = null; }} />;
}

const entsOf = (s: string[]) => { const v = view(); return s.filter(x => !x.includes(".") && v?.entities.some((e: any) => e.id === x)); };
/** Mirrors what is selected about the line selected last (or the x or y axis). */
export async function mirrorSel() {
  const v = view(), s = skSel.value, last = s[s.length - 1];
  const isAxis = last === "x" || last === "y" || v?.entities.find((e: any) => e.id === last)?.type === "line";
  const l = entsOf(s.slice(0, -1));
  if (!isAxis || !l.length) { S.toast(t("Select what to mirror, then the mirror line")); return; }
  if (await edit({ mirror: { entities: l, about: last } }, t("Mirror"))) skSel.value = [];
}
/** Copies of the selected curves at a distance that becomes a dimension. */
/** Rotate or scale what is selected: the next click picks the centre. */
export function moveSel(tool: "srotate" | "sscale") {
  if (!entsOf(skSel.value).length) { S.toast(t("Select what to rotate or scale first")); return; }
  setTool(tool);
}

export function offsetSel() {
  const l = entsOf(skSel.value);
  if (!l.length) { S.toast(t("Select lines, arcs or circles")); return; }
  S.dialog.value = { kind: "ask", title: t("Offset curves"), label: t("Distance"), value: "2", note: t("Positive grows a closed outline, negative shrinks it"), ok: async (d: string) => { if (await edit({ offset_curves: { entities: l, distance: isNaN(+d) ? d : +d } }, t("Offset curves"))) skSel.value = []; } };
}

/** Adds what is missing so that the sketch is fully defined, without moving anything. */
export async function defineSketch() { await edit({ define: true }, t("Define fully")); }

/** Joins the ends that almost meet (the analysis' near pairs) with coincident constraints. */
export async function closeGaps() { await edit({ fix: ["near"] }, t("Close gaps")); }

/** Removes the constraints the solver found redundant (one per group); conflicting ones are left to the user. */
export async function removeRedundant() {
  conHover.value = null;
  // say what goes, so nothing vanishes unexplained
  const v = view(), gone = (v?.suggest ?? []).map((id: string) => v.constraints.find((c: any) => c.id === id)).filter((c: any) => c?.problem?.startsWith("redundant"));
  await edit({ remove_redundant: true }, t("Remove redundant"));
  if (gone.length) S.toast(t("Removed") + ": " + gone.map((c: any) => t(c.type) + (c.value != null ? ` ${typeof c.value === "number" ? U.fmt(c.value, /angle/.test(c.type) ? "angle" : "length") : c.value}` : "")).join(", "));
}

export function toggleConstruction() {
  const k = S.sketching.value!, v = view(), s = skSel.value.filter(x => v?.entities.some((e: any) => e.id === x));
  if (s.length) edit({ set: Object.fromEntries(s.map(x => [x, { construction: !v.entities.find((e: any) => e.id === x).construction }])) }, t("Construction"));
  else S.sketching.value = { ...k, construction: !k.construction };
}
