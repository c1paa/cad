// A model in a web browser: look around, take apart, cut open, measure. The data comes from a server, from the computer
// that shares the document, or from the page itself when the model was exported as one HTML file.
import { render } from "preact";
import { signal, effect, computed } from "@preact/signals";
import { THREE, Viewport, vec, type Geo } from "../viewport";
import type { Doc, Sel, V3 } from "../store";
import { T, when } from "./text";
import "../vars.css";
import "./viewer.css";

interface Node { path: string; name: string; xf: number[]; bodies: any[]; children?: Node[]; material?: string; mass_g?: number }
interface Scene { name: string; time: number; by: string; tree: Node; meshes: string[]; motions?: any[] }

const inline = document.getElementById("model") ? JSON.parse(document.getElementById("model")!.textContent!) : null;
const doc = location.pathname.split("/v/")[1]?.replace(/\/.*$/, "") ?? "";
const key = decodeURIComponent(location.hash.slice(1));
const token = inline ? "" : localStorage.getItem("token") ?? "";
const head: Record<string, string> = { ...(key ? { "x-key": key } : {}), ...(token ? { authorization: "Bearer " + token } : {}) };
const call = async (path: string, body?: any) => {
  const r = await fetch(`/api/doc/${doc}${path}`, { headers: { ...head, "content-type": "application/json" }, ...(body ? { method: "POST", body: JSON.stringify(body) } : {}) });
  const v = await r.json();
  if (!r.ok) throw new Error(v.error ?? r.statusText);
  return v;
};

const scene = signal<Scene | null>(null), fail = signal(""), role = signal("look"), hidden = signal<Record<string, boolean>>({}), open = signal<Record<string, boolean>>({});
const explode = signal(0), cut = signal<{ a: number; p: number; flip: boolean } | null>(null), edges = signal(true), persp = signal(false), picks = signal<Sel[]>([]), tool = signal<"" | "measure" | "note">(""), busy = signal(true);
const notes = signal<any[]>([]), side = signal(innerWidth > 760), dark = signal(matchMedia("(prefers-color-scheme: dark)").matches), motion = signal<{ i: number; t: number; play: boolean } | null>(null);
const nodes = computed(() => { const l: { n: Node; d: number; up: string[] }[] = []; const go = (n: Node, d: number, up: string[]) => { l.push({ n, d, up }); n.children?.forEach(c => go(c, d + 1, [...up, n.path])); }; if (scene.value) go(scene.value.tree, 0, []); return l; });

async function inflate(b: ArrayBuffer): Promise<ArrayBuffer> {
  return new Response(new Blob([b]).stream().pipeThrough(new DecompressionStream("deflate"))).arrayBuffer();
}

class View extends Viewport {
  geos = new Map<string, Promise<Geo | null>>();
  load(h: any): Promise<Geo | null> {
    let p = this.geos.get(h);
    if (!p) {
      p = (async () => {
        const raw = inline ? Uint8Array.from(atob(inline.meshes[h]), c => c.charCodeAt(0)).buffer : await (await fetch(`/api/doc/${doc}/mesh/${h}`, { headers: head })).arrayBuffer();
        const b = await inflate(raw), g = this.decode(b);
        const n = new Uint32Array(b, 0, 5), end = 20 + n[0] * 24 + n[1] * 4 + (n[2] + 1) * 4 + n[3] * 12 + (n[4] + 1) * 4;
        const f = JSON.parse(new TextDecoder().decode(new Uint8Array(b, end)));
        const P = (i: number): V3 => [g.epos[i * 3], g.epos[i * 3 + 1], g.epos[i * 3 + 2]], verts: any[] = [];
        g.names = {
          faces: f.faces.map((x: any, i: number) => ({ n: "f" + i, t: x[0], area: x[1], r: x[2], nrm: x[3], c: null })),
          edges: f.edges.map((x: any, i: number) => { const a = P(g.edgeStart[i]), c = P(g.edgeStart[i + 1] - 1); verts.push({ n: "v" + verts.length, p: a }, { n: "v" + (verts.length + 1), p: c }); return { n: "e" + i, t: x[0], l: x[1], r: x[2], a, b: c, m: P((g.edgeStart[i] + g.edgeStart[i + 1]) >> 1) }; }),
          verts,
        };
        g.topo = Promise.resolve(g.names);
        return g;
      })().catch(() => null);
      this.geos.set(h, p);
    }
    return p;
  }
}
let v: View;
const M = (x: number[]) => new THREE.Matrix4().set(x[0], x[1], x[2], x[3], x[4], x[5], x[6], x[7], x[8], x[9], x[10], x[11], 0, 0, 0, 1);

/** The tree as the 3D view knows documents: one flat list of placed parts. */
function asDoc(): Doc {
  const comps: any = {}, inst: any[] = [], s = scene.value!, box = new THREE.Box3(), mid = new Map<string, THREE.Vector3>();
  const off = (p: string): boolean => !!hidden.value[p] || (p !== "" && off(p.includes("/") ? p.slice(0, p.lastIndexOf("/")) : ""));
  const mo = motion.value && s.motions?.[motion.value.i], fr = mo ? Math.min(mo.frames.length - 1, Math.round(motion.value!.t * (mo.frames.length - 1))) : 0;
  for (const { n } of nodes.value) {
    const id = "n" + n.path.replaceAll("/", "_");
    comps[id] = { id, name: n.name, bodies: n.bodies.map((b, i) => ({ id: "b" + i, name: b.name, mesh: b.mesh, color: b.color, hidden: !!hidden.value[n.path + ":" + i] })), features: [], instances: [], joints: [], sketches: {}, datums: {} };
    const m = M(mo?.frames[fr][n.path] ?? n.xf), b = new THREE.Box3();
    n.bodies.forEach(x => b.expandByPoint(new THREE.Vector3().applyMatrix4(m)).expandByPoint(vec(x.size).applyMatrix4(m)));
    if (n.bodies.length) { const g = v.got.get(n.bodies[0].mesh); const c = g ? g.geo.boundingBox!.clone().applyMatrix4(m) : b; mid.set(n.path, c.getCenter(new THREE.Vector3())); box.union(c); }
    inst.push({ id: n.path || "_", name: n.name, component: id, m, hidden: off(n.path), path: n.path });
  }
  const c = box.getCenter(new THREE.Vector3());
  const list = inst.map(i => {
    const m = i.m.clone(), p = mid.get(i.path);
    if (explode.value && p) { const d = p.clone().sub(c).multiplyScalar(explode.value * 1.6); m.premultiply(new THREE.Matrix4().makeTranslation(d)); }
    const e = m.elements;
    return { id: i.id.replaceAll("/", "_"), name: i.name, component: i.component, hidden: i.hidden, xf: [e[0], e[4], e[8], e[12], e[1], e[5], e[9], e[13], e[2], e[6], e[10], e[14]] };
  });
  comps.root = { id: "root", name: s.name, bodies: [], features: [], instances: list, joints: [], sketches: {}, datums: {} };
  return { id: "x", name: s.name, components: comps } as any;
}
const nodeOf = (s: Sel) => nodes.value.find(x => "n" + x.n.path.replaceAll("/", "_") === s.comp)?.n;

async function load() {
  try {
    busy.value = true;
    const s: Scene = inline ? inline.scene : await call("/scene");
    const first = !scene.value;
    (await Promise.all(s.meshes.map(async h => [h, await v.load(h)] as const))).forEach(([h, g]) => g && v.got.set(h, g));
    scene.value = s;
    document.title = s.name;
    if (first && (s.tree.children?.length ?? 0) <= 12) open.value = { "": true };
    fail.value = "";
  } catch (e: any) { fail.value = e.message; }
  busy.value = false;
}

// --- measuring
const pt = (s: Sel): THREE.Vector3[] => {
  const it = v.items.find(i => i.path === s.path && i.comp === s.comp && i.body.id === s.body);
  if (!it) return [];
  const g = it.g, out: THREE.Vector3[] = [], add = (a: ArrayLike<number>, i: number) => out.push(new THREE.Vector3(a[i * 3], a[i * 3 + 1], a[i * 3 + 2]).applyMatrix4(it.xf));
  if (s.kind === "vertex") return [vec(s.at as V3).applyMatrix4(it.xf)];
  if (s.kind === "edge") for (let i = g.edgeStart[s.idx!]; i < g.edgeStart[s.idx! + 1]; i++) add(g.epos, i);
  else { const p = g.geo.getAttribute("position").array, ix = g.geo.index!.array, seen = new Set<number>(); for (let i = g.faceStart[s.idx!]; i < g.faceStart[s.idx! + 1]; i++) if (!seen.has(ix[i])) { seen.add(ix[i]); add(p, ix[i]); } }
  return out;
};
const f2 = (x: number) => String(Math.round(x * 100) / 100);
function facts(): [string, string][] {
  const l = picks.value, one = l[l.length - 1], out: [string, string][] = [];
  if (!one) return out;
  const n = nodeOf(one);
  if (l.length < 2) {
    if (n) { out.push([T("Part", "Деталь"), n.name]); if (n.material) out.push([T("Material", "Материал"), n.material + (n.mass_g ? `, ${f2(n.mass_g)} ${T("g", "г")}` : "")]); const b = n.bodies[Number((one.body ?? "b0").slice(1))]; if (b) out.push([T("Size", "Размер"), b.size.map(f2).join(" × ")]); }
    const i = one.info as any;
    if (one.kind === "face") { if (i.t === "cylinder") out.push(["⌀", f2(i.r * 2)]); out.push([T("Area", "Площадь"), f2(i.area) + " mm²"]); }
    if (one.kind === "edge") { if (i.t === "circle") out.push(["⌀", f2(i.r * 2)]); out.push([T("Length", "Длина"), f2(i.l) + " mm"]); }
    return out;
  }
  const [a, b] = l.slice(-2), A = pt(a), B = pt(b), ia = a.info as any, ib = b.info as any;
  const dir = (s: Sel) => vec((s.info as any).nrm).transformDirection(v.items.find(i => i.path === s.path && i.comp === s.comp && i.body.id === s.body)!.xf);
  if (a.kind === "face" && b.kind === "face" && ia.t === "plane" && ib.t === "plane") {
    const d = Math.abs(dir(a).dot(dir(b)));
    if (d > 0.99999) return [[T("Distance", "Расстояние"), f2(Math.abs(B[0].clone().sub(A[0]).dot(dir(a)))) + " mm"]];
    out.push([T("Angle", "Угол"), f2((Math.acos(Math.min(1, d)) * 180) / Math.PI) + "°"]);
  }
  let best = Infinity, w = new THREE.Vector3();
  for (const p of A) for (const q of B) { const d = p.distanceToSquared(q); if (d < best) { best = d; w = q.clone().sub(p); } }
  const exact = a.kind === "vertex" && b.kind === "vertex";
  out.push([T("Distance", "Расстояние"), (exact ? "" : "≈ ") + f2(Math.sqrt(best)) + " mm"], ["X Y Z", [w.x, w.y, w.z].map(x => f2(Math.abs(x))).join("  ")]);
  return out;
}

// --- pointer: left turns, right or middle moves, wheel zooms; fingers do the same
function pointers(el: HTMLElement) {
  const p = new Map<number, [number, number]>(); let moved = 0, btn = 0;
  const xy = (e: PointerEvent): [number, number] => { const r = el.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top]; };
  el.addEventListener("contextmenu", e => e.preventDefault());
  el.addEventListener("pointerdown", e => { el.setPointerCapture(e.pointerId); p.set(e.pointerId, xy(e)); if (p.size === 1) { moved = 0; btn = e.button; } });
  el.addEventListener("pointermove", e => {
    const q = xy(e), o = p.get(e.pointerId);
    if (!o) { if (tool.value || e.pointerType === "mouse") hover(q); return; }
    const dx = q[0] - o[0], dy = q[1] - o[1];
    if (p.size === 2) {
      const other = [...p.entries()].find(([i]) => i !== e.pointerId)![1], d0 = Math.hypot(o[0] - other[0], o[1] - other[1]), d1 = Math.hypot(q[0] - other[0], q[1] - other[1]);
      v.pan(dx / 2, dy / 2); if (d0 > 8) v.zoom(d0 / d1, (q[0] + other[0]) / 2, (q[1] + other[1]) / 2); moved = 99;
    } else { moved += Math.abs(dx) + Math.abs(dy); if (moved > 3) { if (btn === 0 && !e.shiftKey) v.orbit(dx, dy); else v.pan(dx, dy); } }
    p.set(e.pointerId, q);
  });
  const up = (e: PointerEvent) => { const q = p.get(e.pointerId); p.delete(e.pointerId); if (q && moved <= 4 && e.type === "pointerup" && btn === 0) click(q, e.shiftKey); };
  el.addEventListener("pointerup", up); el.addEventListener("pointercancel", up);
  el.addEventListener("wheel", e => { e.preventDefault(); const r = el.getBoundingClientRect(); if (e.ctrlKey || Math.abs(e.deltaY) >= Math.abs(e.deltaX)) v.zoom(Math.exp(e.deltaY * (e.ctrlKey ? 0.01 : 0.0016)), e.clientX - r.left, e.clientY - r.top); }, { passive: false });
  el.addEventListener("dblclick", () => v.fit());
}
let hot = 0;
function hover(q: [number, number]) { cancelAnimationFrame(hot); hot = requestAnimationFrame(() => { const s = v.pick(q[0], q[1], k => ["face", "edge", "vertex"].includes(k)); v.mark(v.hov, s ? [s] : [], "#3b82f6", 0.18, 3); }); }
function click(q: [number, number], more: boolean) {
  const s = v.pick(q[0], q[1], k => ["face", "edge", "vertex"].includes(k));
  picks.value = !s ? [] : tool.value === "measure" || more ? [...picks.value.slice(-1), s] : [s];
  const n = s && nodeOf(s);
  if (n) open.value = { ...open.value, ...Object.fromEntries((nodes.value.find(x => x.n === n)?.up ?? []).map(u => [u, true])) };
}

const VIEWS: [string, V3, V3][] = [["3D", [1, -1, 0.8], [0, 0, 1]], [T("Front", "Спереди"), [0, -1, 0], [0, 0, 1]], [T("Top", "Сверху"), [0, 0, 1], [0, 1, 0]], [T("Right", "Справа"), [1, 0, 0], [0, 0, 1]], [T("Back", "Сзади"), [0, 1, 0], [0, 0, 1]], [T("Left", "Слева"), [-1, 0, 0], [0, 0, 1]], [T("Below", "Снизу"), [0, 0, -1], [0, -1, 0]]];
const I = ({ d }: { d: string }) => <svg viewBox="0 0 24 24" width="19" height="19" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d={d} /></svg>;
const Btn = ({ d, t, on, f }: any) => <button class={on ? "on" : ""} title={t} aria-label={t} aria-pressed={!!on} onClick={f}><I d={d} /></button>;

function Tree() {
  const sel = picks.value.length ? nodeOf(picks.value[picks.value.length - 1])?.path : null;
  return <div class="tree">{nodes.value.filter(x => x.up.every(u => open.value[u])).map(({ n, d }) => (
    <div class={"ti" + (sel === n.path && d > 0 ? " on" : "") + (hidden.value[n.path] ? " off" : "")} style={{ paddingLeft: 6 + d * 14 + "px" }}>
      <button class="tw" aria-label={T("Expand", "Раскрыть")} onClick={() => (open.value = { ...open.value, [n.path]: !open.value[n.path] })}>{n.children?.length ? (open.value[n.path] ? "▾" : "▸") : ""}</button>
      {n.bodies[0] && <i style={{ background: n.bodies[0].color }} />}
      <span onClick={() => { const it = v.items.find(i => i.comp === "n" + n.path.replaceAll("/", "_")); if (it) picks.value = [{ kind: "body", ref: it.body.id, body: it.body.id, comp: it.comp, path: it.path, info: it.body } as any]; }}>{n.name}</span>
      <button class="eye" aria-label={T("Show or hide", "Показать или скрыть")} onClick={() => (hidden.value = { ...hidden.value, [n.path]: !hidden.value[n.path] })}><I d={hidden.value[n.path] ? "M4 4l16 16M9.500 5.500A10 10 0 0121 12a16 16 0 01-2.500 3M6 7.500A15 15 0 003 12c2 4 5 6.500 9 6.500a9 9 0 003.500-.700" : "M3 12c2-4 5-6.500 9-6.500S19 8 21 12c-2 4-5 6.500-9 6.500S5 16 3 12zM12 9.500a2.500 2.500 0 100 5 2.500 2.500 0 000-5z"} /></button>
    </div>))}</div>;
}
function Notes() {
  const can = ["comment", "edit", "owner"].includes(role.value), text = signal("");
  const send = async (el: HTMLTextAreaElement) => {
    const t = el.value.trim(); if (!t) return;
    let name = localStorage.getItem("name") ?? ""; if (!name && !token) { name = prompt(T("Your name", "Ваше имя")) ?? ""; localStorage.setItem("name", name); }
    const s = picks.value[0];
    await call("/comments", { text: t, name, on: s ? nodeOf(s)?.name : undefined }).catch(e => alert(e.message)); el.value = ""; await getNotes();
  };
  void text;
  return <div class="notes">{notes.value.filter(n => !n.resolved).map(n => <div><b>{n.by}</b> <small>{when(n.time)}{n.on ? ` · ${n.on}` : ""}</small><p>{n.text}</p></div>)}
    {!notes.value.length && <p class="dim">{T("No comments yet", "Комментариев пока нет")}</p>}
    {can && <><textarea rows={3} placeholder={picks.value[0] ? T("About the selected part…", "О выбранной детали…") : T("Comment…", "Комментарий…")} onKeyDown={e => { if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) send(e.currentTarget); }} /><button class="pri" onClick={e => send((e.currentTarget.previousSibling as HTMLTextAreaElement))}>{T("Send", "Отправить")}</button></>}</div>;
}
const getNotes = async () => { if (!inline && role.value !== "look") notes.value = (await call("/comments").catch(() => ({ comments: [] }))).comments; };

function App() {
  const s = scene.value, c = cut.value, fs = facts(), mo = s?.motions?.length ? motion.value : null;
  return <>
    <header>
      <Btn d="M4 6h16M4 12h16M4 18h16" t={T("Parts", "Детали")} on={side.value} f={() => (side.value = !side.value)} />
      <h1>{s?.name ?? "Tenon"}</h1>{s?.time ? <small>{s.by ? s.by + ", " : ""}{when(s.time)}</small> : null}
      <span class="sp" />
      {!inline && role.value !== "look" && <Btn d="M4 5h16v11H9l-5 4z" t={T("Comments", "Комментарии")} on={tool.value === "note"} f={() => { tool.value = tool.value === "note" ? "" : "note"; getNotes(); }} />}
      {!inline && role.value !== "look" && <button class="txt" onClick={e => { navigator.clipboard?.writeText(location.href); (e.currentTarget as any).textContent = T("Copied: paste it in Tenon, Share", "Скопировано: вставьте в Tenon, «Поделиться»"); }}>{T("Open in Tenon", "Открыть в Tenon")}</button>}
    </header>
    {s && side.value && <aside><Tree /></aside>}
    {tool.value === "note" && <aside class="right"><Notes /></aside>}
    {fs.length > 0 && <div class="facts">{fs.map(([a, b]) => <div><span>{a}</span><b>{b}</b></div>)}</div>}
    {s && <footer>
      {(c || explode.value > 0 || tool.value === "explode" as any || mo) && <div class="sl">
        {c && <><span class="seg">{["X", "Y", "Z"].map((n, i) => <button class={c.a === i ? "on" : ""} onClick={() => (cut.value = { ...c, a: i })}>{n}</button>)}</span><input type="range" min="0" max="1" step="0.002" value={c.p} aria-label={T("Section", "Сечение")} onInput={e => (cut.value = { ...c, p: +e.currentTarget.value })} /><button class="txt" onClick={() => (cut.value = { ...c, flip: !c.flip })}>⇄</button></>}
        {explode.value > 0 && <label>{T("Apart", "Разнести")}<input type="range" min="0.01" max="1.5" step="0.01" value={explode.value} onInput={e => (explode.value = +e.currentTarget.value)} /></label>}
        {mo && <label>{s.motions!.length > 1 ? <select value={mo.i} onChange={e => (motion.value = { i: +e.currentTarget.value, t: 0, play: true })}>{s.motions!.map((m, i) => <option value={i}>{m.name}</option>)}</select> : s.motions![0].name}<input type="range" min="0" max="1" step="0.001" value={mo.t} onInput={e => (motion.value = { ...mo, t: +e.currentTarget.value, play: false })} /></label>}
      </div>}
      <div class="tools">
        <Btn d="M4 9V4h5M15 4h5v5M20 15v5h-5M9 20H4v-5M9 9h6v6H9z" t={T("Fit", "Показать всё")} f={() => v.fit()} />
        <select aria-label={T("View", "Вид")} value="" onChange={e => { const w = VIEWS[+e.currentTarget.value]; v.look(w[1], w[2]); setTimeout(() => v.fit(), 280); e.currentTarget.value = ""; }}><option value="" disabled selected>{T("View", "Вид")}</option>{VIEWS.map((w, i) => <option value={i}>{w[0]}</option>)}</select>
        <i />
        <Btn d="M12 3l8 4.500v9L12 21l-8-4.500v-9zM12 3v18" t={T("Section", "Сечение")} on={!!c} f={() => (cut.value = c ? null : { a: 1, p: 0.5, flip: false })} />
        {nodes.value.length > 2 && <Btn d="M9 9h6v6H9zM4 4l3 3M20 4l-3 3M4 20l3-3M20 20l-3-3" t={T("Take apart", "Разнести детали")} on={explode.value > 0} f={() => (explode.value = explode.value ? 0 : 0.6)} />}
        <Btn d="M3 16L16 3l5 5L8 21zM7 12l2 2M10 9l3 3M13 6l2 2" t={T("Measure", "Измерить")} on={tool.value === "measure"} f={() => { tool.value = tool.value === "measure" ? "" : "measure"; picks.value = []; }} />
        {s.motions?.length ? <Btn d={mo?.play ? "M8 5v14M16 5v14" : "M7 4l13 8-13 8z"} t={T("Motion", "Движение")} on={!!mo} f={() => { motion.value = !mo ? { i: 0, t: 0, play: true } : mo.play ? { ...mo, play: false } : { ...mo, play: true }; if (motion.value?.play) tick(); }} /> : null}
        <i />
        <Btn d="M12 3l8 4.500v9L12 21l-8-4.500v-9zM4 7.500l8 4.500 8-4.500M12 12v9" t={T("Edges", "Рёбра")} on={edges.value} f={() => (edges.value = !edges.value)} />
        <Btn d="M5 5l4 2v10l-4 2zM9 7h6l4-2v14l-4-2H9" t={T("Perspective", "Перспектива")} on={persp.value} f={() => { persp.value = !persp.value; }} />
        <Btn d="M20 14A8 8 0 1110 4a6.500 6.500 0 0010 10z" t={T("Dark", "Тёмная тема")} on={dark.value} f={() => (dark.value = !dark.value)} />
      </div>
    </footer>}
    {busy.value && !s && !fail.value && <div class="msg">{T("Loading…", "Загрузка…")}</div>}
    {fail.value && <div class="msg"><b>{T("This model cannot be shown", "Модель не открывается")}</b><p>{fail.value}</p></div>}
  </>;
}
let last = 0;
function tick() {
  const m = motion.value; if (!m?.play) { last = 0; return; }
  const now = performance.now(), mo = scene.value!.motions![m.i];
  if (last) motion.value = { ...m, t: (m.t + (now - last) / 1000 / (mo.seconds || 4)) % 1 };
  last = now; requestAnimationFrame(tick);
}

v = new View(document.getElementById("gl")!);
pointers(document.getElementById("gl")!);
(window as any).__v = { v, scene, cut, explode, picks, motion };
effect(() => { document.documentElement.classList.toggle("dark", dark.value); v.setDark(dark.value); });
effect(() => { v.persp = persp.value; v.invalidate(); });
effect(() => {
  if (!scene.value) return;
  const c = cut.value, d = asDoc(), m = !!motion.value;
  if (c) {
    const b = full(), a = ["x", "y", "z"][c.a] as "x", o = b.getCenter(new THREE.Vector3()), z: V3 = [0, 0, 0]; z[c.a] = 1;
    o[a] = b.min[a] + (b.max[a] - b.min[a]) * c.p;
    v.setClip({ o: [o.x, o.y, o.z], x: [0, 0, 0], y: [0, 0, 0], z }, c.flip);
  } else v.setClip(null);
  v.setDark(dark.value);
  v.update(d, { active: { comp: "root", path: "" }, override: null, hidden: {}, opts: { edges: edges.value, wire: false }, sketch: null, wantRegions: false, wantOrigin: false }).then(() => { if (!m) v.mark(v.marks, picks.value, "#f97316", 0.3, 3); });
});
effect(() => v.mark(v.marks, picks.value, "#f97316", 0.3, 3));
function full() { const b = new THREE.Box3(); for (const { n } of nodes.value) for (const x of n.bodies) { const g = v.got.get(x.mesh); if (g) b.union(g.geo.boundingBox!.clone().applyMatrix4(M(n.xf))); } return b; }
render(<App />, document.getElementById("app")!);
addEventListener("keydown", e => { if (e.key === "Escape") { picks.value = []; tool.value = ""; } if (e.key === "f" || e.key === "F6") v.fit(); });

(async () => {
  if (!inline) {
    try { const i = await call(""); role.value = i.role; } catch (e: any) { fail.value = e.message; busy.value = false; return; }
    const live = () => {
      const ws = new WebSocket(`${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/sync/${doc}`);
      let t = 0;
      ws.onopen = () => ws.send(JSON.stringify({ t: "hello", v: 2, web: true, name: localStorage.getItem("name") || T("web browser", "браузер"), key, token }));
      ws.onmessage = e => { const m = JSON.parse(e.data); if (m.t === "model") { clearTimeout(t); t = setTimeout(load, 700) as any; } if (m.t === "note") getNotes(); if (m.t === "error") { fail.value = m.text; ws.onclose = null; } };
      ws.onclose = () => setTimeout(live, 4000);
    };
    live();
  }
  await load();
})();
