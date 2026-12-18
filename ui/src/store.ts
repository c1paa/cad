import { batch, computed, signal } from "@preact/signals";
import * as api from "./api";
import { lang, t } from "./i18n";

export type V3 = [number, number, number];
export interface Frame { o: V3; x: V3; y: V3; z: V3 }
export interface BodyInfo { id: string; name: string; mesh: number; color: string; hidden: boolean; min: V3; max: V3; volume: number; by: string; is_mesh: boolean; reference?: boolean; surface?: boolean }
export interface Feature { id: string; component: string; type: string; name: string; suppressed?: boolean; params: any; entities?: [string, any][]; constraints?: [string, any][]; by?: string }
export interface Status { id: string; state: "ok" | "warning" | "error" | "suppressed"; messages?: string[]; ms: number }
export interface Instance { id: string; name: string; component: string; xf: number[]; at: V3; rot: V3; fixed: boolean; hidden: boolean }
export interface Joint { id: string; name: string; type: string; params: any; free: string[]; problem?: string }
/** what keeps a sketch from closing (crates/core/src/sketch_check.rs) */
export interface SketchAnalysis { tol: number; open?: { point: string; at: [number, number]; nearest?: { point: string; distance: number } }[]; near?: { a: string; b: string; distance: number }[]; almost_hv?: { line: string; angle: number; want: string }[]; degenerate?: { entity: string; why: string }[] }
export interface SketchView { entities: any[]; constraints: any[]; dof: number; solved: boolean; errors: string[]; groups?: string[][]; suggest?: string[]; analysis?: SketchAnalysis; frame: Frame; regions?: any[]; region_mesh?: any[] }
export interface Comp {
  id: string; name: string; color: string; material: string; note: string; features: Feature[]; bodies: BodyInfo[]; status: Status[];
  sketches: Record<string, SketchView>; datums: Record<string, any>; instances: Instance[]; joints: Joint[]; claim?: { by: string; note: string };
  /** the geometry comes from another document */
  link?: { file: string; doc: string; comp: string; config?: string | null };
}
export interface Req { id: string; expr: string; text?: string; component?: string; study?: string; by?: string; state: "pass" | "fail" | "unknown"; values: Record<string, number>; error?: string }
/** A measurement kept in the document (decisions/0026); value is a number or [x, y, z] */
export interface Meas { id: string; name: string; component: string; kind: string; measured_as?: string; of: any[]; use: string; state: "ok" | "lost" | "error"; value?: number | number[]; unit?: string; points?: number[][]; error?: string; warnings?: string[] }
export interface Doc {
  id: string; name: string; file: string | null; rev: number; busy: string[]; params: any[]; components: Record<string, Comp>; comments: any[]; versions: any[]; studies?: any[]; motions?: { id: string; name: string; p: any }[]; explodes?: { id: string; name: string; component: string; steps: { parts: string[]; move: number[]; note?: string }[] }[]; cams?: { id: string; name: string; component: string; setup: any; ops: any[] }[]; animations?: import("./anim").Anim[];
  configs?: { id: string; name: string; params: Record<string, string>; suppress: string[] }[]; config?: string; param_links?: { id: string; file: string; doc: string }[]; requirements?: Req[]; measurements?: Meas[];
  /** units of the window (decisions/0051): mm cm m in ft, deg rad, digits after the point */
  units?: string; angle_units?: string; decimals?: number;
  log: any[]; can_undo: boolean; can_redo: boolean; saved: boolean; may: "view" | "comment" | "edit"; plugins: Record<string, any>;
}

/** What can be selected: geometry carries a reference that the tools understand. */
export interface Sel {
  kind: "face" | "edge" | "vertex" | "body" | "sketch" | "region" | "sketch_ent" | "sketch_pt" | "plane" | "axis" | "feature" | "instance" | "joint" | "component";
  ref: string;
  comp: string;
  /** instance path of the occurrence */
  path: string;
  at?: V3;
  body?: string;
  mesh?: number;
  idx?: number;
  region?: any;
  info?: any;
}
export const same = (a: Sel, b: Sel) => a.kind === b.kind && a.ref === b.ref && a.path === b.path && a.comp === b.comp && JSON.stringify(a.region) === JSON.stringify(b.region) && a.idx === b.idx;

export const app = signal<any>(null);
export const online = signal(true);
/** the start page shown over the open documents, from the house tab */
export const home = signal(false);
export const docs = signal<{ id: string; name: string; file: string | null }[]>([]);
export const docId = signal<string | null>(null);
export const doc = signal<Doc | null>(null);
/** component that is being worked on, and the instance through which it was reached */
export const active = signal<{ comp: string; path: string }>({ comp: "root", path: "" });
export const sel = signal<Sel[]>([]);
export const hover = signal<Sel | null>(null);
export const toasts = signal<{ id: number; text: string; kind: "error" | "info" | "ai" }[]>([]);
export const busy = signal(0);
export const panel = signal<string | null>(null);
export const dialog = signal<any>(null);
/** Asks for one line of text in a dialog of the window (the native window has no prompt()). Null when cancelled. */
export function ask(label: string, value = "", title?: string): Promise<string | null> {
  return new Promise(res => { dialog.value = { kind: "ask", title: title ?? label, label, value, ok: (v: string) => res(v), cancel: () => res(null) }; });
}
/** Asks a yes-or-no question in a dialog of the window (the native window has no confirm()). */
export function confirmAsk(text: string, title: string, ok: string): Promise<boolean> {
  return new Promise(res => { dialog.value = { kind: "ask", title, note: text, noInput: true, okLabel: ok, ok: () => res(true), cancel: () => res(false) }; });
}
// in a plain browser the file dialogs ask for a path in a dialog of the window
api.setAskPath((title, value) => ask(title, value, title));
export const knocks = signal<any[]>([]);
export const menu = signal<{ x: number; y: number; items: any[]; trigger?: HTMLButtonElement; keyboard?: boolean } | null>(null);
export const people = signal<Record<string, any>>({});
export const agents = signal<Record<string, number>>({});
/** running command: a feature dialog, sketch mode, joint, measure... */
export const cmd = signal<any>(null);
export const sketching = signal<{
  id: string; tool: string; construction: boolean;
  returnTo: { tab: string; view?: import("./viewport").CameraView };
} | null>(null);
/** replaces the computed state of one component while something is edited */
export const override = signal<{ comp: string; state: any; hot?: string } | null>(null);
/** the history marker: the model is shown as it was right after this feature; null shows all */
export const rollAt = signal<string | null>(null);
export const hiddenItems = signal<Record<string, boolean>>({});
export const opts = signal({ look: "", edges: true, wire: false, persp: false, grid: true, theme: localStorage.getItem("theme") || "dark", ctxbar: localStorage.getItem("ctxbar") !== "off" });
export const section = signal<any>(null);
/** the section cuts the view with its window closed as well, so that work goes on in the cut view */
export const sectionPanel = signal(false);
/** how far the parts of the assembly are pulled apart in the view; 0 is assembled */
export const explode = signal(0);
/** a kept exploded view being played: its name and how many steps in, fractions part way */
export const explodeView = signal<{ name: string; t: number } | null>(null);
export const tab = signal("Solid");
export const measured = signal<any>(null);
/** the kept measurement whose dimension line the view shows */
export const shownMeasure = signal<string | null>(null);

export const comp = computed(() => doc.value?.components[active.value.comp] ?? null);

let tid = 0;
export function toast(text: string, kind: "error" | "info" | "ai" = "info") {
  const id = ++tid;
  toasts.value = [...toasts.value.slice(-3), { id, text, kind }];
  setTimeout(() => { toasts.value = toasts.value.filter(x => x.id !== id); }, kind === "error" ? 8000 : 3500);
}

/** Runs a tool on the current document and shows what went wrong. */
export async function run(name: string, args: any = {}, quiet = false): Promise<any> {
  busy.value++;
  try {
    const r = await api.tool(name, docId.value && !("doc" in args) ? { doc: docId.value, ...args } : args);
    return r;
  } catch (e: any) {
    if (!quiet) toast(e.message, "error");
    return null;
  } finally {
    busy.value--;
  }
}

let running: Promise<void> | null = null, queued: Promise<void> | null = null;
async function load() {
  const id = docId.value;
  if (!id) return;
  try {
    const d = await api.get(`/api/doc/${id}?me=${encodeURIComponent(api.getMe())}`);
    if (docId.value === id) batch(() => {
      doc.value = d;
      if (!d.components[active.value.comp]) active.value = { comp: "root", path: "" };
    });
  } catch { /* closed meanwhile */ }
}
/** Resolves when the document is at least as new as at the moment of the call. */
export function refresh(): Promise<void> {
  if (!running) return (running = load().finally(() => (running = null)));
  return (queued ??= running.then(() => { queued = null; return refresh(); }));
}

export async function loadState() {
  const s = await api.get("/api/state");
  api.setMe(s.me);
  // a crash last time: show what happened and let the person decide whether to report it
  if (s.crashed && !app.value) setTimeout(() => { if (!dialog.value) dialog.value = { kind: "crash", log: s.crashed, version: s.version }; }, 600);
  app.value = s;
  docs.value = s.docs;
  const last = localStorage.getItem("doc");
  if (!docId.value || !s.docs.some((d: any) => d.id === docId.value)) {
    const d = s.docs.find((d: any) => d.id === last) ?? s.docs[0];
    if (d) show(d.id); else { docId.value = null; doc.value = null; }
  }
}
export function show(id: string) {
  batch(() => {
    home.value = false; docId.value = id; doc.value = null; active.value = { comp: "root", path: "" }; sel.value = []; cmd.value = null; hover.value = null; measured.value = null; shownMeasure.value = null; sketching.value = null; override.value = null; section.value = null; hiddenItems.value = {}; explode.value = 0; explodeView.value = null;
  });
  localStorage.setItem("doc", id);
  refresh();
}

export const isHuman = (n: string) => n === api.getMe() || Object.values(people.value).some((p: any) => p.name === n);

export function start() {
  api.connect(m => {
    if (m.t === "doc" && m.id === docId.value) refresh();
    else if (m.t === "opened" || m.t === "closed") loadState().then(() => { if (m.t === "opened" && !docId.value) show(m.id); });
    else if (m.t === "refresh") refresh();
    else if (m.t === "activity") {
      const a = m.a;
      if (a.by !== api.getMe()) {
        agents.value = { ...agents.value, [a.by]: Date.now() };
        if (a.doc === docId.value) toast(`${a.by}: ${a.label}`, "ai");
      }
    } else if (m.t === "presence" && m.doc === docId.value) people.value = { ...people.value, [m.who.peer ?? m.who.id]: m.who };
    else if (m.t === "bye") { const p = { ...people.value }; delete p[m.peer]; people.value = p; }
    else if (m.t === "knock") knocks.value = m.gone ? knocks.value.filter(k => k.knock !== m.knock) : [...knocks.value, m];
    else if (m.t === "ended") toast(m.text, "error");
    else if (m.t === "people") panel.value === "share" && (panel.value = null, panel.value = "share");
    else if (m.t === "open") show(m.id);
  }, ok => { online.value = ok; if (ok) { loadState(); refresh(); } });
}

// where this person is looking, for the others
let lastP = "";
export function presence() {
  if (!docId.value) return;
  const who = { id: api.clientId, name: api.getMe(), color: app.value?.settings?.color ?? "#e8590c", component: active.value.comp, path: active.value.path, sel: sel.value.slice(0, 5).map(s => ({ kind: s.kind, ref: s.ref, comp: s.comp, path: s.path })) };
  const j = JSON.stringify(who);
  if (j !== lastP) { lastP = j; api.send({ t: "presence", doc: docId.value, who }); }
}

// --- actions used in several places
export async function undo(redo = false) {
  const r = await run("undo", redo ? { redo: true } : {});
  if (r) await refresh();
  return r;
}
/** A document's name as shown: the default name follows the language of the window, whichever language made it. */
export const docName = (n?: string) => (n === "Untitled" || n === "Без имени" ? t("Untitled") : n ?? "");
export async function newDoc() {
  const r = await run("doc_new", { name: t("Untitled"), doc: undefined });
  if (r) { await loadState(); show(r.doc); }
}
export async function openDoc() {
  const p = await api.pickOpen(t("Open"), ["tenon", "step", "stp", "FCStd", "json", "iges", "igs", "stl", "obj", "3mf", "brep", "dxf"]);
  if (p) openPath(p);
}
export async function openPath(p: string) {
  const native = p.toLowerCase().endsWith(".tenon");
  const r = native ? await run("doc_open", { path: p, doc: undefined }) : await run("import_file", { path: p, new_doc: true, doc: undefined });
  if (!r) return;
  await loadState();
  if (native) show(r.doc);
  else { const l = await run("doc_list", { doc: undefined }); const d = l.open[l.open.length - 1]; const n = p.split("/").pop()!.replace(/\.[^.]+$/, ""); show((l.open.find((x: any) => x.name === n) ?? d).doc); importNotes(r); }
}
export function importNotes(r: any) {
  const n = [...(r.notes ?? []), ...(r.problems ?? [])];
  if (n.length) dialog.value = { kind: "text", title: t("Import"), lines: n };
}
export async function importInto() {
  const p = await api.pickOpen(t("Import"), ["step", "stp", "FCStd", "json", "iges", "igs", "stl", "obj", "3mf", "brep", "dxf", "tenon"]);
  if (p) { const r = await run("import_file", { path: p, into: active.value.comp === "root" ? undefined : active.value.comp }); if (r) importNotes(r); }
}
export async function saveAs() {
  const p = await api.pickSave(t("Save as"), (doc.value?.name ?? "model") + ".tenon", ["tenon"]);
  if (p) { const r = await run("doc_save", { path: p, overwrite: true, name: p.split("/").pop()!.replace(/\.tenon$/, "") }); if (r) { toast(r.file); loadState(); } }
}
const solidExportFormats = new Set(["step", "stp", "iges", "igs", "brep", "stl", "obj", "3mf", "glb"]);
export async function exportAs(ext: string, args: any = {}) {
  const c = comp.value, id = docId.value;
  if (!c || !id) return;
  const name = c.id === "root" ? doc.value?.name : c.name;
  // operations that failed leave the geometry as it stood before them: say so before a file is written
  const bad = c.status.filter(x => x.state === "error").map(x => `${c!.features.find(f => f.id === x.id)?.name ?? x.id}${x.messages?.[0] ? ` (${x.messages[0]})` : ""}`);
  if (bad.length) {
    if (solidExportFormats.has(ext.toLowerCase())) {
      toast(t("Fix the failed operations before exporting a 3D model.") + " " + bad.join("; "), "error");
      return;
    }
    const ru = lang.value === "ru";
    const text = ru ? `Модель перестроилась частично. Не прошли: ${bad.join("; ")}. В файл попадёт текущая геометрия, а не то, что задаёт история.` : `The model rebuilt only partly. Failed: ${bad.join("; ")}. The file will hold the current geometry, not what the history describes.`;
    if (!(await confirmAsk(text, ru ? "Экспорт при ошибках истории" : "Export with errors in the history", ru ? "Экспортировать всё равно" : "Export anyway"))) return;
  }
  const p = await api.pickSave(t("Export"), `${name ?? "model"}.${ext}`, [ext]);
  if (p) { const r = await run("export_file", { ...args, doc: id, component: c.id, path: p }); if (r) toast(r.path); }
}
export const toggleHidden = (key: string) => { hiddenItems.value = { ...hiddenItems.value, [key]: !hiddenItems.value[key] }; };
export function removeSelected() {
  const s = sel.value;
  const f = s.filter(x => x.kind === "feature" || x.kind === "sketch").map(x => x.ref);
  const i = s.filter(x => x.kind === "instance");
  const j = s.filter(x => x.kind === "joint");
  if (f.length) run("feature_delete", { features: f });
  i.forEach(x => run("instance_edit", { instance: x.ref, delete: true }));
  j.forEach(x => run("joint_edit", { joint: x.ref, delete: true }));
  const faces = s.filter(x => x.kind === "face");
  if (!f.length && !i.length && !j.length && faces.length) run("feature_add", { component: faces[0].comp, type: "delete_face", params: { faces: faces.map(asRef) } });
  sel.value = [];
}
/** Reference with a position, so that it survives renumbering. */
export const asRef = (s: Sel): any => (s.kind === "face" || s.kind === "edge" || s.kind === "vertex" ? (s.at ? { ref: s.ref, at: s.at.map(v => Math.round(v * 1e4) / 1e4) } : s.ref) : s.ref);

/** Where a linked document lies: links are kept relative to the document that holds them. */
export function linkedPath(file: string): string {
  if (file.startsWith("/")) return file;
  const here = doc.value?.file;
  if (!here) return file;
  const parts = here.split("/").slice(0, -1);
  for (const x of file.split("/")) x === ".." ? parts.pop() : x !== "." && parts.push(x);
  return parts.join("/");
}
/** Take a component out into its own document, open it there. The part's file goes next to the assembly, so the
 * assembly has to be saved first (decisions/0065). */
export async function separate(comp: string) {
  if (!doc.value?.file) {
    if (!(await confirmAsk(t("The part gets a file of its own next to the assembly. Save the assembly first."), t("Open as separate part"), t("Save as")))) return;
    await saveAs();
    await refresh();
    if (!doc.value?.file) return;
  }
  const r = await run("component_link", { action: "extract", component: comp });
  if (!r) return;
  await loadState();
  show(r.document);
  toast(t("The part is a document of its own now; the assembly follows its changes"));
}
/** The document of a linked part, in its own tab: the open one, or opened from its file. */
export async function openLinked(l: { file: string; doc: string }) {
  if (docs.value.some(d => d.id === l.doc)) show(l.doc);
  else await openPath(linkedPath(l.file));
}
/** Bodies built in a component go into a new part with their history (decisions/0064). Without bodies: all of them. */
export async function splitBodies(comp: string, bodies?: string[]) {
  const r = await run("component_split", { component: comp, ...(bodies?.length ? { bodies } : {}) });
  if (!r) return;
  await refresh();
  sel.value = [{ kind: "instance", ref: r.instance, comp: r.component, path: r.instance }];
  const notes = [...(r.fixed_planes ?? []), ...(r.notes ?? [])];
  toast(t("Moved to part") + " " + r.name + (notes.length ? ". " + notes.join("; ") : ""));
}

/** The colour picker of the window: swatches, a code and the system picker (decisions/0066). */
export const colorPick = signal<{ x: number; y: number; cur: string; set: (v: string) => void } | null>(null);
let lastXY = { x: 240, y: 200 };
if (typeof window !== "undefined") window.addEventListener("pointerdown", e => { lastXY = { x: e.clientX, y: e.clientY }; }, true);
export function pickColor(cur: string, set: (v: string) => void) {
  colorPick.value = { x: lastXY.x, y: lastXY.y, cur: cur || "#8899aa", set };
}
