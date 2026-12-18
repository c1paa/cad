// Everything around the view: title bar, toolbar, browser, timeline, dialogs.
import { toolHelpAttrs, toolHelpCatalog, toolHelpAudit, TOOL_HELP_TOP, TOOL_HELP_PALETTE } from "./tool-help";
import { signal, useSignal } from "@preact/signals";
import type { ComponentChildren } from "preact";
import { useEffect, useLayoutEffect, useRef } from "preact/hooks";
import * as api from "./api";
import * as C from "./commands";
import { modeFields, type ChamferMode } from "./chamfer-mode";
import { Icon } from "./icons";
import { lang, setLang, t, tShort } from "./i18n";
import { closeGaps, constrain, defineSketch, mirrorSel, moveSel, offsetSel, removeRedundant, setTool, toggleConstruction } from "./sketcher";
import * as Keys from "./keys";
import * as Lesson from "./lesson";
import { filterOf } from "./pickfilter";
import * as S from "./store";
import * as Studio from "./studio";
import * as U from "./units";
import type { Comp, Feature, Sel } from "./store";
import { camTick, THREE, Viewport } from "./viewport";

const num = (v: number, d = 3) => String(+v.toFixed(d));
const hue = (s: string) => { let h = 0; for (const c of s) h = (h * 31 + c.charCodeAt(0)) % 360; return `hsl(${h} 55% 45%)`; };
const initials = (n: string) => n.split(/[\s_-]+/).map(w => w[0]).slice(0, 2).join("").toUpperCase();
export const Ava = ({ n, color }: { n: string; color?: string }) => <div class="ava" title={n} style={{ background: color ?? hue(n) }}>{initials(n)}</div>;

// ---------------------------------------------------------------- actions, one list for toolbar, palette and keys
export interface Act { id: string; label: string; icon: string; key?: string; group?: string; run: () => void; when?: () => boolean; /** the other forms of the tool, such as a rectangle by its centre */ variants?: Act[]; /** the tool a variant belongs to: hiding and pinning go by it */ fam?: string }
/** Every command with its variants, for the search and the key list. */
export const flat = (l: Act[]): Act[] => l.flatMap(a => a.variants ?? [a]);
const VARIANTS: Record<string, [string, string][]> = {
  rect: [["rect", "Rectangle"], ["crect", "Center Rectangle"], ["rect3", "3-Point Rectangle"]],
  circle: [["circle", "Circle"], ["circle2", "2-Point Circle"], ["circle3", "3-Point Circle"]],
  arc: [["arc", "3-Point Arc"], ["tarc", "Tangent Arc"], ["arcc", "Center Arc"]],
  slot: [["slot", "Slot"], ["cslot", "Center Slot"]],
  polygon: [["polygon", "Inscribed Polygon"], ["polygonf", "Circumscribed Polygon"]],
  pattern: [["patl", "Linear Pattern"], ["patc", "Circular Pattern"]],
};
const VKEY: Record<string, string> = { rect: "r", circle: "c", arc: "a" };
/** A tool with forms: the toolbar shows the one used last, the arrow under it opens the others. */
const Vr = (fam: string): Act => {
  const list = VARIANTS[fam], mk = ([id, label]: [string, string]): Act => ({ id, label, icon: id, fam, key: id === list[0][0] ? VKEY[fam] : undefined, run: () => { Keys.setVariant(fam, id); setTool(id); } });
  const cur = list.find(x => x[0] === Keys.variant.value[fam]) ?? list[0];
  return { ...mk(cur), variants: list.map(mk) };
};
const F = (type: string, key?: string): Act => { const s = S.app.value?.feature_types.find((f: any) => f.type === type); return { id: type, label: s?.label ?? type, icon: type, key, run: () => C.startFeature(type), when: () => !!S.doc.value }; };
const A = (id: string, label: string, icon: string, run: () => void, key?: string): Act => ({ id, label, icon, key, run, when: () => !!S.doc.value });
const K = (id: string, label: string, key?: string): Act => ({ id, label, icon: id, key, run: () => setTool(id) });
const Z = (id: string): Act => ({ id, label: id === "hv" ? "Horizontal / Vertical" : id, icon: id, run: () => { constrain(id); } });

/** The tabs of the toolbar, left to right; Sketch shows while a sketch is open. */
export const TABS = ["Solid", "Surfaces", "Sheet Metal", "Assemble", "Inspect", "Motion", "Simulation", "Render", "Manufacture", "Drawings"];
export function toolbar(): Record<string, [string, Act[], number][]> {
  const tb = bar();
  const hid = Keys.hidden.value, pin = Keys.pinned.value, fam = (a: Act) => a.fam ?? a.id;
  const keyed = (a: Act): Act => ({ ...a, key: Keys.keyOf(a.id, a.key), variants: a.variants?.map(keyed) });
  for (const groups of Object.values(tb)) for (const g of groups) {
    // hidden commands go, pinned ones move up to where the room is
    const shown = g[1].slice(0, g[2]).filter(a => !hid.includes(fam(a))), rest = g[1].slice(g[2]).filter(a => !hid.includes(fam(a)));
    const up = rest.filter(a => pin.includes(fam(a)));
    g[1] = [...shown, ...up, ...rest.filter(a => !up.includes(a))].map(keyed);
    g[2] = shown.length + up.length;
  }
  return tb;
}
/** QA checks the real toolbar source before custom hiding, including every Sketch form. */
export function toolHelpCoverage() {
  const byWorkspace = Object.fromEntries(Object.entries(bar()).map(([tab, groups]) => [
    tab, [...new Set([...flat(groups.flatMap(g => g[1])).map(a => a.id), ...(tab === "Sketch" ? ["finish"] : [])])],
  ]));
  const expected = [...new Set([...Object.values(byWorkspace).flat(), ...TOOL_HELP_TOP, ...TOOL_HELP_PALETTE])].sort();
  const available = toolHelpCatalog();
  return { byWorkspace, expected, available, issues: toolHelpAudit(), missing: expected.filter(id => !available.includes(id)), unused: available.filter(id => !expected.includes(id)) };
}

function bar(): Record<string, [string, Act[], number][]> {
  return {
    Solid: [
      ["Create", [A("newsketch", "Sketch", "sketch", C.startSketch, "k"), F("extrude", "e"), F("revolve"), F("sweep"), F("loft"), F("coil"), F("pipe"), F("thicken"), F("box"), F("cylinder"), F("sphere"), F("torus")], 5],
      ["Modify", [F("offset_face", "q"), F("fillet", "f"), F("chamfer"), F("hole", "h"), F("thread"), F("shell"), F("draft"), F("combine"), F("split"), F("move"), F("scale"), F("delete_face"), F("delete_body")], 5],
      ["Pattern", [F("mirror"), F("pattern_linear"), F("pattern_circular"), F("pattern_points"), F("pattern_path")], 3],
      ["Construct", [F("plane"), F("axis"), F("point")], 3],
      ["Insert", [A("library", "Library", "library", () => (S.dialog.value = { kind: "library" })), A("import", "Import", "import", S.importInto), A("recognize", "Recognize Features", "recognize", recognize)], 2],
      DOCUMENT(),
    ],
    Surfaces: [
      ["Create", [A("newsketch", "Sketch", "sketch", C.startSketch, "k"), F("surface_extrude"), F("surface_revolve"), F("surface_loft"), F("patch")], 5],
      ["Modify", [F("trim_surface"), F("extend_surface"), F("offset_surface"), F("stitch"), F("thicken")], 5],
      ["Analysis", [A("zebra", "Zebra", "zebra", () => look("zebra")), A("curvature", "Curvature", "curvature", () => look("curvature")), A("continuity", "Continuity", "continuity", continuity)], 3],
      ["Construct", [F("plane"), F("axis"), F("point")], 3],
      DOCUMENT(),
    ],
    "Sheet Metal": [
      ["Create", [A("newsketch", "Sketch", "sketch", C.startSketch, "k"), F("sheet_metal"), F("flange")], 3],
      ["Modify", [F("hole", "h"), F("chamfer"), F("split"), F("mirror")], 4],
      ["Flat Pattern", [A("flat", "Flat Pattern", "flat", flatPattern)], 1],
      DOCUMENT(),
    ],
    Assemble: [
      ["Create", [A("component", "New Component", "component", newComponent), A("instance", "Insert Instance", "instance", () => (S.dialog.value = { kind: "instance" })), A("library", "Library", "library", () => (S.dialog.value = { kind: "library" }))], 3],
      ["Assemble", [A("joint", "Joint", "joint", () => C.startJoint(), "j"), A("moveinst", "Move", "move", C.startMove, "m"), A("coupling", "Coupling", "coupling", () => (S.dialog.value = { kind: "coupling" })), A("motion", "Motion Study", "motion", C.startMotion)], 4],
      ["Inspect", [A("interference", "Interference", "interference", () => check()), A("bom", "Parts List", "bom", () => (S.dialog.value = { kind: "bom" }))], 2],
    ],
    Inspect: [
      ["Inspect", [A("measure", "Measure", "measure", C.startMeasure, "i"), A("properties", "Properties", "properties", () => (S.dialog.value = { kind: "props" })), A("section", "Section", "section", toggleSection)], 3],
      ["Surface", [A("zebra", "Zebra", "zebra", () => look("zebra")), A("curvature", "Curvature", "curvature", () => look("curvature")), A("continuity", "Continuity", "continuity", continuity)], 3],
      ["Check", [A("check", "Check", "check", () => check()), A("interference", "Interference", "interference", () => check()), A("reqs", "Requirements", "requirements", () => (S.dialog.value = { kind: "reqs" }))], 3],
    ],
    Motion: [
      ["Motion", [A("motion", "Motion Study", "motion", C.startMotion), A("coupling", "Coupling", "coupling", () => (S.dialog.value = { kind: "coupling" }))], 2],
    ],
    Simulation: [
      ["Strength", [A("study", "Strength", "stress", C.startStudy)], 1],
      ["Motion", [A("motion", "Motion Study", "motion", C.startMotion), A("coupling", "Coupling", "coupling", () => (S.dialog.value = { kind: "coupling" }))], 2],
    ],
    Manufacture: [
      ["Milling", [A("cam", "Milling", "cam", () => (S.dialog.value = { kind: "cam" }))], 1],
      ["Cutting", [A("flat", "Flat Pattern", "flat", flatPattern)], 1],
    ],
    Render: [
      ["Picture", [A("photo", "Photo render", "render", Studio.togglePhoto, "shift+r")], 1],
      ["Animation", [A("animation", "Animation", "film", () => Studio.openAnim()), A("turntable", "Turntable", "turntable", () => Studio.openAnim("turntable")), A("animexplode", "Take apart", "explode", () => Studio.openAnim("explode")), A("animmotion", "Motion Clip", "motion_anim", () => Studio.openAnim("motion"))], 4],
    ],
    Drawings: [
      ["Document", [A("drawing", "Drawing", "drawing", () => (S.dialog.value = { kind: "drawing" })), A("bom", "Parts List", "bom", () => (S.dialog.value = { kind: "bom" })), A("export", "Export", "export", () => (S.dialog.value = { kind: "export" }))], 3],
    ],
    Sketch: [
      ["Create", [K("line", "Line", "l"), Vr("rect"), Vr("circle"), Vr("arc"), Vr("slot"), Vr("polygon"), K("spline", "Spline"), K("spoint", "Point"), K("text", "Text")], 8],
      ["Modify", [K("dimension", "Dimension", "d"), K("sfillet", "Fillet", "f"), K("schamfer", "Chamfer"), K("trim", "Trim", "t"), K("extend", "Extend", "w"), K("ssplit", "Split"), { id: "srotate", label: "Rotate", icon: "srotate", run: () => moveSel("srotate") }, { id: "sscale", label: "Scale", icon: "sscale", run: () => moveSel("sscale") }, Vr("pattern"), { id: "skoffset", label: "Offset curves", icon: "skoffset", key: "o", run: offsetSel }, { id: "skmirror", label: "Mirror", icon: "mirror", run: mirrorSel }, K("project", "Project", "p"), K("sintersect", "Intersection with body"), { id: "construction", label: "Construction", icon: "construction", key: "x", run: toggleConstruction }], 6],
      ["Constraints", ["coincident", "hv", "parallel", "perpendicular", "tangent", "equal", "concentric", "midpoint", "symmetric", "collinear", "fix", "block"].map(Z), 8],
    ],
  };
}

/** The last group of the modelling tabs: the document's parameters and its units. */
const DOCUMENT = (): [string, Act[], number] => ["Document", [
  A("params", "Parameters", "params", () => (S.dialog.value = { kind: "params" }), "p"),
  A("units", "Units", "dimension", () => (S.dialog.value = { kind: "units" })),
], 2];
async function newComponent() {
  const r = await S.run("component_add", { name: t("Part"), parent: S.active.value.comp });
  if (r) { await S.refresh(); C.activate(r.component, S.active.value.path ? S.active.value.path + "/" + r.instance : r.instance); }
}
/** The blank of a sheet metal part: its size and bends, and a DXF for cutting. */
async function flatPattern() {
  const ru = lang.value === "ru", r = await S.run("flat_pattern", { component: S.active.value.comp });
  if (!r) return;
  const lines = [`${ru ? "Заготовка" : "Blank"}: ${r.flat_size.map((x: number) => +x.toFixed(2)).join(" × ")} mm, ${ru ? "толщина" : "thickness"} ${r.thickness} mm, K = ${r.k_factor}`, ...r.bends.map((b: any, i: number) => `${ru ? "Гиб" : "Bend"} ${i + 1}: ${+b.angle.toFixed(1)}° ${b.direction === "up" ? (ru ? "вверх" : "up") : ru ? "вниз" : "down"}, ${ru ? "от начала" : "from the start"} ${+b.at.toFixed(2)} mm`)];
  const p = await api.pickSave(t("Flat Pattern"), `${r.feature}-flat.dxf`, ["dxf"]);
  if (p) { const w = await S.run("flat_pattern", { component: S.active.value.comp, feature: r.feature, path: p }); if (w) lines.push(w.file); }
  S.dialog.value = { kind: "text", title: t("Flat Pattern"), lines };
}
/** Zebra stripes or curvature colours on the bodies; the same button turns it off. */
function look(k: string) { const o = S.opts.value as any; S.opts.value = { ...o, look: o.look === k ? "" : k }; }
async function continuity() {
  const ru = lang.value === "ru", r = await S.run("query", { what: "continuity", component: S.active.value.comp });
  if (!r) return;
  const n = r.counts ?? {}, g = (k: string) => n[k] ?? 0;
  const lines = [ru ? `Углы (G0): ${g("G0")} · касание (G1): ${g("G1")} · гладко (G2): ${g("G2")}${g("gap") ? ` · зазоры: ${g("gap")}` : ""}` : `Corners (G0): ${g("G0")} · tangent (G1): ${g("G1")} · smooth (G2): ${g("G2")}${g("gap") ? ` · gaps: ${g("gap")}` : ""}`,
    ...r.edges.map((e: any) => `${e.grade} ${e.body}: ${e.edge}${e.grade === "gap" ? ` · ${num(e.gap)} mm` : ` · ${ru ? "скачок кривизны" : "curvature jump"} ${num(e.curvature_jump, 4)}${e.radius_min ? `, R ${num(e.radius_min, 2)}` : ""}`}`)];
  S.dialog.value = { kind: "text", title: t("Continuity"), lines };
}
/** A row of Check: both bodies are selected and the view comes close to where they overlap. */
function showInterference(i: any) {
  const at = (x: any): S.Sel => ({ kind: "body", ref: x.body, comp: x.component, path: x.path, body: x.body } as any);
  S.sel.value = [at(i.a_at), at(i.b_at)];
  const v = C.vp.value; if (!v) return;
  const [cx, cy, cz] = i.center as number[], r = Math.max(...(i.size as number[]), 0.5) * 2 + 4;
  v.fit(true, new THREE.Box3(new THREE.Vector3(cx - r, cy - r, cz - r), new THREE.Vector3(cx + r, cy + r, cz + r)));
}
async function check() { const r = await S.run("check", {}); if (r) S.dialog.value = { kind: "check", r }; }
async function recognize() {
  const r = await S.run("recognize_features", { component: S.active.value.comp });
  if (r) S.dialog.value = { kind: "text", title: t("Recognize Features"), lines: [r.summary, ...(r.notes ?? [])].filter(Boolean) };
}
export function toggleSection() {
  // a section left on with its window closed: the button brings the window back, a second press turns the section off
  if (S.section.value) { if (S.sectionPanel.value) S.section.value = null; S.sectionPanel.value = !S.sectionPanel.value; return; }
  S.sectionPanel.value = true;
  const s = S.sel.value.map(C.frameOf).find(Boolean);
  const b = C.vp.value!.box, c = b.isEmpty() ? new THREE.Vector3() : b.getCenter(new THREE.Vector3());
  S.section.value = { f: s ?? { o: [c.x, c.y, c.z], x: [1, 0, 0], y: [0, 0, 1], z: [0, -1, 0] }, off: 0, flip: false };
}

const toolMenuItem = (a: Act) => ({ ...a, label: t(a.label), helpKey: Keys.show(a.key) });
const actionHelp = (a: Act, source: "ribbon" | "menu" | "palette" = "ribbon") => toolHelpAttrs(a.id, t(a.label), Keys.show(a.key), source);
const fixedKey = (key: string) => /Mac/i.test(navigator.platform) ? key : key.replaceAll("⌘", "Ctrl+").replaceAll("⇧", "Shift+");
const utilityAnchor = (id: string, label: string, key = "") => toolHelpAttrs(id, t(label), fixedKey(key));
/** Right click on a tool: its own keys, a place on the toolbar. */
function actMenu(e: MouseEvent, a: Act) {
  e.preventDefault(); e.stopPropagation();
  const id = a.fam ?? a.id, kept = Keys.pinned.value.includes(id), hasKey = !!(a.key || Keys.own.value[a.id]);
  S.menu.value = { x: e.clientX, y: e.clientY, items: [
    ...(a.variants ? [...a.variants.map(toolMenuItem), { hr: true }] : []),
    { label: t("Set shortcut…"), icon: "gear", run: () => (S.dialog.value = { kind: "keys", focus: a.id }) },
    ...(hasKey ? [{ label: t("Remove shortcut"), icon: "close", run: () => Keys.setOwn(a.id, "") }] : []),
    { hr: true },
    { label: kept ? t("Let it make room") : t("Keep on toolbar"), icon: "anchor", run: () => Keys.setPinned(id, !kept) },
    { label: t("Hide from toolbar"), icon: "eyeoff", run: () => Keys.toggleHidden(id) },
  ] };
}
/** Right click on the name of a group: bring back what was hidden, keep something from the overflow in sight. */
function capMenu(e: MouseEvent, tab: string, group: string) {
  e.preventDefault(); e.stopPropagation();
  const all = bar()[tab]?.find(g => g[0] === group)?.[1] ?? [], fam = (a: Act) => a.fam ?? a.id;
  const hid = all.filter(a => Keys.hidden.value.includes(fam(a))), tb = toolbar()[tab]?.find(g => g[0] === group), later = (tb?.[1] ?? []).slice(tb?.[2] ?? 0);
  S.menu.value = { x: e.clientX, y: e.clientY, items: [
    ...later.map(a => ({ label: t("Keep on toolbar") + ": " + t(a.label), icon: a.icon, run: () => Keys.setPinned(fam(a), true) })),
    ...hid.map(a => ({ label: t("Show") + ": " + t(a.label), icon: a.icon, run: () => Keys.toggleHidden(fam(a)) })),
    ...(later.length || hid.length ? [{ hr: true }] : []),
    { label: t("Reset toolbar"), icon: "undo", run: Keys.resetToolbar },
  ] };
}
const workspaceIcons: Record<string, string> = { Solid: "solid", Surfaces: "surface", "Sheet Metal": "sheet", Assemble: "assembly", Inspect: "inspect", Motion: "motion", Simulation: "simulation", Render: "render", Manufacture: "manufacture", Drawings: "drawings" };
const workspaceLabels: Record<string, string> = { Surfaces: "Surface", Assemble: "Assembly" };
export function Toolbar() {
  const tb = toolbar(), sk = S.sketching.value, cur = sk ? "Sketch" : TABS.includes(S.tab.value) ? S.tab.value : "Solid";
  const c = S.cmd.value;
  const ribbon = useRef<HTMLDivElement>(null), track = useRef<HTMLDivElement>(null);
  const position = useSignal({ overflow: false, left: false, right: false });
  const updateScroll = () => {
    const host = ribbon.current, el = track.current;
    if (!host || !el) return;
    const total = [...el.children].reduce((width, group) => width + (group as HTMLElement).offsetWidth, 0) + 12;
    const next = {
      overflow: total > host.clientWidth + 2,
      left: el.scrollLeft > 2,
      right: el.scrollLeft < el.scrollWidth - el.clientWidth - 2,
    };
    const prev = position.peek();
    if (next.overflow !== prev.overflow || next.left !== prev.left || next.right !== prev.right) position.value = next;
  };
  const locale = lang.value;
  useEffect(() => {
    updateScroll();
    const observer = new ResizeObserver(updateScroll);
    if (ribbon.current) observer.observe(ribbon.current);
    if (track.current) {
      observer.observe(track.current);
      for (const group of track.current.children) observer.observe(group);
    }
    return () => observer.disconnect();
  }, [cur, locale]);
  const step = (direction: number) => {
    const el = track.current;
    if (el) el.scrollBy({ left: Math.max(100, el.clientWidth * .66) * direction, behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "instant" : "smooth" });
  };
  const tabs = sk ? ["Sketch"] : TABS;
  return (
    <div class="bar ribbon">
      <div class="ws" role="tablist" aria-label={t("Workspaces")} onKeyDown={e => {
        if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(e.key)) return;
        e.preventDefault(); e.stopPropagation();
        const i = tabs.indexOf(cur), n = tabs.length;
        const j = e.key === "Home" ? 0 : e.key === "End" ? n - 1 : (i + (e.key === "ArrowRight" ? 1 : -1) + n) % n;
        if (!sk) S.tab.value = tabs[j];
        e.currentTarget.querySelectorAll<HTMLButtonElement>("button")[j]?.focus();
      }}>{tabs.map(k => <button key={k} id={"ws-" + k.replaceAll(" ", "-")} role="tab" tabIndex={cur === k ? 0 : -1} aria-controls="workspace-ribbon" aria-selected={cur === k} aria-label={t(k)} class={cur === k ? "on" : ""} onClick={() => { if (!sk) S.tab.value = k; }}>
        {t(workspaceLabels[k] ?? k)}
      </button>)}</div>
      <div class="ribbon-body" id="workspace-ribbon" role="tabpanel" aria-labelledby={"ws-" + cur.replaceAll(" ", "-")}>
        <div class="ribbon-scroll" ref={ribbon}>
        <div class="grps" id="ribbon-tools" ref={track} key={cur} onScroll={updateScroll}>
          {(tb[cur] ?? []).map(([name, acts, n]) => (
            <div class="grp" key={name}>
              <div class="row">
                {acts.slice(0, n).map(a => {
                  const active = c?.type === a.id || sk?.tool === a.id || (a.id === "construction" && sk?.construction) || (a.id === "section" && S.section.value) || (S.opts.value as any).look === a.id || (a.id === "photo" && Studio.photo.value) || (a.id === "animation" && Studio.anim.value);
                  const btn = <button key={a.id} data-id={a.id} class={"tb" + (a.id === "newsketch" ? " lead" : "") + (Lesson.lit.value === a.id ? " hl" : "") + (active ? " on" : "")} aria-label={t(a.label)} disabled={a.when ? !a.when() : false} onClick={a.run} onContextMenu={e => actMenu(e, a)}>
                    <Icon n={a.icon} size={33} />
                  </button>;
                  const anchored = <span class="tool-help-anchor" {...actionHelp(a)} key={a.id}>{btn}</span>;
                  return a.variants
                    ? <div class="tbw" key={a.id}>{anchored}<button class="vch" aria-haspopup="true" aria-label={t("Other forms") + ": " + t(a.label)} title={t("Other forms")} onClick={e => { const r = (e.currentTarget.parentElement as HTMLElement).getBoundingClientRect(); S.menu.value = { x: r.left, y: r.bottom + 3, items: a.variants!.map(toolMenuItem), trigger: e.currentTarget, keyboard: e.detail === 0 }; }}><Icon n="chev" size={10} /></button></div>
                    : anchored;
                })}
              </div>
              {acts.length > n
                ? <button class="cap" aria-haspopup="true" aria-label={t("More commands") + ": " + t(name)} onClick={e => { const r = e.currentTarget.getBoundingClientRect(); S.menu.value = { x: r.left, y: r.bottom + 3, items: acts.map(toolMenuItem), trigger: e.currentTarget, keyboard: e.detail === 0 }; }} onContextMenu={e => capMenu(e, cur, name)}>{t(name)}<Icon n="chev" size={11} /></button>
                : <div class="cap" onContextMenu={e => capMenu(e, cur, name)}>{t(name)}</div>}
            </div>
          ))}
        </div>
        {position.value.overflow && <div class="ribbon-pager" aria-label={t("Browse more tools")}>
          <button type="button" class="ib left" aria-controls="ribbon-tools" aria-label={t("Scroll tools left")} title={t("Scroll tools left")} disabled={!position.value.left} onClick={() => step(-1)}><Icon n="chev" size={16} /></button>
          <button type="button" class="ib right" aria-controls="ribbon-tools" aria-label={t("Scroll tools right")} title={t("Scroll tools right")} disabled={!position.value.right} onClick={() => step(1)}><Icon n="chev" size={16} /></button>
        </div>}
        </div>
        {sk && <div class="ribbon-end"><button class={"finish" + (Lesson.lit.value === "finish" ? " hl" : "")} {...utilityAnchor("finish", "Finish Sketch")} onClick={C.finishSketch}><Icon n="finish" size={17} />{t("Finish Sketch")}</button></div>}
      </div>
    </div>
  );
}

/** The document tabs. When they do not fit the width they scroll: two fingers on a trackpad, or the wheel. */
function Tabs({ children, d }: { children: ComponentChildren; d: any }) {
  const el = useRef<HTMLDivElement>(null);
  // the tab that is open stays in sight
  useEffect(() => {
    // scrolls the strip only: scrollIntoView would move the whole window with it
    const t = el.current, x = t?.querySelector<HTMLElement>("[data-on]");
    if (!t || !x) return;
    if (x.offsetLeft < t.scrollLeft) t.scrollLeft = x.offsetLeft - 4;
    else if (x.offsetLeft + x.offsetWidth > t.scrollLeft + t.clientWidth) t.scrollLeft = x.offsetLeft + x.offsetWidth - t.clientWidth + 4;
  }, [S.docId.value, S.home.value, S.docs.value.length, d?.name]);
  const wheel = (e: WheelEvent) => {
    const t = el.current;
    if (!t || t.scrollWidth <= t.clientWidth) return;
    // a vertical wheel moves the tabs sideways as well; a trackpad already sends horizontal deltas
    const dx = Math.abs(e.deltaX) >= Math.abs(e.deltaY) ? e.deltaX : e.deltaY;
    if (!dx) return;
    e.preventDefault();
    t.scrollLeft += dx;
  };
  useEffect(() => { const t = el.current; t?.addEventListener("wheel", wheel, { passive: false }); return () => t?.removeEventListener("wheel", wheel); }, []);
  return <div class="tabs" ref={el}>{children}</div>;
}

export function TopBar() {
  const d = S.doc.value, ppl = Object.values(S.people.value) as any[], now = Date.now();
  const ai = Object.entries(S.agents.value).filter(([, x]) => now - x < 120000).map(x => x[0]);
  return (
    <div class="top" onMouseDown={e => { if ((e.target as Element).classList.contains("drag")) api.native("drag"); }} onDblClick={e => { if ((e.target as Element).classList.contains("drag")) api.native("zoom"); }}>
      <button type="button" class="brand-tenon" aria-label="Tenon" {...utilityAnchor("home", "Home page", "⌘0")} onClick={() => (S.home.value = true)}><Icon n="brand" size={34} /><b>TENON</b></button>
      <button class="ib" {...utilityAnchor("doc_new", "New", "⌘N")} aria-label={t("New")} onClick={S.newDoc}><Icon n="plus" size={17} /></button>
      <button class="ib" {...utilityAnchor("doc_open", "Open", "⌘O")} aria-label={t("Open")} onClick={S.openDoc}><Icon n="folder" size={17} /></button>
      <span class="tool-help-anchor" {...utilityAnchor("doc_save", "Save", "⌘S")}><button class="ib" aria-label={t("Save")} disabled={!d || d.may !== "edit"} onClick={() => d?.file ? S.run("doc_save").then(r => r && S.toast(r.file)) : S.saveAs()}><Icon n="save" size={17} /></button></span>
      <span class="tool-help-anchor" {...utilityAnchor("undo", "Undo", "⌘Z")}><button class="ib" aria-label={t("Undo")} disabled={!d?.can_undo} onClick={() => S.undo()}><Icon n="undo" size={17} /></button></span>
      <span class="tool-help-anchor" {...utilityAnchor("redo", "Redo", "⇧⌘Z")}><button class="ib" aria-label={t("Redo")} disabled={!d?.can_redo} onClick={() => S.undo(true)}><Icon n="redo" size={17} /></button></span>
      <Tabs d={d}>
        {S.docs.value.map(x => (
          <div class={"tabx" + (x.id === S.docId.value && !S.home.value ? " on" : "")} data-on={x.id === S.docId.value && !S.home.value ? "1" : undefined} onMouseDown={() => (x.id !== S.docId.value || S.home.value) && S.show(x.id)} title={x.file ?? ""}>
            <Icon n="bodies" size={14} /><span>{S.docName(x.id === S.docId.value && d ? d.name : x.name)}{((x.id === S.docId.value && d ? (d as any).branch : (x as any).branch) ?? "main") !== "main" && <small style={{ color: "var(--dim)", fontWeight: 400 }}> ⑂ {x.id === S.docId.value && d ? (d as any).branch : (x as any).branch}</small>}</span>{!x.file && <span style={{ color: "var(--accent)" }}>•</span>}
            <button aria-label={t("Close")} onMouseDown={async e => { e.stopPropagation(); await S.run("doc_close", { doc: x.id }); S.docId.value = null; S.loadState(); }}><Icon n="close" size={11} /></button>
          </div>
        ))}
      </Tabs>
      <div class="drag" />
      {d && d.may !== "edit" && <button class="chip" style={{ color: "var(--accent)" }} title={lang.value === "ru" ? "Сделать свою копию, чтобы править" : "Make a copy of your own to change it"} onClick={async () => { const r = await S.run("doc_copy"); if (r) { await S.loadState(); S.show(r.doc); } }}><Icon n="eye" size={16} />{lang.value === "ru" ? (d.may === "view" ? "Только просмотр · сделать копию" : "Можно комментировать · сделать копию") : d.may === "view" ? "View only · make a copy" : "Comments only · make a copy"}</button>}
      {!S.online.value && <span class="chip" style={{ color: "var(--err)" }}>{t("offline")}</span>}
      {(S.busy.value > 0 || (d?.busy.length ?? 0) > 0) && <span class="spin" title={t("computing")} />}
      {ppl.map(p => <Ava n={p.name} color={p.color} />)}
      <button class={"chip" + (ai.length ? " live" : "")} {...utilityAnchor("agents", "Connect an AI agent")} onClick={() => (S.dialog.value = { kind: "agents" })}><Icon n="ai" size={16} />{ai.length ? ai.join(", ") : t("Agents")}</button>
      <button class="chip" {...utilityAnchor("share", "Share")} onClick={() => (S.dialog.value = { kind: "share" })}><Icon n="people" size={16} />{t("Share")}</button>
      {/* a small button by History and Settings: the field took a quarter of the bar; ⌘K and S open it too */}
      {d && <button class="ib command-search" {...utilityAnchor("search", "Search commands", "⌘K")} aria-label={t("Search commands")} onClick={() => (S.panel.value = "palette")}><Icon n="search" size={17} /></button>}
      <button class="ib" {...utilityAnchor("hist", "History")} aria-label={t("History")} onClick={() => (S.dialog.value = { kind: "history" })}><Icon n="history" size={17} /></button>
      <button class="ib" {...utilityAnchor("set", "Settings")} aria-label={t("Settings")} onClick={() => (S.dialog.value = { kind: "settings" })}><Icon n="gear" size={17} /></button>
    </div>
  );
}

// ---------------------------------------------------------------- browser
const open = new Map<string, boolean>();
function Row({ d, k, icon, name, on, act, dim, eye, onEye, sub, onClick, onDbl, menu, badge, rename, color, shut, pad }: any) {
  const tick = useSignal(0), ed = useSignal(false), isOpen = open.get(k) ?? (d < 2 && !shut);
  tick.value;
  return (
    <>
      <div class="tree-indent" style={{ "--tree-depth": pad ?? d }}>
        <div class={"ti" + (on ? " on" : "") + (act ? " act" : "") + (dim ? " dim" : "")} data-row={icon} onClick={onClick} onDblClick={onDbl} onContextMenu={e => { if (menu) { e.preventDefault(); if (!on) onClick?.(e); S.menu.value = { x: e.clientX, y: e.clientY, items: [...(rename ? [{ label: t("Rename"), icon: "text", run: () => (ed.value = true) }] : []), ...menu()] }; } }}>
          {sub ? <button type="button" class={"tw" + (isOpen ? " open" : "")} aria-expanded={isOpen} aria-label={name} onClick={e => { e.stopPropagation(); open.set(k, !isOpen); tick.value++; }}><Icon n="chev" size={11} /></button> : <span class="tw" aria-hidden="true" />}
          {/* the eye keeps its column on every row, so names line up */}
          {!onEye && <span class="ey" aria-hidden="true" />}
          {onEye && <button class={"ey" + (eye ? "" : " off")} title={t(eye ? "Hide" : "Show")} aria-label={eye ? t("Hide") : t("Show")} onDblClick={e => e.stopPropagation()} onClick={e => { e.stopPropagation(); onEye(); }}><Icon n={eye ? "eye" : "eyeoff"} size={14} /></button>}
          <span class="ic"><Icon n={icon} size={16} /></span>
          {color && <span class="sw" style={{ background: color }} />}
          {ed.value ? <input autofocus defaultValue={name} ref={x => { x?.focus(); }} onKeyDown={e => { e.stopPropagation(); if (e.key === "Enter") (e.target as HTMLElement).blur(); if (e.key === "Escape") ed.value = false; }} onBlur={e => { const v = e.currentTarget.value.trim(); if (ed.value && v && v !== name) rename(v); ed.value = false; }} /> : <span class="nm" title={name}>{name}</span>}
          {badge}
          {act && <span class="tree-active" title={t("Active component")} aria-label={t("Active component")} />}
        </div>
      </div>
      {sub && isOpen && sub()}
    </>
  );
}
/** Value of a kept measurement with its unit: 12.5 mm, 30°, [1, 2, 3] mm. */
const measureText = (m: S.Meas) => U.fmtMeasurement(m.value, m.unit);
const isSel = (k: Sel["kind"], ref: string, path: string) => S.sel.value.some(s => s.kind === k && s.ref === ref && s.path === path);
const pickRow = (s: Sel) => (e: MouseEvent) => { const on = S.sel.value.some(x => S.same(x, s)); if (C.commandPick(s, 0, 0)) return; S.sel.value = e.shiftKey || e.metaKey ? (on ? S.sel.value.filter(x => !S.same(x, s)) : [...S.sel.value, s]) : [s]; };

function CompRows({ c, path, d, inst }: { c: Comp; path: string; d: number; inst?: S.Instance }) {
  const a = S.active.value, act = a.path === path && a.comp === c.id, h = S.hiddenItems.value, doc = S.doc.value!;
  // with the history marker moved back, the tree lists the bodies there were at that step
  const o: any = S.override.value, bodies: S.BodyInfo[] = S.rollAt.value && !inst && o?.comp === c.id && Array.isArray(o.state?.bodies) ? o.state.bodies : c.bodies;
  const kids = () => (
    <>
      {!inst && <DocumentRows />}
      {bodies.length > 0 && <Row d={d + 1} k={path + c.id + "b"} icon="folder" name={t("Bodies")} sub={() => bodies.map(b => (
        <Row d={d + 2} k={b.id} icon="bodies" name={b.name} color={b.color} on={isSel("body", b.id, path)} eye={!b.hidden && !h[`b:${path}:${b.id}`]} onEye={() => S.run("component_edit", { component: c.id, bodies: { [b.id]: { hidden: !b.hidden } } })}
          onClick={pickRow({ kind: "body", ref: b.id, comp: c.id, path, body: b.id })} rename={(v: string) => S.run("component_edit", { component: c.id, bodies: { [b.id]: { name: v } } })}
          menu={() => [
            { label: t(b.hidden ? "Show" : "Hide"), icon: "eye", run: () => S.run("component_edit", { component: c.id, bodies: { [b.id]: { hidden: !b.hidden } } }) },
            ...(c.bodies.length > 1 ? [{ label: t("Isolate"), icon: "eye", run: () => S.run("component_edit", { component: c.id, bodies: Object.fromEntries(c.bodies.map(x => [x.id, { hidden: x.id !== b.id }])) }) }] : []),
            { label: t("Properties"), icon: "properties", run: () => { S.sel.value = [{ kind: "body", ref: b.id, comp: c.id, path, body: b.id }]; S.dialog.value = { kind: "props" }; } },
            { label: t("Colour"), icon: "shade", run: () => color(b.color, v => S.run("component_edit", { component: c.id, bodies: { [b.id]: { color: v } } })) },
             ...(!c.link && !b.reference ? [{ label: t("Move to new part"), icon: "component", run: () => S.splitBodies(c.id, chosenBodies(c.id, path, b.id)) }] : []),
             { label: t("Remove Body"), icon: "delete_body", run: () => S.run("feature_add", { component: c.id, type: "delete_body", params: { bodies: [b.id] } }) }]} />
      ))} />}
      {Object.keys(c.sketches).length > 0 && <Row d={d + 1} k={path + c.id + "s"} icon="folder" name={t("Sketches")} sub={() => c.features.filter(f => f.type === "sketch").map(f => <Row d={d + 2} k={f.id} icon="sketch" name={f.name} on={isSel("sketch", f.id, path)} eye={!(h["s:" + f.id] ?? JSON.stringify(c.features.filter(x => x.type !== "sketch").map(x => x.params)).includes(f.id))} onEye={() => { const cur = h["s:" + f.id] ?? JSON.stringify(c.features.filter(x => x.type !== "sketch").map(x => x.params)).includes(f.id); S.hiddenItems.value = { ...h, ["s:" + f.id]: !cur }; }} onClick={pickRow({ kind: "sketch", ref: f.id, comp: c.id, path })} onDbl={() => { if (act) C.editSketch(f.id); }} rename={(v: string) => S.run("feature_edit", { feature: f.id, name: v })} menu={() => featureMenu(f)} />)} />}
      {Object.keys(c.datums).length > 0 && <Row d={d + 1} k={path + c.id + "d"} icon="folder" name={t("Planes")} sub={() => c.features.filter(f => c.datums[f.id]).map(f => <Row d={d + 2} k={f.id} icon={f.type} name={f.name} on={isSel("plane", f.id, path)} eye={!h["s:" + f.id]} onEye={() => S.toggleHidden("s:" + f.id)} onClick={pickRow({ kind: "plane", ref: f.id, comp: c.id, path, info: c.datums[f.id] })} rename={(v: string) => S.run("feature_edit", { feature: f.id, name: v })} menu={() => featureMenu(f)} />)} />}
      {!inst && (doc.measurements ?? []).some(m => m.component === c.id) && <Row d={d + 1} k={path + c.id + "m"} icon="folder" name={t("Measurements")} sub={() => (doc.measurements ?? []).filter(m => m.component === c.id).map(m => <Row d={d + 2} k={m.id} icon="measure" name={m.name}
        badge={m.state === "ok" ? <span class="badge" title={m.use + (m.warnings?.length ? "\n" + m.warnings.join("\n") : "")}>{measureText(m)}</span> : <span style={{ color: m.state === "lost" ? "var(--warn)" : "var(--err)" }} title={m.error}>{t(m.state === "lost" ? "Lost" : "Error")} <Icon n="warn" size={14} /></span>}
        on={S.shownMeasure.value === m.id} onClick={() => (S.shownMeasure.value = S.shownMeasure.value === m.id ? null : m.id)}
        menu={() => [{ label: t("Copy expression"), icon: "text", run: () => navigator.clipboard?.writeText(m.use) }, { label: t("Delete"), icon: "close", run: () => { if (S.shownMeasure.value === m.id) S.shownMeasure.value = null; S.run("params_set", { set: { ["m." + m.name]: null } }); } }]} />)} />}
      {c.joints.length > 0 && <Row d={d + 1} k={path + c.id + "j"} shut={c.joints.length > 3} icon="folder" name={t("Joints")} sub={() => c.joints.map(j => <Row d={d + 2} k={j.id} icon={COUPLINGS.includes(j.type) ? "gear" : "joint"} name={j.name} badge={j.problem && <span style={{ color: "var(--err)" }} title={j.problem}><Icon n="warn" size={14} /></span>} on={isSel("joint", j.id, path)} onClick={() => (S.sel.value = [{ kind: "joint", ref: j.id, comp: c.id, path }])} onDbl={() => editJoint(j)} rename={(v: string) => S.run("joint_edit", { joint: j.id, name: v })} menu={() => [{ label: t("Edit"), icon: "joint", run: () => editJoint(j) }, { label: t("Delete"), icon: "close", run: () => S.run("joint_edit", { joint: j.id, delete: true }) }]} />)} />}
      {c.instances.map(i => doc.components[i.component] && <CompRows c={doc.components[i.component]} path={path ? path + "/" + i.id : i.id} d={d + 1} inst={i} />)}
    </>
  );
  const me: Sel = inst ? { kind: "instance", ref: inst.id, comp: c.id, path } : { kind: "component", ref: c.id, comp: c.id, path };
  const bad = c.status.some(s => s.state === "error");
  return (
    <Row d={act ? 1 : d} pad={d} k={path + c.id} shut={!!inst && !act} icon={c.instances.length ? "component" : "box"} name={inst ? inst.name : S.docName(S.doc.value!.name)} act={act} color={c.bodies.length && inst ? c.bodies[0].color : undefined} on={isSel(me.kind, me.ref, path)} dim={a.path !== "" && !(path.startsWith(a.path) || a.path.startsWith(path))}
      eye={!inst?.hidden && !h["c:" + path]} onEye={inst ? () => S.run("instance_edit", { instance: inst.id, hidden: !inst.hidden }) : () => S.toggleHidden("c:" + path)}
      badge={<>{inst?.fixed && <span title={t("Ground")} style={{ color: "var(--faint)" }}><Icon n="anchor" size={13} /></span>}{bad && <span style={{ color: "var(--err)" }}><Icon n="warn" size={14} /></span>}{c.claim && <span class="badge" title={c.claim.note}>{c.claim.by}</span>}{c.link && <span class="badge" title={c.link.file}>{c.link.config ? "↗ " + c.link.config : "↗"}</span>}</>}
      onClick={pickRow(me)} onDbl={() => C.activate(c.id, path)} rename={inst ? (v: string) => { S.run("instance_edit", { instance: inst.id, name: v }); S.run("component_edit", { component: c.id, name: v }, true); } : (v: string) => S.run("doc_save", { name: v })}
      menu={() => [
        { label: t("Activate"), icon: "sketch", run: () => C.activate(c.id, path) },
        ...(inst ? [
          { label: t(inst.fixed ? "Unground" : "Ground"), icon: "anchor", run: () => S.run("instance_edit", { instance: inst.id, fixed: !inst.fixed }) },
          { label: t("Copy"), icon: "instance", run: () => S.run("instance_add", { component: c.id, parent: parentOf(inst.id), at: [inst.at[0] + 10, inst.at[1] + 10, inst.at[2]] }) },
          { label: t("Isolate"), icon: "eye", run: () => isolate(path) },
          // while editing another part in place: copy this one in as something to build against
          ...(a.comp !== "root" && a.path && a.path !== path && !a.path.startsWith(path + "/") && !path.startsWith(a.path + "/") ? [{ label: t("Use as reference"), icon: "reference", run: () => S.run("reference", { component: a.comp, at: a.path, from: path }) }] : []),
        ] : [{ label: t("Show all"), icon: "eye", run: () => (S.hiddenItems.value = {}) }, ...(!c.link && c.bodies.some(b => !b.reference) ? [{ label: t("Move all bodies to new part"), icon: "component", run: () => S.splitBodies(c.id) }] : [])]),
        { label: t("Colour"), icon: "shade", run: () => color(c.color || c.bodies[0]?.color, v => S.run("component_edit", { component: c.id, color: v })) },
        { label: t("Material") + "…", icon: "properties", run: async () => { const v = await S.ask(t("Material") + " (steel, aluminium, PLA, PETG, oak…)", c.material, t("Material")); if (v != null) S.run("component_edit", { component: c.id, material: v }); } },
        { label: t("Export") + "…", icon: "export", run: () => { C.activate(c.id, path); S.dialog.value = { kind: "export" }; } },
        ...(inst ? [{ hr: true }, ...linkMenu(c)] : []),
        ...(inst ? [{ label: t("Delete"), icon: "close", run: () => S.run("instance_edit", { instance: inst.id, delete: true }) }] : []),
      ]} sub={kids} />
  );
}
function linkMenu(c: Comp): any[] {
  const l = c.link;
  if (!l) return [{ label: t("Open as separate part"), icon: "box", run: () => S.separate(c.id) }];
  return [
    { label: t("Open part"), icon: "doc", run: () => S.openLinked(l) },
    { label: t("Configuration") + "…", icon: "properties", run: async () => {
      const r = await api.tool("configure", { doc: l.doc }).catch(() => null);
      const names = r?.configurations?.map((x: any) => x.name) ?? [];
      const v = await S.ask(t("Configuration") + (names.length ? " (" + names.join(", ") + ")" : "") + "; " + t("empty for the default"), l.config ?? "", t("Configuration"));
      if (v != null) S.run("component_link", { action: "config", component: c.id, config: v || null });
    } },
    { label: t("Bring back into assembly"), icon: "component", run: () => S.run("component_link", { action: "embed", component: c.id }) },
  ];
}
const parentOf = (i: string) => Object.values(S.doc.value!.components).find(c => c.instances.some(x => x.id === i))?.id;
function isolate(path: string) {
  const h: any = {}, top = path.split("/")[0];
  for (const i of S.doc.value!.components.root.instances) if (i.id !== top) h["c:" + i.id] = true;
  S.hiddenItems.value = { ...h };
}
/** The bodies a menu acts on: those selected in the same component with this one, or this one alone. */
function chosenBodies(comp: string, path: string, b: string): string[] {
  const l = S.sel.value.filter(s => s.kind === "body" && s.comp === comp && s.path === path).map(s => s.ref);
  return l.includes(b) ? l : [b];
}
// a hidden <input type=color> clicked from code opened nothing in the native window: the window has a picker of its own
const color = (cur: string, set: (v: string) => void) => S.pickColor(cur, set);
const SWATCHES = ["#e03131", "#f76707", "#f59f00", "#fab005", "#74b816", "#2f9e44", "#0ca678", "#1098ad", "#1c7ed6", "#4263eb", "#7048e8", "#ae3ec9", "#d6336c", "#868e96", "#495057", "#212529", "#f8f9fa", "#c9a27e", "#8899aa", "#b0b7bf"];
export function ColourPop() {
  const p = S.colorPick.value, r = useRef<HTMLDivElement>(null), code = useSignal("");
  useEffect(() => { code.value = p?.cur ?? ""; }, [p]);
  useEffect(() => { if (!p || !r.current) return; const b = r.current.getBoundingClientRect(); if (b.right > innerWidth) r.current.style.left = innerWidth - b.width - 8 + "px"; if (b.bottom > innerHeight) r.current.style.top = innerHeight - b.height - 8 + "px"; }, [p]);
  if (!p) return null;
  const done = (v: string) => { S.colorPick.value = null; p.set(v); };
  const ok = /^#[0-9a-f]{6}$/i.test(code.value.trim());
  return <><div style={{ position: "fixed", inset: 0, zIndex: 59 }} onMouseDown={() => (S.colorPick.value = null)} onContextMenu={e => { e.preventDefault(); S.colorPick.value = null; }} />
    <div class="menu colourpop" ref={r} role="dialog" aria-label={t("Colour")} style={{ left: p.x + "px", top: p.y + "px" }} onKeyDown={e => { if (e.key === "Escape") S.colorPick.value = null; }}>
      <div class="swatches">{SWATCHES.map(c => <button class={"sw" + (c.toLowerCase() === p.cur.toLowerCase() ? " on" : "")} style={{ background: c }} title={c} aria-label={c} onClick={() => done(c)} />)}</div>
      <div class="row">
        <input type="color" value={ok ? code.value.trim() : p.cur} title={t("More colours")} aria-label={t("More colours")} onInput={e => (code.value = e.currentTarget.value)} onChange={e => done(e.currentTarget.value)} />
        <input class="code" value={code.value} aria-label={t("Colour")} spellcheck={false} onInput={e => (code.value = e.currentTarget.value)} onKeyDown={e => { e.stopPropagation(); if (e.key === "Enter" && ok) done(code.value.trim()); if (e.key === "Escape") S.colorPick.value = null; }} />
        <button class="btn" disabled={!ok} onClick={() => done(code.value.trim())}>{t("OK")}</button>
      </div>
      <button class="auto" onClick={() => done("")}>{t("Automatic colour")}</button>
    </div></>;
}

type RailPanel = "model" | "materials" | "view";

export function WorkspaceSidebar() {
  const panel = useSignal<RailPanel | null>("model");
  const mode = panel.value;
  return <>
    <div hidden={mode !== "model"}><Browser choose={panelName => (panel.value = panelName)} /></div>
    {mode === "materials" && <PaneRail id="sidebar-materials" label="Materials" icon="material_rail" close={() => (panel.value = "model")}><MaterialShelf /></PaneRail>}
    {mode === "view" && <PaneRail id="sidebar-view" label="Display" icon="shade" close={() => (panel.value = "model")}><DisplayShelf /></PaneRail>}
  </>;
}

function PaneRail({ id, label, icon, close, children }: { id: string; label: string; icon: string; close: () => void; children: ComponentChildren }) {
  return <aside id={id} class="pane browser rail-panel" aria-label={t(label)}>
    <div class="hd browser-hd"><Icon n={icon} size={16} /><span class="sp">{t(label)}</span><button class="ib" onClick={close} aria-label={t("Close")} title={t("Close")}><Icon n="close" size={14} /></button></div>
    <div class="rail-panel-body">{children}</div>
  </aside>;
}

const materials = [
  ["steel", "Steel"], ["stainless", "Stainless steel"], ["aluminium", "Aluminium"],
  ["brass", "Brass"], ["PLA", "PLA"], ["PETG", "PETG"], ["ABS", "ABS"], ["nylon", "Nylon"], ["oak", "Oak"],
];
function MaterialShelf() {
  const d = S.doc.value!;
  const found = S.sel.value.length === 1 ? d.components[S.sel.value[0].comp] : null;
  const c = found ?? S.comp.value ?? d.components.root;
  const pending = useSignal("");
  const change = async (value: string) => {
    if (pending.peek()) return;
    pending.value = c.id;
    try { await S.run("component_edit", { component: c.id, material: value }); }
    finally { pending.value = ""; }
  };
  return <div class="material-shelf">
    <div class="rail-target"><span>{t("Component material")}</span><b title={c.name}>{c.id === "root" ? S.docName(d.name) : c.name}</b></div>
    <label class="rail-field"><span>{t("Material")}</span><select disabled={d.may !== "edit" || !!pending.value}
      value={c.material} onChange={e => change(e.currentTarget.value)}>
      <option value="">{t("No material")}</option>
      {c.material && !materials.some(([id]) => id === c.material) && <option value={c.material}>{c.material}</option>}
      {materials.map(([id, name]) => <option key={id} value={id}>{t(name)}</option>)}
    </select></label>
    <p>{t("Material affects mass and supported simulations. It does not change the colour.")}</p>
  </div>;
}

const namedViews: [string, S.V3, S.V3][] = [
  ["View from top", [0, 0, 1], [0, 1, 0]],
  ["View from front", [0, -1, 0], [0, 0, 1]],
  ["View from right", [1, 0, 0], [0, 0, 1]],
  ["Isometric", [1, -1, .8], [0, 0, 1]],
];
const showNamedView = (direction: S.V3, up: S.V3) => C.vp.value?.look(direction, up, false);

function DocumentRows() {
  const id = S.doc.value!.id;
  return <>
    <Row d={1} k={id + ":named-views"} icon="folder" name={t("Named Views")} shut sub={() => namedViews.map(([name, direction, up]) =>
      <div class="tree-indent" style={{ "--tree-depth": 2 }} key={name}><button type="button" class="ti tree-view" onClick={() => showNamedView(direction, up)}><Icon n="box" size={15} />{t(name)}</button></div>
    )} />
    <Row d={1} k={id + ":origin"} icon="folder" name={t("Origin")} eye={S.hiddenItems.value.origin === false} onEye={() => (S.hiddenItems.value = { ...S.hiddenItems.value, origin: S.hiddenItems.value.origin === false ? true : false })} />
  </>;
}

function DisplayShelf() {
  const o = S.opts.value;
  const change = (patch: Partial<typeof o>) => { S.opts.value = { ...S.opts.value, ...patch }; };
  return <>
    <div class="rail-presets" aria-label={t("Standard views")}>
      {namedViews.map(([name, direction, up]) => <button class="btn" type="button" key={name} onClick={() => showNamedView(direction, up)}>{t(name)}</button>)}
    </div>
    <label class="rail-field"><span>{t("Display style")}</span><select value={o.wire ? "wire" : o.edges ? "edges" : "shade"}
      onChange={e => change({ wire: e.currentTarget.value === "wire", edges: e.currentTarget.value === "edges" })}>
      <option value="edges">{t("Shaded")}</option><option value="shade">{t("No edges")}</option><option value="wire">{t("Wireframe")}</option>
    </select></label>
    <label class="rail-field"><span>{t("Grid")}</span><input type="checkbox" checked={o.grid} onChange={e => change({ grid: e.currentTarget.checked })} /></label>
    <label class="rail-field"><span>{t("Perspective")}</span><input type="checkbox" checked={o.persp} onChange={e => change({ persp: e.currentTarget.checked })} /></label>
  </>;
}

function browserMatches(doc: S.Doc, query: string) {
  const q = query.toLocaleLowerCase().trim();
  const matches: { name: string; parent: string; icon: string; sel: Sel }[] = [];
  if (!q) return matches;
  const add = (name: string, parent: string, icon: string, sel: Sel) => {
    if (matches.length < 60 && name.toLocaleLowerCase().includes(q)) matches.push({ name, parent, icon, sel });
  };
  const visit = (comp: Comp, path: string, title: string, prev: Set<string>) => {
    if (prev.has(comp.id) || matches.length >= 60) return;
    const lineage = new Set(prev).add(comp.id);
    for (const body of comp.bodies) add(body.name, title, "bodies", { kind: "body", ref: body.id, comp: comp.id, path, body: body.id });
    for (const feat of comp.features) {
      if (feat.type === "sketch" && comp.sketches[feat.id]) add(feat.name, title, "sketch", { kind: "sketch", ref: feat.id, comp: comp.id, path });
      else if (comp.datums[feat.id]) add(feat.name, title, feat.type, { kind: "plane", ref: feat.id, comp: comp.id, path, info: comp.datums[feat.id] });
    }
    for (const item of comp.instances) {
      const sub = doc.components[item.component];
      if (!sub) continue;
      const branch = path ? path + "/" + item.id : item.id;
      add(item.name, title, "component", { kind: "instance", ref: item.id, comp: sub.id, path: branch });
      visit(sub, branch, title + " / " + item.name, lineage);
    }
  };
  visit(doc.components.root, "", doc.name, new Set());
  return matches;
}

export function Browser({ choose }: { choose: (panel: RailPanel) => void }) {
  const d = S.doc.value, collapsed = useSignal(false), search = useSignal(false), query = useSignal("");
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => { if (search.value && !collapsed.value) input.current?.focus(); }, [search.value, collapsed.value]);
  if (!d) return null;
  const list = browserMatches(d, query.value);
  const closeSearch = () => { query.value = ""; search.value = false; };
  return (
    <aside id="sidebar-model" class={"pane browser" + (collapsed.value ? " collapsed" : "")} aria-label={t("Model tree")}>
      <div class="hd browser-hd"><Icon n="tree" size={15} /><span class="sp">{t("Browser")}</span>
        <button class="ib" aria-haspopup="true" aria-label={t("Browser options")} title={t("Browser options")} onClick={e => {
          const r = e.currentTarget.getBoundingClientRect();
          S.menu.value = { x: r.right - 162, y: r.bottom + 3, items: [
            { label: t("Find in model"), icon: "search", run: () => { collapsed.value = false; search.value = true; input.current?.focus(); } },
            { hr: true },
            { label: t("Library"), icon: "rail_library", run: () => (S.dialog.value = { kind: "library" }) },
            { label: t("Materials"), icon: "rail_material", run: () => choose("materials") },
            { label: t("Display"), icon: "rail_appearance", run: () => choose("view") },
            { label: t("Settings"), icon: "gear", run: () => (S.dialog.value = { kind: "settings" }) },
          ] };
        }}><Icon n="ellipsis" size={15} /></button>
        <button class="ib browser-minimize" aria-expanded={!collapsed.value} aria-controls="model-tree" aria-label={t(collapsed.value ? "Expand model tree" : "Collapse model tree")} title={t(collapsed.value ? "Expand model tree" : "Collapse model tree")} onClick={() => (collapsed.value = !collapsed.value)}><Icon n={collapsed.value ? "plus" : "minus"} size={14} /></button>
      </div>
      {search.value && !collapsed.value && <div class="tree-search"><input type="search" ref={input} placeholder={t("Find in model")} aria-label={t("Find in model")}
        value={query.value} onInput={e => (query.value = e.currentTarget.value)}
        onKeyDown={e => { if (e.key === "Escape") { e.stopPropagation(); closeSearch(); } }} /></div>}
      <div class="tree" id="model-tree" hidden={collapsed.value}>
        {search.value && query.value.trim() ? <div class="tree-matches">
          {list.length ? list.map(({ name, parent, icon, sel }) => <button key={sel.path + ":" + sel.kind + ":" + sel.ref} class="tree-result"
            aria-pressed={isSel(sel.kind, sel.ref, sel.path)} title={parent + " / " + name} onClick={pickRow(sel)}>
            <Icon n={icon} size={16} /><span><b>{name}</b><small>{parent}</small></span>
          </button>) : <p>{t("No matching model items")}</p>}
        </div> : <CompRows c={d.components.root} path="" d={0} />}
      </div>
    </aside>
  );
}

// ---------------------------------------------------------------- timeline
export const featureMenu = (f: Feature) => [
  f.type === "sketch" ? { label: t("Edit Sketch"), icon: "sketch", run: () => C.editSketch(f.id) } : { label: t("Edit"), icon: f.type, run: () => C.startFeature(f.type, f) },
  ...(f.type === "sketch" ? [{ label: t("Extrude"), icon: "extrude", run: () => { S.sel.value = [{ kind: "sketch", ref: f.id, comp: f.component, path: S.active.value.path }]; C.startFeature("extrude"); } }] : []),
  { label: t("Rename"), icon: "text", run: async () => { const v = await S.ask(t("Name"), f.name, t("Rename")); if (v) S.run("feature_edit", { feature: f.id, name: v }); } },
  { label: t(f.suppressed ? "Unsuppress" : "Suppress"), icon: "eyeoff", run: () => S.run("feature_edit", { feature: f.id, suppressed: !f.suppressed, force: true }) },
  { label: t("Delete"), icon: "close", run: () => S.run("feature_delete", { features: [f.id] }) },
];
export function Timeline() {
  const c = S.comp.value, drag = useSignal<{ id: string; over: string | null } | null>(null), list = useRef<HTMLDivElement>(null);
  const n = c?.features.length ?? 0;
  useEffect(() => { list.current?.scrollTo({ left: 1e6 }); }, [n, c?.id]);
  if (!c) return null;
  const ed = S.cmd.value?.editing ?? S.sketching.value?.id ?? S.rollAt.value, at = ed ? c.features.findIndex(f => f.id === ed) : -1;
  // the marker: dropped on a feature, the model shows how it was right after it
  const roll = async (id: string | null) => {
    S.rollAt.value = id;
    if (!id || id === c.features[n - 1]?.id) { S.rollAt.value = null; S.override.value = null; return; }
    const r = await api.post("/api/state_at", { doc: S.docId.value, component: c.id, feature: id, before: false }).catch(() => null);
    if (r && S.rollAt.value === id) S.override.value = { comp: c.id, state: r };
  };
  const position = S.rollAt.value ? Math.max(0, at) : n - 1;
  const step = (index: number) => { if (index >= 0 && index < n) roll(c.features[index].id); };
  const nav = (id: string, label: string, index: number, disabled: boolean) => <button type="button" class="ib" aria-label={t(label)} title={t(label)} disabled={disabled || n < 2 || !!S.sketching.value || !!S.cmd.value} onClick={() => step(index)}><Icon n={id} size={19} /></button>;
  const marker = <div class={"mk" + (drag.value?.id === "@" ? " on" : "")} draggable title={t("Drag to see the model at an earlier step")} onDragStart={e => { e.dataTransfer?.setData("text/plain", "@"); drag.value = { id: "@", over: null }; }} onDragEnd={() => (drag.value = null)} onClick={e => e.stopPropagation()} onDblClick={e => { e.stopPropagation(); roll(null); }} />;
  return (
    <div class="pane time" role="region" aria-label={t("Timeline")}>
      <div class="history-controls">
        <button type="button" class="btn" onClick={() => (S.dialog.value = { kind: "history" })}>{t("History")}<Icon n="chev" size={12} /></button>
        {nav("time_first", "First operation", 0, position <= 0)}
        {nav("time_prev", "Previous operation", position - 1, position <= 0)}
        {nav("time_next", "Next operation", position + 1, position >= n - 1)}
        {nav("time_last", "Latest operation", n - 1, position >= n - 1)}
      </div>
      {S.active.value.path && <button class="ib" title={t("Home")} aria-label={t("Home")} onClick={() => C.activate("root", "")}><Icon n="home" size={17} /></button>}
      <div class="list" ref={list} onWheel={e => { list.current!.scrollLeft += e.deltaY + e.deltaX; }}>
        {c.features.map((f, i) => {
          const s = c.status.find(x => x.id === f.id), on = S.sel.value.some(x => (x.kind === "feature" || x.kind === "sketch") && x.ref === f.id);
          return (
            <div class={"fi" + (on ? " on" : "") + (f.suppressed ? " sup" : "") + (s?.state === "error" ? " err" : s?.state === "warning" ? " warn" : "") + (drag.value?.over === f.id ? " drop" : "") + (at >= 0 && i > at ? " late" : "")} draggable
              title={`${f.name}${f.by ? " · " + f.by : ""}${s?.messages?.length ? "\n" + s.messages.join("\n") : ""}\n${s ? num(s.ms, 0) + " ms" : ""}`}
              onClick={e => { if (S.cmd.value?.field === "features") { C.commandPick({ kind: "feature", ref: f.id, comp: c.id, path: S.active.value.path }, 0, 0); return; } const q: Sel = { kind: f.type === "sketch" ? "sketch" : "feature", ref: f.id, comp: c.id, path: S.active.value.path }; S.sel.value = e.shiftKey ? [...S.sel.value, q] : [q]; }}
              onDblClick={() => (f.type === "sketch" ? C.editSketch(f.id) : C.startFeature(f.type, f))}
              onContextMenu={e => { e.preventDefault(); S.menu.value = { x: e.clientX, y: e.clientY - 150, items: featureMenu(f) }; }}
              onDragStart={() => (drag.value = { id: f.id, over: null })} onDragOver={e => { e.preventDefault(); if (drag.value) drag.value = { ...drag.value, over: f.id }; }}
              onDrop={() => { const q = drag.value; drag.value = null; if (q?.id === "@") { roll(f.id); return; } if (q && q.id !== f.id) S.run("feature_edit", { feature: q.id, move_after: i ? c.features[i - 1].id : "start" }); }} onDragEnd={() => (drag.value = null)}>
              <Icon n={f.type} size={21} />
              {S.rollAt.value === f.id && !S.cmd.value && !S.sketching.value && marker}
            </div>
          );
        })}
        {!S.rollAt.value && n > 0 && !S.cmd.value && !S.sketching.value && marker}
        {!n && <span class="time-empty">{t("New operations appear here")}</span>}
      </div>
      <Stat />
    </div>
  );
}
function Stat() {
  const s = S.sel.value, d = S.doc.value!, sk = S.sketching.value, out: ComponentChildren[] = [];
  if (sk) {
    const v = (S.override.value?.state?.sketches ?? S.comp.value?.sketches)?.[sk.id];
    if (v && !v.entities.length) out.push(<span style={{ color: "var(--dim)" }}>{t("Empty sketch")}</span>);
    else if (v) out.push(v.errors.length ? <span style={{ color: "var(--err)" }} title={v.errors.join("\n")}>{t("Sketch has errors")}</span> : v.dof ? <span><b>{v.dof}</b> {t("degrees of freedom")} <button class="chip" style={{ display: "inline-flex", color: "var(--accent)" }} title={t("Adds coincidences, horizontal and vertical lines, sizes and positions that hold now")} onClick={defineSketch}>{t("Define fully")}</button></span> : <span style={{ color: "var(--ok)" }}>{t("Fully defined")}</span>);
    // ends that meet nothing, and one click for the ones that almost meet
    const open = v?.analysis?.open ?? [], gaps = (v?.analysis?.near ?? []).filter(n => n.distance > 0);
    if (open.length) out.push(<span style={{ color: "var(--warn)" }} title={open.map(o => `${o.point} (${o.at.map(x => num(x)).join(", ")})`).join("\n")}><b>{open.length}</b> {t("open ends")}</span>);
    if (gaps.length) out.push(<button class="chip" style={{ display: "inline-flex", color: "var(--warn)" }} title={t("Joins the ends that almost meet") + ": " + gaps.map(g => `${g.a}–${g.b} ${num(g.distance, 4)}`).join(", ")} onClick={closeGaps}>{t("Close gaps")} ({gaps.length})</button>);
    // constraints that only repeat others: one click takes them out
    const red = v ? (v.suggest ?? []).filter(id => v.constraints.find((c: any) => c.id === id)?.problem?.startsWith("redundant")) : [];
    if (red.length) out.push(<button class="chip" style={{ display: "inline-flex", color: "var(--warn)" }} title={t("Removes the constraints that only repeat others") + ": " + red.join(", ")} onClick={removeRedundant}>{t("Remove redundant")} ({red.length})</button>);
  } else if (s.length === 1) {
    const x = s[0], i = x.info;
    if (x.kind === "face" && i) out.push(<b>{names(x.ref)}</b>, <span>{U.fmtPow(i.a, 2)}</span>, i.r && <span>R {U.fmt(i.r)}</span>);
    else if (x.kind === "edge" && i) out.push(<span>{t("Length")} <b>{U.fmt(i.l)}</b></span>, i.r && <span>⌀ {U.fmt(2 * i.r)}</span>);
    else if (x.kind === "body") { const b = d.components[x.comp]?.bodies.find(b => b.id === x.ref); if (b) out.push(<b>{b.name}</b>, <span>{[0, 1, 2].map(k => num(U.toUnit(b.max[k] - b.min[k]), U.decimals())).join(" × ")} {U.lenUnit()}</span>, <span>{U.lenUnit() === "mm" ? num(b.volume / 1000) + " cm³" : U.fmtPow(b.volume, 3, 3)}</span>); }
    else if (x.kind === "instance") { const q = Object.values(d.components).flatMap(c => c.instances).find(q => q.id === x.ref); if (q) out.push(<b>{q.name}</b>, <span>{q.at.map(v => num(v, 2)).join(", ")}</span>); }
  } else if (s.length > 1) {
    const l = s.filter(x => x.kind === "edge").reduce((a, x) => a + (x.info?.l ?? 0), 0);
    out.push(<span><b>{s.length}</b> {t("selected")}</span>, l > 0 && <span>Σ {U.fmt(l)}</span>);
  }
  const rq = d.requirements ?? [];
  if (rq.length) { const bad = rq.filter(r => r.state === "fail").length, unk = rq.filter(r => r.state === "unknown").length; out.push(<button class="chip req" style={{ color: bad ? "var(--err)" : unk ? "var(--warn)" : "var(--ok)" }} title={rq.map(r => `${r.state === "pass" ? "✓" : r.state === "fail" ? "✗" : "?"} ${r.text || r.expr}`).join("\n")} onClick={() => (S.dialog.value = { kind: "reqs" })}>{bad ? "✗" : unk ? "?" : "✓"} {rq.length - bad - unk}/{rq.length}</button>); }
  if (!out.length) { const vp = C.vp.value, b = vp?.displayBox; camTick.value; if (b && !b.isEmpty()) { const z = b.getSize(new THREE.Vector3()); out.push(<span title={vp?.displayBoxApproximate ? t("Approximate visible bounds") : undefined}>{vp?.displayBoxApproximate ? "≈ " : ""}{[z.x, z.y, z.z].map(x => num(U.toUnit(x), U.decimals())).join(" × ")} {U.lenUnit()}</span>); } }
  return <div class="stat">{out}</div>;
}

// ---------------------------------------------------------------- view cube and navigation
export function Cube() {
  camTick.value;
  const v = C.vp.value;
  if (!v) return null;
  const m = new THREE.Matrix4().makeRotationFromQuaternion(v.q.clone().invert()).elements;
  // css y points down
  const css = `matrix3d(${[m[0], -m[1], m[2], 0, m[4], -m[5], m[6], 0, m[8], -m[9], m[10], 0, 0, 0, 0, 1].join(",")})`;
  const faces: [string, string, S.V3, S.V3, S.V3][] = [
    ["TOP", "translateZ(28px)", [0, 0, 1], [0, 1, 0], [1, 0, 0]], ["BOTTOM", "rotateX(180deg) translateZ(28px)", [0, 0, -1], [0, -1, 0], [1, 0, 0]],
    ["FRONT", "rotateX(90deg) translateZ(28px)", [0, -1, 0], [0, 0, 1], [1, 0, 0]], ["BACK", "rotateX(90deg) rotateY(180deg) translateZ(28px)", [0, 1, 0], [0, 0, 1], [-1, 0, 0]],
    ["RIGHT", "rotateX(90deg) rotateY(90deg) translateZ(28px)", [1, 0, 0], [0, 0, 1], [0, 1, 0]], ["LEFT", "rotateX(90deg) rotateY(-90deg) translateZ(28px)", [-1, 0, 0], [0, 0, 1], [0, -1, 0]],
  ];
  const RU: any = { TOP: "ВЕРХ", BOTTOM: "НИЗ", FRONT: "ПЕРЕД", BACK: "ЗАД", RIGHT: "ПРАВО", LEFT: "ЛЕВО" };
  return (
    <div class="cube"><div class="c" style={{ transform: `${css} scale3d(1,-1,1)` }}>
      {faces.map(([n, tr, d, up, r]) => (
        <div class="f" style={{ transform: fix(tr) }} onClick={() => v.look(d, up)}>
          {lang.value === "ru" ? <span style={{ fontSize: "9.5px", letterSpacing: 0 }}>{RU[n]}</span> : n}
          {[[-1, -1], [0, -1], [1, -1], [-1, 0], [1, 0], [-1, 1], [0, 1], [1, 1]].map(([a, b]) => (
            <div class="k" style={{ left: a < 0 ? 0 : a > 0 ? "41px" : "13px", top: b < 0 ? 0 : b > 0 ? "41px" : "13px", width: a ? "13px" : "28px", height: b ? "13px" : "28px" }}
              onClick={e => { e.stopPropagation(); const q = [0, 1, 2].map(i => d[i] + r[i] * a - up[i] * b) as S.V3; v.look(q, Math.abs(q[2]) > 0.9 && !q[0] && !q[1] ? [0, 1, 0] : [0, 0, 1]); }} />
          ))}
        </div>
      ))}
    </div></div>
  );
}
// the cube is mirrored once so that css coordinates match the model
const fix = (s: string) => s.replace(/rotateX\(([-\d]+)deg\)/, (_, a) => `rotateX(${-a}deg)`) + " scale3d(1,1,1)";

function setExplode(k: number) { S.explode.value = k; if (!k) S.explodeView.value = null; }
async function keepExplode() {
  const n = await S.ask(t("Name"), t("Exploded view") + " " + ((S.doc.value?.explodes?.length ?? 0) + 1), t("Keep as steps"));
  if (!n) return;
  const r = await S.run("explode", { name: n, auto: S.explode.value, component: S.active.value.comp });
  if (r) S.explodeView.value = { name: n, t: 1e9 };
}
/** A kept exploded view: which one, and a slider through its steps with the note of the step reached. */
function ExplodeSteps() {
  const l = S.doc.value!.explodes!, ev = S.explodeView.value, e = ev && l.find(x => x.name === ev.name);
  const n = e?.steps.length ?? 0, at = e ? Math.min(ev!.t, n) : 0, note = e?.steps[Math.max(0, Math.ceil(at) - 1)]?.note;
  return <>
    <select class="explode" value={e?.name ?? ""} title={t("Exploded view")} onChange={ev2 => { const v = ev2.currentTarget.value; S.explodeView.value = v ? { name: v, t: 0 } : null; }}>
      <option value="">{t("Take apart")}</option>{l.map(x => <option value={x.name}>{x.name}</option>)}
    </select>
    {e && <input class="explode" type="range" min="0" max={n} step="0.02" value={at} title={`${t("Step")} ${Math.ceil(at)}/${n}${note ? " · " + note : ""}`} onInput={x => (S.explodeView.value = { name: e.name, t: +x.currentTarget.value })} />}
    {e && <span class="dim" style={{ fontSize: "12px", whiteSpace: "nowrap" }}>{Math.ceil(at)}/{n}{note ? " · " + note : ""}</span>}
  </>;
}
export function Nav() {
  const o = S.opts.value, set = (x: any) => { S.opts.value = { ...o, ...x }; };
  return (
    <div class="pane nav">
      <button class="ib" title={t("Home")} aria-label={t("Home")} onClick={() => { C.vp.value!.lookFit([1, -1, 0.8], [0, 0, 1]); }}><Icon n="home" size={17} /></button>
      <button class="ib" title={t("Fit view") + "  (F6)"} aria-label={t("Fit view")} onClick={() => C.vp.value!.fit()}><Icon n="fit" size={17} /></button>
      <button class={"ib" + (o.wire ? " on" : "")} title={t(o.wire ? "Wireframe" : o.edges ? "Shaded" : "No edges")} aria-label={t("Shaded")} onClick={() => set(o.wire ? { wire: false, edges: true } : o.edges ? { edges: false } : { wire: true })}><Icon n="shade" size={17} /></button>
      <button class={"ib" + (S.section.value ? " on" : "")} title={t("Section")} aria-label={t("Section")} aria-pressed={!!S.section.value} onClick={toggleSection}><Icon n="section" size={17} /></button>
      {(S.doc.value?.components[S.active.value.comp]?.instances.length ?? 0) > 1 && <button class={"ib" + (S.explode.value || S.explodeView.value ? " on" : "")} title={t("Take apart")} aria-label={t("Take apart")} onClick={() => setExplode(S.explode.value || S.explodeView.value ? 0 : 0.8)}><Icon n="explode" size={17} /></button>}
      {S.explode.value > 0 && !S.explodeView.value && <><input class="explode" type="range" min="0.05" max="2" step="0.05" value={S.explode.value} title={t("Take apart")} onInput={e => setExplode(+e.currentTarget.value)} />
        <button class="ib" title={t("Keep as steps")} aria-label={t("Keep as steps")} onClick={keepExplode}><Icon n="save" size={17} /></button></>}
      {(S.explode.value > 0 || S.explodeView.value) && (S.doc.value?.explodes?.length ?? 0) > 0 && <ExplodeSteps />}
      <button class={"ib" + (o.persp ? " on" : "")} title={t("Perspective")} aria-label={t("Perspective")} aria-pressed={!!o.persp} onClick={() => set({ persp: !o.persp })}><Icon n="persp" size={17} /></button>
      <button class={"ib" + (o.grid ? " on" : "")} title={t("Grid")} aria-label={t("Grid")} aria-pressed={!!o.grid} onClick={() => set({ grid: !o.grid })}><Icon n="grid" size={17} /></button>
    </div>
  );
}

// ---------------------------------------------------------------- command dialogs
/** A field for a number or an expression. With dim, bare numbers are read and shown in the units of the document. */
export function Expr({ v, set, bad, dim, ph, label }: { v: any; set: (v: any) => void; bad?: boolean; dim?: U.Dim; ph?: string; label?: string }) {
  const r = useRef<HTMLInputElement>(null), txt = U.shown(v, dim);
  useEffect(() => { if (r.current && document.activeElement !== r.current) r.current.value = txt; }, [txt]);
  const val = () => U.typed(r.current!.value, dim);
  return <input ref={r} aria-label={label} class={bad ? "bad" : ""} defaultValue={txt} placeholder={ph} list="params" onInput={() => set(val())} onBlur={() => { if (r.current) r.current.value = U.shown(v, dim); }} onKeyDown={e => {
    if (e.key === "Enter") { e.preventDefault(); C.accept(); }
    if (e.key === "ArrowUp" || e.key === "ArrowDown") { const m = /^(-?[\d.]+)(.*)$/.exec(r.current!.value); if (m) { e.preventDefault(); const n = +(+m[1] + (e.key === "ArrowUp" ? 1 : -1) * (e.shiftKey ? 10 : 1)).toFixed(4); r.current!.value = n + m[2]; set(val()); } }
  }} />;
}
const names = (v: any): string => { const r = typeof v === "string" ? v : v?.ref ?? v?.sketch; if (!r) return "…"; const c = S.comp.value, [h, ...q] = r.split("."); const f = c?.features.find(f => f.id === h), b = c?.bodies.find(b => b.id === r); return b ? b.name : f ? (q.length ? `${f.name}.${q.join(".")}` : f.name) : r; };

/** A chip label a person can read: an edge or a corner is counted ("Edge 2"), a face says whose face it is;
 * the full reference stays in the tooltip. */
function human(v: any, i: number, n: number): string {
  const r = typeof v === "string" ? v : v?.ref ?? v?.sketch;
  if (typeof r !== "string") return names(v);
  const k = n > 1 ? ` ${i + 1}` : "";
  if (r.includes("|")) return t("Edge") + k;
  if (r.includes("&")) return t("Corner") + k;
  const [h, ...q] = r.split("."), f = S.comp.value?.features.find(f => f.id === h);
  if (!f || !q.length || /^e\d+$|^p\d+$/.test(q[q.length - 1]) && f.type === "sketch") return names(v);
  const end = q[q.length - 1];
  return `${f.name}: ${t(end === "end" ? "end face" : end === "start" ? "start face" : "face")}`;
}

const seriesLabels: Record<string, string> = { iso: "ISO metric", iso_fine: "ISO metric fine", unc: "UNC", unf: "UNF", g: "G (BSPP)", npt: "NPT (taper)", rc: "Rc (BSPT taper)", rp: "Rp (BSPT parallel)" };
/** The thread series a designation belongs to, for the hole dialog: M8 iso, M8x1 iso_fine, 1/4-20 UNC unc, G1/2 g, 1/2 NPT npt, Rc1/2 rc, Rp1/2 rp. */
function seriesOf(s: any): string {
  const n = typeof s === "string" ? s.trim().toUpperCase() : "";
  if (/NPT$/.test(n)) return "npt";
  if (/^RP/.test(n)) return "rp";
  if (/^RC?\s*\d/.test(n)) return "rc";
  if (/UNF$/.test(n)) return "unf";
  if (/UNC$/.test(n)) return "unc";
  if (/^G/.test(n)) return "g";
  if (/^M[\d.]+\s*[X×]/.test(n)) return "iso_fine";
  return "iso";
}
/** What an empty size of a hole becomes when a screw is chosen, from the thread tables: shown greyed in the field. */
function holeAuto(c: any, name: string): number | undefined {
  const v = c.values, row = v.screw && S.app.value?.hole_sizes?.[v.screw];
  if (!row) return;
  const kind = v.kind ?? "simple";
  if (name === "d") { const fit = v.fit ?? (row.clearance ? "normal" : "tap"); return fit === "tap" || !row.clearance ? row.tap : row.clearance[{ close: 0, normal: 1, loose: 2 }[fit as string] ?? 1]; }
  if (name === "head_d") return kind === "counterbore" ? row.cbore?.[0] : kind === "countersink" ? row.csink ?? undefined : undefined;
  if (name === "head_depth") return kind === "counterbore" ? row.cbore?.[1] : undefined;
}
const operationLabels: Record<string, string> = { join: "Join bodies", cut: "Cut material", intersect: "Keep intersection", new: "New Body" };
const operationCaptions: Record<string, string> = { join: "Join", cut: "Cut", intersect: "Intersect", new: "New Body" };
const extentIcons: Record<string, string> = { blind: "extent_one", two_sides: "extent_two", symmetric: "extent_sym", through: "extent_through", to: "extent_face" };

const cap = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);
function Field({ p, c }: { p: any; c: any }) {
  const v = c.values[p.name], set = (x: any) => C.change({ [p.name]: x });
  let el: any;
  if (c.type === "hole" && p.name === "at") {
    const l: any[] = Array.isArray(v) ? v : [];
    el = typeof v === "string" ? <div class="pickf"><span class="tok"><span>{names(v)}</span><button onClick={() => set(null)}><Icon n="close" size={11} /></button></span></div> : (
      <div style={{ display: "grid", gap: "4px" }}>{l.map((q, i) => <div class="row" style={{ gap: "4px" }}><Expr dim="length" v={q[0]} set={x => set(l.map((z, k) => (k === i ? [x ?? 0, z[1]] : z)))} /><Expr dim="length" v={q[1]} set={x => set(l.map((z, k) => (k === i ? [z[0], x ?? 0] : z)))} /><button class="ib" style={{ width: "20px", height: "20px" }} aria-label={t("Delete")} onClick={() => set(l.length > 1 ? l.filter((_, k) => k !== i) : null)}><Icon n="close" size={11} /></button></div>)}{!l.length && <span style={{ color: "var(--dim)" }}>{t("Select")}…</span>}</div>
    );
  } else if (c.type === "pipe" && p.name === "points") {
    const l: any[] = Array.isArray(v) ? v : [];
    const put = (i: number, j: number, x: any) => set(l.map((z, k) => (k === i ? z.map((w: any, m: number) => (m === j ? x ?? 0 : w)) : z)));
    el = <div style={{ display: "grid", gap: "4px" }}>{l.map((q, i) => <div class="row" style={{ gap: "4px" }}>{[0, 1, 2].map(j => <Expr dim="length" v={q[j]} set={x => put(i, j, x)} />)}<button class="ib" style={{ width: "20px", height: "20px" }} aria-label={t("Delete")} disabled={l.length <= 2} onClick={() => set(l.filter((_, k) => k !== i))}><Icon n="close" size={11} /></button></div>)}
      <button class="btn" onClick={() => { const a = l[l.length - 1] ?? [0, 0, 0], b = l[l.length - 2] ?? [0, 0, 0], n = (x: any) => (typeof x === "number" ? x : 0); set([...l, [0, 1, 2].map(k => n(a[k]) + (n(a[k]) - n(b[k]) || (k === 2 ? 50 : 0)))]); }}>{t("Add point")}</button></div>;
  } else if (C.isPick(p)) {
    const l = v == null ? [] : Array.isArray(v) ? v : [v], many = l.length > 3, on = c.field === p.name;
    el = (
      <div class={"pickf" + (on ? " on" : "")} onClick={() => (S.cmd.value = { ...c, field: on ? null : p.name })}>
        {many ? <span class="tok"><span>{l.length} {t("selected")}</span><button aria-label={t("Delete")} onClick={e => { e.stopPropagation(); set(null); }}><Icon n="close" size={11} /></button></span>
          : l.map((x, i) => <span class="tok"><span title={names(x)}>{x && typeof x === "object" && !x.ref && !x.sketch ? JSON.stringify(x) : human(x, i, l.length)}{p.type === "profile" && c.values.regions?.length ? ` ×${c.values.regions.length}` : ""}</span><button aria-label={t("Delete")} onClick={e => { e.stopPropagation(); const n = l.filter((_, k) => k !== i); C.change({ [p.name]: n.length ? (Array.isArray(v) ? n : null) : null, ...(p.type === "profile" ? { regions: null } : {}) }); }}><Icon n="close" size={11} /></button></span>)}
        {!l.length && (on && filterOf(p) ? t(filterOf(p)!.hint) + "…" : t("Select") + (on ? "…" : ""))}
        {["plane", "axis"].includes(p.type) && !l.length && on && c.type !== "hole" && <>{(p.type === "plane" ? ["XY", "XZ", "YZ"] : ["X", "Y", "Z"]).map(x => <button class="tok" style={{ padding: "0 6px" }} onClick={e => { e.stopPropagation(); C.change({ [p.name]: x }, { field: null }); }}>{x}</button>)}</>}
      </div>
    );
  } else if (p.name === "op" && p.type === "enum" && p.options.every((o: string) => operationLabels[o])) {
    el = <div class="op-options" role="group" aria-label={t(p.label)}>
      {p.options.map((o: string) => <button key={o} type="button" class="op-option" aria-pressed={(v ?? p.default) === o}
        aria-label={t(operationLabels[o])} title={t(operationLabels[o])} onClick={() => set(o)}>
        <Icon n={"op_" + o} size={39} /><span aria-hidden="true">{tShort(operationCaptions[o])}</span>
      </button>)}
    </div>;
  } else if (c.type === "extrude" && p.name === "extent" && p.type === "enum") {
    const mode = v ?? p.default ?? "blind", direction = mode === "symmetric" ? "symmetric" : mode === "two_sides" ? "two_sides" : "blind";
    const choices: [string, string, string][] = [["blind", "One Side", "extent_one"], ["two_sides", "Two Sides", "extent_two"], ["symmetric", "Symmetric", "extent_sym"]];
    return <>
      <div class="fld wide-choice"><label>{t("Direction")}</label><div class="op-options" role="group" aria-label={t("Direction")}>
        {choices.map(([id, name, icon]) => <button key={id} type="button" class="op-option" aria-pressed={direction === id} aria-label={t(name)} title={t(name)} onClick={() => { if (id !== direction) set(id); }}><Icon n={icon} size={40} /><span aria-hidden="true">{t(name)}</span></button>)}
      </div></div>
      <div class="fld"><label>{t("Extent")}</label><select aria-label={t("Extent")} value={mode === "to" || mode === "through" ? mode : "blind"}
        onChange={e => set(e.currentTarget.value)}><option value="blind">{t("Distance")}</option><option value="through">{t("Through All")}</option><option value="to">{t("Up to face")}</option></select></div>
    </>;
  } else if (c.type === "hole" && p.name === "series") {
    const cur = v ?? seriesOf(c.values.screw ?? c.values.thread);
    el = <select aria-label={t(p.label)} value={cur} onChange={e => { const s = e.currentTarget.value; C.change({ series: s === "iso" ? null : s, screw: null }); }}>{p.options.map((o: string) => <option value={o}>{t(seriesLabels[o] ?? o)}</option>)}</select>;
  } else if (p.type === "enum") {
    const options = <select aria-label={t(p.label)} value={v ?? p.default ?? ""} onChange={e => set(e.currentTarget.value || null)}>{v == null && p.default == null && <option value="" />}{p.options.map((o: string) => <option value={o}>{cap(t(o))}</option>)}</select>;
    const icon = p.name === "extent" && c.type === "extrude" ? extentIcons[v ?? p.default ?? "blind"] : null;
    el = icon ? <div class="extent-indicator"><Icon n={icon} size={20} />{options}</div> : options;
  }
  else if (p.type === "bool") el = <input type="checkbox" checked={v ?? p.default ?? false} onChange={e => set(e.currentTarget.checked)} />;
  else if (p.type === "vec") { const q = v ?? p.default ?? [0, 0, 0]; // a direction is a unit vector without units; its length is set by Distance
      const dir = p.name === "direction"; el = <div class="v3" title={dir ? (lang.value === "ru" ? "Направление X, Y, Z без единиц; по умолчанию нормаль эскиза" : "Direction X, Y, Z, no units; the sketch normal by default") : undefined}>{[0, 1, 2].map(i => <Expr dim={dir ? undefined : "length"} ph={dir ? "XYZ"[i] : undefined} v={q[i]} set={x => set(q.map((z: any, k: number) => (k === i ? x ?? 0 : z)))} />)}</div>; }
  else if (p.name === "screw") {
    const series = c.values.series ?? seriesOf(v), sizes: string[] = p.sizes?.[series] ?? [];
    el = <select value={v ?? ""} onChange={e => { const s = e.currentTarget.value || null; C.change({ screw: s, ...(s ? { d: null } : { d: c.values.d ?? 5 }) }); }}><option value="">—</option>{v && !sizes.includes(v) && <option>{v}</option>}{sizes.map(o => <option>{o}</option>)}</select>;
  }
  else if (p.name === "plugin") el = <select value={v ?? ""} onChange={e => C.change({ plugin: e.currentTarget.value, args: {} })}><option value="" />{Object.values(S.doc.value!.plugins).map((x: any) => <option value={x.name}>{x.label}</option>)}</select>;
  else if (p.name === "args") return <Args c={c} />;
  else { const auto = c.type === "hole" ? holeAuto(c, p.name) : undefined; el = <Expr dim={p.type === "length" || p.type === "angle" ? p.type : undefined} v={v ?? (p.default !== undefined && p.type !== "any" ? p.default : null)} set={set} ph={auto != null ? U.fmt(auto) : p.name === "depth" && c.type === "hole" ? t("Through All") : undefined} />; }
  return <div class={"fld" + (p.name === "op" ? " wide-choice" : "")} title={p.doc}><label>{t(p.label)}{p.required ? "" : ""}</label>{el}</div>;
}
export function ArgFields({ meta, v, set }: { meta: any; v: any; set: (v: any) => void }) {
  return <>{Object.entries(meta?.params ?? {}).map(([k, d]: any) => (
    <div class="fld" title={d.doc}><label>{k.replace(/_/g, " ")}</label>
      {d.type === "enum" ? <select value={v[k] ?? d.default} onChange={e => set({ ...v, [k]: e.currentTarget.value })}>{d.options.map((o: string) => <option>{o}</option>)}</select>
        : d.type === "bool" ? <input type="checkbox" checked={v[k] ?? d.default} onChange={e => set({ ...v, [k]: e.currentTarget.checked })} />
        : d.type === "any" && Array.isArray(d.default) ? <div class="v3">{(v[k] ?? d.default).map((x: any, i: number) => <Expr v={x} set={y => set({ ...v, [k]: (v[k] ?? d.default).map((z: any, j: number) => (j === i ? y ?? 0 : z)) })} />)}</div>
        : <Expr v={v[k] ?? d.default} set={x => { const n = { ...v }; if (x == null) delete n[k]; else n[k] = x; set(n); }} />}
    </div>
  ))}</>;
}
function Args({ c }: { c: any }) { return <ArgFields meta={S.doc.value!.plugins[c.values.plugin]} v={c.values.args ?? {}} set={v => C.change({ args: v })} />; }

// Keep the kernel's API instructions in Details, not in the primary recovery path.
function extrudeHelp(c: any) {
  const part = S.comp.value;
  if (c.type !== "extrude" || !part || part.link || c.comp !== part.id || c.path !== S.active.value.path) return null;
  const id = c.values.profile;
  // Switching commands cancels this preview. Never offer a shortcut that drops custom input.
  const canSwitch = !c.editing && !part.claim && Object.entries(c.values).every(([key, value]) =>
    value == null || key === "profile" || (key === "distance" && value === "10 mm") ||
    (key === "op" && value === (part.bodies.length ? "join" : "new")));
  if (!id && !c.error && !c.editing && !part.features.length && !part.instances.length && !part.bodies.length) {
    return <div class="command-tip">
      {t("Draw a closed outline in a sketch first, then use Extrude.")}
      {canSwitch && <div><button type="button" class="btn" style={{ marginTop: "6px" }} onClick={C.startSketch}>{t("Create Sketch")}</button></div>}
    </div>;
  }
  if (!c.error || typeof id !== "string" || !part.sketches[id]) return null;
  const sketch = part.features.find(f => f.id === id && f.type === "sketch" && !f.suppressed);
  if (!sketch) return null;
  const prefix = `sketch ${sketch.name} has no `;
  let message: string;
  if (c.error === prefix + "curves") {
    message = t("There is no outline to extrude. Draw a closed shape in this sketch.");
  } else if (c.error.startsWith(prefix + "closed region:")) {
    message = part.sketches[id].analysis?.open?.length
      ? t("No closed area to extrude. Edit the sketch and connect the marked ends.")
      : t("No closed area to extrude. Check the sketch for crossing or incomplete curves.");
  } else return null;

  return <div class="msg">
    <div role="alert">{message}</div>
    {canSwitch && <button type="button" class="btn" style={{ marginTop: "6px" }} onClick={() => C.editSketch(id)}>{t("Edit Sketch")}</button>}
    <details style={{ marginTop: "6px" }}><summary style={{ cursor: "pointer" }}>{t("Technical details")}</summary>{c.error}</details>
  </div>;
}

export function CommandPanel() {
  const more = useSignal(false), c = S.cmd.value;
  useEffect(() => { more.value = false; }, [c?.stamp]);
  if (!c) return null;
  const head = (n: string, icon: string) => <div class="hd"><Icon n={icon} size={17} /><span>{n}</span><span class="sp" /><button class="ib" style={{ width: "22px", height: "22px" }} aria-label={t("Cancel")} onClick={C.endCommand}><Icon n="close" size={13} /></button></div>;
  if (c.kind === "feature") {
    const show = (p: any) => { if (c.type === "chamfer" && ((p.name === "d2" && c.chamferMode !== "two") || (p.name === "angle" && c.chamferMode !== "angle"))) return false; if (p.type === "regions" || p.name === "require_overlap" || (p.name === "targets" && (c.values.op ?? "new") === "new")) return false; if (!p.when) return true; const [k, l] = p.when.split("="); return l.split(",").includes(c.values[k] ?? c.spec.params.find((q: any) => q.name === k)?.default); };
    return (
      <div class="pane dlg" onKeyDown={e => e.stopPropagation()}>
        {head(c.editing ? `${c.label}: ${S.comp.value?.features.find(f => f.id === c.editing)?.name ?? ""}` : c.label, c.type)}
        <div class="body">
          {c.type === "chamfer" && <div class="fld"><label>{t("Chamfer mode")}<select value={c.chamferMode} onChange={e => {
            const m = e.currentTarget.value as ChamferMode;
            C.change(modeFields(m, c.values), { chamferMode: m });
          }}><option value="equal">{t("Equal distances")}</option><option value="two">{t("Two distances")}</option><option value="angle">{t("Distance and angle")}</option></select></label></div>}
          {c.type === "hole" && <p class="command-tip">{t(c.values.on ? "Click again on the same face to add another hole." : "Click a flat face where you want the center of the hole.")}</p>}
          {c.spec.params.filter((p: any) => show(p) && (c.type !== "extrude" || p.required || !["reverse", "start", "taper", "targets"].includes(p.name))).map((p: any) => <Field key={p.name} p={p} c={c} />)}
          {c.type === "extrude" && <><button type="button" class="advanced-fields" aria-expanded={more.value} onClick={() => (more.value = !more.value)}><Icon n="chev" size={14} />{t("Advanced")}</button>
            {more.value && c.spec.params.filter((p: any) => show(p) && ["reverse", "start", "taper", "targets"].includes(p.name)).map((p: any) => <Field key={p.name} p={p} c={c} />)}
          </>}
          {extrudeHelp(c) ?? (c.error && <div class="msg">{t(c.error)}{(() => { const m = /try (\w+) = (-?[\d.]+)/.exec(c.error); return m && c.spec.params.some((p: any) => p.name === m[1]) && <div><button class="btn pri" style={{ marginTop: "6px" }} onClick={() => C.change({ [m[1]]: +m[2] })}>{t("Apply")} {m[1]} = {m[2]}</button></div>; })()}</div>)}
          {c.warn?.map((w: string) => <div class="msg w">{w}</div>)}
        </div>
        <div class="foot"><button class="btn pri" disabled={!C.ready(c) || !!c.error} onClick={C.accept}>{t("OK")}</button><button class="btn" onClick={C.endCommand}>{t("Cancel")}</button></div>
      </div>
    );
  }
  if (c.kind === "joint") {
    const v = c.values, set = (x: any) => (S.cmd.value = { ...c, values: { ...v, ...x } });
    const types = { rigid: t("Rigid joint"), revolute: t("Revolute joint"), slider: t("Slider joint"), cylindrical: t("Cylindrical joint"), pin_slot: t("Pin-slot joint"), planar: t("Planar joint"), ball: t("Ball joint") };
    const motionLabel = (k: string) => k === "rot" ? t("Rotation about Z") : k === "z" ? t("Travel along Z") : k.toUpperCase();
    const currentLimits = v.limits ?? {};
    const limit = (k: string, n: number, x: any) => {
      const pair = [...(currentLimits[k] ?? [null, null])]; pair[n] = x;
      set({ limits: { ...currentLimits, [k]: pair } });
    };
    const hint = ({ rigid: "Keeps both parts fixed to each other.", revolute: "Turns only about the first side’s axis.", slider: "Slides only along the first side’s axis.", cylindrical: "Turns and slides on the first side’s axis." } as Record<string, string>)[v.type];
    const sideF = (k: string, l: string) => <div class="fld"><label>{t(l)}</label><div class={"pickf" + (c.field === k ? " on" : "")} onClick={() => (S.cmd.value = { ...c, field: k })}>{v[k] ? <span class="tok"><span>{(v[k].on ? Object.values(S.doc.value!.components).flatMap(x => x.instances).find(i => i.id === v[k].on.split("/").pop())?.name + ": " : "") + names(v[k].ref)}</span></span> : t("Select") + "…"}</div></div>;
    return (
      <div class="pane dlg" onKeyDown={e => e.stopPropagation()}>
        {head(t("Joint"), "joint")}
        <div class="body">
          <div class="fld"><label>{t("Type")}</label><select aria-label={t("Joint type")} value={v.type} onChange={e => set({ type: e.currentTarget.value })}>{Object.entries(types).map(([k, label]) => <option value={k}>{label}</option>)}</select></div>
          {hint && <p class="command-tip">{t(hint)}</p>}
          <p class="command-tip">{t("Select a face, an edge or a plane for the axis, or click a part in the tree to use its origin.")}</p>
          {sideF("a", "First side")}{sideF("b", "Second side")}
          <div class="fld"><label>{t("Offset")}</label><Expr v={v.offset} dim="length" label={t("Offset")} set={x => set({ offset: x })} /></div>
          <div class="fld"><label>{t("Angle offset")}</label><Expr v={v.angle} dim="angle" label={t("Angle offset")} set={x => set({ angle: x })} /></div>
          <div class="fld"><label>{t("Same direction")}</label><input type="checkbox" checked={v.flip} onChange={e => set({ flip: e.currentTarget.checked })} /></div>
          {C.jointMotions(v.type).length > 0 && <div class="joint-limits">
            <div class="hd">{t("Motion limits")}</div>
            {C.jointMotions(v.type).map(k => <div class="fld" key={k}><label>{motionLabel(k)}</label>
              <div class="row">{["Min", "Max"].map((cap, n) => <Expr key={cap} v={currentLimits[k]?.[n]}
                label={motionLabel(k) + " · " + t(cap)} ph={t(cap) + " · " + t("Unlimited")}
                dim={k.startsWith("r") ? "angle" : "length"} set={x => limit(k, n, x)} />)}</div>
            </div>)}
          </div>}
        </div>
        <div class="foot"><button class="btn" onClick={C.endCommand}>{t("Cancel")}</button><button class="btn pri" disabled={!v.a || !v.b} onClick={C.accept}>{t("OK")}</button></div>
      </div>
    );
  }
  if (c.kind === "measure") {
    // lengths and angles in the document's units; the measure tool answers in mm and degrees
    const L = (x: number) => num(U.toUnit(x), U.decimals());
    const row = (l: string, v: any, f: (x: number) => string = x => U.fmt(x)) => v != null && <tr><td>{l}</td><td class="n"><b>{Array.isArray(v) ? v.map(L).join(", ") + " " + U.lenUnit() : typeof v === "number" ? f(v) : v}</b></td></tr>;
    const m = S.measured.value, one = (x: any) => x && <>{row(t("Length"), x.length)}{row(t("Diameter"), x.diameter)}{row(t("Area"), x.area, a => U.fmtPow(a, 2))}{row(t("Centre"), x.center ?? x.at)}</>;
    const keep = async () => { const n = await S.ask(t("Measurement name"), "", t("Keep measurement")); if (n) await S.run("measure", { ...c.args, keep: n }); };
    return <div class="pane dlg">{head(t("Measure"), "measure")}<div class="body">{!m ? <span style={{ color: "var(--dim)" }}>{t("Pick one or two points, edges or faces")}</span> : <table><tbody>{m.distance != null ? <>{row(t("Distance"), m.distance)}{row("X Y Z", m.between_centers?.delta)}{row(t("Centre"), m.between_centers?.distance)}{row(t("Angle"), m.angle, a => U.fmt(a, "angle"))}</> : one(m)}</tbody></table>}</div>
      {m && c.args && !c.args.instance && !c.args.b_instance && <div class="foot"><button class="btn" title={t("Keeps it in the document: it follows changes and can be used in expressions as m.name")} onClick={keep}>{t("Keep measurement")}</button></div>}</div>;
  }
  return null;
}

/** Sliders for the joint that is selected. */
/** How far the running analysis has come, asked while it runs; the window stays free meanwhile. */
const going = signal<{ seconds: number; rounds: number } | null>(null);
async function watchJobs(on: () => boolean) {
  while (on()) {
    await new Promise(r => setTimeout(r, 600));
    const j = await api.tool("jobs", { doc: S.docId.value }).catch(() => null);
    going.value = on() && j?.running?.[0] ? j.running[0] : null;
  }
  going.value = null;
}

/** Strength: supports, loads, run, colours. */
export function StudyPanel() {
  const c = S.cmd.value, ru = lang.value === "ru";
  if (c?.kind !== "study") return null;
  const set = (x: any) => (S.cmd.value = { ...S.cmd.value, ...x });
  const sel = (q: any): string => typeof q === "string" ? q : q?.ref ?? Object.entries(q?.faces ?? q ?? {}).map(([k, v]) => (v === true ? k : `${k} ${Array.isArray(v) ? v.join(",") : v}`)).join(", ");
  const name = (r: any) => sel(r.faces) + (r.on ? " · " + r.on : "");
  const vib = c.modes > 0, ht = !!c.heat;
  // a vibration mode is drawn with its largest movement at a tenth of the model's size times the slider
  const draw = async (k: number) => { const b = await api.bin("/api/analysis/" + S.docId.value); const r = S.cmd.value.result; C.vp.value?.showField(b, !k ? 0 : r?.frequencies_hz ? k * 0.1 * C.vp.value.half : r?.max_displacement_mm > 0 ? (k * 0.05 * C.vp.value.half) / r.max_displacement_mm : 0); };
  const mode = async (k: number) => { const r = await S.run("analyze", { mode: k }); if (r) { set({ result: { ...S.cmd.value.result, mode_shown: k } }); draw(S.cmd.value.scale || 0.5); } };
  const run = async () => {
    set({ busy: true });
    watchJobs(() => !!S.cmd.value?.busy);
    if (ht) {
      // supports and loads are kept in the shape the tool takes: {temperature} or {air}, and {watts}
      const r = await S.run("analyze", { component: c.comp, heat: true, supports: c.supports.map(({ kind, ...x }: any) => x), loads: c.loads.map(({ mode, value, force, ...x }: any) => x), quality: c.quality, picture: false, save: "study" });
      set({ busy: false, result: r });
      if (r) draw(0);
      return;
    }
    if (vib) {
      const r = await S.run("analyze", { component: c.comp, supports: c.supports, modes: c.modes, quality: c.quality === "normal" ? undefined : c.quality, picture: false, save: "study" });
      set({ busy: false, result: r, scale: c.scale || 0.5 });
      if (r) draw(S.cmd.value.scale);
      return;
    }
    const r = await S.run("analyze", { component: c.comp, supports: c.supports, loads: c.loads.map((l: any) => { const { mode, value, ...x } = l; return mode === "pressure" ? { ...x, force: undefined, pressure: +value } : { ...x, force: value === undefined ? l.force : isNaN(+value) ? value.split(",").map((v: string) => +v) : +value }; }), quality: c.quality, picture: false, save: "study" });
    set({ busy: false, result: r, field: null });
    if (r) draw(S.cmd.value.scale);
  };
  const r = c.result, row = (l: any[], k: string, i: number, body: any) => <div class="row"><span class="grow" style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }} title={name(l[i])}>{name(l[i])}</span>{body}<button class="ib" aria-label={t("Delete")} onClick={() => set({ [k]: l.filter((_, j) => j !== i) })}><Icon n="close" size={13} /></button></div>;
  return (
    <div class="pane dlg" style={{ width: "330px" }}><div class="hd"><Icon n="stress" size={17} />{ru ? "Расчёт" : "Analysis"}<span class="sp" /><button class="ib" style={{ width: "22px", height: "22px" }} aria-label={t("Close")} onClick={() => { C.vp.value?.showField(null); C.endCommand(); }}><Icon n="close" size={13} /></button></div><div class="body">
      <div class="row"><span class="grow">{ru ? "Что считать" : "Compute"}</span><select value={ht ? "heat" : vib ? "modes" : "stress"} onChange={e => { const v = e.currentTarget.value, h = v === "heat"; set({ modes: v === "modes" ? 4 : 0, heat: h, result: null, ...(h !== ht ? { supports: [], loads: [] } : {}) }); }}><option value="stress">{ru ? "прочность" : "strength"}</option><option value="modes">{ru ? "собственные частоты" : "natural frequencies"}</option><option value="heat">{ru ? "нагрев" : "heat"}</option></select>{vib && <input type="number" min="1" max="12" value={c.modes} title={ru ? "Сколько частот" : "How many"} style={{ width: "44px" }} onChange={e => set({ modes: Math.max(1, Math.min(12, +e.currentTarget.value || 1)) })} />}</div>
      <div class="row"><b class="grow">{ht ? (ru ? "Температура и воздух" : "Temperature and air") : ru ? "Опоры" : "Supports"}</b><button class={"btn" + (c.field === "support" ? " pri" : "")} onClick={() => set({ field: "support" })}>{ru ? "Указать грани" : "Pick faces"}</button></div>
      {ht && c.supports.map((x: any, i: number) => { const air = x.air != null, put = (y: any) => set({ supports: c.supports.map((z: any, j: number) => (j === i ? y : z)) }); const { temperature, air: _a, ...base } = x; return row(c.supports, "supports", i, <><select value={air ? "air" : "temp"} onChange={e => put(e.currentTarget.value === "air" ? { ...base, air: 10 } : { ...base, temperature: 20 })}><option value="temp">{ru ? "температура, °C" : "temperature, °C"}</option><option value="air">{ru ? "воздух, Вт/(м²·К)" : "air, W/(m²·K)"}</option></select><input style={{ width: "54px" }} title={air ? (ru ? "Около 10 в неподвижном воздухе, 25–100 с вентилятором; воздух 20 °C" : "About 10 in still air, 25–100 with a fan; air at 20 °C") : ""} value={air ? (x.air === true ? 10 : x.air) : temperature} onInput={e => put(air ? { ...base, air: +e.currentTarget.value || 10 } : { ...base, temperature: +e.currentTarget.value })} /></>); })}
      {!ht && c.supports.map((x: any, i: number) => row(c.supports, "supports", i, <select value={x.kind} onChange={e => set({ supports: c.supports.map((y: any, j: number) => (j === i ? { ...y, kind: e.currentTarget.value } : y)) })}><option value="fixed">{ru ? "закреплена" : "fixed"}</option><option value="slide">{ru ? "скользит" : "sliding"}</option></select>))}
      {ht && <><div class="row"><b class="grow">{ru ? "Тепло внутрь" : "Heat in"}</b><button class={"btn" + (c.field === "load" ? " pri" : "")} onClick={() => set({ field: "load" })}>{ru ? "Указать грани" : "Pick faces"}</button></div>
      {c.loads.map((x: any, i: number) => row(c.loads, "loads", i, <><span>{ru ? "Вт" : "W"}</span><input style={{ width: "54px" }} value={x.watts} onInput={e => set({ loads: c.loads.map((y: any, j: number) => (j === i ? { ...y, watts: +e.currentTarget.value } : y)) })} /></>))}</>}
      {!vib && !ht && <><div class="row"><b class="grow">{ru ? "Нагрузки" : "Loads"}</b><button class={"btn" + (c.field === "load" ? " pri" : "")} onClick={() => set({ field: "load" })}>{ru ? "Указать грани" : "Pick faces"}</button></div>
      {c.loads.map((x: any, i: number) => row(c.loads, "loads", i, <><select value={x.mode ?? (x.pressure != null ? "pressure" : "force")} onChange={e => set({ loads: c.loads.map((y: any, j: number) => (j === i ? { ...y, mode: e.currentTarget.value } : y)) })}><option value="force">{ru ? "сила, Н" : "force, N"}</option><option value="pressure">{ru ? "давление, МПа" : "pressure, MPa"}</option></select><input style={{ width: "74px" }} title={ru ? "Число давит в грань; x, y, z задают направление" : "A number pushes into the face; x, y, z give a direction"} value={x.value ?? (Array.isArray(x.force) ? x.force.join(", ") : x.force ?? x.pressure)} onInput={e => set({ loads: c.loads.map((y: any, j: number) => (j === i ? { ...y, value: e.currentTarget.value } : y)) })} /></>))}</>}
      <div class="row"><span class="grow">{ru ? "Точность" : "Quality"}</span><select value={c.quality} onChange={e => set({ quality: e.currentTarget.value })}><option value="draft">{ru ? "черновая" : "draft"}</option><option value="normal">{ru ? "обычная" : "normal"}</option><option value="fine">{ru ? "точная" : "fine"}</option></select></div>
      {c.busy ? <div class="row"><span class="grow" style={{ color: "var(--dim)" }}>{ru ? "Считаю" : "Computing"}{going.value ? ` · ${num(going.value.seconds, 0)} ${ru ? "с" : "s"} · ${going.value.rounds} ${ru ? "шагов" : "rounds"}` : "…"}</span><button class="btn" onClick={() => api.tool("jobs", { doc: S.docId.value, stop: true }).catch(() => null)}>{ru ? "Стоп" : "Stop"}</button></div>
        : <button class="btn pri" disabled={!c.supports.length || (!vib && !ht && !c.loads.length)} onClick={run}>{ru ? "Рассчитать" : "Run"}</button>}
      {r?.frequencies_hz && <>
        <div class="modes">{r.frequencies_hz.map((f: number, i: number) => <button class={"btn" + (r.mode_shown === i + 1 ? " pri" : "")} onClick={() => mode(i + 1)}>{i + 1}: {f} {ru ? "Гц" : "Hz"}</button>)}</div>
        <p style={{ margin: 0, color: "var(--dim)" }}>{ru ? (r.frequencies_hz[0] < 50 ? "Низшая частота меньше 50 Гц: моторы, вентиляторы и шаги могут её раскачать." : r.frequencies_hz[0] < 200 ? "Держите обороты и другие источники тряски подальше от этих частот." : "Жёсткая деталь: то, что работает рядом, обычно до этих частот не достаёт.") : r.summary}</p>
        <label class="row"><span class="grow">{ru ? "Размах" : "Swing"}</span><input type="range" min="0" max="1" step="0.01" value={c.scale} onInput={e => { set({ scale: +e.currentTarget.value }); draw(+e.currentTarget.value); }} /></label>
      </>}
      {r?.max_temperature_c != null && <>
        <div class="legend"><span>{r.min_temperature_c} °C</span><i /><span>{r.max_temperature_c} °C</span></div>
        <p style={{ margin: 0 }}>{ru ? "Уходит через грани" : "Leaving through the faces"}: {r.heat_out_w.map((w: number) => num(w)).join(", ")} {ru ? "Вт" : "W"}<br /><span style={{ color: "var(--dim)" }}>{r.materials.join("; ")}</span></p>
      </>}
      {r && !r.frequencies_hz && r.max_temperature_c == null && <>
        <div class="legend"><span>0</span><i /><span>{r.max_stress_mpa} {ru ? "МПа" : "MPa"}</span></div>
        <p style={{ margin: 0 }}><b style={{ color: r.safety_factor < 1.5 ? "var(--err)" : r.safety_factor < 3 ? "var(--warn)" : "var(--ok)" }}>{ru ? "Запас прочности" : "Safety factor"} {r.safety_factor}</b> · {r.material}, {r.strength_mpa} {ru ? "МПа" : "MPa"}<br />{ru ? "Наибольшее смещение" : "Largest displacement"} {r.max_displacement_mm} mm</p>
        <label class="row"><span class="grow">{ru ? "Показать прогиб" : "Show deflection"}</span><input type="range" min="0" max="1" step="0.01" value={c.scale} onInput={e => { set({ scale: +e.currentTarget.value }); draw(+e.currentTarget.value); }} /></label>
      </>}
    </div></div>
  );
}
const COUPLINGS = ["gear", "belt", "rack", "screw"];
const editJoint = (j: S.Joint) => (COUPLINGS.includes(j.type) ? (S.dialog.value = { kind: "coupling", editing: j }) : C.startJoint(j));

/** Motion study: drive a joint through a range, see the parts move and where they collide. */
export function MotionPanel() {
  const c = S.cmd.value, ru = lang.value === "ru", tm = useRef<any>(null);
  if (c?.kind !== "motion") return null;
  const d = S.doc.value!, js = d.components[c.comp]?.joints.filter(j => j.free.length) ?? [];
  const set = (x: any) => (S.cmd.value = { ...S.cmd.value, ...x });
  // Steps: empty means 24 (shown in the field); anything else must be a whole number from 1 to 360
  const stepsText = String(c.steps ?? "").trim();
  const stepsErr = stepsText === "" ? "" : /^\d+$/.test(stepsText) && +stepsText >= 1 && +stepsText <= 360 ? "" : ru ? "Целое число от 1 до 360" : "A whole number from 1 to 360";
  const args = () => ({ component: c.comp, joint: c.joint, steps: stepsText === "" ? 24 : +stepsText, ...(c.from !== "" ? { from: c.from } : {}), ...(c.to !== "" ? { to: c.to } : {}) });
  const show = (k: number) => { const r = S.cmd.value?.result; if (r?.frames) C.vp.value?.pose(r.frames[k]); };
  const run = async () => {
    if (stepsErr) return;
    const used = args();
    set({ busy: true, play: false });
    const r = await S.run("motion", { ...used, frames: true });
    set({ busy: false, result: r, used: r ? used : null, k: 0 });
    if (r) show(0);
  };
  const play = () => {
    if (S.cmd.value?.play) return set({ play: false });
    set({ play: true });
    let last = performance.now(), at = S.cmd.value!.k;
    const go = (now: number) => {
      const m = S.cmd.value; if (m?.kind !== "motion" || !m.play || !m.result) return;
      at = (at + ((now - last) / 4000) * (m.result.frames.length - 1)) % m.result.frames.length; last = now;
      const k = Math.floor(at); if (k !== m.k) { S.cmd.value = { ...m, k }; show(k); }
      tm.current = requestAnimationFrame(go);
    };
    tm.current = requestAnimationFrame(go);
  };
  // Keep saves exactly what the visible result was computed with, never the form as edited since
  const save = async () => { const n = await S.ask(t("Name"), d.motions?.[0]?.name ?? (ru ? "Движение" : "Motion")); if (n && c.used) S.run("motion", { ...c.used, action: "save", name: n }); };
  const stale = !!c.result && (!c.used || JSON.stringify(c.used) !== JSON.stringify(args()));
  const r = c.result, hits: any[] = r?.collisions ?? [], at = r ? r.values[c.k] : 0;
  const lines: string[] = r ? String(r.text).trim().split("\n") : [];
  return (
    <div class="pane dlg" style={{ width: "330px" }}><div class="hd"><Icon n="motion" size={17} />{t("Motion Study")}<span class="sp" /><button class="ib" style={{ width: "22px", height: "22px" }} aria-label={t("Close")} onClick={() => C.endCommand()}><Icon n="close" size={13} /></button></div><div class="body">
      <div class="row"><span class="grow">{t("Joint")}</span><select value={c.joint} onChange={e => set({ joint: e.currentTarget.value })}>{js.map(j => <option value={j.id}>{j.name}</option>)}</select></div>
      <div class="row"><span class="grow">{ru ? "От, до, шагов" : "From, to, steps"}</span><input style={{ width: "54px" }} placeholder="0" value={c.from} onInput={e => set({ from: e.currentTarget.value })} /><input style={{ width: "54px" }} placeholder="360" value={c.to} onInput={e => set({ to: e.currentTarget.value })} /><input style={{ width: "40px", ...(stepsErr ? { borderColor: "var(--err)" } : {}) }} placeholder="24" aria-invalid={!!stepsErr} value={c.steps} onInput={e => set({ steps: e.currentTarget.value })} /></div>
      {stepsErr && <p style={{ margin: 0, color: "var(--err)" }}>{ru ? "Шагов" : "Steps"}: {stepsErr}</p>}
      <button class="btn pri" disabled={c.busy || !!stepsErr} onClick={run}>{c.busy ? (ru ? "Считаю…" : "Computing…") : ru ? "Прогнать" : "Run"}</button>
      {r && <>
        <div class="row"><button class="ib" aria-label={c.play ? "Pause" : "Play"} onClick={play}><Icon n={c.play ? "pause" : "play"} size={15} /></button><input class="grow" type="range" min="0" max={r.frames.length - 1} step="1" value={c.k} onInput={e => { const k = +e.currentTarget.value; set({ k, play: false }); show(k); }} /><span style={{ width: "52px", textAlign: "right" }}>{num(at, 1)}</span></div>
        {stale && <p style={{ margin: 0, color: "var(--warn)" }}><Icon n="warn" size={13} /> {ru ? "Параметры изменены: результат устарел, нажмите «Прогнать»" : "Settings changed: this result is out of date, press Run"}</p>}
        {hits.length ? hits.map(h => <p style={{ margin: 0, color: "var(--err)", cursor: "pointer" }} onClick={() => { set({ k: h.steps[0], play: false }); show(h.steps[0]); }}><Icon n="warn" size={13} /> {h.a} × {h.b}: {h.steps.map((k: number) => num(r.values[k], 1)).join(", ")} · {num(h.volume, 1)} mm³</p>) : r.checked?.pairs_watched === 0 ? <p style={{ margin: 0, color: "var(--warn)" }}>{ru ? `Пересечения не проверялись: нет пар, которые движутся друг относительно друга (${r.values.length} положений)` : `No collision check: no pair of parts moves against each other (${r.values.length} positions)`}</p> : <p style={{ margin: 0, color: "var(--ok)" }}>{ru ? `0 пересечений в ${r.values.length} положениях, проверено пар: ${r.checked?.pairs_watched ?? "?"}` : `0 intersections at ${r.values.length} positions, ${r.checked?.pairs_watched ?? "?"} pairs checked`}</p>}
        <p style={{ margin: 0, fontSize: "11px", color: "var(--dim)" }}>{ru ? "Проверены только эти положения, между ними и неподвижные пары не проверялись." : "Only these positions were tested; between them, and fixed pairs, were not."}</p>
        <details><summary>{ru ? "Подробно" : "Details"}</summary><pre style={{ whiteSpace: "pre-wrap", fontSize: "11px", margin: 0 }}>{lines.join("\n")}</pre></details>
        <button class="btn" onClick={save}>{ru ? "Сохранить в документе" : "Keep in the document"}</button>
      </>}
    </div></div>
  );
}

/** Gears, belts, racks and screws: one joint follows another. */
function Coupling() {
  const dl = S.dialog.value, e: S.Joint | undefined = dl.editing, ru = lang.value === "ru";
  const comp = S.active.value.comp, js = S.doc.value!.components[comp]?.joints.filter(j => j.free.length) ?? [];
  const p = e?.params ?? {};
  const v = useSignal<any>({ type: e?.type ?? "gear", a: p.a ?? js[0]?.id, b: p.b ?? js[1]?.id, size: p.teeth?.join(", ") ?? p.d?.toString() ?? p.lead?.toString() ?? p.ratio?.toString() ?? "", reverse: !!p.reverse });
  const x = v.value, set = (y: any) => (v.value = { ...v.value, ...y });
  const what: Record<string, [string, string]> = { gear: [ru ? "Зубья: z1, z2" : "Teeth: z1, z2", "20, 40"], belt: [ru ? "Диаметры шкивов: d1, d2" : "Pulley diameters: d1, d2", "30, 60"], rack: [ru ? "Делительный диаметр шестерни" : "Pinion pitch diameter", "40"], screw: [ru ? "Шаг, мм за оборот" : "Lead, mm per turn", "2"] };
  const go = async () => {
    const n = String(x.size).split(",").map((s: string) => s.trim()).filter(Boolean);
    const size = x.type === "gear" ? { teeth: n.length === 2 ? n : null, ratio: n.length === 1 ? n[0] : null } : x.type === "belt" ? { d: n.length === 2 ? n : null, ratio: n.length === 1 ? n[0] : null } : x.type === "rack" ? { d: n[0] } : { lead: n[0] };
    const r = e ? await S.run("joint_edit", { joint: e.id, ...size, reverse: x.reverse }) : await S.run("joint_add", { assembly: comp, type: x.type, a: x.a, b: x.b, ...size, reverse: x.reverse });
    if (r) S.dialog.value = null;
  };
  return (
    <Win title={t("Coupling")} foot={<><span class="sp" /><button class="btn" onClick={() => (S.dialog.value = null)}>{t("Cancel")}</button><button class="btn pri" disabled={!x.a || !x.b || x.a === x.b} onClick={go}>{e ? t("Save") : t("Add")}</button></>}>
      {js.length < 2 && <p style={{ color: "var(--err)" }}>{ru ? "Нужны два подвижных соединения в этой сборке." : "This assembly needs two joints that move."}</p>}
      <div class="fld"><label>{ru ? "Вид" : "Kind"}</label><div class="row">{COUPLINGS.map(k => <button class={"btn grow" + (x.type === k ? " pri" : "")} disabled={!!e} onClick={() => set({ type: k })}>{t(k)}</button>)}</div></div>
      <div class="fld"><label>{ru ? "Ведущее" : "Driving"}</label><select disabled={!!e} value={x.a} onChange={q => set({ a: q.currentTarget.value })}>{js.map(j => <option value={j.id}>{j.name}</option>)}</select></div>
      <div class="fld"><label>{ru ? "Ведомое" : "Driven"}</label><select disabled={!!e} value={x.b} onChange={q => set({ b: q.currentTarget.value })}>{js.map(j => <option value={j.id}>{j.name}</option>)}</select></div>
      <div class="fld"><label>{what[x.type][0]}</label><input placeholder={what[x.type][1]} value={x.size} onInput={q => set({ size: q.currentTarget.value })} /></div>
      <label class="row"><input type="checkbox" checked={x.reverse} onChange={q => set({ reverse: q.currentTarget.checked })} />{ru ? "В обратную сторону" : "The other way"}</label>
    </Win>
  );
}
export function JointPanel() {
  const s = S.sel.value.find(x => x.kind === "joint"), j = s && S.doc.value?.components[s.comp]?.joints.find(j => j.id === s.ref), b = useRef<any>({});
  if (!j || S.cmd.value || !j.free.length) return null;
  const drive = (k: string, v: number) => { b.current.next = { [k]: v }; if (b.current.on) return; b.current.on = true; (async () => { while (b.current.next) { const n = b.current.next; b.current.next = null; await S.run("joint_edit", { joint: j.id, label: `${t("Drive")}: ${j.name}`, ...n }, true); } b.current.on = false; })(); };
  return (
    <div class="pane dlg"><div class="hd"><Icon n="joint" size={17} />{j.name}</div><div class="body">
      {j.free.map(k => { const rot = k.startsWith("r"), v = +(j.params[k] ?? 0) || 0, l = j.params.limits?.[k] ?? (rot ? [-180, 180] : [-50, 50]); return <div class="fld"><label>{k === "rot" ? t("Angle") : k}</label><div class="row"><input type="range" min={l[0] ?? -180} max={l[1] ?? 180} step={rot ? 1 : 0.1} value={v} onInput={e => drive(k, +e.currentTarget.value)} /><span style={{ width: "44px", textAlign: "right" }}>{num(v, 1)}</span></div></div>; })}
    </div></div>
  );
}
export function SectionPanel() {
  const s = S.section.value;
  if (!s || !S.sectionPanel.value || S.cmd.value) return null;
  const keep = () => (S.sectionPanel.value = false);
  const b = C.vp.value!.box, m = b.isEmpty() ? 50 : b.getSize(new THREE.Vector3()).length() / 2, set = (x: any) => (S.section.value = { ...s, ...x });
  return <div class="pane dlg"><div class="hd"><Icon n="section" size={17} />{t("Section")}<span class="sp" /><button class="ib" style={{ width: "22px", height: "22px" }} aria-label={t("Close")} onClick={keep}><Icon n="close" size={13} /></button></div><div class="body">
    <div class="row">{([["XY", [0, 0, 1], [1, 0, 0], [0, 1, 0]], ["XZ", [0, -1, 0], [1, 0, 0], [0, 0, 1]], ["YZ", [1, 0, 0], [0, 1, 0], [0, 0, 1]]] as any[]).map(([n, z, x, y]) => <button class="btn grow" onClick={() => set({ f: { ...s.f, z, x, y } })}>{n}</button>)}</div>
    <input type="range" min={-m} max={m} step={m / 200} value={s.off} onInput={e => set({ off: +e.currentTarget.value })} />
    <button class="btn" onClick={() => set({ flip: !s.flip })}>{t("Flip")}</button>
    <button class="btn" onClick={keep}>{t("Keep and continue")}</button>
    <button class="btn" onClick={() => (S.section.value = null)}>{t("Turn off section")}</button>
  </div></div>;
}

// ---------------------------------------------------------------- windows
function Win({ title, wide, children, foot }: { title: string; wide?: boolean; children: ComponentChildren; foot?: ComponentChildren }) {
  return <div class="modal" onMouseDown={e => { if (e.target === e.currentTarget) S.dialog.value = null; }}><div class={"win" + (wide ? " wide" : "")} role="dialog" aria-label={title} onKeyDown={e => { e.stopPropagation(); if (e.key === "Escape") S.dialog.value = null; }}><div class="hd">{title}<span class="sp" /><button class="ib" aria-label={t("Close")} onClick={() => (S.dialog.value = null)}><Icon n="close" size={15} /></button></div><div class="body">{children}</div>{foot && <div class="foot">{foot}</div>}</div></div>;
}
const copy = (s: string) => { navigator.clipboard?.writeText(s); S.toast(t("Copied")); };
const Code = ({ s }: { s: string }) => <div class="row"><code>{s}</code><button class="btn" onClick={() => copy(s)}>{t("Copy text")}</button></div>;
const ago = (x: number) => { const s = Math.max(0, (Date.now() - x) / 1000); return s < 60 ? "<1 min" : s < 3600 ? Math.round(s / 60) + " min" : s < 86400 ? Math.round(s / 3600) + " h" : new Date(x).toLocaleDateString(); };

function Params() {
  const d = S.doc.value!, n = useSignal(""), e = useSignal("10 mm");
  const set = (s: any, notes?: any) => S.run("params_set", { set: s, notes });
  return (
    <Win title={t("Parameters")} wide>
      <table><thead><tr><th style={{ width: "22%" }}>{t("Name")}</th><th>{t("Expression")}</th><th style={{ width: "14%", textAlign: "right" }}>{t("Value")}</th><th style={{ width: "30%" }}>{t("Note")}</th><th /></tr></thead><tbody>
        {d.params.map(p => String(p.id).startsWith("link:") ? <tr key={p.id}><td><b>{p.name}</b></td><td style={{ color: "var(--faint)" }}>{p.expr}</td><td class="n">{num(p.value)}</td><td style={{ color: "var(--faint)" }}>↗ {p.note}</td><td /></tr> : <tr key={p.id}><td><input style={{ fontWeight: 600 }} aria-label={t("Name")} defaultValue={p.name} key={p.name} onChange={x => { const v = x.currentTarget.value.trim(); if (v && v !== p.name) S.run("params_set", { rename: { [p.name]: v } }); }} onKeyDown={x => x.key === "Enter" && x.currentTarget.blur()} /></td><td><input defaultValue={p.expr} key={p.expr} onChange={x => set({ [p.name]: x.currentTarget.value })} onKeyDown={x => x.key === "Enter" && x.currentTarget.blur()} /></td><td class="n" style={p.error ? { color: "var(--err)" } : {}} title={p.error ?? ""}>{p.error ? "!" : num(p.value)}</td><td><input defaultValue={p.note} onChange={x => set({}, { [p.name]: x.currentTarget.value })} /></td><td><button class="ib" aria-label={t("Delete")} onClick={() => set({ [p.name]: null })}><Icon n="close" size={13} /></button></td></tr>)}
        <tr><td><input placeholder="width" value={n.value} onInput={x => (n.value = x.currentTarget.value)} /></td><td><input value={e.value} onInput={x => (e.value = x.currentTarget.value)} onKeyDown={x => x.key === "Enter" && n.value && set({ [n.value]: e.value }).then(r => r && (n.value = ""))} /></td><td /><td><button class="btn" disabled={!n.value} onClick={() => set({ [n.value]: e.value }).then(r => r && (n.value = ""))}>{t("Add")}</button></td><td /></tr>
      </tbody></table>
      <Configs />
      <p>{lang.value === "ru" ? "В любом поле размера можно писать выражения: width/2 + 3, 1 in, sin(30)*r, max(a, b)." : "Any size field takes expressions: width/2 + 3, 1 in, sin(30)*r, max(a, b)."}</p>
    </Win>
  );
}
/** Configurations: named sets of parameter values and switched-off features. Shared variables: parameters of another document. */
function Configs() {
  const d = S.doc.value!, cfgs = d.configs ?? [], links = d.param_links ?? [];
  const own = d.params.filter(p => !String(p.id).startsWith("link:"));
  const save = async () => {
    const n = await S.ask(t("Configuration name"), d.config || "");
    if (n) await S.run("configure", { action: "save", name: n, params: Object.fromEntries(own.map(p => [p.name, p.expr])) });
    // the question took the place of the parameters: bring them back
    S.dialog.value = { kind: "params" };
  };
  const use = async () => {
    const p = await api.pickOpen(t("Document with variables"), ["tenon"]);
    if (p) S.run("variables", { file: p });
  };
  return (
    <div class="row" style={{ flexWrap: "wrap", gap: "6px", margin: "10px 0" }}>
      <b>{t("Configuration")}</b>
      <select value={d.config ?? ""} onChange={x => S.run("configure", { action: "use", name: x.currentTarget.value })}>
        <option value="">{t("Default")}</option>
        {cfgs.map(c => <option value={c.name}>{c.name}</option>)}
      </select>
      <button class="btn" onClick={save}>{t("Save values as configuration")}</button>
      {d.config && <button class="btn" onClick={async () => { if (await S.confirmAsk(`${t("Delete")} «${d.config}»?`, t("Configuration"), t("Delete"))) S.run("configure", { action: "delete", name: d.config }); }}>{t("Delete")}</button>}
      <span style={{ flex: 1 }} />
      {links.map(l => <span class="badge" title={l.file}>{l.file.split("/").pop()} <button class="ib" aria-label={t("Delete")} onClick={() => S.run("variables", { file: S.linkedPath(l.file), remove: true })}><Icon n="close" size={11} /></button></span>)}
      <button class="btn" onClick={use}>{t("Use variables from…")}</button>
    </div>
  );
}
function Library() {
  const q = useSignal(""), pick = useSignal<any>(null), args = useSignal<any>({}), list = useSignal<any[]>([]), shop = useSignal(false);
  useEffect(() => { api.tool("plugin_list", { doc: S.docId.value }).then(async r => { list.value = r.plugins; }); }, []);
  if (pick.value) {
    const face = Object.values(pick.value.params ?? {}).some((d: any) => d.type === "face"), root = S.active.value.comp;
    const asFeature = async () => { S.dialog.value = null; await C.startFeature("custom", undefined, { plugin: pick.value.name, args: args.value, op: pick.value.op ?? "new" }); };
    return <Win title={pick.value.label} foot={<><button class="btn" onClick={() => (pick.value = null)}>{t("Cancel")}</button><button class="btn" onClick={asFeature}>{t("Features")}</button><button class="btn pri" disabled={face} onClick={async () => { const r = await S.run("component_add", { plugin: pick.value.name, args: args.value, parent: root }); if (r) S.dialog.value = null; }}>{t("Insert into this document")}</button></>}>
      <p>{pick.value.doc}</p><ArgFields meta={pick.value} v={args.value} set={v => (args.value = v)} />
    </Win>;
  }
  const g = list.value.filter(p => !q.value || JSON.stringify(p).toLowerCase().includes(q.value.toLowerCase()));
  const tabs = <div class="row" style={{ marginBottom: "8px" }}><button class={"btn" + (!shop.value ? " pri" : "")} onClick={() => (shop.value = false)}>{t("Installed")}</button><button class={"btn" + (shop.value ? " pri" : "")} onClick={() => (shop.value = true)}>{t("Catalogue")}</button></div>;
  if (shop.value) return <Win title={t("Library")} wide>{tabs}<Catalogue reload={() => api.tool("plugin_list", { doc: S.docId.value }).then(r => (list.value = r.plugins))} /></Win>;
  return <Win title={t("Library")} wide>{tabs}<input autofocus placeholder={t("Search")} value={q.value} onInput={e => (q.value = e.currentTarget.value)} />
    <div class="cards">{g.map(p => <button class="card" onClick={async () => { pick.value = await api.tool("plugin_list", { name: p.name, doc: S.docId.value }); args.value = {}; }}><b>{p.label}</b><small>{p.doc.split(/(?<=\.)\s/)[0]}</small></button>)}</div></Win>;
}
/** Packages that others share: from the Tenon catalogue, your servers and the catalogues you added. */
function Catalogue({ reload }: { reload: () => void }) {
  const q = useSignal(""), r = useSignal<any>(null), busy = useSignal(""), ru = lang.value === "ru";
  const find = () => { r.value = null; api.tool("catalog", { query: q.value }).then(x => (r.value = x)).catch(e => (r.value = { packages: [], unreachable: [String(e)] })); };
  useEffect(find, []);
  const install = async (p: any) => { busy.value = p.name; const x = await S.run("catalog", { action: "install", name: p.name, source: p.source }); busy.value = ""; if (x) { S.toast((ru ? "Установлено: " : "Installed: ") + x.features.join(", ")); reload(); find(); } };
  const add = async () => { const u = await S.ask(ru ? "Адрес каталога или папка с index.json" : "Catalogue address, or a folder with index.json"); if (u) S.run("catalog", { action: "sources", add: u }).then(find); };
  return <>
    <div class="row"><input class="grow" autofocus placeholder={t("Search")} value={q.value} onInput={e => (q.value = e.currentTarget.value)} onKeyDown={e => e.key === "Enter" && find()} /><button class="btn" onClick={find}>{t("Search")}</button><button class="btn" onClick={add}>{ru ? "Добавить каталог" : "Add catalogue"}</button></div>
    {!r.value ? <p>{ru ? "Ищу…" : "Looking…"}</p> : <div class="cards">{r.value.packages.map((p: any) => <div class="card"><b>{p.label || p.name}</b><small>{p.doc}</small><small style={{ color: "var(--faint)" }}>{p.author} · v{p.version}</small><button class="btn" disabled={p.installed || busy.value === p.name} onClick={() => install(p)}>{p.installed ? (ru ? "Установлено" : "Installed") : busy.value === p.name ? "…" : ru ? "Установить" : "Install"}</button></div>)}</div>}
    {r.value?.packages.length === 0 && <p>{ru ? "Ничего не нашлось." : "Nothing found."}</p>}
    {r.value?.unreachable?.length > 0 && <p style={{ color: "var(--faint)", fontSize: "12px" }}>{ru ? "Недоступно: " : "Could not reach: "}{r.value.unreachable.join("; ")}</p>}
  </>;
}
function InstanceDlg() {
  const d = S.doc.value!;
  return <Win title={t("Insert Instance")}><div class="cards">{Object.values(d.components).filter(c => c.id !== "root" && c.id !== S.active.value.comp).map(c => <button class="card" onClick={async () => { const b = C.vp.value!.box; if (await S.run("instance_add", { component: c.id, parent: S.active.value.comp, at: [b.isEmpty() ? 0 : Math.round(b.max.x + 10), 0, 0] })) S.dialog.value = null; }}><b>{c.name}</b><small>{c.bodies.length} {t("Bodies").toLowerCase()}</small></button>)}</div></Win>;
}
const ROLES = (): [string, string][] => lang.value === "ru"
  ? [["look", "смотреть модель в браузере"], ["view", "открывать без правки"], ["comment", "комментировать"], ["edit", "редактировать"], ["owner", "управлять доступом"]]
  : [["look", "see the model in a browser"], ["view", "open, read only"], ["comment", "comment"], ["edit", "edit"], ["owner", "manage access"]];
const roleName = (r: string) => ROLES().find(x => x[0] === r)?.[1] ?? r;
function Share() {
  const st = useSignal<any>(null), ls = useSignal<any>(null), url = useSignal(""), near = useSignal<any[]>([]), docs = useSignal<any[]>([]), role = useSignal("edit"), days = useSignal(""), made = useSignal<any>(null), form = useSignal(false), wait = useSignal(false), id = S.docId.value;
  const ru = lang.value === "ru", s = st.value?.shared?.find((x: any) => x.doc === id), owner = s?.role === "owner";
  const load = () => api.tool("share", id ? { doc: id } : {}).then(r => { st.value = r; if (id && r.shared?.some((x: any) => x.doc === id && x.role === "owner")) api.tool("share", { doc: id, action: "links" }).then(x => (ls.value = x)).catch(() => {}); });
  const find = () => { api.tool("share", { action: "nearby", doc: id }).then(r => (near.value = r.nearby)).catch(() => {}); api.tool("share", { action: "documents", doc: id }).then(r => (docs.value = r.documents)).catch(() => {}); };
  useEffect(() => { load(); find(); const k = setInterval(load, 2000), n = setInterval(find, 8000); return () => { clearInterval(k); clearInterval(n); }; }, []);
  const act = async (a: any) => { wait.value = true; const r = await S.run("share", a); wait.value = false; if (r) { if (a.action === "join") { await S.loadState(); S.show(r.doc); S.dialog.value = null; } else { load(); find(); } } return r; };
  const copy = (u: string) => { navigator.clipboard?.writeText(u); S.toast(ru ? "Ссылка скопирована" : "Link copied"); };
  const join = (d: any) => act({ action: "join", url: d.url });
  return (
    <Win title={t("Share")}>
      {id && (s ? <>
        <p>{s.where === "this computer" ? (ru ? <>Документом делится этот компьютер, пока Tenon открыт. Адрес в сети: <b>{s.addresses[0]}</b></> : <>This computer shares the document while Tenon is open. Address in the network: <b>{s.addresses[0]}</b></>) : <>{ru ? "Документ на сервере" : "The document is on"} <b>{s.where}</b>{s.state !== "connected" ? `, ${s.state}` : ""}. {ru ? "Ваше право" : "You may"}: {roleName(s.role)}.</>}</p>
        {owner && <>
          <div class="row"><span>{ru ? "Кто откроет ссылку, сможет" : "Whoever opens the link may"}</span><select value={role.value} onChange={e => { role.value = e.currentTarget.value; made.value = null; }}>{ROLES().map(([k, l]) => <option value={k}>{l}</option>)}</select><input style={{ width: "92px" }} placeholder={ru ? "дней" : "days"} title={ru ? "Через сколько дней ссылка перестанет работать. Пусто: без срока" : "Days until the link ends. Empty: never"} value={days.value} onInput={e => (days.value = e.currentTarget.value.replace(/[^0-9.]/g, ""))} /><button class="btn pri" onClick={async () => { const r = await act({ action: "link", role: role.value, ...(+days.value ? { days: +days.value } : {}) }); if (r) { made.value = r; copy(r.url); } }}>{ru ? "Копировать ссылку" : "Copy link"}</button></div>
          {made.value && <Code s={made.value.url} />}
          <p>{ru ? "Ссылка открывается в любом браузере, там модель можно покрутить и измерить. Чтобы править, её вставляют в Tenon: «Поделиться», поле внизу." : "The link opens in any browser, where the model can be turned and measured. To edit, paste it into Tenon: Share, the field below."}</p>
          {(ls.value?.links ?? []).map((l: any) => <div class="row"><Icon n="people" size={15} /><span class="grow">{roleName(l.role)}{l.name ? ` · ${l.name}` : ""}{l.hours_left != null ? ` · ${l.hours_left > 48 ? Math.round(l.hours_left / 24) + (ru ? " дн." : " days") : l.hours_left + (ru ? " ч" : " h")}` : ""}</span><button class="btn" onClick={() => copy(l.url)}>{t("Copy text")}</button><button class="btn danger" onClick={() => act({ action: "revoke", link: l.id })}>{ru ? "Отозвать" : "Withdraw"}</button></div>)}
          {(ls.value?.members ?? []).map((m: any) => <div class="row"><Ava n={m.name} /><span class="grow">{m.name}</span><select value={m.role} onChange={e => act({ action: "member", user: m.name, role: e.currentTarget.value })}>{ROLES().map(([k, l]) => <option value={k}>{l}</option>)}<option value="none">{ru ? "убрать" : "remove"}</option></select></div>)}
          {s.where !== "this computer" && st.value?.servers?.some((x: any) => x.url === s.where) && <form class="row" onSubmit={e => { e.preventDefault(); const f = e.target as HTMLFormElement; act({ action: "member", user: new FormData(f).get("u"), role: "edit" }).then(() => f.reset()); }}><input name="u" required placeholder={ru ? "имя аккаунта на сервере" : "account on the server"} /><button class="btn">{ru ? "Добавить человека" : "Add a person"}</button></form>}
        </>}
        <div class="row">{(s.people ?? []).map((n: any) => <span class="person" title={roleName(n.role)}><Ava n={n.name} />{n.name}</span>)}<span class="grow" /><button class="btn danger" onClick={() => act({ action: "leave" })}>{s.where === "this computer" ? t("Stop sharing") : ru ? "Отключиться" : "Disconnect"}</button></div>
      </> : <>
        <div class="row"><button class="btn pri" disabled={wait.value} onClick={() => act({ action: "host" })}>{t("Share this document")}</button><span style={{ color: "var(--dim)" }}>{ru ? "в локальной сети, пока приложение открыто" : "in the local network, while the app is open"}</span></div>
        {(st.value?.servers ?? []).map((v: any) => <div class="row"><button class="btn" disabled={wait.value} onClick={() => act({ action: "host", url: v.url })}>{ru ? "Выложить на сервер" : "Put on the server"}</button><span class="grow" style={{ color: "var(--dim)" }}>{v.url}, {v.name}</span><button class="btn" onClick={() => api.post("/api/sign_in", { server: v.url, out: true }).then(load)}>{ru ? "Выйти" : "Sign out"}</button></div>)}
        {form.value ? <form class="row" style={{ flexWrap: "wrap" }} onSubmit={e => { e.preventDefault(); const f = Object.fromEntries(new FormData(e.target as HTMLFormElement)); if (String(f.server).includes("#join=")) { const [a, c] = String(f.server).split("#join="); f.server = a; f.invite = c; } api.post("/api/sign_in", f).then(() => { form.value = false; load(); find(); }).catch(x => S.toast(x.message, "error")); }}><input name="server" required placeholder={ru ? "адрес сервера или приглашение" : "server address or invitation"} style={{ flex: "1 1 100%" }} /><input name="name" required placeholder={ru ? "имя" : "name"} autocomplete="username" /><input name="password" type="password" required placeholder={ru ? "пароль" : "password"} autocomplete="current-password" /><button class="btn pri">{ru ? "Войти" : "Sign in"}</button></form>
          : <div class="row"><button class="btn" onClick={() => (form.value = true)}>{ru ? "Войти на сервер…" : "Sign in to a server…"}</button><span style={{ color: "var(--dim)" }}>{ru ? "для работы через интернет" : "for work over the internet"}</span></div>}
      </>)}
      <div class="hd" style={{ padding: "8px 0 0", fontSize: "13px" }}>{t("Join a document")}</div>
      <div class="row"><input placeholder="http://…/v/…#…" value={url.value} onInput={e => (url.value = e.currentTarget.value)} /><button class="btn" disabled={!url.value || wait.value} onClick={() => act({ action: "join", url: url.value.trim() })}>{ru ? "Открыть" : "Open"}</button></div>
      {near.value.map(d => <div class="row"><Icon n="box" size={16} /><span class="grow"><b>{d.name}</b> <span style={{ color: "var(--dim)" }}>{d.by}, {ru ? "рядом, в этой сети" : "nearby, in this network"}</span></span><button class="btn" disabled={wait.value} onClick={() => join(d)}>{ru ? "Попроситься" : "Ask to join"}</button></div>)}
      {docs.value.filter(d => d.doc && d.doc !== id).map(d => <div class="row"><Icon n="box" size={16} /><span class="grow"><b>{d.name}</b> <span style={{ color: "var(--dim)" }}>{d.url.split("/v/")[0]}, {roleName(d.role)}</span></span><button class="btn" disabled={wait.value} onClick={() => join(d)}>{ru ? "Открыть" : "Open"}</button></div>)}
      {wait.value && <p>{ru ? "Подождите…" : "One moment…"}</p>}
    </Win>
  );
}
/** People who ask to be let in. Only the person at this computer answers. */
export function Knocks() {
  const ru = lang.value === "ru", say = (k: any, role: string | null) => { S.knocks.value = S.knocks.value.filter(x => x.knock !== k.knock); api.post("/api/knock", { knock: k.knock, role }).catch(e => S.toast(e.message, "error")); };
  return <div class="knocks">{S.knocks.value.map(k => <div><Ava n={k.name} /><span><b>{k.name}</b> {ru ? "просит открыть" : "asks to open"} «{k.document}»</span><button class="btn pri" onClick={() => say(k, "edit")}>{ru ? "Пусть правит" : "Let edit"}</button><button class="btn" onClick={() => say(k, "view")}>{ru ? "Только смотреть" : "Only view"}</button><button class="btn" onClick={() => say(k, null)}>{ru ? "Нет" : "No"}</button></div>)}</div>;
}
function Agents() {
  const exe = S.app.value.exe ?? "tenon", ru = lang.value === "ru", l = useSignal<any>(null);
  useEffect(() => { const f = () => api.tool("doc_list").then(r => (l.value = r)); f(); const k = setInterval(f, 2000); return () => clearInterval(k); }, []);
  const ag = (l.value?.agents ?? []).filter((a: any) => a.name !== api.getMe());
  return (
    <Win title={t("Connect an AI agent")}>
      <p>{ru ? "Агент работает в тех же документах, что и вы: видно каждое его действие, и любое можно отменить. Для Claude Code выполните в терминале:" : "An agent works in the same documents as you: you see every step and can undo any of them. For Claude Code, run in a terminal:"}</p>
      <Code s={`claude mcp add --scope user tenon -- "${exe}" mcp`} />
      <p>{ru ? "Для Claude Desktop, Cursor и других добавьте в настройки MCP:" : "For Claude Desktop, Cursor and others, add to their MCP settings:"}</p>
      <Code s={JSON.stringify({ mcpServers: { tenon: { command: exe, args: ["mcp"] } } }, null, 2)} />
      <p>{ru ? "По HTTP, пока приложение открыто:" : "Over HTTP, while the app is open:"} <b>{`http://${location.host}/mcp`}</b></p>
      {ag.length > 0 && <div class="row" style={{ flexWrap: "wrap" }}>{ag.map((a: any) => <span class="person"><Ava n={a.name} />{a.name} <span style={{ color: "var(--faint)" }}>{a.idle_s < 60 ? "" : Math.round(a.idle_s / 60) + " min"}</span></span>)}</div>}
      <div class="hd" style={{ padding: "4px 0", fontSize: "13px" }}>{t("Activity")}</div>
      <Log />
    </Win>
  );
}
const Log = () => <div class="log">{(S.doc.value?.log ?? []).map(x => <div><b>{x.by || "—"}</b><span>{x.label}</span><time>{ago(x.time)}</time></div>)}</div>;
/** Versions of all branches as a graph, like a git history. */
function Graph() {
  const g = useSignal<any>(null), ru = lang.value === "ru", id = S.docId.value, rev = S.doc.value?.rev;
  const load = () => api.tool("branch", { doc: id }).then(r => (g.value = r)).catch(() => {});
  useEffect(() => { load(); }, [rev]);
  const x = g.value;
  if (!x) return null;
  const lanes: string[] = [x.branch, ...x.branches.map((b: any) => b.branch).filter((b: string) => b !== x.branch)].filter((b, i, l) => l.indexOf(b) === i);
  const vs: any[] = [...x.versions].reverse(), row = new Map(vs.map((v, i) => [v.id, i])), lane = (v: any) => Math.max(0, lanes.indexOf(v.branch ?? "main"));
  const H = 34, X = (l: number) => 12 + l * 20, Y = (i: number) => 18 + (i + 1) * H, W = 12 + lanes.length * 20;
  const heads = x.branches.filter((b: any) => b.state !== "missing");
  const col = (l: number) => ["#e8590c", "#1f6fd6", "#2c8a4b", "#9c36b5", "#c92a2a", "#0c8599"][l % 6];
  const act = async (a: any) => { const r = await S.run("branch", { doc: id, ...a }); if (r) { await S.loadState(); if (r.doc && a.action !== "merge") S.show(r.doc); load(); if (r.conflicts) S.toast((ru ? "Конфликтов: " : "Conflicts: ") + r.conflicts.length + ". " + r.conflicts.slice(0, 3).map((c: any) => `${c.name}.${c.field}`).join(", "), "error"); else if (a.action === "merge") S.toast(ru ? `Влито изменений: ${r.changes_taken}` : `Changes taken: ${r.changes_taken}`); } };
  const branchFrom = async (v?: any) => { const n = await S.ask(ru ? "Имя ветки" : "Branch name"); if (n) act({ action: "create", name: n, ...(v ? { from: v.id } : {}) }); };
  return <div class="graph">
    <div class="row" style={{ flexWrap: "wrap" }}>{lanes.map((l, i) => { const h = heads.find((b: any) => b.branch === l); return <span class="person"><i style={{ width: "10px", height: "10px", borderRadius: "5px", background: col(i), display: "inline-block" }} /><b>{l}</b>{h?.current ? <small style={{ color: "var(--dim)" }}>{ru ? " (открыта)" : " (here)"}</small> : <>{h?.state === "merged" && <small style={{ color: "var(--dim)" }}>{ru ? " влита" : " merged"}</small>}<button class="btn" onClick={() => act({ action: "open", name: l })}>{ru ? "Открыть" : "Open"}</button>{h?.state !== "parent" && <button class="btn" onClick={() => act({ action: "merge", from: l })}>{ru ? "Влить сюда" : "Merge here"}</button>}</>}</span>; })}<span class="grow" /><button class="btn" onClick={() => branchFrom()}>{ru ? "Новая ветка" : "New branch"}</button></div>
    <div style={{ position: "relative", minHeight: Y(vs.length) + "px" }}>
      <svg width={W} height={Y(vs.length)} style={{ position: "absolute", left: 0, top: 0 }}>
        {vs.flatMap(v => (v.parents ?? []).filter((p: string) => row.has(p)).map((p: string) => { const a = [X(lane(v)), Y(row.get(v.id)!)], b = [X(lane(vs[row.get(p)!])), Y(row.get(p)!)]; return <path d={`M${a[0]},${a[1]} C${a[0]},${(a[1] + b[1]) / 2} ${b[0]},${(a[1] + b[1]) / 2} ${b[0]},${b[1]}`} fill="none" stroke={col(lane(v))} stroke-width="2" />; }))}
        {heads.filter((h: any) => row.has(h.head)).map((h: any) => { const l = lanes.indexOf(h.branch), y = Y(row.get(h.head)!); return <><path d={`M${X(l)},18 L${X(l)},${y}`} stroke={col(l)} stroke-width="2" stroke-dasharray="3 3" /><circle cx={X(l)} cy={18} r={5} fill="var(--pane-solid)" stroke={col(l)} stroke-width="2" /></>; })}
        {vs.map((v, i) => <circle cx={X(lane(v))} cy={Y(i)} r={(v.parents ?? []).length > 1 ? 6 : 5} fill={col(lane(v))} />)}
      </svg>
      <div class="row" style={{ height: H + "px", marginLeft: W + 6 + "px", color: "var(--dim)" }}>{ru ? "сейчас" : "now"}</div>
      {vs.map(v => <div class="row" style={{ height: H + "px", marginLeft: W + 6 + "px" }}><b class="grow" style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{v.name}</b><span style={{ color: "var(--dim)", whiteSpace: "nowrap" }}>{v.by}, {ago(v.time)}</span>{(v.branch ?? "main") === x.branch && <button class="btn" onClick={() => S.run("version", { action: "restore", name: v.id }).then(load)}>{t("Restore")}</button>}<button class="btn" title={ru ? "Ветка от этой версии" : "Branch from this version"} onClick={() => branchFrom(v)}>⑂</button><button class="btn" title={ru ? "Что изменилось с этой версии" : "What changed since this version"} onClick={() => compareWith(v)}>≠</button></div>)}
    </div>
  </div>;
}
/** What changed since a version, in words: features, parameters, and volume added or removed. */
async function compareWith(v: any) {
  const r = await S.run("version", { action: "compare", name: v.id }), ru = lang.value === "ru";
  if (!r) return;
  const L: string[] = [];
  if (r.same) L.push(ru ? "Ничего не изменилось." : "Nothing changed.");
  for (const p of r.parameters ?? []) L.push(`${p.name}: ${p.was ?? "—"} → ${p.now ?? "—"}`);
  for (const c of r.components ?? []) {
    const g = c.geometry, head = c.component || "";
    if (c.change) { L.push(`${head}: ${c.change === "added" ? (ru ? "добавлен" : "added") : ru ? "удалён" : "removed"}`); continue; }
    if (c.features_added) L.push(`${head}: + ${c.features_added.join(", ")}`);
    if (c.features_removed) L.push(`${head}: − ${c.features_removed.join(", ")}`);
    for (const f of c.features_changed ?? []) L.push(`${head}: ${f.feature} ${(f.params ?? []).map((p: any) => `${p.param} ${JSON.stringify(p.was)} → ${JSON.stringify(p.now)}`).join(", ")}${f.sketch ? (ru ? " (эскиз)" : " (sketch)") : ""}`);
    if (g && g !== "same") L.push(`${head}: ${ru ? "объём" : "volume"} +${num(g.added_volume)} / −${num(g.removed_volume)} mm³, ${ru ? "габарит" : "size"} ${c.a.size.map((x: number) => num(x, 1)).join("×")} → ${c.b.size.map((x: number) => num(x, 1)).join("×")}`);
  }
  S.dialog.value = { kind: "text", title: `${v.name} → ${ru ? "сейчас" : "now"}`, lines: L };
}
function History() {
  const n = useSignal(""), d = S.doc.value!, c = useSignal("");
  return (
    <Win title={t("History")} wide>
      <div class="row"><input placeholder={t("Version name")} value={n.value} onInput={e => (n.value = e.currentTarget.value)} /><button class="btn pri" disabled={!n.value} onClick={() => S.run("version", { action: "save", name: n.value }).then(() => (n.value = ""))}>{t("Save version")}</button></div>
      <Graph />
      <div class="hd" style={{ padding: "6px 0", fontSize: "13px" }}>{t("Comments")}</div>
      {d.comments.filter(x => !x.resolved).map(x => <div class="row"><Ava n={x.by} /><span class="grow">{x.text}</span><button class="btn" onClick={() => S.run("comment", { resolve: x.id })}>✓</button></div>)}
      <div class="row"><input value={c.value} placeholder="…" onInput={e => (c.value = e.currentTarget.value)} onKeyDown={e => { if (e.key === "Enter" && c.value) { S.run("comment", { text: c.value, on: S.sel.value[0]?.ref }); c.value = ""; } }} /></div>
      <div class="hd" style={{ padding: "6px 0", fontSize: "13px" }}>{t("Activity")}</div>
      <Log />
    </Win>
  );
}
function Settings() {
  const s = S.app.value.settings, save = async (x: any) => { const r = await api.post("/api/settings", x); S.app.value = { ...S.app.value, settings: r }; if (x.name) api.setMe(x.name); };
  return (
    <Win title={t("Settings")}>
      <div class="fld"><label>{t("Your name")}</label><input defaultValue={api.getMe()} onChange={e => save({ name: e.currentTarget.value })} /></div>
      <div class="fld"><label>{t("Colour")}</label><input type="color" defaultValue={s.color ?? "#e8590c"} onChange={e => save({ color: e.currentTarget.value })} /></div>
      <div class="fld"><label>{t("Language")}</label><select value={lang.value} onChange={e => setLang(e.currentTarget.value as any)}><option value="en">English</option><option value="ru">Русский</option></select></div>
      <div class="fld"><label>{t("Interface size")}</label><select value={localStorage.getItem("uiScale") ?? "1"} onChange={e => { localStorage.setItem("uiScale", e.currentTarget.value); applyScale(); }}>{["1", "1.15", "1.3", "1.5"].map(v => <option value={v}>{Math.round(+v * 100)}%</option>)}</select></div>
      <div class="fld"><label>{t("Mouse")}</label><select value={Keys.mouse.value} onChange={e => Keys.setMouse(e.currentTarget.value as Keys.Mouse)}><option value="tenon">Tenon</option><option value="fusion">{t("Like Fusion")}</option><option value="onshape">{t("Like Onshape")}</option><option value="solidworks">{t("Like SolidWorks")}</option></select></div>
      <p style={{ color: "var(--dim)", margin: "-4px 0 8px" }}>{Keys.MOUSE_HELP[Keys.mouse.value].map(([k, a]) => `${t(k)}: ${t(a).toLowerCase()}`).join(" · ")}</p>
      <div class="fld"><label>{t("Two fingers on the trackpad turn the view")}</label><input type="checkbox" checked={Keys.padOrbit.value} onChange={e => Keys.setPadOrbit(e.currentTarget.checked)} /></div>
      <div class="fld"><label>{t("Commands next to the selection")}</label><input type="checkbox" checked={S.opts.value.ctxbar} onChange={e => { const on = e.currentTarget.checked; localStorage.setItem("ctxbar", on ? "on" : "off"); S.opts.value = { ...S.opts.value, ctxbar: on }; }} /></div>
      <div class="fld"><label>{t("Theme")}</label><select value={S.opts.value.theme} onChange={e => { localStorage.setItem("theme", e.currentTarget.value); S.opts.value = { ...S.opts.value, theme: e.currentTarget.value }; }}>{[["system", "System"], ["light", "Light"], ["dark", "Dark"]].map(([v, l]) => <option value={v}>{t(l)}</option>)}</select></div>
      <p>Tenon {S.app.value.version}</p>
    </Win>
  );
}
function Export() {
  const F: [string, string][] = [["step", "STEP"], ["stl", "STL"], ["3mf", "3MF"], ["glb", "GLB"], ["obj", "OBJ"], ["iges", "IGES"], ["pdf", "PDF"], ["svg", "SVG"], ["dxf", "DXF"], ["html", "HTML"]];
  const face = S.sel.value.find(s => s.kind === "face" && s.info?.t === "plane"), q = useSignal(2), ru = lang.value === "ru";
  return <Win title={`${t("Export")}: ${S.comp.value?.id === "root" ? S.doc.value?.name : S.comp.value?.name}`}>
    <div class="cards">{F.map(([e, l]) => <button class="card" onClick={() => { S.dialog.value = null; S.exportAs(e, ["stl", "3mf", "glb", "obj"].includes(e) ? { quality: q.value } : {}); }}><b>{l}</b><small>{["pdf", "svg", "dxf"].includes(e) ? t("Drawing") : ["stl", "3mf"].includes(e) ? (ru ? "3D-печать" : "3D printing") : e === "step" ? (ru ? "другие CAD" : "other CAD") : e === "html" ? (ru ? "страница для браузера, без Tenon и интернета" : "a page for any browser, no Tenon, no internet") : ""}</small></button>)}
      {face && <button class="card" onClick={() => { S.dialog.value = null; S.exportAs("dxf", { face: S.asRef(face) }); }}><b>DXF · {t("Face")}</b><small>{ru ? "контур грани для резки" : "outline for cutting"}</small></button>}</div>
    <div class="fld"><label>{t("Quality")}</label><input type="range" min="0.5" max="10" step="0.5" value={q.value} onInput={e => (q.value = +e.currentTarget.value)} /></div>
  </Win>;
}
function Props() {
  const m = useSignal<any>(null);
  useEffect(() => { S.run("measure", { component: S.active.value.comp }).then(r => (m.value = r)); }, []);
  const r = m.value, f = (l: string, v: any) => v != null && <tr><td>{l}</td><td class="n"><b>{v}</b></td></tr>;
  return <Win title={t("Properties")}>{r && <table><tbody>{f(t("Size"), r.size.map((x: number) => num(U.toUnit(x), U.decimals())).join(" × ") + " " + U.lenUnit())}{f(t("Volume"), U.lenUnit() === "mm" ? num(r.volume_mm3 / 1000) + " cm³" : U.fmtPow(r.volume_mm3, 3, 3))}{f(t("Area"), U.lenUnit() === "mm" ? num(r.area_mm2 / 100) + " cm²" : U.fmtPow(r.area_mm2, 2, 3))}{f(t("Mass"), r.mass_g != null ? num(r.mass_g, 1) + " g" : "—")}{f(t("Centre of mass"), r.center_of_mass.map((x: number) => num(U.toUnit(x), U.decimals())).join(", "))}</tbody></table>}{r?.mass_hint && <p>{r.mass_hint}</p>}</Win>;
}
/** Units of the document, as in other CAD: what the window shows and what a bare number means. Geometry stays in mm. */
function Units() {
  const d = S.doc.value!, ru = lang.value === "ru";
  const put = (x: any) => S.run("doc_units", x);
  const names: Record<string, string> = ru ? { mm: "Миллиметр", cm: "Сантиметр", m: "Метр", in: "Дюйм", ft: "Фут", deg: "Градус", rad: "Радиан" } : { mm: "Millimetre", cm: "Centimetre", m: "Metre", in: "Inch", ft: "Foot", deg: "Degree", rad: "Radian" };
  const row = (label: string, el: any) => <div class="fld"><label>{label}</label>{el}</div>;
  return <Win title={t("Units")} foot={<button class="btn pri" onClick={() => (S.dialog.value = null)}>{t("Done")}</button>}>
    {row(t("Length"), <select aria-label={t("Length")} value={U.lenUnit()} onChange={e => put({ length: e.currentTarget.value })}>{U.LENGTHS.map(([u]) => <option value={u}>{names[u]} ({u})</option>)}</select>)}
    {row(t("Angle"), <select aria-label={t("Angle")} value={U.angUnit()} onChange={e => put({ angle: e.currentTarget.value })}>{U.ANGLES.map(([u]) => <option value={u}>{names[u]} ({u})</option>)}</select>)}
    {row(t("Decimals"), <select aria-label={t("Decimals")} value={String(U.decimals())} onChange={e => put({ decimals: +e.currentTarget.value })}>{[0, 1, 2, 3, 4, 5, 6].map(n => <option value={String(n)}>{n ? (0).toFixed(n).replace(/0$/, "1") : "1"}</option>)}</select>)}
    <p>{ru ? "Пример" : "Example"}: <b>{U.fmt(25.4)}</b>, <b>{U.fmt(45, "angle")}</b></p>
    <p style={{ color: "var(--dim)" }}>{ru
      ? `Число без единиц в полях значит ${U.lenUnit()} и ${U.angUnit()}. Другие единицы можно писать прямо в поле: 1 in, 2.5 cm, 0.5 rad. Модель не меняется: смена единиц только меняет, как размеры показаны.`
      : `A bare number in a field means ${U.lenUnit()} and ${U.angUnit()}. Other units can be typed right in: 1 in, 2.5 cm, 0.5 rad. The model does not change: switching units only changes how sizes are shown.`}</p>
  </Win>;
}
/** Requirements: conditions that the model must meet, re-checked after every change. Agents see the same ones. */
function Reqs() {
  const d = S.doc.value!, e = useSignal(""), tx = useSignal(""), ru = lang.value === "ru", l = d.requirements ?? [];
  const add = () => e.value && S.run("require", { expr: e.value, text: tx.value || undefined }).then(r => { if (r) { e.value = ""; tx.value = ""; } });
  const vals = (r: S.Req) => Object.entries(r.values).map(([k, v]) => `${k} = ${num(v, 2)}`).join(", ");
  return (
    <Win title={t("Requirements")} wide>
      <table><tbody>
        {l.map(r => <tr key={r.id}><td style={{ width: "28px", color: r.state === "pass" ? "var(--ok)" : r.state === "fail" ? "var(--err)" : "var(--warn)", fontWeight: 700 }}>{r.state === "pass" ? "✓" : r.state === "fail" ? "✗" : "?"}</td><td><b>{r.text || r.expr}</b>{r.text && <div style={{ color: "var(--dim)" }}><code>{r.expr}</code></div>}<div style={{ color: "var(--faint)" }}>{r.error ?? vals(r)}</div></td><td style={{ color: "var(--dim)", whiteSpace: "nowrap" }}>{r.by}</td><td><button class="ib" aria-label={t("Delete")} onClick={() => S.run("require", { remove: r.id })}><Icon n="close" size={13} /></button></td></tr>)}
        <tr><td /><td><input placeholder="size_max <= 80 && mass < 120" value={e.value} onInput={x => (e.value = x.currentTarget.value)} onKeyDown={x => x.key === "Enter" && add()} /><input placeholder={ru ? "что это значит (необязательно)" : "what it means (optional)"} value={tx.value} onInput={x => (tx.value = x.currentTarget.value)} onKeyDown={x => x.key === "Enter" && add()} /></td><td /><td><button class="btn" disabled={!e.value} onClick={add}>{t("Add")}</button></td></tr>
      </tbody></table>
      <p>{ru ? "Условия пересчитываются после каждого изменения, их видят и агенты. Можно писать параметры документа и: size_x, size_y, size_z, size_max, size_min (мм), volume (мм³), area (мм²), mass (г), bodies, holes(6.6), errors, dof, safety (запас прочности, считается в «Проверке»)." : "Conditions are re-checked after every change, and agents see them too. Use the document's parameters and: size_x, size_y, size_z, size_max, size_min (mm), volume (mm³), area (mm²), mass (g), bodies, holes(6.6), errors, dof, safety (safety factor, computed by Check)."}</p>
    </Win>
  );
}
/** Every shortcut, ready-made layouts, and own keys: click a key, press the new one. */
function KeysDlg() {
  const ru = lang.value === "ru", wait = useSignal<string | null>(S.dialog.value?.focus ?? null), tb = toolbar();
  const rows = [...TABS, "Sketch"].map(k => [k, [...new Map(flat(tb[k].flatMap(g => g[1])).map(a => [a.id, a])).values()]] as const);
  const grab = (e: KeyboardEvent) => { if (!wait.value) return; e.preventDefault(); e.stopPropagation(); if (e.key === "Escape") { wait.value = null; return; } if (e.key === "Backspace" || e.key === "Delete") { Keys.setOwn(wait.value, ""); wait.value = null; return; } const p = Keys.pressed(e); if (p) { Keys.setOwn(wait.value, p); wait.value = null; } };
  useEffect(() => { addEventListener("keydown", grab, true); return () => removeEventListener("keydown", grab, true); }, []);
  return (
    <Win title={t("Keyboard shortcuts")} wide foot={<><button class="btn" onClick={Keys.resetOwn}>{ru ? "Сбросить свои клавиши" : "Reset my keys"}</button></>}>
      <div class="fld"><label>{ru ? "Раскладка" : "Layout"}</label><select value={Keys.layout.value} onChange={e => Keys.setLayout(e.currentTarget.value as Keys.Layout)}><option value="tenon">Tenon</option><option value="fusion">{t("Like Fusion")}</option><option value="onshape">{t("Like Onshape")}</option></select></div>
      <p style={{ color: "var(--dim)" }}>{ru ? "Щёлкните по клавише и нажмите новую; Delete убирает клавишу, Esc — отмена." : "Click a key and press the new one; Delete removes it, Esc cancels."}</p>
      <div class="keys">
        {rows.map(([k, l]) => <div><div class="hd" style={{ padding: "6px 0", fontSize: "13px" }}>{t(k)}</div>{l.map(a => <div class="row"><span class="grow">{t(a.label)}</span><button class={"kb" + (wait.value === a.id ? " on" : "") + (Keys.own.value[a.id] != null ? " own" : "")} onClick={() => (wait.value = wait.value === a.id ? null : a.id)}>{wait.value === a.id ? "…" : Keys.show(a.key) || "—"}</button></div>)}</div>)}
        <div><div class="hd" style={{ padding: "6px 0", fontSize: "13px" }}>{ru ? "Всегда" : "Always"}</div>{Keys.FIXED.map(([k, l]) => <div class="row"><span class="grow">{t(l)}</span><kbd>{k}</kbd></div>)}</div>
      </div>
    </Win>
  );
}
/** A question with one answer, such as a distance. */
function Ask() {
  const d = S.dialog.value, v = useSignal(d.value ?? ""), ck = useSignal(!!d.checked), go = () => { S.dialog.value = null; d.ok(v.value, ck.value); };
  useEffect(() => () => { if (S.dialog.value !== d) d.cancel?.(); }, []);
  return <Win title={d.title} foot={<><button class="btn" onClick={() => (S.dialog.value = null)}>{t("Cancel")}</button><button class="btn pri" ref={x => { if (d.noInput) x?.focus(); }} onClick={go}>{d.okLabel ?? t("OK")}</button></>}>
    {!d.noInput && <div class="fld"><label>{d.label}</label><input list="params" ref={x => { x?.focus(); }} value={v.value} onInput={e => (v.value = e.currentTarget.value)} onKeyDown={e => { if (e.key === "Enter") go(); }} /></div>}
    {d.check && <label class="chk"><input type="checkbox" checked={ck.value} onChange={e => (ck.value = e.currentTarget.checked)} /> {d.check}</label>}
    {d.note && <p style={{ color: "var(--dim)" }}>{d.note}</p>}
  </Win>;
}
/** After a crash: the end of the log as it is, and a report that leaves only when the person sends it. */
function Crash() {
  const d = S.dialog.value, ru = lang.value === "ru";
  const body = `Tenon ${d.version}, ${navigator.userAgent}\n\nWhat I was doing:\n\n\nThe end of the log:\n\`\`\`\n${d.log}\n\`\`\``;
  // the native window hands this one address to the browser; a browser tab opens a new one
  const send = () => { S.dialog.value = null; const u = "https://github.com/c1paa/cad/issues/new?" + new URLSearchParams({ title: "Tenon closed with an error", body: body.slice(0, 6000) }); if (api.isNative) location.href = u; else window.open(u, "_blank", "noopener"); };
  return <Win title={ru ? "Tenon закрылся с ошибкой" : "Tenon closed with an error"} wide foot={<><button class="btn" onClick={() => api.post("/api/show_logs", {})}>{ru ? "Показать журнал" : "Show the log"}</button><button class="btn" onClick={() => { navigator.clipboard?.writeText(body); S.toast(t("Copied")); }}>{t("Copy text")}</button><button class="btn pri" onClick={send}>{ru ? "Сообщить на GitHub" : "Report on GitHub"}</button></>}>
    <p>{ru ? "В прошлый раз Tenon закрылся не сам. Вот конец журнала. Ничего не отправляется без вас: кнопка ниже откроет в браузере страницу отчёта с этим текстом, и вы сможете поправить его перед отправкой." : "Last time Tenon did not close by itself. Here is the end of its log. Nothing is sent without you: the button opens a report page in your browser with this text, and you can edit it before sending."}</p>
    <textarea readOnly style={{ width: "100%", height: "220px", font: "11px ui-monospace, monospace" }} value={d.log} />
  </Win>;
}
/** 2.5D milling: operations in order, paths shown in the view, G-code for the machine. */
const CAM_OPS = ["face", "pocket", "profile", "drill"];
/** What the operation is called in the table (never the internal id). */
const CAM_LABEL: Record<string, string> = { face: "Face milling", pocket: "Pocketing", profile: "Profile cut", drill: "Drilling" };
function Cam() {
  const kept = S.doc.value?.cams?.[0];
  const name = useSignal<string>(kept?.name ?? t("Milling"));
  const post = useSignal<string>(kept?.setup?.post ?? "grbl");
  const top = useSignal<number>(kept?.setup?.stock?.margin?.[2] ?? 1);
  const ops = useSignal<any[]>(kept?.ops ?? [{ type: "face", tool: 20 }, { type: "profile", tool: 6 }, { type: "drill" }]);
  const res = useSignal<any>(null);
  useEffect(() => () => C.vp.value?.toolpaths(null), []);
  const args = () => ({ component: S.active.value.comp, name: name.value, ops: ops.value, post: post.value, stock: { margin: [0, 0, +top.value || 0] } });
  const put = (i: number, v: any) => { ops.value = ops.value.map((o, k) => (k === i ? { ...o, ...v } : o)); };
  const fromSel = (i: number) => { const f = S.sel.value.filter(s => s.kind === "face"); if (!f.length) { S.toast(t("Select the floor faces first")); return; } put(i, { faces: f.map(S.asRef) }); };
  const show = async () => { const r = await S.run("cam", { ...args(), preview: true }); if (r) { res.value = r; C.vp.value?.toolpaths(r.paths); } };
  const save = async () => { const p = await api.pickSave(t("Save G-code"), `${name.value}.nc`, ["nc", "gcode", "ngc", "tap"]); if (p) { const r = await S.run("cam", { ...args(), path: p }); if (r) { res.value = r; S.toast(r.file); } } };
  const keep = async () => { const r = await S.run("cam", { ...args(), action: "save" }); if (r) { res.value = r; S.toast(t("Kept in the document")); } };
  const n = (i: number, k: string, def = "") => <input type="number" min="0" step="any" value={ops.value[i][k] ?? def} placeholder={def} onChange={e => put(i, { [k]: e.currentTarget.value === "" ? undefined : +e.currentTarget.value })} style={{ width: "64px" }} />;
  return <Win title={t("Milling")} wide foot={<><button onClick={keep}>{t("Keep in document")}</button><span class="sp" /><button onClick={show}>{t("Show paths")}</button><button class="pri" onClick={save}>{t("Save G-code")}…</button></>}>
    <div class="fld"><label>{t("Name")}</label><input value={name.value} onInput={e => (name.value = e.currentTarget.value)} /></div>
    <div class="fld"><label>{t("Machine")}</label><select value={post.value} onChange={e => (post.value = e.currentTarget.value)}>{["grbl", "linuxcnc", "fanuc"].map(p => <option value={p}>{p === "grbl" ? "GRBL" : p === "linuxcnc" ? "LinuxCNC" : "Fanuc"}</option>)}</select></div>
    <div class="fld"><label>{t("Stock on top")}, mm</label><input type="number" step="any" value={top.value} onChange={e => (top.value = +e.currentTarget.value)} /></div>
    <table><thead><tr><th>{t("Operation")}</th><th>{t("Tool")}, mm</th><th>{t("Step down")}</th><th>{t("Feed")}</th><th>{t("Speed")}</th><th /></tr></thead><tbody>
      {ops.value.map((o, i) => <tr>
        <td><select value={o.type} onChange={e => put(i, { type: e.currentTarget.value })}>{CAM_OPS.map(k => <option value={k}>{t(CAM_LABEL[k])}</option>)}</select>{o.type === "pocket" && <button class="lnk" onClick={() => fromSel(i)}>{o.faces ? `${o.faces.length} ${t("floors")}` : t("Floors from selection")}</button>}</td>
        <td>{n(i, "tool", o.type === "drill" ? "" : "6")}</td><td>{o.type === "drill" ? n(i, "peck", "0") : n(i, "stepdown")}</td><td>{n(i, "feed", o.type === "drill" ? "150" : "800")}</td><td>{n(i, "rpm", "12000")}</td>
        <td><button class="ib" aria-label={t("Delete")} onClick={() => (ops.value = ops.value.filter((_, k) => k !== i))}><Icon n="close" size={14} /></button></td>
      </tr>)}
    </tbody></table>
    <button class="lnk" onClick={() => (ops.value = [...ops.value, { type: "pocket" }])}>+ {t("Add operation")}</button>
    {res.value && <>
      <table><thead><tr><th>{t("Operation")}</th><th>{t("Tool")}</th><th style={{ textAlign: "right" }}>{t("Path")}, mm</th><th style={{ textAlign: "right" }}>{t("Time")}, min</th></tr></thead><tbody>
        {res.value.ops.map((o: any) => <tr><td>{o.name}{o.note && <div class="dim">{o.note}</div>}</td><td>{o.tool}</td><td class="n">{num(o.cut_mm, 0)}</td><td class="n">{num(o.minutes, 1)}</td></tr>)}
        <tr><td colspan={3} /><td class="n"><b>{num(res.value.minutes, 1)}</b></td></tr></tbody></table>
      {(res.value.warnings ?? []).map((w: string) => <p style={{ color: "var(--warn)" }}>{w}</p>)}
      <p class="dim">{t("Zero")}: {res.value.zero}</p>
    </>}
  </Win>;
}
const GDT_NAMES: Record<string, string> = {
  flatness: "Flatness", straightness: "Straightness", circularity: "Circularity", cylindricity: "Cylindricity",
  profile_line: "Profile of a line", profile_surface: "Profile of a surface", parallelism: "Parallelism",
  perpendicularity: "Perpendicularity", angularity: "Angularity", position: "True position", concentricity: "Concentricity",
  symmetry: "Symmetry", runout: "Circular runout", total_runout: "Total runout",
};
const GDT = Object.keys(GDT_NAMES);
/** A drawing sheet with what a workshop needs on it: tolerances, fits, datums, frames, surface finish, a detail. */
function DrawingDlg() {
  const o = useSignal<any>({ size: "", projection: "first", section: "", tolerance: "ISO 2768-m", dim_tol: "", hole_fit: "", roughness: "", note: "", author: "", balloons: false, bom_table: false, centerlines: true, ordinates: true, set: false });
  const datums = useSignal<any[]>([]), gdt = useSignal<any[]>([]), detail = useSignal<any>(null), pages = useSignal<{ title: string; sheet: string; scale: string; svg: string }[]>([]), page = useSignal(0), sym = useSignal("flatness"), val = useSignal(0.05), dat = useSignal("A");
  const face = () => { const f = S.sel.value.find(s => s.kind === "face"); if (!f) S.toast(t("Select a face first")); return f && S.asRef(f); };
  const args = () => {
    const v = o.value, a: any = { component: S.active.value.comp, projection: v.projection, tolerance: v.tolerance || undefined };
    for (const k of ["size", "hole_fit", "note", "author"]) if (v[k]) a[k] = v[k];
    if (v.section) a.section = v.section;
    if (v.balloons) a.balloons = "auto";
    if (v.bom_table) a.bom_table = true;
    if (!v.centerlines) a.centerlines = false;
    if (!v.ordinates) a.ordinates = false;
    if (v.set) a.set = true;
    if (v.dim_tol) a.dim_tol = isNaN(+v.dim_tol) ? v.dim_tol : +v.dim_tol;
    if (v.roughness) a.roughness = isNaN(+v.roughness) ? v.roughness : +v.roughness;
    if (datums.value.length) a.datums = datums.value;
    if (gdt.value.length) a.gdt = gdt.value;
    if (detail.value && !v.section) a.detail = detail.value;
    return a;
  };
  const show = async () => { const r = await S.run("drawing", args()); if (r) { pages.value = r.sheets ?? [{ title: "", sheet: r.sheet, scale: r.scale, svg: r.svg }]; page.value = Math.min(page.value, pages.value.length - 1); } };
  useEffect(() => { show(); }, [o.value, datums.value, gdt.value, detail.value]);
  const save = async (ext: string) => { const c = S.comp.value; const p = await api.pickSave(t("Drawing"), `${c?.id === "root" ? S.doc.value?.name : c?.name}.${ext}`, [ext]); if (p) { const r = await S.run("drawing", { ...args(), path: p }); if (r) S.toast(r.paths ? `${r.paths.length} ${t("files")}: ${r.paths[0]} …` : r.path ?? p); } };
  // a set is for assembling: item numbers and the parts list come with it, and can still be unticked
  const set = (k: string, v: any) => (o.value = { ...o.value, [k]: v, ...(k === "set" && v ? { balloons: true, bom_table: true } : {}) });
  const txt = (k: string, ph = "") => <input value={o.value[k]} placeholder={ph} onChange={e => set(k, e.currentTarget.value)} />;
  // an empty field leaves it off the sheet; the grey text is an example, not a value
  const ph = (x: string) => `${t("not shown")} · ${t("e.g.")} ${x}`;
  const next = String.fromCharCode(65 + datums.value.length);
  return <Win title={t("Drawing")} wide foot={<><button onClick={() => save("dxf")}>DXF…</button><button onClick={() => save("svg")}>SVG…</button><span class="sp" /><button class="pri" onClick={() => save("pdf")}>PDF…</button></>}>
    <div class="drw">
      <div class="drw-opts">
        <div class="fld"><label>{t("Sheet")}</label><select value={o.value.size} onChange={e => set("size", e.currentTarget.value)}><option value="">{t("Automatic")}</option>{["A4", "A3", "A2", "A1", "A0"].map(x => <option value={x}>{x}</option>)}</select></div>
        <div class="fld"><label>{t("Projection")}</label><select value={o.value.projection} onChange={e => set("projection", e.currentTarget.value)}><option value="first">{t("First angle")}</option><option value="third">{t("Third angle")}</option></select></div>
        <div class="fld"><label>{t("Section")}</label><select value={o.value.section} onChange={e => set("section", e.currentTarget.value)}><option value="">—</option>{["XZ", "YZ", "XY"].map(x => <option value={x}>{x}</option>)}</select></div>
        <div class="fld"><label>{t("General tolerances")}</label>{txt("tolerance")}</div>
        <div class="fld"><label>{t("Size tolerance")}</label>{txt("dim_tol", ph("±0.1"))}</div>
        <div class="fld"><label>{t("Hole fit")}</label>{txt("hole_fit", ph("H7"))}</div>
        <div class="fld"><label>{t("Roughness")}, Ra</label>{txt("roughness", ph("3.2"))}</div>
        <div class="fld"><label>{t("Author")}</label>{txt("author")}</div>
        <div class="fld"><label>{t("Note")}</label>{txt("note")}</div>
        {([["set", t("Set: assembly and every part")], ["balloons", t("Item numbers")], ["bom_table", t("Parts list on the sheet")], ["centerlines", t("Centre lines")], ["ordinates", t("Sizes from datums")]] as const).map(([k, l]) => <label class="row"><input type="checkbox" checked={o.value[k]} onChange={e => set(k, e.currentTarget.checked)} /><span>{l}</span></label>)}
        <div class="hd">{t("Datums")}</div>
        {datums.value.map((d, i) => <div class="row"><b>{d.label}</b><span class="grow" /><button class="ib" aria-label={t("Delete")} onClick={() => (datums.value = datums.value.filter((_, k) => k !== i))}><Icon n="close" size={13} /></button></div>)}
        <button class="lnk" onClick={() => { const f = face(); if (f) datums.value = [...datums.value, { label: next, face: f }]; }}>+ {t("Datum")} {next} {t("from selection")}</button>
        <div class="hd">{t("Tolerance frames")}</div>
        {gdt.value.map((g, i) => <div class="row"><span class="grow">{t(GDT_NAMES[g.symbol] ?? g.symbol)} {g.value}{g.datum ? " | " + g.datum : ""}</span><button class="ib" aria-label={t("Delete")} onClick={() => (gdt.value = gdt.value.filter((_, k) => k !== i))}><Icon n="close" size={13} /></button></div>)}
        <div class="row"><select value={sym.value} onChange={e => (sym.value = e.currentTarget.value)}>{GDT.map(k => <option value={k}>{t(GDT_NAMES[k])}</option>)}</select><input type="number" step="any" min="0" value={val.value} onChange={e => (val.value = +e.currentTarget.value)} style={{ width: "60px" }} /><input value={dat.value} onChange={e => (dat.value = e.currentTarget.value)} style={{ width: "36px" }} /></div>
        <button class="lnk" onClick={() => { const f = face(); if (f) gdt.value = [...gdt.value, { symbol: sym.value, value: val.value, datum: ["flatness", "straightness", "circularity", "cylindricity", "profile_line", "profile_surface"].includes(sym.value) ? undefined : dat.value || undefined, face: f }]; }}>+ {t("Frame on the selected face")}</button>
        <div class="hd">{t("Detail view")}</div>
        {detail.value ? <div class="row"><span class="grow">B, R{detail.value.radius ?? "…"}</span><button class="ib" aria-label={t("Delete")} onClick={() => (detail.value = null)}><Icon n="close" size={13} /></button></div>
          : <button class="lnk" onClick={() => { const f = face(); if (f) detail.value = { face: f }; }}>+ {t("Detail around the selected face")}</button>}
      </div>
      <div class="drw-view">
        {pages.value.length > 1 && <div class="drw-pages">
          <button class="ib" aria-label={t("Previous sheet")} title={t("Previous sheet")} disabled={page.value === 0} onClick={() => page.value--}><Icon n="chev" size={14} /></button>
          <span>{t("Sheet")} {page.value + 1} / {pages.value.length} · {pages.value[page.value]?.title} · {pages.value[page.value]?.sheet} {pages.value[page.value]?.scale}</span>
          <button class="ib nx" aria-label={t("Next sheet")} title={t("Next sheet")} disabled={page.value >= pages.value.length - 1} onClick={() => page.value++}><Icon n="chev" size={14} /></button>
        </div>}
        <div class="drw-sheet" dangerouslySetInnerHTML={{ __html: pages.value[page.value]?.svg ?? "" }} />
      </div>
    </div>
  </Win>;
}
function Bom() {
  const m = useSignal<any>(null);
  useEffect(() => { S.run("bom", {}).then(r => (m.value = r)); }, []);
  return <Win title={t("Parts List")} wide>{m.value && <table><thead><tr><th class="n">{t("Item")}</th><th>{t("Part")}</th><th style={{ textAlign: "right" }}>{t("Quantity")}</th><th>{t("Material")}</th><th style={{ textAlign: "right" }}>{t("Volume")}, cm³</th><th style={{ textAlign: "right" }}>{t("Mass")}, g</th></tr></thead><tbody>{m.value.parts.map((p: any) => <tr><td class="n">{p.item}</td><td>{p.name}</td><td class="n">{p.quantity}</td><td>{p.material}</td><td class="n">{num(p.volume_cm3, 2)}</td><td class="n">{p.mass_g != null ? num(p.mass_g, 1) : "—"}</td></tr>)}<tr><td colspan={4} /><td class="n">{m.value.without_material ? (lang.value === "ru" ? "Известная масса" : "Known mass") : (lang.value === "ru" ? "Масса" : "Mass")}</td><td class="n"><b>{num(m.value.total_mass_g, 1)}</b></td></tr></tbody></table>}{m.value?.without_material > 0 && <p class="msg w">{lang.value === "ru" ? `Это сумма только строк с материалом. Материал нужен ещё ${m.value.without_material} компонентам (правый клик в Browser → Material…); полная масса не определена.` : `This adds up only the rows that have a material. ${m.value.without_material} more component(s) need one (right-click in the Browser → Material…); the full mass is unknown.`}</p>}</Win>;
}
/** Larger text and controls for those who need them: the whole window scales. */
export function applyScale() {
  let k = 1;
  try { k = +(localStorage.getItem("uiScale") ?? "1") || 1; } catch {}
  // panels and bars grow; the 3D view and what is placed at the pointer keep their coordinates
  document.documentElement.style.setProperty("--ui-zoom", String(k));
}
export function Dialogs() {
  const d = S.dialog.value;
  if (!d) return null;
  switch (d.kind) {
    case "params": return <Params />; case "library": return <Library />; case "instance": return <InstanceDlg />; case "share": return <Share />; case "agents": return <Agents />;
    case "history": return <History />; case "settings": return <Settings />; case "export": return <Export />; case "props": return <Props />; case "units": return <Units />; case "bom": return <Bom />; case "cam": return <Cam />; case "drawing": return <DrawingDlg />; case "coupling": return <Coupling />; case "reqs": return <Reqs />; case "keys": return <KeysDlg />; case "ask": return <Ask />; case "crash": return <Crash />;
    case "text": return <Win title={d.title}>{d.lines.map((l: string) => <p style={{ userSelect: "text" }}>{l}</p>)}</Win>;
    case "check": { const r = d.r, l = [...r.problems.map((p: any) => ["err", p]), ...r.notes.map((p: any) => ["warn", p])]; return <Win title={t("Check")}>{r.ok && !l.length && <p>{t("Everything is fine")}</p>}{(r.requirements ?? []).filter((q: any) => q.state !== "pass").map((q: any) => <div class="row"><span style={{ color: q.state === "fail" ? "var(--err)" : "var(--warn)" }}><Icon n="warn" size={16} /></span><span class="grow"><b>{q.text || q.expr}</b> {q.error ?? Object.entries(q.values).map(([k, v]: any) => `${k} = ${num(v, 2)}`).join(", ")}</span></div>)}{(r.interferences ?? []).map((i: any) => <div class="row" style={i.center ? { cursor: "pointer" } : undefined} title={i.center ? (lang.value === "ru" ? "Показать место пересечения" : "Show where they overlap") : undefined} onClick={i.center ? () => showInterference(i) : undefined}><Icon n="interference" size={16} /><span class="grow">{i.a} ∩ {i.b}</span><b>{num(i.volume)} mm³</b></div>)}{l.map(([k, p]: any) => <div class="row"><span style={{ color: `var(--${k})` }}><Icon n="warn" size={16} /></span><span class="grow"><b>{p.component} {p.name ?? p.body ?? p.joint ?? p.parameter ?? ""}</b> {p.messages.join("; ")}</span></div>)}</Win>; }
  }
  return null;
}

export function Menu() {
  const m = S.menu.value, r = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (!m || !r.current) return;
    const el = r.current, b = el.getBoundingClientRect();
    el.style.left = Math.max(8, Math.min(m.x, innerWidth - b.width - 8)) + "px";
    el.style.top = Math.max(8, Math.min(m.y, innerHeight - b.height - 8)) + "px";
    if (m.keyboard) queueMicrotask(() => { if (S.menu.peek() === m) (el.querySelector<HTMLButtonElement>("button:not(:disabled)") ?? el).focus({ preventScroll: true }); });
  }, [m]);
  if (!m) return null;
  return <><div style={{ position: "fixed", inset: 0, zIndex: 59 }} onMouseDown={() => (S.menu.value = null)} onContextMenu={e => { e.preventDefault(); S.menu.value = null; }} /><div class="menu" ref={r} tabIndex={m.trigger ? -1 : undefined} style={{ left: m.x + "px", top: m.y + "px" }} onKeyDown={e => {
    if (!m.trigger) return;
    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); S.menu.value = null; m.trigger.focus({ preventScroll: true }); return; }
    if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key)) return;
    e.preventDefault(); e.stopPropagation();
    const rows = [...e.currentTarget.querySelectorAll<HTMLButtonElement>("button:not(:disabled)")];
    if (!rows.length) return;
    const i = rows.indexOf(document.activeElement as HTMLButtonElement);
    const j = e.key === "Home" ? 0 : e.key === "End" ? rows.length - 1 : (i + (e.key === "ArrowDown" ? 1 : -1) + rows.length) % rows.length;
    rows[j]?.focus();
  }}>{m.items.map((i, k) => {
    if (i.hr) return <hr key={k} />;
    const btn = <button key={k} disabled={i.when ? !i.when() : false} onMouseEnter={() => { if (i.hover) S.hover.value = i.hover; }} onMouseLeave={() => { if (i.hover) S.hover.value = null; }} onClick={() => { S.menu.value = null; if (i.hover) S.hover.value = null; i.run(); }}><span class="ic"><Icon n={i.icon ?? "custom"} size={17} /></span>{i.label}{i.key && <kbd>{Keys.show(i.key)}</kbd>}</button>;
    return i.id ? <span class="tool-help-anchor" {...toolHelpAttrs(i.id, i.label, i.helpKey ?? Keys.show(i.key), "menu")} key={k}>{btn}</span> : btn;
  })}</div></>;

}
/** What other programs call a command, so people find it under the name they know. */
const ALIASES: Record<string, string[]> = {
  newsketch: ["Fusion: Create Sketch", "Onshape: Sketch", "SolidWorks: Sketch"],
  extrude: ["Onshape: Extrude", "SolidWorks: Extruded Boss/Base", "SolidWorks: Extruded Cut", "FreeCAD: Pad", "FreeCAD: Pocket"],
  revolve: ["SolidWorks: Revolved Boss/Base", "FreeCAD: Revolution", "FreeCAD: Groove"],
  sweep: ["SolidWorks: Swept Boss/Base", "FreeCAD: Additive Pipe"],
  loft: ["SolidWorks: Lofted Boss/Base", "FreeCAD: Additive Loft"],
  coil: ["Fusion: Coil", "Onshape: Helix", "SolidWorks: Helix and Spiral", "spring", "thread"],
  pipe: ["Fusion: Pipe", "Onshape: Sweep along 3D path", "SolidWorks: Routing", "tube", "wire", "3D sketch"],
  thicken: ["Fusion: Thicken", "Onshape: Thicken", "SolidWorks: Thicken"],
  sheet_metal: ["Fusion: Flange", "Onshape: Sheet metal model", "SolidWorks: Base Flange/Tab"],
  surface_extrude: ["Fusion: Extrude (surface)", "Onshape: Extrude surface", "SolidWorks: Extruded Surface", "sheet"],
  surface_revolve: ["Fusion: Revolve (surface)", "Onshape: Revolve surface", "SolidWorks: Revolved Surface"],
  surface_loft: ["Fusion: Loft (surface)", "Onshape: Loft surface", "SolidWorks: Lofted Surface", "boundary surface"],
  patch: ["Fusion: Patch", "Onshape: Fill", "SolidWorks: Filled Surface", "fill"],
  offset_surface: ["Fusion: Offset (surface)", "Onshape: Offset surface", "SolidWorks: Offset Surface", "copy surface"],
  zebra: ["Fusion: Zebra Analysis", "Onshape: Zebra stripes", "SolidWorks: Zebra Stripes"],
  curvature: ["Fusion: Curvature Map Analysis", "Onshape: Curvature analysis", "SolidWorks: Curvature"],
  continuity: ["Onshape: G0 G1 G2 analysis", "tangency", "smoothness"],
  trim_surface: ["Fusion: Trim", "Onshape: Split (surface)", "SolidWorks: Trim Surface", "cut surface"],
  extend_surface: ["Fusion: Extend", "Onshape: Extend surface", "SolidWorks: Extend Surface"],
  stitch: ["Fusion: Stitch", "Onshape: Enclose", "SolidWorks: Knit Surface", "knit", "sew"],
  flange: ["Fusion: Flange on edge", "Onshape: Flange", "SolidWorks: Edge Flange"],
  offset_face: ["Fusion: Press Pull", "Onshape: Move face", "SolidWorks: Move Face", "push pull"],
  fillet: ["Onshape: Fillet", "SolidWorks: Fillet", "round"],
  hole: ["SolidWorks: Hole Wizard", "Onshape: Hole", "counterbore", "countersink", "tapped", "NPT", "pipe thread"],
  thread: ["Fusion: Thread", "SolidWorks: Thread", "Onshape: Thread", "modeled thread", "bolt", "screw thread"],
  shell: ["Fusion: Shell", "SolidWorks: Shell", "FreeCAD: Thickness", "hollow"],
  draft: ["SolidWorks: Draft", "Onshape: Draft", "taper"],
  combine: ["Fusion: Combine", "Onshape: Boolean", "SolidWorks: Combine", "union", "subtract", "intersect"],
  split: ["Fusion: Split Body", "Onshape: Split", "SolidWorks: Split"],
  move: ["Fusion: Move/Copy", "Onshape: Transform", "SolidWorks: Move/Copy Body"],
  delete_face: ["Fusion: Delete face", "Onshape: Delete face", "SolidWorks: Delete Face", "defeature"],
  mirror: ["SolidWorks: Mirror", "symmetry"],
  pattern_linear: ["Fusion: Rectangular Pattern", "Onshape: Linear pattern", "SolidWorks: Linear Pattern", "array"],
  pattern_circular: ["Fusion: Circular Pattern", "Onshape: Circular pattern", "SolidWorks: Circular Pattern", "polar array"],
  pattern_points: ["SolidWorks: Sketch Driven Pattern", "Onshape: Sketch pattern", "FreeCAD: PointPattern", "pattern on points"],
  pattern_path: ["Fusion: Pattern on Path", "Onshape: Curve pattern", "SolidWorks: Curve Driven Pattern", "array along a curve"],
  plane: ["Fusion: Offset Plane", "Onshape: Plane", "SolidWorks: Reference Plane", "datum"],
  axis: ["SolidWorks: Reference Axis", "datum"],
  component: ["Fusion: New Component", "Onshape: Part Studio", "SolidWorks: New Part"],
  instance: ["Onshape: Insert", "SolidWorks: Insert Components"],
  joint: ["Fusion: Joint", "Fusion: As-built Joint", "Onshape: Mate", "Onshape: Fastened mate", "Onshape: Revolute mate", "SolidWorks: Mate", "constraint"],
  coupling: ["Fusion: Motion Link", "Onshape: Gear relation", "SolidWorks: Gear Mate", "Onshape: Screw relation"],
  motion: ["Fusion: Motion Study", "Onshape: Animate", "SolidWorks: Motion Study"],
  interference: ["SolidWorks: Interference Detection", "Onshape: Check interference", "collision", "clash"],
  bom: ["Fusion: Bill of Materials", "Onshape: Bill of materials", "SolidWorks: BOM", "BOM"],
  measure: ["Fusion: Inspect", "Onshape: Measure", "SolidWorks: Measure", "distance"],
  properties: ["SolidWorks: Mass Properties", "Onshape: Mass properties", "weight", "mass"],
  section: ["Fusion: Section Analysis", "Onshape: Section view", "SolidWorks: Section View", "cut view"],
  study: ["Fusion: Simulation", "SolidWorks: Simulation", "FEA", "stress"],
  drawing: ["Fusion: Drawing", "Onshape: Drawing", "SolidWorks: Make Drawing from Part"],
  flat: ["Fusion: Flat Pattern", "Onshape: Flat", "SolidWorks: Flatten", "unfold"],
  params: ["Fusion: Change Parameters", "Onshape: Variable", "SolidWorks: Equations", "variables"],
  library: ["Fusion: Insert McMaster-Carr", "Onshape: Standard content", "SolidWorks: Toolbox", "screws", "bolts", "bearings"],
  recognize: ["SolidWorks: FeatureWorks", "dumb solid"],
  sfillet: ["Fusion: Sketch Fillet", "SolidWorks: Sketch Fillet"],
  project: ["Fusion: Project", "Onshape: Use", "SolidWorks: Convert Entities"],
  construction: ["Fusion: Normal/Construction", "SolidWorks: For construction"],
  skoffset: ["Fusion: Sketch Offset", "SolidWorks: Offset Entities"],
  skmirror: ["SolidWorks: Mirror Entities"],
};
/** The name under which a command matched the search, when it is not its own. */
export function aliasHit(id: string, s: string): string | null {
  if (!s) return null;
  return (ALIASES[id] ?? []).find(x => x.toLowerCase().includes(s)) ?? null;
}
export const palette = S.panel;
export function Palette() {
  const q = useSignal(""), i = useSignal(0);
  if (S.panel.value !== "palette") return null;
  const tb = toolbar(), all = flat((S.sketching.value ? ["Sketch"] : TABS).flatMap(k => tb[k].flatMap(g => g[1])));
  const extra: Act[] = [A("doc_save_as", "Save as", "save", S.saveAs), A("doc_open", "Open", "folder", S.openDoc), A("doc_new", "New", "plus", S.newDoc), A("export", "Export", "export", () => (S.dialog.value = { kind: "export" })), A("share", "Share", "people", () => (S.dialog.value = { kind: "share" })), A("agents", "Connect an AI agent", "ai", () => (S.dialog.value = { kind: "agents" })), A("hist", "History", "history", () => (S.dialog.value = { kind: "history" })), A("set", "Settings", "gear", () => (S.dialog.value = { kind: "settings" })), A("keys", "Keyboard shortcuts", "gear", () => (S.dialog.value = { kind: "keys" }))];
  const u = [...new Map([...all, ...extra].map(a => [a.label, a])).values()], s = q.value.toLowerCase(), l = u.filter(a => t(a.label).toLowerCase().includes(s) || a.label.toLowerCase().includes(s) || a.id.includes(s) || aliasHit(a.id, s)).slice(0, 40);
  const go = (a?: Act) => { S.panel.value = null; q.value = ""; i.value = 0; a?.run(); };
  return <><div style={{ position: "fixed", inset: 0, zIndex: 54 }} onMouseDown={() => go()} /><div class="pal"><input ref={x => { x?.focus(); }} placeholder={t("Search commands")} value={q.value} onInput={e => { q.value = e.currentTarget.value; i.value = 0; }} onKeyDown={e => { e.stopPropagation(); if (e.key === "Escape") go(); if (e.key === "Enter") go(l[i.value]); if (e.key === "ArrowDown") { e.preventDefault(); i.value = Math.min(l.length - 1, i.value + 1); } if (e.key === "ArrowUp") { e.preventDefault(); i.value = Math.max(0, i.value - 1); } }} /><div class="l">{l.map((a, k) => <button class={k === i.value ? "on" : ""} {...toolHelpAttrs(a.id, t(a.label), a.id === "doc_new" ? fixedKey("⌘N") : a.id === "doc_open" ? fixedKey("⌘O") : a.id === "doc_save_as" ? fixedKey("⇧⌘S") : Keys.show(a.key), "palette")} onMouseMove={() => (i.value = k)} onClick={() => go(a)}><Icon n={a.icon} size={18} />{t(a.label)}{(() => { const h = !t(a.label).toLowerCase().includes(s) && !a.label.toLowerCase().includes(s) && aliasHit(a.id, s); return h ? <small style={{ color: "var(--dim)", marginLeft: "8px" }}>{h}</small> : null; })()}{a.key && <kbd>{a.key.toUpperCase()}</kbd>}</button>)}</div></div></>;
}
export const Toasts = () => <div class="toasts">{S.toasts.value.map(x => <div key={x.id} class={"toast " + x.kind}>{x.text}</div>)}</div>;

/** Starting points that show how a part is built: each is a short list of the same tool calls agents make. */
const TEMPLATES: { name: string; ru: string; note: string; noteRu: string; steps: [string, any][] }[] = [
  { name: "Plate", ru: "Пластина", note: "sketch, holes, extrude", noteRu: "эскиз, отверстия, выдавливание", steps: [
    ["params_set", { set: { width: 80, depth: 50, thick: 5 } }],
    ["sketch", { plane: "XY", name: "Outline", shapes: [{ type: "rect", center: [0, 0], w: "width", h: "depth", r: 4 }, ...[[-1, -1], [1, -1], [-1, 1], [1, 1]].map(([x, y]) => ({ type: "circle", center: [`${x} * (width/2 - 10)`, `${y} * (depth/2 - 10)`], d: 6.6 }))] }],
    ["feature_add", { type: "extrude", name: "Plate", params: { profile: "Outline", distance: "thick" } }],
    ["require", { expr: "holes(6.6) == 4", text: "four holes for M6" }],
  ] },
  { name: "Enclosure", ru: "Корпус", note: "box, shell, fillets", noteRu: "блок, оболочка, скругления", steps: [
    ["params_set", { set: { w: 90, d: 60, h: 35, t_wall: 2 } }],
    ["feature_add", { type: "box", name: "Block", params: { size: ["w", "d", "h"] } }],
    ["feature_add", { type: "fillet", params: { edges: { parallel: "Z" }, r: 6 } }],
    ["feature_add", { type: "shell", params: { open: { faces: { normal: "Z", max: "Z" } }, t: "t_wall" } }],
    ["require", { expr: "wall >= 1.5", text: "walls thick enough to print" }],
  ] },
  { name: "Flange", ru: "Фланец", note: "revolved disc, bolt circle pattern", noteRu: "диск, отверстия по окружности", steps: [
    ["sketch", { plane: "XY", name: "Disc", shapes: [{ type: "circle", center: [0, 0], d: 60 }, { type: "circle", center: [0, 0], d: 20 }] }],
    ["feature_add", { type: "extrude", name: "Body", params: { profile: "Disc", distance: 8 } }],
    ["sketch", { plane: "XY", name: "Bolt", shapes: [{ type: "circle", center: [22.5, 0], d: 5.5 }] }],
    ["feature_add", { type: "extrude", name: "BoltHole", params: { profile: "Bolt", distance: 8, op: "cut" } }],
    ["feature_add", { type: "pattern_circular", params: { features: ["{BoltHole}"], axis: "Z", count: 6 } }],
  ] },
  { name: "Sheet bracket", ru: "Гнутый кронштейн", note: "sheet metal and its flat pattern", noteRu: "листовой металл и развёртка", steps: [
    ["sketch", { plane: "XZ", name: "Path", shapes: [{ type: "polyline", pts: [[0, 30], [0, 0], [40, 0]] }] }],
    ["feature_add", { type: "sheet_metal", name: "Sheet", params: { profile: "Path", t: 2, r: 2, width: 25 } }],
    ["component_edit", { material: "steel" }],
  ] },
];
async function fromTemplate(tp: (typeof TEMPLATES)[number]) {
  const r = await S.run("doc_new", { name: lang.value === "ru" ? tp.ru : tp.name, doc: undefined });
  if (!r) return;
  const ids: Record<string, string> = {};
  for (const [tool, args] of tp.steps) {
    const a = JSON.parse(JSON.stringify(args).replace(/\{(\w+)\}/g, (m, n) => ids[n] ?? m));
    const x = await S.run(tool, { ...a, doc: r.doc });
    if (!x) break;
    if (a.name && x.id) ids[a.name] = x.id;
  }
  await S.loadState();
  S.show(r.doc);
}

export function Welcome({ over }: { over?: boolean }) {
  const drafts = useSignal<string[]>([]);
  useEffect(() => { api.tool("doc_list").then(r => (drafts.value = r.unsaved_drafts)).catch(() => {}); }, []);
  const ru = lang.value === "ru";
  return <div class={"empty" + (over ? " over" : "")}><div class="in">
    <div class="welcome-head"><div class="welcome-mark"><Icon n="tenon_mark" size={26} /></div><div><h1>Tenon</h1><p>{t("Sketch, build and assemble in 3D.")}</p></div></div>
    <div class="welcome-actions">
      <button class="card welcome-new" onClick={S.newDoc}><Icon n="plus" size={22} /><b>{t("New design")}</b><small>{t("Start with an empty model")}</small></button>
      <button class="card" onClick={S.openDoc}><Icon n="folder" size={22} /><b>{t("Open a file")}</b><small>.tenon, STEP, FreeCAD, Fusion, Onshape, STL…</small></button>
    </div>
    <div class="welcome-section"><h2>{t("Learn the basics")}</h2><div class="welcome-lessons">{Lesson.LESSONS.map(l => <button class="btn" onClick={() => Lesson.start(l.id)}>{ru ? l.ru : l.en}</button>)}</div></div>
    <div class="welcome-section"><h2>{t("Start from an example")}</h2><div class="cards">{TEMPLATES.map(tp => <button class="card" onClick={() => fromTemplate(tp)}><b>{ru ? tp.ru : tp.name}</b><small>{ru ? tp.noteRu : tp.note}</small></button>)}</div></div>
    <div class="welcome-links"><button class="chip" onClick={() => (S.dialog.value = { kind: "agents" })}><Icon n="ai" size={17} />{t("Connect an AI agent")}</button><button class="chip" onClick={() => (S.dialog.value = { kind: "share" })}><Icon n="people" size={17} />{t("Join a document")}</button></div>
    {drafts.value.length > 0 && <p>{t("Recent drafts")}: {drafts.value.slice(0, 5).map(d => <button class="btn" style={{ marginRight: "6px" }} onClick={() => S.openPath(d)}>{d.split("/").pop()!.replace(".tenon", "").slice(0, 8)}</button>)}</p>}
  </div></div>;
}
export { Viewport };
