// Running commands: feature dialogs with live preview, joints, measuring, choosing a sketch plane.
import { batch, effect, signal } from "@preact/signals";
import * as api from "./api";
import { t } from "./i18n";
import { modeOf, modeReady } from "./chamfer-mode";
import * as S from "./store";
import type { Frame, Sel, V3 } from "./store";
import { accepts, filterOf, kindsOf } from "./pickfilter";
import { ORIGIN, type Viewport } from "./viewport";

export const vp = signal<Viewport | null>(null);
export const hint = signal<string>("");

/** What each field takes from the view: the table is in pickfilter.ts (decisions/0025). */
export const kinds = (p: any): Sel["kind"][] => kindsOf(p);
export const isPick = (p: any) => kinds(p).length > 0;
const single = (p: any) => ["plane", "axis", "point", "sketch"].includes(p.type) || p.name === "by";

/** Frame of a flat face exactly as the modeller builds it. */
export function faceFrame(center: V3, n: V3): Frame {
  const d = center[0] * n[0] + center[1] * n[1] + center[2] * n[2], l = Math.hypot(n[0], n[1]);
  const x: V3 = Math.abs(n[2]) > 0.999 ? [1, 0, 0] : [-n[1] / l, n[0] / l, 0];
  const y: V3 = [n[1] * x[2] - n[2] * x[1], n[2] * x[0] - n[0] * x[2], n[0] * x[1] - n[1] * x[0]];
  return { o: [n[0] * d, n[1] * d, n[2] * d], x, y, z: n };
}
export function frameOf(s: Sel): Frame | null {
  if (s.kind === "plane") return ORIGIN[s.ref] ?? s.info?.plane ?? null;
  if (s.kind === "face" && s.info?.t === "plane") return faceFrame(s.info.c, s.info.d);
  if (s.kind === "sketch") return S.comp.value?.sketches[s.ref]?.frame ?? null;
  return null;
}

// --- feature dialogs
const refOf = (v: any) => (typeof v === "string" ? v : v?.ref);
const kindOfRef = (r: string): Sel["kind"] => {
  let d = 0, k: Sel["kind"] = "face";
  for (const c of r) { if (c === "(") d++; else if (c === ")") d--; else if (d === 0 && c === "|") return "edge"; else if (d === 0 && c === "&") k = "vertex"; }
  return k;
};
/** What a parameter value points at, for highlighting. */
export function toSel(v: any, p: any, comp: string, path: string): Sel[] {
  if (v == null) return [];
  if (Array.isArray(v)) return v.flatMap(x => toSel(x, p, comp, path));
  const r = refOf(v), c = S.doc.value?.components[comp], b = { comp, path };
  if (!r || typeof r !== "string") return [];
  if (p.type === "bodies") return [{ kind: "body", ref: r, ...b }];
  if (p.type === "features") return [{ kind: "feature", ref: r, ...b }];
  if (c?.sketches[r.split(".")[0]]) { const i = c.sketches[r.split(".")[0]].entities.findIndex(e => e.id === r.split(".")[1]); return [r.includes(".") ? { kind: "sketch_ent", ref: r, idx: i, ...b } : { kind: "sketch", ref: r, ...b }]; }
  if (ORIGIN[r] || c?.datums[r]) return [{ kind: "plane", ref: r, ...b }];
  return [{ kind: kindOfRef(r), ref: r, at: v.at, ...b }];
}

function add(cur: any, p: any, s: Sel): any {
  const v = S.asRef(s);
  if (single(p)) return refOf(cur) === s.ref ? null : v;
  const l: any[] = Array.isArray(cur) ? cur : cur == null ? [] : [cur];
  const i = l.findIndex(x => refOf(x) === s.ref && (!x?.at || !s.at || Math.hypot(x.at[0] - s.at[0], x.at[1] - s.at[1], x.at[2] - s.at[2]) < 1e-2));
  const n = i >= 0 ? l.filter((_, k) => k !== i) : [...l, v];
  return n.length ? n : null;
}

/** A feature lives in one part: geometry picked on another one takes the work there, as if it were activated first. */
const GEOMETRY: Sel["kind"][] = ["face", "edge", "vertex", "body", "region", "sketch", "sketch_ent"];
const elsewhere = (s: Sel | undefined, comp: string) => !!s && GEOMETRY.includes(s.kind) && s.comp !== comp;
const enter = (s: Sel) => { S.active.value = { comp: s.comp, path: s.path }; };

let stamp = 0;
export async function startFeature(type: string, editing?: S.Feature, preset: any = {}) {
  await endCommand();
  const spec = S.app.value.feature_types.find((f: any) => f.type === type);
  const held = S.sel.value.filter(s => GEOMETRY.includes(s.kind));
  if (!editing && elsewhere(held[0], S.active.value.comp) && held.every(s => s.comp === held[0].comp && s.path === held[0].path)) enter(held[0]);
  const comp = editing?.component ?? S.active.value.comp;
  const values: any = { ...preset };
  if (editing) Object.assign(values, structuredClone(editing.params));
  const c: any = { kind: "feature", type, spec, comp, path: S.active.value.path, editing: editing?.id, values, field: null, error: null, warn: [], label: t(spec.label) };
  if (type === "chamfer") {
    // Older versions accepted both values and the kernel used the angle.
    c.chamferMode = modeOf(values);
    if (c.chamferMode === "angle") delete values.d2;
  }
  // what is already selected goes into the first field that takes it
  const now = S.sel.value.filter(s => s.comp === comp);
  if (!editing) {
    for (const p of spec.params) if (isPick(p) && values[p.name] == null) {
      const fit = now.filter(s => accepts(p, s));
      if (fit.length && p.type !== "bodies") { for (const s of fit) putIn(c, p, s); break; }
      if (fit.length) { for (const s of fit) putIn(c, p, s); break; }
    }
    defaults(c);
  }
  S.sel.value = [];
  c.field = spec.params.find((p: any) => isPick(p) && p.required && c.values[p.name] == null)?.name ?? (type.startsWith("pattern") || type === "mirror" ? (c.values.features || c.values.bodies ? null : "features") : null);
  if (editing) {
    const r = await api.post("/api/state_at", { doc: S.docId.value, component: comp, feature: editing.id, before: true });
    c.base = r;
  }
  c.stamp = ++stamp;
  S.cmd.value = c;
  schedule(0);
}

function defaults(c: any) {
  const v = c.values, has = (S.doc.value?.components[c.comp]?.bodies.length ?? 0) > 0;
  const d: any = { extrude: { distance: "10 mm" }, revolve: { angle: 360 }, fillet: { r: "2 mm" }, chamfer: { d: "1 mm" }, shell: { t: "2 mm" }, offset_face: { d: "5 mm" }, box: { size: [20, 20, 20] }, cylinder: { d: 20, h: 20 }, sphere: { d: 20 }, torus: { d: 40, d2: 8 }, coil: { diameter: 20, pitch: 5, size: 2 }, pipe: { points: [[0, 0, 0], [60, 0, 0], [60, 60, 0]], d: 10 }, flange: { length: "15 mm" }, surface_extrude: { distance: "10 mm" }, surface_revolve: { angle: 360 }, extend_surface: { distance: "5 mm" }, draft: { angle: 3 }, thicken: { t: 2 }, scale: { factor: 2 }, pattern_linear: { count: 3, spacing: 15 }, pattern_circular: { count: 6 }, plane: { offset: 10 }, hole: { d: 5 } }[c.type as string];
  for (const k in d ?? {}) v[k] ??= d[k];
  if (c.spec.params.some((p: any) => p.name === "op" && p.options?.includes("new")) && v.op == null) v.op = has ? "join" : "new";
}

function putIn(c: any, p: any, s: Sel) {
  const v = c.values;
  if (p.type === "profile") {
    if (s.kind === "region") {
      const l = v.profile === s.ref && Array.isArray(v.regions) ? v.regions : [];
      const k = JSON.stringify(s.region.bounded_by) + s.region.at.map((x: number) => x.toFixed(2));
      const key = (r: any) => JSON.stringify(r.bounded_by) + r.at?.map((x: number) => x.toFixed(2));
      const n = l.some((r: any) => key(r) === k) ? l.filter((r: any) => key(r) !== k) : [...l, { bounded_by: s.region.bounded_by, at: s.region.at.map((x: number) => +x.toFixed(4)) }];
      v.profile = n.length ? s.ref : null; v.regions = n.length ? n : null;
    } else if (s.kind === "sketch") { v.profile = v.profile === s.ref ? null : s.ref; v.regions = null; }
    else { v.profile = add(Array.isArray(v.profile) || typeof v.profile === "object" ? v.profile : null, p, s); v.regions = null; }
    // cutting is the usual wish on a face of a body
    return;
  }
  if (p.name === "sections" && s.kind === "region") { v.sections = [...(v.sections ?? []), { sketch: s.ref, regions: [s.region] }]; return; }
  if (p.name === "path" && s.kind === "sketch") { v.path = s.ref; return; }
  // a whole sketch is a legal value of Curves: the engine takes all of its curves (an id in the list would be searched among body edges)
  if (p.name === "curves" && s.kind === "sketch") { v.curves = v.curves === s.ref ? null : s.ref; return; }
  v[p.name] = add(v[p.name], p, s);
}

export function change(values: any, more: any = {}) {
  const c = S.cmd.value;
  if (!c) return;
  S.cmd.value = { ...c, ...more, values: { ...c.values, ...values } };
  schedule(90);
}

let timer: any, ctl: AbortController | null = null;
function schedule(ms: number) { clearTimeout(timer); timer = setTimeout(preview, ms); }
const clean = (v: any) => Object.fromEntries(Object.entries(v).filter(([, x]) => x != null && x !== ""));
export const ready = (c: any) => (c.type !== "chamfer" || modeReady(c.chamferMode, c.values)) && c.spec.params.every((p: any) => !p.required || (c.values[p.name] != null && c.values[p.name] !== ""));

export async function preview() {
  const c = S.cmd.value;
  if (c?.kind !== "feature") return;
  if (!ready(c)) { S.override.value = c.base ? { comp: c.comp, state: c.base } : null; if (c.error) S.cmd.value = { ...c, error: null }; return; }
  ctl?.abort(); ctl = new AbortController();
  try {
    const r = await api.post("/api/preview", { doc: S.docId.value, component: c.comp, feature: c.editing, type: c.type, params: full(c) }, ctl.signal);
    if (S.cmd.value?.stamp !== c.stamp) return;
    const f = r.feature, bad = f?.state === "error";
    S.override.value = bad ? (c.base ? { comp: c.comp, state: c.base } : null) : ({ comp: c.comp, state: r, base: c.base ?? S.doc.value!.components[c.comp] } as any);
    S.cmd.value = { ...S.cmd.value, error: bad ? f.messages?.join("\n") : null, warn: bad ? [] : f?.messages ?? [] };
  } catch (e: any) {
    if (e.name !== "AbortError" && S.cmd.value?.stamp === c.stamp) S.cmd.value = { ...S.cmd.value, error: e.message };
  }
}
/** When editing, cleared fields have to be sent as null. */
function full(c: any) {
  const v: any = clean(c.values);
  if (c.editing) for (const p of c.spec.params) if (!(p.name in v) && (S.doc.value?.components[c.comp].features.find(f => f.id === c.editing)?.params ?? {})[p.name] !== undefined) v[p.name] = null;
  return v;
}

export async function accept() {
  const c = S.cmd.value;
  if (!c) return;
  if (c.kind === "feature") {
    if (!ready(c)) return;
    const r = c.editing ? await S.run("feature_edit", { feature: c.editing, params: full(c) }) : await S.run("feature_add", { component: c.comp, type: c.type, params: full(c) });
    if (r) { await S.refresh(); endCommand(); }
  } else if (c.kind === "joint") {
    const v = c.values;
    if (!v.a || !v.b) return;
    const limits = Object.fromEntries(jointMotions(v.type)
      .map(k => [k, (v.limits?.[k] ?? [null, null]).map((x: any) => x === "" ? null : x)])
      .filter(([, pair]) => pair.some((x: any) => x != null)));
    const args = { ...clean(v), limits, ...(c.editing ? { offset: v.offset || null, angle: v.angle || null } : {}) };
    const r = c.editing ? await S.run("joint_edit", { joint: c.editing, ...args, flip: !!v.flip }) : await S.run("joint_add", { assembly: c.comp, ...args });
    if (r) { await S.refresh(); endCommand(); }
  } else endCommand();
}
let sketchRequest = 0;
export async function endCommand() {
  ++sketchRequest; // A late state_at must not start a sketch over the next command.
  clearTimeout(timer); ctl?.abort();
  if (S.cmd.value?.kind === "motion") { S.cmd.value.play = false; vp.value?.pose(null); }
  S.cmd.value = null; S.override.value = null; hint.value = ""; S.measured.value = null;
}

// --- other commands
export async function startSketch() {
  const s = S.sel.value.find(s => frameOf(s));
  if (s && elsewhere(s, S.active.value.comp)) enter(s);
  await endCommand();
  if (s) return newSketch(s);
  S.cmd.value = { kind: "sketchplane", comp: S.active.value.comp };
  hint.value = t("Select a plane or a flat face");
}
export async function newSketch(s: Sel) {
  const active = S.active.value, request = sketchRequest;
  const r = await S.run("sketch", { component: active.comp, plane: S.asRef(s), shapes: [] });
  if (active !== S.active.value || request !== sketchRequest) return;
  endCommand();
  if (!r) return;
  const pending = sketchRequest;
  await S.refresh();
  if (active === S.active.value && pending === sketchRequest) await editSketch(r.id, true);
}
export async function editSketch(id: string, fresh = false) {
  endCommand();
  const active = S.active.value, request = sketchRequest, c = S.comp.value;
  const i = c?.features.findIndex(f => f.id === id) ?? -1;
  if (!c || i < 0) return;
  const state = i < c.features.length - 1
    ? await api.post("/api/state_at", { doc: S.docId.value, component: c.id, feature: id, before: false })
    : null;
  // Switching documents also replaces active, even if both have a "root" component.
  if (active !== S.active.value || request !== sketchRequest) return;
  const returnTo = S.sketching.value?.returnTo ?? { tab: S.tab.value, view: fresh ? undefined : vp.value?.captureView() };
  batch(() => {
    S.override.value = state ? { comp: c.id, state } : null;
    S.sel.value = [];
    S.sketching.value = { id, tool: c.features[i].entities?.length ? "select" : "line", construction: false, returnTo };
    S.tab.value = "Sketch";
  });
}
/** N: look straight at the plane of the open sketch, or at the selected plane, flat face or sketch. */
export function lookNormal() {
  const v = vp.value;
  if (!v) return;
  const sk = S.sketching.value, sketches = () => S.override.value?.state?.sketches ?? S.comp.value?.sketches;
  if (sk) { const f = sketches()?.[sk.id]?.frame; if (f) { v.lookAt(f, true, sketchBox(v, sk.id)); return; } }
  for (const s of S.sel.value) {
    const f = frameOf(s);
    if (!f) continue;
    v.lookAt(s.kind === "face" && s.info?.c ? { ...f, o: s.info.c } : f, true, s.kind === "sketch" ? sketchBox(v, s.ref) : undefined);
    return;
  }
  S.toast(t("Select a plane, a flat face or a sketch to look at"));
}
/** The drawing of a sketch in model space, to fit the view round it. */
export function sketchBox(v: Viewport, id: string) {
  const k = (S.override.value?.state?.sketches ?? S.comp.value?.sketches)?.[id], f = k?.frame, b = new (v.box.constructor as any)();
  if (f) for (const e of k.entities ?? []) for (const l of e.lines) for (const q of l) b.expandByPoint({ x: f.o[0] + f.x[0] * q[0] + f.y[0] * q[1], y: f.o[1] + f.x[1] * q[0] + f.y[1] * q[1], z: f.o[2] + f.x[2] * q[0] + f.y[2] * q[1] });
  return b.isEmpty() ? undefined : b;
}
export function finishSketch() {
  ++sketchRequest;
  const k = S.sketching.value, v = vp.value;
  if (!k) return;
  const { tab, view } = k.returnTo;
  batch(() => {
    S.sketching.value = null; S.override.value = null; hint.value = "";
    S.tab.value = tab !== "Sketch" ? tab : "Solid";
    if (view && S.opts.value.persp !== view.persp) S.opts.value = { ...S.opts.value, persp: view.persp };
    S.sel.value = [{ kind: "sketch", ref: k.id, comp: S.active.value.comp, path: S.active.value.path }];
  });
  if (!v) return;
  if (view) v.restoreView(view, !matchMedia("(prefers-reduced-motion: reduce)").matches);
  else v.lookFit([1, -1, 0.8], [0, 0, 1], true, sketchBox(v, k.id));
}
export function startMeasure() { endCommand(); S.cmd.value = { kind: "measure", picks: [] }; hint.value = t("Select") + "…"; measure(S.sel.value); }
export async function measure(l: Sel[]) {
  const g = l.filter(s => ["face", "edge", "vertex", "body"].includes(s.kind)).slice(-2);
  S.cmd.value = { ...S.cmd.value, picks: g };
  if (!g.length) { S.measured.value = null; return; }
  const a: any = { a: S.asRef(g[0]) };
  if (g[0].path) a.instance = g[0].path; else a.component = g[0].comp;
  if (g[1]) { a.b = S.asRef(g[1]); if (g[1].path && g[1].path !== g[0].path) a.b_instance = g[1].path; }
  S.cmd.value = { ...S.cmd.value, args: a };
  S.measured.value = await S.run("measure", a, true);
}
/** Strength: faces for supports and loads are clicked in the view. */
export function startStudy() {
  endCommand();
  const st = S.doc.value?.studies?.[0]?.p;
  S.cmd.value = { kind: "study", comp: S.active.value.comp, field: st ? null : "support", supports: st?.supports ?? [], loads: st?.loads ?? [], quality: st?.quality ?? "normal", result: null, scale: 0, modes: st?.modes ?? 0, heat: !!st?.heat };
}
export function startMotion() {
  endCommand();
  const d = S.doc.value!, comp = S.active.value.comp, js = d.components[comp]?.joints.filter(j => j.free.length) ?? [];
  if (!js.length) { S.toast(t("Add a joint that moves first"), "error"); return; }
  const kept = (d as any).motions?.[0]?.p;
  S.cmd.value = { kind: "motion", comp, joint: kept?.joint ?? js[0].id, from: kept?.from ?? "", to: kept?.to ?? "", steps: kept?.steps ?? 24, result: null, k: 0, play: false };
}
export const jointMotions = (type: string): string[] => ({
  revolute: ["rot"], slider: ["z"], cylindrical: ["rot", "z"], pin_slot: ["rot", "x"],
  planar: ["rot", "x", "y"], ball: ["rx", "ry", "rot"],
} as Record<string, string[]>)[type] ?? [];
export function startJoint(editing?: S.Joint) {
  endCommand();
  const p = editing?.params ?? {};
  S.cmd.value = { kind: "joint", comp: S.active.value.comp, editing: editing?.id, field: editing ? null : "a", values: { type: editing?.type ?? "rigid", a: p.a ?? null, b: p.b ?? null, offset: p.offset ?? null, angle: p.angle ?? null, flip: p.flip ?? false, limits: structuredClone(p.limits ?? {}) } };
}
export function startMove() {
  const s = S.sel.value.find(s => s.path && s.path !== S.active.value.path) ?? S.sel.value.find(s => s.kind === "instance");
  endCommand();
  if (!s) { S.toast(t("Select") + ": " + t("Part")); return; }
  const id = direct(s.path);
  S.cmd.value = { kind: "move", inst: id };
}
/** The instance of the active assembly that an occurrence belongs to. */
export function direct(path: string): string {
  const a = S.active.value.path, rest = a && path.startsWith(a + "/") ? path.slice(a.length + 1) : path;
  return rest.split("/")[0];
}
export function activate(comp: string, path: string) {
  if (S.sketching.value?.returnTo.view) finishSketch();
  else S.sketching.value = null;
  endCommand();
  S.active.value = { comp, path }; S.sel.value = [];
}

/** A click in the view while a command is running. Returns false when nobody wanted it. */
export function commandPick(s: Sel | null, x: number, y: number): boolean {
  const c = S.cmd.value;
  if (!c) return false;
  if (!s) return c.kind !== "measure" ? true : false;
  if (c.kind === "sketchplane") { if (frameOf(s)) { if (elsewhere(s, c.comp)) enter(s); if (s.comp === S.active.value.comp) newSketch(s); } return true; }
  if (c.kind === "measure") { const l = c.picks.some((p: Sel) => S.same(p, s)) ? c.picks.filter((p: Sel) => !S.same(p, s)) : [...c.picks.slice(-1), s]; measure(l); return true; }
  if (c.kind === "study") {
    if (s.kind !== "face" || !c.field) return true;
    const a = S.active.value.path, rest = a ? s.path.slice(a.length + 1) : s.path;
    const v: any = { faces: S.asRef(s) };
    if (rest) v.on = rest;
    if (c.field === "support") S.cmd.value = { ...c, supports: [...c.supports, c.heat ? { ...v, temperature: 20 } : { ...v, kind: "fixed" }] };
    else S.cmd.value = { ...c, loads: [...c.loads, c.heat ? { ...v, watts: 1 } : { ...v, force: 100 }] };
    return true;
  }
  if (c.kind === "joint" && c.field) {
    const a = S.active.value.path, rest = a ? s.path.slice(a.length + 1) : s.path;
    if (a && s.path !== a && !s.path.startsWith(a + "/")) return true;
    if (s.kind === "instance" && !rest) return true;
    const v: any = { ref: s.kind === "instance" ? "origin" : S.asRef(s) };
    if (rest) v.on = rest;
    S.cmd.value = { ...c, values: { ...c.values, [c.field]: v }, field: c.field === "a" && !c.values.b ? "b" : null };
    return true;
  }
  if (c.kind === "feature") {
    if (elsewhere(s, c.comp)) {
      if (c.editing || c.spec.params.some((p: any) => isPick(p) && c.values[p.name] != null)) { S.toast(t("That belongs to another part: a feature works inside one part")); return true; }
      enter(s);
      c.comp = s.comp; c.path = s.path; delete c.values.op; defaults(c);
    }
    // a click on a region of a sketch always chooses the profile, even when no field is active (the whole sketch was filled in)
    const p = c.spec.params.find((p: any) => p.name === c.field) ?? (s.kind === "region" ? c.spec.params.find((p: any) => p.type === "profile") : undefined);
    if (p && p.name !== c.field && s.kind === "region") c.field = p.name;
    if (c.type === "hole" && s.kind === "face" && s.info?.t === "plane") {
      const f = faceFrame(s.info.c, s.info.d), q = vp.value!.onPlane(f, x, y);
      const pt = q ? q.map(v => Math.round(v * 2) / 2) : [0, 0];
      const cur = refOf(c.values.on) === s.ref && Array.isArray(c.values.at) ? c.values.at : [];
      change({ on: S.asRef(s), at: [...cur, pt] }, { field: "on" });
      return true;
    }
    if (c.type === "hole" && s.kind === "sketch") { change({ at: s.ref }); return true; }
    if (!p) return true;
    const n = { ...c, values: { ...c.values } };
    putIn(n, p, s);
    let field = c.field;
    if (single(p)) field = c.spec.params.find((q: any) => q !== p && isPick(q) && q.required && n.values[q.name] == null)?.name ?? field;
    change(n.values, { field });
    return true;
  }
  return false;
}
/** What can be picked right now: by kind, and with the pick itself at hand also by what it is (a straight edge, a flat face). */
export type Allow = (k: Sel["kind"], s?: Sel) => boolean;
export function allowed(): Allow {
  const c = S.cmd.value;
  if (S.sketching.value) { const tl = S.sketching.value.tool; return k => (tl === "project" ? k === "edge" || k === "vertex" : tl === "sintersect" ? k === "face" || k === "body" : false); }
  if (!c) { const a = S.active.value; void a; return k => k !== "sketch_pt" && k !== "region" && k !== "vertex"; }
  if (c.kind === "sketchplane") return k => k === "plane" || k === "face";
  if (c.kind === "measure") return k => ["face", "edge", "vertex"].includes(k);
  if (c.kind === "joint") return k => !!c.field && ["face", "edge", "vertex", "plane"].includes(k);
  if (c.kind === "study") return k => !!c.field && k === "face";
  if (c.kind === "move") return () => false;
  if (c.type === "hole") return k => k === "face" || k === "sketch";
  const p = c.spec?.params.find((p: any) => p.name === c.field);
  // no field is waiting for a pick: a region of a sketch still chooses the profile
  if (!p && c.spec?.params.some((q: any) => q.type === "profile")) return k => k === "region";
  const l = p ? kinds(p) : [];
  return (k, s) => (s ? accepts(p, s) : l.includes(k));
}
/** The filter of the field that takes picks now, while a feature dialog is open. */
export function activeFilter() {
  const c = S.cmd.value;
  if (c?.kind !== "feature" || c.type === "hole" || !c.field) return null;
  return filterOf(c.spec?.params.find((p: any) => p.name === c.field));
}
export const wantRegions = () => {
  const c = S.cmd.value;
  if (!c) return false;
  if (c.kind === "sketchplane") return true;
  return c.kind === "feature" && c.spec.params.some((p: any) => p.type === "profile" || p.name === "sections" || (p.name === c.field && ["plane", "axis"].includes(p.type)));
};

export const wantOrigin = () => {
  const c = S.cmd.value, p = c?.kind === "feature" && c.spec.params.find((p: any) => p.name === c.field);
  return c?.kind === "sketchplane" || (!!p && c.type !== "hole" && (["plane", "axis"].includes(p.type) || p.name === "by"));
};

/** An arrow in the view that sets the main distance. */
export function handle(): { o: V3; d: V3; param: string; value: number; sign: number; scale?: number } | null {
  const c = S.cmd.value, k = c && S.doc.value?.components[c.comp];
  if (c?.kind !== "feature" || !k) return null;
  const num = (v: any) => (typeof v === "number" ? v : /^-?[\d.]+( ?mm)?$/.test(String(v ?? "").trim()) ? parseFloat(v) : null);
  if (c.type === "extrude" && (c.values.extent ?? "blind") !== "through" && c.values.extent !== "to") {
    const v = num(c.values.distance);
    if (v == null) return null;
    const src = c.base ?? k, sk = typeof c.values.profile === "string" ? src.sketches[c.values.profile] : null;
    const sign = (c.values.op === "cut" ? -1 : 1) * (c.values.reverse ? -1 : 1);
    if (sk) {
      const r = c.values.regions?.[0]?.at ?? sk.regions?.[0]?.point ?? [0, 0], f = sk.frame;
      return { o: [0, 1, 2].map(i => f.o[i] + f.x[i] * r[0] + f.y[i] * r[1]) as V3, d: f.z, param: "distance", value: c.values.extent === "symmetric" ? v / 2 : v, sign };
    }
  }
  if (c.type === "offset_face" && Array.isArray(c.values.faces)) {
    const v = num(c.values.d), r = c.values.faces[0], s = vp.value?.items.flatMap(i => i.g.names?.faces.filter((f: any) => f.n === refOf(r)) ?? [])[0];
    if (v != null && s) return { o: s.c, d: s.d, param: "d", value: v, sign: 1 };
  }
  if ((c.type === "chamfer" || c.type === "fillet") && Array.isArray(c.values.edges) && c.values.edges.length) {
    // a chamfer: square to its sloping face, so it starts at 45 degrees and follows the two distances; a fillet: along the first face
    const param = c.type === "chamfer" ? "d" : "r", v = num(c.values[param]), nm = refOf(c.values.edges[0]);
    const g = vp.value?.items.map(i => i.g.names).find((t: any) => t?.edges.some((e: any) => e.n === nm));
    const e = g?.edges.find((e: any) => e.n === nm), fs = e && [0, 1].map(k => g.faces[e.f?.[k]]);
    if (v != null && e && fs[0] && e.a && e.b) {
      const t = [0, 1, 2].map(i => e.b[i] - e.a[i]);
      const cross = (a: number[], b: number[]) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
      const unit = (a: number[]) => { const l = Math.hypot(...a) || 1; return a.map(x => x / l); };
      const dot = (a: number[], b: number[]) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
      // into the face, square to the edge
      const into = (f: any) => { const u = unit(cross(f.d, t)); return dot(u, [0, 1, 2].map(i => f.c[i] - e.m[i])) < 0 ? u.map(x => -x) : u; };
      const u0 = into(fs[0]);
      let dir = u0, scale = 1;
      const d2 = c.type === "chamfer" ? num(c.values.d2) : null;
      if (c.type === "chamfer" && fs[1] && !(c.values.angle > 0)) {
        const u1 = into(fs[1]), d1 = d2 ?? v;
        const nn = unit(cross(t, [0, 1, 2].map(i => u1[i] * d1 - u0[i] * v)));
        const k = dot(nn, u0);
        if (Math.abs(k) > 1e-6) { dir = k < 0 ? nn.map(x => -x) : nn; scale = Math.abs(k); }
      }
      return { o: e.m as V3, d: dir as V3, param, value: v, sign: 1, scale };
    }
  }
  if (c.type === "plane" && c.values.base) {
    const v = num(c.values.offset), f = ORIGIN[refOf(c.values.base)];
    if (v != null && f) return { o: f.o, d: f.z, param: "offset", value: v, sign: 1 };
  }
  return null;
}

effect(() => { S.sel.value; S.active.value; S.docId.value; S.presence(); });
