import "./style.css";
import { effect, signal, useSignal } from "@preact/signals";
import { render } from "preact";
import { useEffect, useRef } from "preact/hooks";
import * as api from "./api";
import * as C from "./commands";
import { Icon } from "./icons";
import { t } from "./i18n";
import * as P from "./panels";
import * as Keys from "./keys";
import { SketchLayer } from "./sketcher";
import * as Lesson from "./lesson";
import { LessonPane } from "./lesson";
import { explodeOffsets } from "./explode";
import * as Studio from "./studio";
import * as S from "./store";
import * as U from "./units";
import { ToolHelpCard } from "./tool-help";

/** the selection box being dragged, in view pixels: x0, y0, x1, y1 */
/** selected things in the view: a warm, strong colour that reads on grey parts and on blue sketches; hovering is a lighter blue */
const SELECTED = "#ff8a1f", HOVER = "#5aa9ff", MUTED = "#8b94a3";
/** what is under the pointer but does not fit the field of the dialog: shown faint, it cannot be picked (decisions/0025) */
const muted = signal<Sel | null>(null);
const selBox = signal<[number, number, number, number] | null>(null);
import type { Sel, V3 } from "./store";
import { camTick, type CameraView, THREE, vec, Viewport } from "./viewport";

if (api.isNative) document.documentElement.classList.add("native");
P.applyScale();
// errors of the interface go to the same log as the program's
let sent = 0;
const report = (message: string, stack?: string) => { if (sent++ < 50) api.post("/api/log", { message, stack }).catch(() => {}); };
addEventListener("error", e => report(String(e.message), e.error?.stack));
addEventListener("unhandledrejection", e => report("unhandled: " + String(e.reason?.message ?? e.reason), e.reason?.stack));
const mq = matchMedia("(prefers-color-scheme: dark)");
const dark = () => (S.opts.value.theme === "system" ? mq.matches : S.opts.value.theme === "dark");

function Canvas() {
  const el = useRef<HTMLDivElement>(null), gl = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const v = new Viewport(gl.current!);
    C.vp.value = v;
    (window as any).__view = v;
    // One viewport, one framing per open tab. Projection remains a global preference.
    const views = new Map<string, { view: Omit<CameraView, "persp">; seen: boolean }>();
    let displayed: string | null = null, editing: ReturnType<typeof S.sketching.peek> = null;
    const stops = [
      effect(() => {
        const open = S.docs.value;
        for (const id of views.keys()) if (!open.some(x => x.id === id)) views.delete(id);
      }),
      effect(() => {
        const d = S.doc.value, o = S.opts.value, s = S.section.value, dk = dark();
        document.documentElement.classList.toggle("dark", dk);
        v.setDark(dk); v.persp = o.persp; v.grid.visible = o.grid;
        v.setClip(s ? { ...s.f, o: [0, 1, 2].map(i => s.f.o[i] + s.f.z[i] * s.off) as V3 } : null, s?.flip);
        if (!d) {
          // show() clears the sketch and document together. Never save a temporary sketch-plane view.
          if (displayed && v.placed && S.docs.peek().some(x => x.id === displayed)) {
            const camera = editing ? editing.returnTo.view : v.captureView();
            if (camera) {
              const { q, target, half } = camera;
              views.set(displayed, { view: { q, target, half }, seen: v.seen });
            }
          }
          displayed = null; editing = null;
          v.resetPlacement();
          v.bodies.clear(); v.flats.clear(); v.datums.clear(); v.items = []; v.fl = []; v.box.makeEmpty(); v.pose(null); v.mark(v.marks, [], SELECTED, 0.55, 5); v.mark(v.hov, [], HOVER, 0.3, 3.4); v.dimension(null); v.toolpaths(null); v.showField(null); v.invalidate(); return;
        }
        if (displayed !== d.id) {
          displayed = d.id;
          const saved = views.get(d.id);
          if (saved) {
            views.delete(d.id);
            v.restoreView({ ...saved.view, persp: o.persp });
            v.placed = true; v.seen = saved.seen;
          }
        }
        editing = S.sketching.value;
        v.update(d, { active: S.active.value, override: S.override.value, hidden: S.hiddenItems.value, opts: o, sketch: editing?.id ?? null, wantRegions: C.wantRegions(), wantOrigin: C.wantOrigin() }).then(marks);
      }),
      effect(marks),
      // the dimension line of the kept measurement picked in the browser, in the coordinates of the open component
      effect(() => { const id = S.shownMeasure.value, m = S.doc.value?.measurements?.find(x => x.id === id); v.dimension(m && m.state === "ok" && m.component === S.active.value.comp ? m.points ?? null : null); }),
      effect(() => { const h = S.hover.value, m = muted.value; if (h || !m) v.mark(v.hov, h ? [h] : [], HOVER, 0.3, 3.4); else v.mark(v.hov, [m], MUTED, 0.1, 1.6); }),
      effect(() => { el.current!.style.cursor = muted.value ? "not-allowed" : ""; }),
      effect(() => { S.cmd.value; muted.value = null; }),
      // a command or a sketch works on the whole history: the marker goes back to the end
      effect(() => { if ((S.cmd.value || S.sketching.value) && S.rollAt.peek()) S.rollAt.value = null; }),
      effect(() => { S.docId.value; S.active.value; if (S.rollAt.peek()) { S.rollAt.value = null; S.override.value = null; } }),
    ];
    function marks() {
      const c = S.cmd.value;
      let l: Sel[] = S.sel.value;
      if (c?.kind === "feature") l = c.spec.params.filter(C.isPick).flatMap((p: any) => (p.type === "profile" && c.values.regions?.length ? regionSel(c) : C.toSel(c.values[p.name], p, c.comp, c.path)));
      else if (c?.kind === "measure") l = c.picks;
      else if (c?.kind === "joint") l = ["a", "b"].flatMap(k => { const x = c.values[k]; if (!x) return []; const base = c.path ?? S.active.value.path, path = x.on ? (base ? base + "/" : "") + x.on : base; const id = x.on?.split("/").pop(), comp = id ? Object.values(S.doc.value!.components).flatMap(q => q.instances).find(i => i.id === id)?.component ?? c.comp : c.comp; return C.toSel(x.ref, { type: "any" }, comp, path); });
      v.mark(v.marks, l, SELECTED, 0.55, 5);
      for (const p of Object.values(S.people.value) as any[]) if (p.remote && p.sel?.length) { const g = new THREE.Group(); v.mark(g, p.sel, p.color ?? "#e8590c", 0.25, 3); v.marks.add(g); }
    }
    const regionSel = (c: any): Sel[] => { const r = S.doc.value?.components[c.comp]?.sketches[c.values.profile]?.regions ?? []; return c.values.regions.flatMap((q: any) => { const i = r.findIndex((x: any) => JSON.stringify(x.loops[0]) === JSON.stringify(q.bounded_by) && Math.hypot(x.point[0] - (q.at?.[0] ?? x.point[0]), x.point[1] - (q.at?.[1] ?? x.point[1])) < 1 + Math.sqrt(x.area)); return i < 0 ? [] : [{ kind: "region", ref: c.values.profile, comp: c.comp, path: c.path, idx: i } as Sel]; }); };
    const redraw = () => { S.opts.value = { ...S.opts.value }; };
    mq.addEventListener("change", redraw);

    // --- pointer
    const dom = el.current!;
    let drag: any = null, last = 0, mid: { t: number; x: number; y: number } | null = null, padTurn = 0;
    const pos = (e: MouseEvent): [number, number] => { const r = dom.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top]; };
    let finishingPart = false;
    const dragRay = (g: any, x: number, y: number) => {
      const r = v.ray(x, y), o = r.origin.clone().applyMatrix4(g.inv), d = r.direction.clone().transformDirection(g.inv);
      return { o: o.toArray(), d: d.toArray() };
    };
    const partArgs = (g: any, ray: any) => ({ doc: g.doc, instance: g.inst, from: g.from, ray, revision: g.revision });
    const currentPart = (g: any) => !g.dead && g.doc === S.docId.value && g.path === S.active.value.path;
    const queuePart = (g: any, x: number, y: number) => {
      // The exact same immutable ray and revision feed preview and commit.
      if (g.request?.x !== x || g.request?.y !== y) g.request = { x, y, ray: dragRay(g, x, y) };
      if (!g.work && g.last?.request !== g.request) {
        g.work = (async () => {
          while (currentPart(g) && g.last?.request !== g.request) {
            const request = g.request;
            const q = await api.tool("instance_drag", { ...partArgs(g, request.ray), preview: true });
            if (!currentPart(g)) return;
            g.last = { request, result: q };
            if ((!g.released || request === g.request) && q.poses) v.poseAssembly(g.path, q.poses);
          }
        })().catch((error: Error) => { g.error = error; }).finally(() => { g.work = null; });
      }
      return g.work;
    };
    const painted = () => new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve())));
    const cancelPointer = () => {
      const g = drag; drag = null;
      if (g?.mode === "orbit") v.endOrbit();
      if (g?.mode === "part") { g.dead = true; v.pose(null); dom.classList.remove("part-dragging"); }
      if (g?.mode === "box") selBox.value = null;
    };
    const cancelDragKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && drag?.mode === "part") { cancelPointer(); e.stopImmediatePropagation(); }
    };
    window.addEventListener("keydown", cancelDragKey, true);
    const down = (e: PointerEvent) => {
      // buttons and fields over the view keep their clicks: capturing the pointer would send the click to the view
      if ((e.target as Element).closest(".pane, .cube, .dimin, .handle, .empty .in, .lesson, .toasts, button, input, select, textarea, a")) return;
      if (finishingPart) return;
      (document.activeElement as HTMLElement)?.blur?.();
      const [x, y] = pos(e);
      drag = { x: e.clientX, y: e.clientY, sx: x, sy: y, b: e.button, moved: false, mode: Keys.dragMode(Keys.mouse.value, e.button, { shift: e.shiftKey, ctrl: e.ctrlKey || e.metaKey, inCommand: !!S.cmd.value }) };
      if (drag.mode === "select") {
        // on a part of the open assembly the drag moves it the way its joints let it, elsewhere it draws a box
        const s = S.doc.value && !S.sketching.value ? v.pick(x, y, C.allowed()) : null, a = S.active.value;
        const inst = s && s.path && s.path !== a.path ? S.comp.value?.instances.find(i => i.id === C.direct(s.path)) : null, hit = s && inst && !inst.fixed ? v.hitPoint(x, y, s.path) : null;
        if (inst && hit) { const inv = v.xfOf(a.path).clone().invert(); drag = { ...drag, mode: "part", inst: inst.id, name: inst.name, doc: S.docId.value, revision: S.doc.value?.rev, path: a.path, from: hit.applyMatrix4(inv).toArray(), inv }; }
        else drag.mode = "box";
      }
      dom.setPointerCapture(e.pointerId);
    };
    const move = (e: PointerEvent) => {
      const [x, y] = pos(e);
      if (drag) {
        const dx = e.clientX - drag.x, dy = e.clientY - drag.y;
        if (!drag.moved && Math.hypot(dx, dy) < 4) return;
        if (!drag.moved) { drag.moved = true; S.hover.value = null; muted.value = null; if (drag.mode === "orbit") v.startOrbit(drag.sx, drag.sy); }
        if (S.sketching.value && drag.b === 0) return;
        if (drag.mode === "box") { selBox.value = [drag.sx, drag.sy, x, y]; return; }
        if (drag.mode === "part") {
          const g = drag;
          if (!dom.classList.contains("part-dragging")) { dom.classList.add("part-dragging"); S.sel.value = []; }
          queuePart(g, x, y);
          return;
        }
        if (drag.mode === "orbit") v.orbit(dx, dy); else if (drag.mode === "pan") v.pan(dx, dy); else if (drag.mode === "zoom") v.zoom(Math.exp(dy * 0.01), drag.sx, drag.sy);
        drag.x = e.clientX; drag.y = e.clientY;
        return;
      }
      if (S.sketching.value || !S.doc.value) return;
      const now = performance.now();
      if (now - last < 24) return;
      last = now;
      if ((e.target as Element).closest(".pane, .cube, .handle")) { S.hover.value = null; muted.value = null; return; }
      const h = v.pick(x, y, C.allowed()), o = S.hover.value;
      if (!(h && o && S.same(h, o)) && h !== o) S.hover.value = h;
      // a field of a dialog takes only some things: what else is under the pointer shows faint
      const m = !h && C.activeFilter() ? v.pick(x, y, k => k !== "body" && k !== "sketch") : null, om = muted.value;
      if (!(m && om && S.same(m, om)) && m !== om) muted.value = m;
    };
    const up = (e: PointerEvent) => {
      const d = drag; drag = null;
      if (d?.mode === "part" && d.moved) {
        dom.classList.remove("part-dragging");
        if (!currentPart(d)) { v.pose(null); return; }
        finishingPart = true;
        d.released = true;
        const [x, y] = pos(e);
        (async () => {
          let saved = false;
          try {
            // Flush the latest pointer position even when mouseup arrived
            // while an older asynchronous preview was in flight.
            await queuePart(d, x, y);
            if (!currentPart(d)) return;
            if (d.error) throw d.error;
            if (!d.last || d.last.request !== d.request) return;
            if (d.last.result.poses) v.poseAssembly(d.path, d.last.result.poses);
            await painted();
            if (!currentPart(d)) return;
            const q = await S.run("instance_drag", { ...partArgs(d, d.last.request.ray), label: `${t("Move")}: ${d.name}` });
            if (q && currentPart(d)) { v.handoffPose(d.doc, q.committed_revision); saved = true; await S.refresh(); }
          } catch (e: any) { S.toast(e.message, "error"); }
          finally {
            d.dead = true; finishingPart = false;
            if (!saved) v.pose(null);
          }
        })();
        return;
      }
      if (d?.mode === "orbit") v.endOrbit();
      // middle button twice in the same place: the model there comes to the middle of the view
      if (d && d.b === 1 && !d.moved) {
        const [x, y] = pos(e), now = performance.now();
        if (mid && now - mid.t < 400 && Math.hypot(x - mid.x, y - mid.y) < 6) { mid = null; v.centerAt(x, y); } else mid = { t: now, x, y };
        return;
      }
      if (d?.mode === "box" && d.moved) {
        const b = selBox.value; selBox.value = null;
        if (b && S.doc.value) {
          // what shows inside the box: picks on a grid of at most 30 x 30 points
          const [x0, x1, y0, y1] = [Math.min(b[0], b[2]), Math.max(b[0], b[2]), Math.min(b[1], b[3]), Math.max(b[1], b[3])];
          const step = Math.max(6, (x1 - x0) / 30, (y1 - y0) / 30);
          let got: Sel[] = [];
          for (let y = y0 + step / 2; y < y1; y += step) for (let x = x0 + step / 2; x < x1; x += step) { const q = v.pick(x, y, C.allowed()); if (q && !got.some(o => S.same(o, q))) got.push(q); }
          // as in Onshape: dragged to the right selects what lies wholly inside, to the left whatever the box touches
          if (b[2] >= b[0]) got = got.filter(q => v.insideBox(q, x0, y0, x1, y1));
          const keep = e.shiftKey || e.ctrlKey || e.metaKey ? S.sel.value : [];
          S.sel.value = [...keep, ...got.filter(q => !keep.some(o => S.same(o, q)))];
          // a left drag that caught nothing was most likely meant to turn the view: say how, twice at most
          const shown = Number(localStorage.getItem("navhint") ?? 0);
          if (!got.length && !keep.length && shown < 2) { localStorage.setItem("navhint", String(shown + 1)); S.toast(t(Keys.navHint(Keys.mouse.value))); }
        }
        return;
      }
      if (!d || d.moved || S.sketching.value) return;
      const [x, y] = pos(e), s = S.doc.value ? v.pick(x, y, C.allowed()) : null;
      if (d.b === 2) { context(e, s); return; }
      if (d.b !== 0) return;
      // Alt+click: everything under the pointer, hidden faces too, to choose from
      if (e.altKey && S.doc.value) {
        const l = v.pickAll(x, y, C.allowed());
        if (l.length > 1) {
          S.menu.value = { x: e.clientX, y: e.clientY, items: l.slice(0, 14).map(q => ({ label: `${t(q.kind === "face" ? "Face" : q.kind === "edge" ? "Edge" : q.kind === "vertex" ? "Point" : q.kind === "body" ? "Body" : q.kind)} ${q.kind === "body" ? (q.info?.name ?? q.ref) : q.ref}`, icon: q.kind === "body" ? "bodies" : q.kind === "edge" ? "fillet" : "sketch", run: () => { if (!C.commandPick(q, x, y)) S.sel.value = e.shiftKey ? [...S.sel.value, q] : [q]; }, hover: q })) };
          return;
        }
      }
      if (C.commandPick(s, x, y)) return;
      if (!s) { if (!e.shiftKey) S.sel.value = []; return; }
      const a = S.active.value;
      // outside of the active component a click selects the part, a second one goes into it
      const q: Sel = s.path !== a.path && s.path ? partOf(s) : s;
      const on = S.sel.value.some(z => S.same(z, q));
      S.sel.value = e.shiftKey || e.metaKey ? (on ? S.sel.value.filter(z => !S.same(z, q)) : [...S.sel.value, q]) : [q];
      clickAt.value = { x, y, selection: S.sel.value };
    };
    const partOf = (s: Sel): Sel => { const i = C.direct(s.path), base = S.active.value.path, path = (base && s.path.startsWith(base) ? base + "/" : "") + i, inst = Object.values(S.doc.value!.components).flatMap(c => c.instances).find(z => z.id === i); return { kind: "instance", ref: i, comp: inst?.component ?? s.comp, path }; };
    const dbl = (e: MouseEvent) => {
      if ((e.target as Element).closest(".pane, .cube, .sk, .handle") || S.cmd.value || S.sketching.value) return;
      const [x, y] = pos(e), s = v.pick(x, y, k => k !== "region");
      if (!s) { v.fit(); return; }
      if (s.path !== S.active.value.path) C.activate(s.comp, s.path);
      else if (s.kind === "sketch_ent") C.editSketch(s.ref.split(".")[0]);
      else if (s.kind === "face") { const id = s.ref.split(/[.(]/)[0], f = S.comp.value?.features.find(f => f.id === id); if (f && f.type !== "import") C.startFeature(f.type, f); }
    };
    const context = (e: MouseEvent, s: Sel | null) => {
      const items: any[] = [];
      if (S.cmd.value) items.push({ label: t("OK"), icon: "finish", run: C.accept }, { label: t("Cancel"), icon: "close", run: C.endCommand });
      else {
        // a part outside the one being edited is chosen whole, as a left click would
        if (s && !S.sel.value.some(z => S.same(z, s))) { const q = s.path !== S.active.value.path && s.path ? partOf(s) : s; if (!S.sel.value.some(z => S.same(z, q))) S.sel.value = [q]; }
        const q = S.sel.value[0];
        items.push(...selActions(q), ...menuOnly(q));
        if (items.length) items.push({ hr: true });
        items.push({ label: t("Measure"), icon: "measure", run: C.startMeasure }, { label: t("Fit view"), icon: "fit", run: () => v.fit() }, { label: t("Show all"), icon: "eye", run: () => (S.hiddenItems.value = {}) });
      }
      S.menu.value = { x: e.clientX, y: e.clientY, items };
    };
    const wheel = (e: WheelEvent) => {
      if ((e.target as Element).closest(".pane")) return;
      e.preventDefault();
      const [x, y] = pos(e);
      // two fingers on a trackpad move, pinch and mouse wheels zoom
      const pad = !e.ctrlKey && e.deltaMode === 0 && (e.deltaX !== 0 || !Number.isInteger(e.deltaY) || Math.abs(e.deltaY) < 40);
      if (e.ctrlKey) v.zoom(Math.exp(e.deltaY * 0.011), x, y);
      else if (pad) {
        if ((e.shiftKey || e.altKey) !== Keys.padOrbit.value) {
          // a turn with two fingers lasts until they rest for a moment; it turns about the model under the pointer
          if (!padTurn) v.startOrbit(x, y);
          clearTimeout(padTurn); padTurn = setTimeout(() => { padTurn = 0; v.endOrbit(); }, 300) as any;
          v.orbit(-e.deltaX, -e.deltaY);
        } else v.pan(-e.deltaX, -e.deltaY);
      }
      else v.zoom(Math.exp(Math.sign(e.deltaY) * Math.min(Math.abs(e.deltaY) * 0.0022, 0.3)), x, y);
    };
    let g0 = 1;
    const gs = (e: any) => { e.preventDefault(); g0 = 1; }, gc = (e: any) => { e.preventDefault(); const [x, y] = pos(e); v.zoom(g0 / e.scale, x, y); g0 = e.scale; };
    const stop = (e: Event) => e.preventDefault();
    dom.addEventListener("pointerdown", down); dom.addEventListener("pointermove", move); dom.addEventListener("pointerup", up); dom.addEventListener("pointercancel", cancelPointer); dom.addEventListener("dblclick", dbl); dom.addEventListener("wheel", wheel, { passive: false }); dom.addEventListener("contextmenu", stop);
    dom.addEventListener("gesturestart", gs as any); dom.addEventListener("gesturechange", gc as any);
    return () => { cancelPointer(); window.removeEventListener("keydown", cancelDragKey, true); stops.forEach(f => f()); };
  }, []);
  const h = C.hint.value;
  return (
    <div class="view" ref={el}>
      <div class="gl" ref={gl} />
      {S.home.value && S.doc.value ? <P.Welcome over /> : null}
      {S.doc.value ? <>
        {S.sketching.value && C.vp.value && <SketchLayer key={S.sketching.value.id} />}
        <Handle /><MoveTool />
        <P.WorkspaceSidebar key={S.doc.value.id} /><P.Cube /><P.Nav /><P.CommandPanel /><P.JointPanel /><P.StudyPanel /><P.MotionPanel /><Studio.PhotoPanel /><Studio.AnimPanel /><P.SectionPanel /><P.Timeline /><CtxBar /><LinkedBar />
        {h && <div class="pane hint">{h}</div>}
        {selBox.value && <div class={"selbox" + (selBox.value[2] < selBox.value[0] ? " cross" : "")} style={{ left: Math.min(selBox.value[0], selBox.value[2]) + "px", top: Math.min(selBox.value[1], selBox.value[3]) + "px", width: Math.abs(selBox.value[2] - selBox.value[0]) + "px", height: Math.abs(selBox.value[3] - selBox.value[1]) + "px" }} />}
      </> : S.app.value && !S.docId.value ? <P.Welcome /> : null}
      <P.Toasts /><P.Knocks /><LessonPane />
    </div>
  );
}

/** Arrow that pulls the main distance of the running feature. */
function Handle() {
  camTick.value;
  const h = C.handle(), v = C.vp.value, st = useRef<any>(null), typing = useSignal<string | null>(null);
  if (!h || !v) return null;
  const xf = v.xfOf(S.active.value.path), o = vec(h.o).applyMatrix4(xf), d = vec(h.d).transformDirection(xf);
  const sc = h.scale ?? 1, len = h.value * h.sign * sc, tip = o.clone().addScaledVector(d, len), a = v.project(o), b = v.project(tip), q = v.project(tip.clone().addScaledVector(d, v.scale * 34 * Math.sign(len || 1)));
  const ang = (Math.atan2(q[1] - b[1], q[0] - b[0]) * 180) / Math.PI, flat = Math.hypot(q[0] - b[0], q[1] - b[1]) < 5;
  if (flat) return null;
  const move = (e: PointerEvent) => {
    if (!st.current) return;
    e.stopPropagation();
    const r = v.el.getBoundingClientRect(), s = v.onAxis(o.toArray() as V3, d.toArray() as V3, e.clientX - r.left, e.clientY - r.top);
    const step = e.altKey ? 0.1 : v.half > 400 ? 5 : v.half > 40 ? 1 : 0.5, k = Math.round(((s - st.current.off) * h.sign) / sc / step) * step;
    if (Math.abs(k) > 1e-6 && (k > 0 || !/^(d|r)$/.test(h.param) || S.cmd.value.type === "offset_face")) C.change({ [h.param]: +(S.cmd.value.values.extent === "symmetric" ? 2 * k : k).toFixed(3) });
  };
  // the value next to the arrow: double-click to type it, expressions and parameters work
  // in the document's units: a bare number typed here means them too
  const dim: U.Dim = /angle|taper/.test(h.param) ? "angle" : "length";
  const cur = S.cmd.value?.values?.[h.param], shown = typeof cur === "string" ? U.shown(cur, dim) : U.fmt(+h.value, dim);
  const put = (x: string) => { typing.value = null; const v = U.typed(x, dim); if (v != null) C.change({ [h.param]: v }); };
  const at = [(b[0] + q[0]) / 2 + 14, (b[1] + q[1]) / 2 - 10];
  return (
    <>
    {typing.value == null
      ? <div class="dimval handle" style={{ left: at[0] + "px", top: at[1] + "px" }} title={t("Double-click to edit")} onPointerDown={e => e.stopPropagation()} onDblClick={e => { e.stopPropagation(); typing.value = typeof cur === "string" ? cur : String(+U.toUnit(+h.value, dim).toFixed(U.decimals())); }}>{shown}</div>
      : <input class="dimin" list="params" style={{ left: at[0] + "px", top: at[1] + "px" }} value={typing.value} ref={x => { if (x && document.activeElement !== x) { x.focus(); x.select(); } }} onInput={e => (typing.value = e.currentTarget.value)} onKeyDown={e => { e.stopPropagation(); if (e.key === "Enter") put(typing.value ?? ""); if (e.key === "Escape") typing.value = null; }} onBlur={() => (typing.value = null)} />}
    <svg class="ov">
      <path d={`M${a}L${b}`} stroke="var(--accent)" stroke-width="1.5" stroke-dasharray="4 3" />
      <g class="handle" transform={`translate(${b[0]} ${b[1]}) rotate(${ang})`} style={{ pointerEvents: "auto", cursor: "grab" }}
        onPointerDown={e => { e.stopPropagation(); (e.currentTarget as Element).setPointerCapture(e.pointerId); const r = v.el.getBoundingClientRect(); st.current = { off: v.onAxis(o.toArray() as V3, d.toArray() as V3, e.clientX - r.left, e.clientY - r.top) - len }; }}
        onPointerMove={move} onPointerUp={e => { e.stopPropagation(); st.current = null; }}>
        <rect x="-6" y="-14" width="52" height="28" fill="transparent" /><path d="M4 0H24" stroke="var(--accent)" stroke-width="5" stroke-linecap="round" /><path d="M22 -9L40 0L22 9z" fill="var(--accent)" />
      </g>
    </svg>
    </>
  );
}

/** Three arrows and three rings that move an instance of the assembly. */
function MoveTool() {
  camTick.value;
  const c = S.cmd.value, v = C.vp.value, st = useRef<any>(null);
  if (c?.kind !== "move" || !v) return null;
  const par = S.comp.value, i = par?.instances.find(x => x.id === c.inst);
  if (!i) return null;
  const xf = v.xfOf(S.active.value.path), at = (st.current?.at ?? i.at) as V3, o = vec(at).applyMatrix4(xf), L = v.scale * 78;
  const ax: [V3, string][] = [[[1, 0, 0], "#d9443f"], [[0, 1, 0], "#3e9b57"], [[0, 0, 1], "#2f6fd6"]], O = v.project(o);
  const start = (e: PointerEvent, k: number, rot: boolean) => {
    e.stopPropagation(); (e.currentTarget as Element).setPointerCapture(e.pointerId);
    const r = v.el.getBoundingClientRect(), d = vec(ax[k][0]).transformDirection(xf), x = e.clientX - r.left, y = e.clientY - r.top;
    st.current = { k, rot, at0: [...i.at], rot0: [...i.rot], at: [...i.at], s0: v.onAxis(o.toArray() as V3, d.toArray() as V3, x, y), a0: Math.atan2(y - O[1], x - O[0]), o: o.toArray(), O, d: d.toArray(), face: d.dot(new THREE.Vector3(0, 0, 1).applyQuaternion(v.q)) };
  };
  const move = (e: PointerEvent) => {
    const s = st.current;
    if (!s) return;
    e.stopPropagation();
    const r = v.el.getBoundingClientRect(), x = e.clientX - r.left, y = e.clientY - r.top, label = `${t("Move")}: ${i.name}`;
    let a: any;
    if (!s.rot) { const step = e.altKey ? 0.1 : 1, n = Math.round((v.onAxis(s.o, s.d, x, y) - s.s0) / step) * step; s.at = s.at0.map((q: number, j: number) => q + ax[s.k][0][j] * n); a = { at: s.at, rot: s.rot0 }; }
    else {
      const step = e.altKey ? 1 : 15, g = Math.round(((-(Math.atan2(y - s.O[1], x - s.O[0]) - s.a0) * (s.face < 0 ? -1 : 1) * 180) / Math.PI) / step) * step;
      const E = (q: number[]) => new THREE.Quaternion().setFromEuler(new THREE.Euler(...(q.map(z => (z * Math.PI) / 180) as [number, number, number]), "ZYX"));
      const q = new THREE.Quaternion().setFromAxisAngle(vec(ax[s.k][0]), (g * Math.PI) / 180).multiply(E(s.rot0)), u = new THREE.Euler().setFromQuaternion(q, "ZYX");
      a = { at: s.at0, rot: [u.x, u.y, u.z].map(z => +((z * 180) / Math.PI).toFixed(4)) };
    }
    s.next = { instance: i.id, label, ...a };
    if (s.on) return;
    s.on = true;
    (async () => { while (s.next) { const n = s.next; s.next = null; await S.run("instance_edit", n, true); } s.on = false; })();
  };
  const end = (e: PointerEvent) => { e.stopPropagation(); st.current = null; camTick.value++; };
  return (
    <svg class="ov">
      {ax.map(([d, col], k) => { const p = v.project(o.clone().addScaledVector(vec(d).transformDirection(xf), L)); if (Math.hypot(p[0] - O[0], p[1] - O[1]) < 12) return null; return <g class="handle" style={{ pointerEvents: "auto", cursor: "grab" }} onPointerDown={e => start(e, k, false)} onPointerMove={move} onPointerUp={end}><path d={`M${O}L${p}`} stroke="transparent" stroke-width="16" /><path d={`M${O}L${p}`} stroke={col} stroke-width="4" stroke-linecap="round" /><circle cx={p[0]} cy={p[1]} r="7" fill={col} /></g>; })}
      {ax.map(([d, col], k) => { const u = vec(ax[(k + 1) % 3][0]).transformDirection(xf), w = vec(ax[(k + 2) % 3][0]).transformDirection(xf); const pts = Array.from({ length: 13 }, (_, n) => v.project(o.clone().addScaledVector(u, L * 0.62 * Math.cos((n / 24) * Math.PI)).addScaledVector(w, L * 0.62 * Math.sin((n / 24) * Math.PI)))); void d; return <g class="handle" style={{ pointerEvents: "auto", cursor: "grab" }} onPointerDown={e => start(e, k, true)} onPointerMove={move} onPointerUp={end}><path d={"M" + pts.join("L")} stroke="transparent" stroke-width="14" fill="none" /><path d={"M" + pts.join("L")} stroke={col} stroke-opacity=".65" stroke-width="3" fill="none" /></g>; })}
    </svg>
  );
}

/** What can be done with a selection: the context menu and the bar next to the selection show the same. */
function selActions(q: Sel | undefined): any[] {
  if (!q) return [];
  const go = (f: string) => ({ label: t(S.app.value.feature_types.find((x: any) => x.type === f)?.label ?? f), icon: f, run: () => C.startFeature(f) });
  if (q.kind === "face") return [{ label: t("Sketch"), icon: "sketch", run: C.startSketch }, go("extrude"), go("offset_face"), go("hole"), go("shell"), go("delete_face")];
  if (q.kind === "edge") return [go("fillet"), go("chamfer")];
  if (q.kind === "body") return [go("move"), go("mirror"), go("pattern_linear"), go("combine")];
  if (q.kind === "sketch" || q.kind === "sketch_ent") { const sk = () => { S.sel.value = [{ ...q, kind: "sketch", ref: q.ref.split(".")[0] }]; }; return [{ label: t("Edit Sketch"), icon: "sketch", run: () => C.editSketch(q.ref.split(".")[0]) }, { label: t("Extrude"), icon: "extrude", run: () => { sk(); C.startFeature("extrude"); } }, { label: t("Revolve"), icon: "revolve", run: () => { sk(); C.startFeature("revolve"); } }]; }
  if (q.kind === "instance") return [{ label: t("Activate"), icon: "sketch", run: () => C.activate(q.comp, q.path) }, { label: t("Move"), icon: "move", run: C.startMove }, { label: t("Joint"), icon: "joint", run: () => C.startJoint() }, { label: t("Hide"), icon: "eyeoff", run: () => S.run("instance_edit", { instance: q.ref, hidden: true }) }, { label: t("Delete"), icon: "close", run: S.removeSelected }];
  return [];
}
/** What the right-click menu offers besides the commands of the bar next to the selection: colour, parts. */
function menuOnly(q: Sel | undefined): any[] {
  const d = S.doc.value;
  if (!q || !d) return [];
  const c = d.components[q.comp];
  if (!c) return [];
  if (q.kind === "instance") {
    const l = c.link;
    return [
      { label: t("Colour"), icon: "shade", run: () => S.pickColor(c.color || c.bodies[0]?.color, v => S.run("component_edit", { component: c.id, color: v })) },
      l ? { label: t("Open part"), icon: "doc", run: () => S.openLinked(l) } : { label: t("Open as separate part"), icon: "box", run: () => S.separate(c.id) },
    ];
  }
  const b = q.kind === "body" ? q.ref : q.kind === "face" || q.kind === "edge" || q.kind === "vertex" ? q.body : undefined, body = b ? c.bodies.find(x => x.id === b) : undefined;
  if (!body) return [];
  return [
    { label: t("Colour"), icon: "shade", run: () => S.pickColor(body.color, v => S.run("component_edit", { component: c.id, bodies: { [body.id]: { color: v } } })) },
    ...(!c.link && !body.reference && q.path === S.active.value.path ? [{ label: t("Move to new part"), icon: "component", run: () => S.splitBodies(c.id, q.kind === "body" ? S.sel.value.filter(s => s.kind === "body" && s.comp === c.id && s.path === q.path).map(s => s.ref) : [body.id]) }] : []),
  ];
}
/** A part that lives in a file of its own, opened in place: it is changed in its own tab (decisions/0065). */
function LinkedBar() {
  const c = S.comp.value, l = c?.link;
  if (!c || !l || !S.active.value.path || S.sketching.value) return null;
  return <div class="pane linkbar"><Icon n="doc" size={15} /><span>{t("This part is a file of its own: change it in its tab, the assembly follows")}</span><button class="btn" onClick={() => S.openLinked(l)}>{t("Open part")}</button></div>;
}
const clickAt = signal<{ x: number; y: number; selection: Sel[] } | null>(null);
/** Next to what was clicked: the few commands that fit it, so that the toolbar is rarely needed. */
function CtxBar() {
  const s = S.sel.value, hit = clickAt.value, el = useRef<HTMLDivElement>(null);
  if (hit?.selection !== s || !s.length || S.cmd.value || S.sketching.value || S.dialog.value || S.menu.value || !S.opts.value.ctxbar) return null;
  const kinds = new Set(s.map(x => x.kind)), l = kinds.size === 1 ? selActions(s[0]) : [];
  if (!l.length) return null;
  const { x, y } = hit, w = l.length * 34 + 8;
  const left = Math.max(8, Math.min(x + 14, (el.current?.parentElement?.clientWidth ?? 9999) - w - 8)), top = Math.max(8, y + 18);
  return <div class="pane ctxbar" ref={el} style={{ left: left + "px", top: top + "px" }}>{l.map(a => <button class="ib" title={a.label} aria-label={a.label} onClick={a.run}><Icon n={a.icon} size={19} /></button>)}</div>;
}

function App() {
  useEffect(() => {
    S.start();
    const key = (e: KeyboardEvent) => {
      if ((e.target as HTMLElement).matches?.("input, textarea, select")) return;
      const m = e.metaKey || e.ctrlKey, k = e.key.toLowerCase();
      const run = (f: () => void) => { e.preventDefault(); f(); };
      if (m && k === "z") return run(() => S.undo(e.shiftKey));
      if (m && k === "y") return run(() => S.undo(true));
      if (m && k === "s") return run(() => (S.doc.value?.file && !e.shiftKey ? S.run("doc_save").then(r => r && S.toast(r.file)) : S.saveAs()));
      if (m && k === "o") return run(S.openDoc);
      if (m && k === "n") return run(S.newDoc);
      if (m && k === "k") return run(() => (S.panel.value = "palette"));
      // ⌘1 ⌘2 ... the open documents in the order of their tabs, ⌘0 the start page
      if (m && !e.shiftKey && !e.altKey && /^[0-9]$/.test(e.key)) return run(() => { if (e.key === "0") S.home.value = true; else { const x = S.docs.value[+e.key - 1]; if (x) S.show(x.id); } });
      if (k === "escape" && S.dialog.value) return run(() => (S.dialog.value = null));
      if (m || !S.doc.value || S.dialog.value) return;
      if (k === "escape") { if (S.menu.value) S.menu.value = null; else if (S.cmd.value) C.endCommand(); else if (S.sel.value.length) S.sel.value = []; else if (S.active.value.path) C.activate("root", ""); return; }
      if (k === "enter" && S.cmd.value) return run(C.accept);
      if ((k === "delete" || k === "backspace") && !S.cmd.value && !S.sketching.value) return run(S.removeSelected);
      if (k === "f6") return run(() => C.vp.value!.fit());
      if (k === "?" && !S.cmd.value) return run(() => (S.dialog.value = { kind: "keys" }));
      const p = Keys.pressed(e);
      if (!p) return;
      const tb = P.toolbar(), l = P.flat((S.sketching.value ? ["Sketch"] : P.TABS).flatMap(q => tb[q].flatMap(g => g[1]))).find(a => a.key === p);
      if (!l && p === "s" && !S.cmd.value) return run(() => (S.panel.value = "palette"));
      if (!l && p === "n") return run(C.lookNormal);
      if (l && !S.cmd.value) run(l.run);
    };
    addEventListener("keydown", key);
    // the native menu and the Finder talk to the window through these
    (window as any).__menu = (id: string) => ({ new: S.newDoc, open: S.openDoc, save: () => (S.doc.value?.file ? S.run("doc_save") : S.saveAs()), save_as: S.saveAs, import: S.importInto, export: () => (S.dialog.value = { kind: "export" }), undo: () => S.undo(), redo: () => S.undo(true), settings: () => (S.dialog.value = { kind: "settings" }), agents: () => (S.dialog.value = { kind: "agents" }), share: () => (S.dialog.value = { kind: "share" }), fit: () => C.vp.value?.fit(), palette: () => (S.panel.value = "palette") }[id] as any)?.();
    (window as any).__open = (p: string) => S.openPath(p);
    api.native("ready");
    return () => removeEventListener("keydown", key);
  }, []);
  return (
    <div class="main">
      <P.TopBar /><P.Toolbar /><Canvas />
      <P.Dialogs /><P.Menu /><P.ColourPop /><P.Palette /><ToolHelpCard />
      <datalist id="params">{(S.doc.value?.params ?? []).map(p => <option value={p.name} />)}</datalist>
    </div>
  );
}
void Icon;
(window as any).__tenon = { S, C, Keys, Lesson, toolHelpCoverage: P.toolHelpCoverage };
effect(() => {
  const k = S.explode.value, ev = S.explodeView.value, v = C.vp.value;
  const e = ev && S.doc.value?.explodes?.find(x => x.name === ev.name);
  if (e) v?.explodeBy(explodeOffsets(e.steps, ev!.t)); else v?.explode(k);
});
render(<App />, document.getElementById("app")!);
