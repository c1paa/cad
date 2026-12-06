// Sketch mode: an overlay in the plane of the sketch. Geometry lives in the document; every finished shape or
// constraint is one tool call, dragging is solved by the server without touching the document.
import { signal, useSignal, useSignalEffect } from "@preact/signals";
import { useEffect, useRef } from "preact/hooks";
import * as api from "./api";
import { finishSketch, hint, vp } from "./commands";
import { t } from "./i18n";
import * as S from "./store";
import { camTick } from "./viewport";

type P = [number, number];
export const skSel = signal<string[]>([]);
const live = signal<any>(null); // solved state while dragging
const pts = signal<P[]>([]); // clicks of the running tool
const snaps = signal<any[]>([]);
const cur = signal<{ p: P; snap: any } | null>(null);
const editing = signal<{ id: string | null; x: number; y: number; make?: any; value: string } | null>(null);

const view = () => live.value ?? (S.sketching.value && (S.override.value?.state?.sketches ?? S.comp.value?.sketches)?.[S.sketching.value.id]);
const frame = () => (S.override.value?.state?.sketches ?? S.comp.value?.sketches)?.[S.sketching.value!.id]?.frame;
const dist = (a: P, b: P) => Math.hypot(a[0] - b[0], a[1] - b[1]);
const r3 = (v: number) => +v.toFixed(3);
const R = (p: P): P => [r3(p[0]), r3(p[1])];

export async function edit(args: any, label?: string) {
  const r = await S.run("sketch_edit", { sketch: S.sketching.value!.id, label, ...args });
  await S.refresh();
  live.value = null;
  return r;
}
export function setTool(tool: string) {
  S.sketching.value = { ...S.sketching.value!, tool };
  pts.value = []; snaps.value = [];
  const H: any = { line: "Pick the first point", rect: "Pick the first corner", crect: "Pick the centre", circle: "Pick the centre", arc: "Pick the first point", polygon: "Pick the centre", slot: "Pick the first point", spline: "Pick the first point", spoint: "Pick where it goes", text: "Pick where it goes", sfillet: "Pick two lines that share a corner", schamfer: "Pick two lines that share a corner", extend: "Click a line near the end to lengthen", trim: "Click the piece to remove", project: "Pick an edge of the model", dimension: "Select geometry to dimension" };
  hint.value = H[tool] ? t(H[tool]) : "";
  if (tool !== "select") skSel.value = [];
}

/** Applies a constraint to what is selected. */
export async function constrain(type: string) {
  const s = skSel.value, v = view();
  if (!v || !s.length) { S.toast(t("Nothing selected")); return; }
  const e = (id: string) => v.entities.find((x: any) => x.id === id);
  const isPt = (r: string) => r === "o" || r.includes(".") || e(r)?.type === "point";
  let c: any[];
  if (type === "hv") {
    c = s.length === 2 && s.every(isPt) ? [{ ...hv(v, s), of: s }] : s.filter(x => e(x)?.type === "line").map(x => { const p = e(x).points; return { type: Math.abs(p.a[0] - p.b[0]) > Math.abs(p.a[1] - p.b[1]) ? "horizontal" : "vertical", of: [x] }; });
  } else if (type === "fix") c = [{ type, of: s }];
  else if (type === "symmetric") c = [{ type, of: s.slice(0, 3) }];
  else c = type === "equal" || type === "parallel" || type === "perpendicular" || type === "collinear" ? [{ type, of: s }] : s.length > 2 ? s.slice(1).map(x => ({ type, of: [s[0], x] })) : [{ type, of: s }];
  if (!c.length) return;
  if (await edit({ constrain: c }, t(type))) skSel.value = [];
}
const ptOf = (v: any, r: string): P => { if (r === "o") return [0, 0]; const [id, k] = r.split("."); const e = v.entities.find((x: any) => x.id === id); return e?.points[k ?? "p"] ?? e?.points.c ?? [0, 0]; };
const hv = (v: any, s: string[]) => { const a = ptOf(v, s[0]), b = ptOf(v, s[1]); return { type: Math.abs(a[0] - b[0]) > Math.abs(a[1] - b[1]) ? "horizontal" : "vertical" }; };

/** Dimension that fits the selection best. */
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
      return { type: "angle", of: s, value: r3((Math.acos(Math.max(-1, Math.min(1, Math.abs(u[0] * w[0] + u[1] * w[1])))) * 180) / Math.PI) };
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

/** Nearest thing to the pointer: a point first, then a curve. */
function near(p: P, tol: number, skip?: string): any {
  const v = view();
  let best: any = null;
  const take = (d: number, o: any) => { if (d < tol && (!best || d < best.d)) best = { d, ...o }; };
  take(dist(p, [0, 0]), { ref: "o", p: [0, 0], pt: true });
  for (const e of v.entities) for (const [k, q] of Object.entries(e.points) as [string, P][]) {
    const ref = e.type === "point" ? e.id : `${e.id}.${k}`;
    if (ref !== skip && !(e.type === "spline" && (k === "a" || k === "b")) && k !== "at" && k !== "m") take(dist(p, q), { ref, p: q, pt: true });
  }
  if (best) return best;
  for (const e of v.entities) for (const l of e.lines) for (let i = 0; i + 1 < l.length; i++) {
    if (skip && e.id === skip.split(".")[0]) continue;
    const [d, q] = segDist(p, l[i], l[i + 1]);
    take(d, { ref: e.id, p: q, ent: e });
  }
  return best;
}

export function SketchLayer() {
  const svg = useRef<SVGSVGElement>(null), down = useRef<any>(null), space = useSignal(false);
  useEffect(() => {
    const f = frame(), v = vp.value;
    if (!f || !v) return;
    v.gridFrame = f;
    const b = new (v.box.constructor as any)();
    for (const e of view()?.entities ?? []) for (const l of e.lines) for (const q of l) b.expandByPoint({ x: f.o[0] + f.x[0] * q[0] + f.y[0] * q[1], y: f.o[1] + f.x[1] * q[0] + f.y[1] * q[1], z: f.o[2] + f.x[2] * q[0] + f.y[2] * q[1] });
    v.lookAt(f, true, b.isEmpty() ? v.box : b);
    setTool(S.sketching.value!.tool);
    return () => { v.gridFrame = { o: [0, 0, 0], x: [1, 0, 0], y: [0, 1, 0], z: [0, 0, 1] }; v.invalidate(); skSel.value = []; live.value = null; pts.value = []; editing.value = null; };
  }, []);
  useSignalEffect(() => { S.doc.value; if (!down.current) live.value = null; });
  camTick.value;
  const k = S.sketching.value, v = view(), f = frame(), w = vp.value;
  if (!k || !v || !f || !w) return null;
  const at = (p: P): P => w.project([0, 1, 2].map(i => f.o[i] + f.x[i] * p[0] + f.y[i] * p[1]) as any);
  const tool = k.tool, draw = !["select", "dimension", "trim", "extend", "sfillet", "schamfer", "project"].includes(tool);
  const xy = (e: MouseEvent): P => { const r = svg.current!.getBoundingClientRect(); return w.onPlane(f, e.clientX - r.left, e.clientY - r.top) ?? [0, 0]; };
  const path = (l: P[]) => l.map((p, i) => { const q = at(p); return (i ? "L" : "M") + q[0].toFixed(1) + " " + q[1].toFixed(1); }).join("");
  const tol = 9 * w.scale;

  const snapTo = (e: MouseEvent): { p: P; snap: any } => {
    const p = xy(e), s = near(p, tol);
    if (e.metaKey || e.ctrlKey) return { p: R(p), snap: null };
    if (s) return { p: s.p, snap: s };
    const l = pts.value[pts.value.length - 1], q = R(p);
    const g = Math.pow(10, Math.floor(Math.log10(w.half / 4))) / 2; // half a grid step
    const round: P = [r3(Math.round(p[0] / g) * g), r3(Math.round(p[1] / g) * g)];
    if (l && ["line", "spline"].includes(tool)) {
      const dx = Math.abs(p[0] - l[0]), dy = Math.abs(p[1] - l[1]);
      if (dy < dx * 0.045 || dy < tol * 0.5) return { p: [round[0], l[1]], snap: { hv: "horizontal" } };
      if (dx < dy * 0.045 || dx < tol * 0.5) return { p: [l[0], round[1]], snap: { hv: "vertical" } };
    }
    return { p: dist(round, p) < tol * 0.8 ? round : q, snap: null };
  };
  const cst = k.construction ? { construction: true } : {};
  const tie = (ref: string, s: any) => (s?.ref ? [{ type: "coincident", of: [ref, s.ref] }] : []);

  async function click(e: MouseEvent) {
    const c = snapTo(e), l = [...pts.value, c.p], sn = [...snaps.value, c.snap];
    const keep = () => { pts.value = l; snaps.value = sn; };
    const done = async (shape: any, link?: (ids: string[]) => any[]) => {
      pts.value = []; snaps.value = [];
      const r = await edit({ add: [{ ...shape, ...cst }] }, t("Draw") + ": " + shape.type);
      const ids = r?.added?.[0];
      if (ids && link) { const q = link(ids); if (q.length) { const ok = await S.run("sketch_edit", { sketch: k!.id, constrain: q }, true); if (ok) await S.refresh(); } }
      return ids as string[] | undefined;
    };
    const n = l.length;
    if (tool === "line") {
      if (n === 1) { hint.value = t("Pick the next point, Esc to stop"); return keep(); }
      if (dist(l[0], l[1]) < 1e-6) return;
      const ids = await done({ type: "line", a: l[0], b: l[1] }, ids => [...tie(ids[0] + ".a", sn[0]), ...tie(ids[0] + ".b", sn[1]), ...(sn[1]?.hv ? [{ type: sn[1].hv, of: [ids[0]] }] : [])]);
      if (ids && !(sn[1]?.pt)) { pts.value = [l[1]]; snaps.value = [{ ref: ids[0] + ".b", pt: true }]; } else hint.value = t("Pick the first point");
    } else if (tool === "rect" || tool === "crect") {
      if (n === 1) { hint.value = t("Pick the opposite corner"); return keep(); }
      const [a, b] = l, m = tool === "crect" ? 2 : 1, wd = Math.abs(b[0] - a[0]) * m, h = Math.abs(b[1] - a[1]) * m;
      if (wd < 1e-6 || h < 1e-6) return;
      await done(tool === "crect" ? { type: "rect", center: a, w: r3(wd), h: r3(h), dims: e.altKey } : { type: "rect", corner: [Math.min(a[0], b[0]), Math.min(a[1], b[1])], w: r3(wd), h: r3(h), dims: e.altKey }, ids => {
        if (tool === "crect") return sn[0]?.ref === "o" ? [{ type: "symmetric", of: [ids[3], ids[1], "y"] }, { type: "symmetric", of: [ids[0], ids[2], "x"] }] : [];
        const q = (p: P) => { const left = Math.abs(p[0] - Math.min(a[0], b[0])) < 1e-9, low = Math.abs(p[1] - Math.min(a[1], b[1])) < 1e-9; return ids[low ? (left ? 0 : 1) : left ? 3 : 2] + ".a"; };
        return [...tie(q(a), sn[0]?.pt ? sn[0] : null), ...tie(q(b), sn[1]?.pt ? sn[1] : null)];
      });
      hint.value = t(tool === "rect" ? "Pick the first corner" : "Pick the centre");
    } else if (tool === "circle" || tool === "polygon") {
      if (n === 1) { hint.value = t("Pick a point on it"); return keep(); }
      const r = dist(l[0], l[1]);
      if (r < 1e-6) return;
      if (tool === "circle") await done({ type: "circle", center: l[0], d: r3(2 * r), dims: false }, ids => [...tie(ids[0] + ".c", sn[0]), ...(sn[1]?.ref && sn[1].pt && sn[1].ref !== "o" ? [{ type: "coincident", of: [sn[1].ref, ids[0]] }] : [])]);
      else S.dialog.value = { kind: "ask", title: t("Polygon"), label: t("Number of sides"), value: "6", ok: async (v: string) => { const s = Math.round(+v); if (s >= 3) await done({ type: "polygon", center: l[0], n: s, d: r3(2 * r), dims: false }, ids => tie(ids[s] + ".c", sn[0])); } };
      hint.value = t("Pick the centre");
    } else if (tool === "arc") {
      if (n === 1) { hint.value = t("Pick the end"); return keep(); }
      if (n === 2) { hint.value = t("Pick a point in between"); return keep(); }
      await done({ type: "arc", a: l[0], b: l[1], mid: l[2] }, ids => {
        // the arc is stored counter-clockwise: find out which end is which
        const cr = (l[2][0] - l[0][0]) * (l[1][1] - l[0][1]) - (l[2][1] - l[0][1]) * (l[1][0] - l[0][0]), [p, q] = cr > 0 ? [".a", ".b"] : [".b", ".a"];
        return [...tie(ids[0] + p, sn[0]), ...tie(ids[0] + q, sn[1])];
      });
      hint.value = t("Pick the first point");
    } else if (tool === "slot") {
      if (n < 3) { hint.value = t(n === 1 ? "Pick the end" : "Pick the width"); return keep(); }
      const wd = 2 * segDist(l[2], l[0], l[1])[0];
      if (wd > 1e-6) await done({ type: "slot", a: l[0], b: l[1], w: r3(wd), dims: false }, ids => [...tie(ids[3] + ".c", sn[0]), ...tie(ids[1] + ".c", sn[1])]);
      hint.value = t("Pick the first point");
    } else if (tool === "spline") { keep(); hint.value = t("Enter to finish"); }
    else if (tool === "spoint") await done({ type: "point", p: c.p, dims: false }, ids => tie(ids[0], c.snap));
    else if (tool === "text") { const at = c.p, size = r3(w!.half / 10); S.dialog.value = { kind: "ask", title: t("Text"), label: t("Text"), value: "", ok: async (x: string) => { if (x) await done({ type: "text", text: x, at, size }); } }; }
  }
  const finishSpline = async () => { if (pts.value.length > 1) { const l = pts.value; pts.value = []; snaps.value = []; const closed = dist(l[0], l[l.length - 1]) < tol && l.length > 3; await edit({ add: [{ type: "spline", pts: closed ? l.slice(0, -1) : l, closed, ...cst }] }, t("Spline")); } };

  async function askDim(d: any, p: P) {
    const q = at(p);
    editing.value = { id: null, x: q[0], y: q[1], make: { ...d, at: R(p) }, value: String(d.value) };
  }
  const pickAt = (e: MouseEvent) => near(xy(e), tol);

  function onDown(e: PointerEvent) {
    if (e.button !== 0 || e.altKey && tool === "select") return; // the view turns
    e.stopPropagation();
    editing.value = null;
    (e.currentTarget as Element).setPointerCapture(e.pointerId);
    const s = pickAt(e);
    down.current = { x: e.clientX, y: e.clientY, s, moved: false, p: xy(e) };
  }
  function onMove(e: PointerEvent) {
    const d = down.current;
    if (d && tool === "select" && d.s && d.s.ref !== "o") {
      if (!d.moved && Math.hypot(e.clientX - d.x, e.clientY - d.y) < 4) return;
      d.moved = true;
      let ref = d.s.ref;
      if (!d.s.pt) { const en = d.s.ent; ref = en.type === "circle" || en.type === "ellipse" ? en.id + ".c" : en.points.a ? en.id + ".a" : null; if (!ref) return; }
      const p = xy(e), off = d.s.pt ? [0, 0] : [ptOf(v, ref)[0] - d.p[0], ptOf(v, ref)[1] - d.p[1]];
      d.off ??= off;
      drag(ref, [p[0] + d.off[0], p[1] + d.off[1]]);
      d.last = { ref, to: R([p[0] + d.off[0], p[1] + d.off[1]]) };
      return;
    }
    cur.value = draw ? snapTo(e) : { p: xy(e), snap: pickAt(e) };
    if (tool === "project") S.hover.value = modelEdge(e);
  }
  const modelEdge = (e: MouseEvent) => { const r = svg.current!.getBoundingClientRect(); return w.pick(e.clientX - r.left, e.clientY - r.top, x => x === "edge" || x === "vertex"); };
  async function onUp(e: PointerEvent) {
    const d = down.current;
    down.current = null;
    if (!d) return;
    if (d.moved) { if (d.last) await edit({ drag: { point: d.last.ref, to: d.last.to } }, t("Move")); return; }
    if (Math.hypot(e.clientX - d.x, e.clientY - d.y) > 5) return;
    if (draw) return click(e);
    const s = d.s, p = xy(e);
    if (tool === "select") { skSel.value = !s ? [] : e.shiftKey || e.metaKey || skSel.value.length ? (skSel.value.includes(s.ref) ? skSel.value.filter(x => x !== s.ref) : [...skSel.value, s.ref]) : [s.ref]; return; }
    if (tool === "dimension") {
      if (s && !skSel.value.includes(s.ref) && skSel.value.length < 2) { skSel.value = [...skSel.value, s.ref]; hint.value = t("Pick where it goes"); return; }
      const dm = dimensionFor(v, skSel.value, p);
      if (dm) await askDim(dm, p); else if (!s) skSel.value = [];
      return;
    }
    if (tool === "sfillet") {
      if (!s?.ent || s.ent.type !== "line") return;
      const l = [...skSel.value.filter(x => x !== s.ref), s.ref];
      if (l.length < 2) { skSel.value = l; return; }
      skSel.value = [];
      // a dialog of our own: the native window has no prompt()
      S.dialog.value = { kind: "ask", title: t("Fillet"), label: t("Radius"), value: "3", ok: (r: string) => r && edit({ fillet: [{ lines: l, r: isNaN(+r) ? r : +r }] }, t("Fillet")) };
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
    if (tool === "trim" && s?.ent) await edit({ trim: { entity: s.ref, at: R(p) } }, t("Trim"));
  }
  const busyDrag = useRef<any>({});
  function drag(ref: string, to: P) {
    const b = busyDrag.current;
    b.next = { ref, to };
    if (b.on) return;
    b.on = true;
    (async () => {
      const ft = S.comp.value!.features.find(x => x.id === k!.id)!;
      let ents = Object.fromEntries(ft.entities ?? []);
      const cons = Object.fromEntries(ft.constraints ?? []);
      while (b.next) {
        const n = b.next; b.next = null;
        try { const r = await api.post("/api/solve", { doc: S.docId.value, sketch: k!.id, entities: ents, constraints: cons, drag: { point: n.ref, to: n.to } }); ents = { ...ents, ...r.store }; if (down.current) live.value = { ...r, frame: f }; } catch { /* the next move tries again */ }
      }
      b.on = false;
    })();
  }

  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if ((e.target as HTMLElement).matches?.("input, textarea, select")) return;
      if (S.menu.value) return;
      if (e.key === "Escape") { if (pts.value.length) { pts.value = []; snaps.value = []; setTool(S.sketching.value!.tool); } else if (S.sketching.value!.tool !== "select") setTool("select"); else if (skSel.value.length) skSel.value = []; else finishSketch(); e.stopPropagation(); }
      else if (e.key === "Enter" && pts.value.length && S.sketching.value!.tool === "spline") finishSpline();
      else if ((e.key === "Delete" || e.key === "Backspace") && skSel.value.length) { const l = skSel.value.map(x => x.split(".")[0]); skSel.value = []; edit({ remove: [...new Set(l)].filter(x => x !== "o") }, t("Delete")); e.stopPropagation(); }
      else if (e.key === "x" && !e.metaKey) toggleConstruction();
    };
    addEventListener("keydown", key, true);
    return () => removeEventListener("keydown", key, true);
  }, []);

  // ---- drawing
  const C = { def: "var(--text)", free: "var(--blue)", cst: "#d98324", ext: "#9a5fd0", sel: "var(--accent)", hov: "#f0a070" };
  const hovRef = tool !== "select" && draw ? null : cur.value?.snap?.ref;
  const rub = () => {
    const l = pts.value, c = cur.value?.p;
    if (!c || !draw) return null;
    const a = l[0], o: any[] = [];
    if (a && tool === "line") o.push(path([a, c]));
    if (a && tool === "rect") o.push(path([a, [c[0], a[1]], c, [a[0], c[1]], a]));
    if (a && tool === "crect") { const x = Math.abs(c[0] - a[0]), y = Math.abs(c[1] - a[1]); o.push(path([[a[0] - x, a[1] - y], [a[0] + x, a[1] - y], [a[0] + x, a[1] + y], [a[0] - x, a[1] + y], [a[0] - x, a[1] - y]])); }
    if (a && (tool === "circle" || tool === "polygon")) { const r = dist(a, c), n = tool === "circle" ? 64 : 6; o.push(path(Array.from({ length: n + 1 }, (_, i) => [a[0] + r * Math.cos((i / n) * 2 * Math.PI), a[1] + r * Math.sin((i / n) * 2 * Math.PI)] as P))); }
    if (tool === "arc" && l.length === 1) o.push(path([a, c]));
    if (tool === "arc" && l.length === 2) o.push(path([a, c, l[1]]));
    if (tool === "slot" && l.length === 1) o.push(path([a, c]));
    if (tool === "slot" && l.length === 2) { const r = segDist(c, a, l[1])[0], b = l[1], d = dist(a, b) || 1, n: P = [(-(b[1] - a[1]) / d) * r, ((b[0] - a[0]) / d) * r]; o.push(path([[a[0] + n[0], a[1] + n[1]], [b[0] + n[0], b[1] + n[1]]]), path([[a[0] - n[0], a[1] - n[1]], [b[0] - n[0], b[1] - n[1]]])); }
    if (tool === "spline" && l.length) o.push(path([...l, c]));
    const q = at(c);
    let label = "";
    if (a) { const d = dist(l[l.length - 1], c); label = tool === "rect" || tool === "crect" ? `${r3(Math.abs(c[0] - a[0]) * (tool === "crect" ? 2 : 1))} × ${r3(Math.abs(c[1] - a[1]) * (tool === "crect" ? 2 : 1))}` : tool === "circle" ? `⌀${r3(2 * d)}` : String(r3(d)); }
    return (
      <g>
        {o.map(d => <path d={d} fill="none" stroke={C.sel} stroke-width="1.6" />)}
        {cur.value?.snap?.ref ? <rect x={q[0] - 5} y={q[1] - 5} width="10" height="10" fill="none" stroke={C.sel} stroke-width="1.5" /> : <circle cx={q[0]} cy={q[1]} r="2.5" fill={C.sel} />}
        {cur.value?.snap?.hv && <text x={q[0] + 10} y={q[1] + 18} fill={C.sel}>{cur.value.snap.hv === "horizontal" ? "—" : "|"}</text>}
        {label && <text x={q[0] + 12} y={q[1] - 10} fill="var(--text)">{label}</text>}
      </g>
    );
  };
  const o = at([0, 0]), ax = at([w.half * 4, 0]), ay = at([0, w.half * 4]);
  return (
    <>
      <svg class="sk" ref={svg} onPointerDown={onDown} onPointerMove={onMove} onPointerUp={onUp} onDblClick={() => tool === "spline" && finishSpline()} style={{ cursor: draw || tool === "dimension" ? "crosshair" : "default" }}>
        <path d={`M${o}L${ax}`} stroke="#cf4a4a" stroke-opacity=".5" /><path d={`M${o}L${ay}`} stroke="#3e9b57" stroke-opacity=".5" />
        {(v.region_mesh ?? []).map((m: any) => m && <path fill="var(--blue)" fill-opacity=".09" d={Array.from({ length: m.i.length / 3 }, (_, n) => path([0, 1, 2].map(q => [m.p[2 * m.i[3 * n + q]], m.p[2 * m.i[3 * n + q] + 1]] as P)) + "Z").join("")} />)}
        {v.entities.map((e: any) => {
          const on = skSel.value.includes(e.id), c = on ? C.sel : hovRef === e.id ? C.hov : e.external ? C.ext : e.construction ? C.cst : e.fixed ? C.def : C.free;
          return e.lines.map((l: P[]) => <path d={path(l)} fill="none" stroke={c} stroke-width={on ? 2.6 : 1.7} stroke-dasharray={e.construction ? "6 4" : undefined} stroke-linecap="round" />);
        })}
        {v.entities.flatMap((e: any) => (e.lines.length > 8 ? [] : Object.entries(e.points)).filter(([n]) => n !== "at" && !(e.type === "spline" && (n === "a" || n === "b"))).map(([n, p]: any) => { const ref = e.type === "point" ? e.id : `${e.id}.${n}`, q = at(p), on = skSel.value.includes(ref); return <circle cx={q[0]} cy={q[1]} r={on || hovRef === ref ? 4.5 : n === "c" ? 2 : 2.8} fill={on ? C.sel : hovRef === ref ? C.hov : e.fixed ? C.def : C.free} />; }))}
        <circle cx={o[0]} cy={o[1]} r={hovRef === "o" || skSel.value.includes("o") ? 5 : 3.5} fill={skSel.value.includes("o") ? C.sel : "var(--pane-solid)"} stroke="var(--text)" stroke-width="1.4" />
        {v.constraints.map((c: any) => <Dim c={c} v={v} at={at} scale={w.scale} />)}
        {rub()}
      </svg>
      {editing.value && <DimInput />}
      {space.value}
    </>
  );
}

const GLYPH: Record<string, string> = { horizontal: "—", vertical: "|", parallel: "∥", perpendicular: "⊥", tangent: "⌒", equal: "=", concentric: "◎", midpoint: "△", symmetric: "⋈", collinear: "⟍", fix: "⚓" };

function Dim({ c, v, at, scale }: { c: any; v: any; at: (p: P) => P; scale: number }) {
  const e = (id: string) => v.entities.find((x: any) => x.id === id), bad = c.problem && !c.problem.startsWith("redundant");
  const col = bad ? "var(--err)" : c.problem ? "var(--warn)" : "var(--dim)";
  const of: string[] = c.of, en = of.map(x => e(x.split(".")[0]));
  if (of.some((x, i) => x !== "o" && x !== "x" && x !== "y" && !en[i])) return null;
  const mid = (r: string): P => { const x = e(r); if (!x || r.includes(".") || r === "o") return ptOf(v, r); if (x.type === "line") return [(x.points.a[0] + x.points.b[0]) / 2, (x.points.a[1] + x.points.b[1]) / 2]; return x.lines[0]?.[Math.floor(x.lines[0].length / 5)] ?? x.points.c ?? ptOf(v, r); };
  const isDim = ["distance", "distance_x", "distance_y", "radius", "diameter", "angle"].includes(c.type);
  if (!isDim) {
    const g = GLYPH[c.type];
    if (!g) return null;
    return <g>{of.filter(r => r !== "x" && r !== "y" && r !== "o").slice(0, 4).map((r, i) => { const q = at(mid(r)); return <text x={q[0] + 7} y={q[1] + 15 + (c.type.charCodeAt(0) % 3) * 4} fill={col} fill-opacity=".75" style={{ fontSize: "11px", cursor: "pointer", pointerEvents: "auto" }} onPointerDown={ev => { ev.stopPropagation(); skSel.value = [c.id]; }}>{skSel.value.includes(c.id) ? <tspan fill="var(--accent)" font-weight="700">{g}</tspan> : g}{i < 0 ? "" : ""}</text>; })}</g>;
  }
  const val = c.value == null ? "?" : String(r3(c.value)), expr = typeof c.expr === "string" && isNaN(+c.expr) ? "ƒ " : "";
  const txt = expr + (c.type === "diameter" ? "⌀" : c.type === "radius" ? "R" : "") + val + (c.type === "angle" ? "°" : "");
  let a: P, b: P, lab: P, ext: P[][] = [];
  const off = 26 * scale;
  if (c.type === "radius" || c.type === "diameter") {
    const x = en[0], ctr: P = x.points.c, r = dist(x.lines[0][0], ctr), m: P = c.at ?? [ctr[0] + (r + off) * 0.72, ctr[1] + (r + off) * 0.72], d = dist(ctr, m) || 1;
    a = [ctr[0] + ((m[0] - ctr[0]) / d) * r, ctr[1] + ((m[1] - ctr[1]) / d) * r]; b = m; lab = m;
  } else if (c.type === "angle") { lab = c.at ?? [mid(of[0])[0] + off * 0.6, mid(of[0])[1] + off * 0.6]; a = mid(of[0]); b = lab; }
  else {
    const L = of.map((r, i) => (r === "x" || r === "y" ? null : !r.includes(".") && en[i]?.type === "line" ? en[i] : null));
    let p: P, q: P;
    if (of.length === 1 && L[0]) { p = L[0].points.a; q = L[0].points.b; }
    else if (of.length === 1) { p = [0, 0]; q = ptOf(v, of[0]); }
    else if (L[0] || L[1]) {
      const l = L[0] ?? L[1], o: P = L[0] && L[1] ? mid(of[1]) : ptOf(v, L[0] ? of[1] : of[0]), u = dir(l), s0 = (o[0] - l.points.a[0]) * u[0] + (o[1] - l.points.a[1]) * u[1];
      p = [l.points.a[0] + u[0] * s0, l.points.a[1] + u[1] * s0]; q = o;
    } else { p = ptOf(v, of[0]); q = ptOf(v, of[1]); }
    const n: P = c.type === "distance_x" ? [0, 1] : c.type === "distance_y" ? [1, 0] : (() => { const d = dist(p, q) || 1; return [-(q[1] - p[1]) / d, (q[0] - p[0]) / d] as P; })();
    const m: P = [(p[0] + q[0]) / 2, (p[1] + q[1]) / 2];
    // default place: outwards from the middle of the drawing
    const all = v.entities.flatMap((x: any) => x.lines.flat()), cx = all.reduce((s: number, z: P) => s + z[0], 0) / (all.length || 1), cy = all.reduce((s: number, z: P) => s + z[1], 0) / (all.length || 1);
    const sg = (m[0] - cx) * n[0] + (m[1] - cy) * n[1] >= 0 ? 1 : -1;
    const h = c.at ? (c.at[0] - m[0]) * n[0] + (c.at[1] - m[1]) * n[1] : sg * off;
    const pr = (z: P): P => { const k = h - ((z[0] - m[0]) * n[0] + (z[1] - m[1]) * n[1]); return [z[0] + n[0] * k, z[1] + n[1] * k]; };
    a = pr(p); b = pr(q); ext = [[p, a], [q, b]]; lab = [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
  }
  const A = at(a), B = at(b), Q = at(lab), on = skSel.value.includes(c.id), w = txt.length * 6.6 + 8, k = on ? "var(--accent)" : col;
  return (
    <g class="dim" style={{ pointerEvents: "auto" }} onPointerDown={ev => { ev.stopPropagation(); skSel.value = [c.id]; }} onDblClick={() => { editing.value = { id: c.id, x: Q[0], y: Q[1], value: String(c.expr ?? "") }; }}>
      {ext.map(l => { const p = at(l[0]), q = at(l[1]); return <path d={`M${p}L${q}`} stroke={k} stroke-opacity=".4" />; })}
      <path d={`M${A}L${B}`} stroke={k} stroke-opacity=".8" />
      <rect x={Q[0] - w / 2} y={Q[1] - 9} width={w} height="18" rx="4" fill="var(--pane-solid)" fill-opacity=".92" stroke={k} stroke-opacity={on ? 1 : 0.25} />
      <text x={Q[0]} y={Q[1] + 4.2} text-anchor="middle" fill={k}>{txt}</text>
    </g>
  );
}

function DimInput() {
  const e = editing.value!, r = useRef<HTMLInputElement>(null);
  useEffect(() => { r.current?.focus(); r.current?.select(); }, [e.id, e.x]);
  const ok = async () => {
    const t0 = r.current!.value.trim(), v = isNaN(+t0) ? t0 : +t0;
    if (t0 === "") { editing.value = null; return; }
    const x = e.id ? await edit({ set: { [e.id]: { value: v } } }, t("Dimension")) : await edit({ constrain: [{ ...e.make, value: v }] }, t("Dimension"));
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
export function offsetSel() {
  const l = entsOf(skSel.value);
  if (!l.length) { S.toast(t("Select lines, arcs or circles")); return; }
  S.dialog.value = { kind: "ask", title: t("Offset curves"), label: t("Distance"), value: "2", note: t("Positive grows a closed outline, negative shrinks it"), ok: async (d: string) => { if (await edit({ offset_curves: { entities: l, distance: isNaN(+d) ? d : +d } }, t("Offset curves"))) skSel.value = []; } };
}

/** Adds what is missing so that the sketch is fully defined, without moving anything. */
export async function defineSketch() { await edit({ define: true }, t("Define fully")); }

export function toggleConstruction() {
  const k = S.sketching.value!, v = view(), s = skSel.value.filter(x => v?.entities.some((e: any) => e.id === x));
  if (s.length) edit({ set: Object.fromEntries(s.map(x => [x, { construction: !v.entities.find((e: any) => e.id === x).construction }])) }, t("Construction"));
  else S.sketching.value = { ...k, construction: !k.construction };
}
