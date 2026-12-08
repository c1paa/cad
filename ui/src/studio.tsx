// The render tab: a photo-real picture of the view that cleans up while you look, and animations of the design (the
// camera flying round, the parts coming apart, a motion study playing) that play here and are written out as video.
import { signal } from "@preact/signals";
import * as THREE from "three";
import { RectAreaLightUniformsLib } from "three/examples/jsm/lights/RectAreaLightUniformsLib.js";
import * as api from "./api";
import * as C from "./commands";
import { Icon } from "./icons";
import { lang } from "./i18n";
import * as S from "./store";
import type { Viewport } from "./viewport";
import { ENVS, Env, Tracer, cameraOf, sceneOf } from "./render";
import { Anim, Key, State, keyOf, motionAt, preset, quatOf, sample } from "./anim";
import { Recorder, canEncode } from "./mp4";
import { explodeOffsets } from "./explode";

const ru = () => lang.value === "ru";
const ENV_RU: Record<Env, string> = { studio: "Студия", daylight: "День", dark: "Тёмная", sunset: "Закат" };
const ENV_EN: Record<Env, string> = { studio: "Studio", daylight: "Daylight", dark: "Dark", sunset: "Sunset" };
const SIZES: [string, number, number][] = [["window", 0, 0], ["1280×720", 1280, 720], ["1920×1080", 1920, 1080], ["1080×1080", 1080, 1080], ["3840×2160", 3840, 2160]];
const sizeOf = (k: string, vp: Viewport): [number, number] => { const s = SIZES.find(x => x[0] === k); return s && s[1] ? [s[1], s[2]] : [Math.round(vp.w), Math.round(vp.h)]; };

// ---------------------------------------------------------------- photo render
/** the render shown over the view: its environment, floor, size and how many samples to take */
export const photo = signal<null | { env: Env; floor: boolean; size: string; target: number; samples: number; busy?: string }>(null);
let tr: Tracer | null = null, raf = 0, seenBuilt = -1, seenCam = "", seenKey = "";

export function togglePhoto() {
  if (photo.value) return stopPhoto();
  anim.value = null;
  photo.value = { env: "studio", floor: true, size: "window", target: 256, samples: 0 };
  loop();
}
function stopPhoto() {
  cancelAnimationFrame(raf); photo.value = null;
  tr?.dispose(); tr = null; seenBuilt = -1; seenKey = "";
}
const camKey = (vp: Viewport) => [vp.q.x, vp.q.y, vp.q.z, vp.q.w, vp.target.x, vp.target.y, vp.target.z, vp.half].map(x => x.toFixed(5)).join();
function loop() {
  cancelAnimationFrame(raf);
  const p = photo.value, vp = C.vp.value, d = S.doc.value;
  if (!p || !vp || !d) return;
  try {
    if (!tr) { tr = new Tracer(); tr.canvas.className = "photo"; vp.el.appendChild(tr.canvas); }
    const [w, h] = sizeOf(p.size, vp), key = `${p.env}|${p.floor}|${w}x${h}`;
    if (vp.built !== seenBuilt || key !== seenKey) {
      tr.size(w, h);
      tr.set(sceneOf(vp, d, p.env, p.floor), cameraOf(vp, w / h));
      seenBuilt = vp.built; seenKey = key; seenCam = camKey(vp);
    } else if (camKey(vp) !== seenCam) { tr.view(cameraOf(vp, w / h)); seenCam = camKey(vp); }
    if (tr.samples < p.target) { tr.sample(); photo.value = { ...p, samples: Math.floor(tr.samples) }; }
  } catch (e: any) {
    S.toast(String(e?.message ?? e), "error"); stopPhoto(); return;
  }
  raf = requestAnimationFrame(loop);
}
async function savePhoto() {
  const p = photo.value; if (!p || !tr) return;
  const name = (S.doc.value?.name ?? "render").replace(/[\\/:*?"<>|]/g, "_");
  const path = await api.pickSave(ru() ? "Сохранить картинку" : "Save picture", name + ".png", ["png"]);
  if (!path) return;
  const r = await S.run("media_save", { path, data: tr.png() });
  if (r) S.toast((ru() ? "Сохранено: " : "Saved: ") + r.file, "info");
}

export function PhotoPanel() {
  const p = photo.value;
  if (!p) return null;
  const set = (x: any) => { photo.value = { ...photo.value!, ...x }; loop(); };
  const R = ru(), pct = Math.min(100, Math.round((p.samples / p.target) * 100));
  return (
    <div class="pane dlg" style={{ width: "260px" }}><div class="hd"><Icon n="render" size={17} />{R ? "Фоторендер" : "Photo render"}<span class="sp" /><button class="ib" style={{ width: "22px", height: "22px" }} aria-label={R ? "Закрыть" : "Close"} onClick={stopPhoto}><Icon n="close" size={13} /></button></div><div class="body">
      <div class="row"><span class="grow">{R ? "Освещение" : "Lighting"}</span><select value={p.env} onChange={e => set({ env: e.currentTarget.value })}>{ENVS.map(k => <option value={k}>{R ? ENV_RU[k] : ENV_EN[k]}</option>)}</select></div>
      <div class="row"><span class="grow">{R ? "Размер" : "Size"}</span><select value={p.size} onChange={e => set({ size: e.currentTarget.value })}>{SIZES.map(([k]) => <option value={k}>{k === "window" ? (R ? "как окно" : "as the window") : k}</option>)}</select></div>
      <div class="row"><span class="grow">{R ? "Качество" : "Quality"}</span><select value={p.target} onChange={e => set({ target: +e.currentTarget.value })}>{[[64, R ? "черновое" : "draft"], [256, R ? "хорошее" : "good"], [1024, R ? "лучшее" : "best"]].map(([v, l]) => <option value={v}>{l}</option>)}</select></div>
      <label class="row"><input type="checkbox" checked={p.floor} onChange={e => set({ floor: e.currentTarget.checked })} /><span class="grow">{R ? "Пол с тенями" : "Floor with shadows"}</span></label>
      <div class="meter"><div style={{ width: pct + "%" }} /></div>
      <p style={{ margin: 0, color: "var(--dim)", fontSize: "11px" }}>{R ? `Проходов ${p.samples} из ${p.target}. Вид можно вращать — картинка начнётся заново.` : `${p.samples} of ${p.target} samples. Turn the view and it starts over.`}</p>
      <button class="btn pri" onClick={savePhoto}><Icon n="save" size={15} />{R ? "Сохранить PNG" : "Save PNG"}</button>
    </div></div>
  );
}

// ---------------------------------------------------------------- animation
/** the animation being made or played: its keys, where the playhead is, the key picked */
export const anim = signal<null | { a: Anim; t: number; play: boolean; pick: number; rec?: string; dirty?: boolean }>(null);
let playRaf = 0, motionFrames: { name: string; frames: Record<string, number[]>[] } | null = null, stopRec = false;

export function openAnim(kind?: "turntable" | "explode" | "motion") {
  if (photo.value) stopPhoto();
  const d = S.doc.value; if (!d) return;
  const kept = (d as any).animations as Anim[] | undefined;
  let a: Anim;
  if (kind) a = { name: newName(kind), seconds: kind === "turntable" ? 8 : 6, keys: preset(kind, kind === "turntable" ? 8 : 6), motion: d.motions?.[0]?.name ?? null };
  else if (kept?.length) a = structuredClone(kept[0]);
  else a = { name: newName("turntable"), seconds: 8, keys: preset("turntable", 8), motion: d.motions?.[0]?.name ?? null };
  if (kind === "motion" && !d.motions?.length) { S.toast(R("Сначала сохраните исследование движения (Сборка → Движение)", "Keep a motion study first (Assemble → Motion Study)"), "error"); return; }
  if (kind === "explode" && !hasParts()) { S.toast(R("Разносить можно сборку из двух и более деталей", "Only an assembly of two or more parts comes apart"), "error"); return; }
  anim.value = { a, t: 0, play: false, pick: -1, dirty: !!kind };
  show(0);
}
const R = (r: string, e: string) => (ru() ? r : e);
function newName(kind: string) {
  const base = kind === "turntable" ? R("Облёт", "Turntable") : kind === "explode" ? R("Разнесение", "Take apart") : R("Движение", "Motion");
  const l: Anim[] = (S.doc.value as any)?.animations ?? [];
  let n = base, i = 2; while (l.some(x => x.name === n)) n = `${base} ${i++}`;
  return n;
}
const hasParts = () => (S.doc.value?.components[S.active.value.comp]?.instances.length ?? 0) > 1;
export function closeAnim() {
  cancelAnimationFrame(playRaf); stopRec = true; anim.value = null;
  const vp = C.vp.value; if (vp) { vp.pose(null); vp.explode(S.explode.value); vp.invalidate(); }
}

async function framesFor(a: Anim) {
  if (!a.motion || !a.keys.some(k => k.motion != null)) return null;
  if (motionFrames?.name === a.motion) return motionFrames.frames;
  const r = await S.run("motion", { name: a.motion, frames: true }, true);
  motionFrames = r?.frames ? { name: a.motion, frames: r.frames } : null;
  return motionFrames?.frames ?? null;
}
/** Puts the view where the animation is at state s. */
function apply(vp: Viewport, a: Anim, s: State, frames: Record<string, number[]>[] | null) {
  const q = quatOf(s.yaw, s.pitch);
  vp.anim = null; vp.q.copy(q);
  const b = vp.box.isEmpty() ? new THREE.Box3(new THREE.Vector3(-40, -40, -10), new THREE.Vector3(40, 40, 30)) : vp.box;
  if (s.target) vp.target.set(s.target[0], s.target[1], s.target[2]); else b.getCenter(vp.target);
  // a fitted view leaves room for the parts taken apart
  vp.half = s.size ? s.size / 2 : vp.halfFor(b, q, false) * (1 + Math.min(1.5, (s.explode ?? 0) * 0.6));
  if (frames && s.motion != null) vp.pose(motionAt(frames, s.motion)); else if (vp.posed) vp.pose(null);
  const ev = a.explode_view && S.doc.value?.explodes?.find(x => x.name === a.explode_view);
  if (ev && s.step != null) vp.explodeBy(explodeOffsets(ev.steps, s.step)); else vp.explode(s.explode ?? 0);
  vp.invalidate();
}
async function show(t: number) {
  const st = anim.value, vp = C.vp.value; if (!st || !vp) return;
  apply(vp, st.a, sample(st.a, t), await framesFor(st.a));
}
function setA(x: Partial<NonNullable<typeof anim.value>>) { if (anim.value) anim.value = { ...anim.value, ...x }; }
function edit(f: (a: Anim) => void) { const st = anim.value; if (!st) return; const a = structuredClone(st.a); f(a); a.keys.sort((x, y) => x.t - y.t); anim.value = { ...st, a, dirty: true }; show(st.t); }

function play() {
  const st = anim.value; if (!st) return;
  if (st.play) { setA({ play: false }); return; }
  let last = performance.now(), t = st.t >= st.a.seconds - 1e-3 ? 0 : st.t;
  setA({ play: true });
  const go = async (now: number) => {
    const m = anim.value; if (!m?.play) return;
    t += (now - last) / 1000; last = now;
    if (t >= m.a.seconds) { t = m.a.seconds; anim.value = { ...m, t, play: false }; await show(t); return; }
    anim.value = { ...m, t }; await show(t);
    playRaf = requestAnimationFrame(go);
  };
  playRaf = requestAnimationFrame(go);
}

async function keep() {
  const st = anim.value; if (!st) return;
  const n = await S.ask(R("Имя", "Name"), st.a.name, R("Сохранить анимацию", "Keep the animation"));
  if (!n) return;
  const a = st.a;
  const r = await S.run("animation", { name: n, seconds: a.seconds, keys: a.keys.map(k => ({ ...k })), ...(a.motion ? { motion: a.motion } : {}), ...(a.explode_view ? { explode_view: a.explode_view } : {}), component: S.active.value.comp });
  if (r) setA({ a: { ...a, name: n }, dirty: false });
}

function toBase64(b: Uint8Array): Promise<string> {
  return new Promise((res, rej) => { const f = new FileReader(); f.onload = () => res(String(f.result)); f.onerror = () => rej(f.error); f.readAsDataURL(new Blob([b as BlobPart])); });
}
/** lets the window breathe; a timer, because frames stop when the window is hidden */
const frame = () => new Promise(r => setTimeout(r, 0));

/** Writes the animation out as an MP4: every frame put in place, drawn fast or traced to a number of samples. */
async function record(size: string, fps: number, spp: number, env: Env) {
  const st = anim.value, vp = C.vp.value, d = S.doc.value; if (!st || !vp || !d) return;
  const [w0, h0] = sizeOf(size, vp), w = w0 & ~1, h = h0 & ~1;
  if (!(await canEncode(w, h))) { S.toast(R("Это окно не умеет кодировать видео H.264", "This window cannot encode H.264 video"), "error"); return; }
  const name = st.a.name.replace(/[\\/:*?"<>|]/g, "_");
  const path = await api.pickSave(R("Сохранить видео", "Save video"), name + ".mp4", ["mp4"]);
  if (!path) return;
  cancelAnimationFrame(playRaf); stopRec = false;
  const a = st.a, frames = await framesFor(a), n = Math.max(1, Math.round(a.seconds * fps)) + 1, moves = a.keys.some(k => k.explode != null || k.step != null || k.motion != null);
  const t = new Tracer(), rec = new Recorder(w, h, fps);
  t.size(w, h);
  if (spp <= 1) { RectAreaLightUniformsLib.init(); t.r.shadowMap.enabled = true; t.r.shadowMap.type = THREE.VSMShadowMap; }
  let scene: THREE.Scene | null = null;
  try {
    for (let i = 0; i < n && !stopRec; i++) {
      const at = Math.min(a.seconds, i / fps);
      apply(vp, a, sample(a, at), frames);
      const cam = cameraOf(vp, w / h);
      if (spp <= 1) {
        // fast: the same materials and light, drawn at once with shadows
        if (!scene || moves) { drop(scene); scene = sceneOf(vp, d, env, true); dressForRaster(scene); }
        t.r.render(scene, cam);
      } else {
        if (!scene || moves) { scene = sceneOf(vp, d, env, true); t.set(scene, cam); } else t.view(cam);
        while (t.samples < spp && !stopRec) { t.sample(); await frame(); }
      }
      await rec.add(t.canvas);
      setA({ t: at, rec: `${i + 1}/${n}` });
      if (i % 4 === 0) await frame();
    }
    if (stopRec) return;
    setA({ rec: R("кодирую…", "encoding…") });
    const bytes = await rec.done();
    const r = await S.run("media_save", { path, data: await toBase64(bytes) });
    if (r) S.toast(R("Видео сохранено: ", "Video saved: ") + r.file, "info");
  } catch (e: any) {
    S.toast(String(e?.message ?? e), "error");
  } finally {
    if (spp <= 1) drop(scene);
    t.dispose(); setA({ rec: undefined });
  }
}
function drop(s: THREE.Scene | null) {
  s?.traverse(o => { const m = o as THREE.Mesh; if (m.isMesh) m.geometry.dispose(); });
  (s?.background as THREE.Texture | null)?.dispose(); (s?.environment as THREE.Texture | null)?.dispose();
}
function dressForRaster(s: THREE.Scene) {
  const b = new THREE.Box3();
  s.traverse(o => { const m = o as THREE.Mesh; if (m.isMesh && !(m.geometry as any).parameters) { m.castShadow = true; b.union(m.geometry.boundingBox!.clone().applyMatrix4(m.matrix)); } else if (m.isMesh) m.receiveShadow = true; });
  const size = b.isEmpty() ? 100 : b.getSize(new THREE.Vector3()).length(), c = b.isEmpty() ? new THREE.Vector3() : b.getCenter(new THREE.Vector3());
  const sun = new THREE.DirectionalLight("#ffffff", 1.6);
  sun.position.copy(c).add(new THREE.Vector3(-0.4, -0.5, 1).multiplyScalar(size * 2)); sun.target.position.copy(c);
  sun.castShadow = true; sun.shadow.mapSize.set(2048, 2048); sun.shadow.radius = 8; sun.shadow.blurSamples = 16;
  const k = size * 0.8, sc = sun.shadow.camera; sc.left = -k; sc.right = k; sc.top = k; sc.bottom = -k; sc.near = 0.1; sc.far = size * 5;
  s.add(sun, sun.target);
}

export function AnimPanel() {
  const st = anim.value, d = S.doc.value;
  if (!st || !d) return null;
  const a = st.a, kept: Anim[] = (d as any).animations ?? [], vp = C.vp.value;
  const pk = st.pick >= 0 ? a.keys[st.pick] : null, recording = st.rec != null;
  const opts = recOpts.value, setO = (x: any) => (recOpts.value = { ...recOpts.value, ...x });
  const seek = (t: number) => { setA({ t, play: false, pick: a.keys.findIndex(k => Math.abs(k.t - t) < a.seconds / 200) }); show(t); };
  const addKey = () => { if (!vp) return; edit(x => { const prev = [...x.keys].reverse().find(k => k.t <= st.t) ?? x.keys[0]; const k = keyOf(vp, st.t, prev); const old = x.keys.findIndex(q => Math.abs(q.t - st.t) < 1e-3); const cur = sample(x, st.t); for (const c of ["explode", "step", "motion"] as const) if (cur[c] != null) (k as any)[c] = Math.round(cur[c]! * 1000) / 1000; if (old >= 0) x.keys[old] = { ...x.keys[old], ...k }; else x.keys.push(k); }); };
  const delKey = () => { if (st.pick < 0 || a.keys.length < 2) return; edit(x => x.keys.splice(st.pick, 1)); setA({ pick: -1 }); };
  const setKey = (f: (k: Key) => void) => edit(x => f(x.keys[st.pick]));
  const usePreset = (k: "turntable" | "explode" | "motion") => { const ev = a.explode_view && d.explodes?.find(x => x.name === a.explode_view); edit(x => { x.keys = preset(k, x.seconds, k === "explode" && ev ? ev.steps.length : undefined); if (k === "motion") x.motion = x.motion ?? d.motions?.[0]?.name ?? null; }); };
  const scale = (s: number) => { if (!(s > 0.2)) return; edit(x => { const f = s / x.seconds; x.keys.forEach(k => (k.t = Math.round(k.t * f * 100) / 100)); x.seconds = s; }); setA({ t: Math.min(st.t, s) }); };
  return (
    <div class="pane anim">
      <div class="row">
        <Icon n="film" size={16} />
        <select value={kept.some(k => k.name === a.name) && !st.dirty ? a.name : ""} title={R("Анимации документа", "Animations of the document")} onChange={e => { const k = kept.find(x => x.name === e.currentTarget.value); if (k) { anim.value = { a: structuredClone(k), t: 0, play: false, pick: -1 }; show(0); } }}>
          <option value="">{a.name}{st.dirty ? " •" : ""}</option>
          {kept.filter(k => k.name !== a.name || st.dirty).map(k => <option value={k.name}>{k.name}</option>)}
        </select>
        <button class="chip" onClick={() => usePreset("turntable")} title={R("Камера делает круг", "The camera goes round")}><Icon n="turntable" size={14} />{R("Облёт", "Turntable")}</button>
        {hasParts() && <button class="chip" onClick={() => usePreset("explode")} title={R("Детали расходятся и собираются", "The parts come apart and back")}><Icon n="explode" size={14} />{R("Разнести", "Take apart")}</button>}
        {(d.motions?.length ?? 0) > 0 && <button class="chip" onClick={() => usePreset("motion")} title={R("Проигрывает исследование движения", "Plays the motion study")}><Icon n="motion" size={14} />{R("Движение", "Motion")}</button>}
        <span class="sp" />
        <label title={R("Длина, секунд", "Length, seconds")}><input style={{ width: "44px" }} type="number" min="0.5" step="0.5" value={a.seconds} onChange={e => scale(+e.currentTarget.value)} /> {R("с", "s")}</label>
        <button class="ib" aria-label={R("Закрыть", "Close")} onClick={closeAnim}><Icon n="close" size={13} /></button>
      </div>
      <div class="row">
        <button class="ib" aria-label={st.play ? "Pause" : "Play"} disabled={recording} onClick={play}><Icon n={st.play ? "pause" : "play"} size={15} /></button>
        <div class="track">
          <input type="range" min="0" max={a.seconds} step={a.seconds / 1000} value={st.t} disabled={recording} onInput={e => seek(+e.currentTarget.value)} />
          {a.keys.map((k, i) => <button class={"key" + (i === st.pick ? " on" : "")} style={{ left: `${(k.t / a.seconds) * 100}%` }} title={`${k.t} ${R("с", "s")}`} onClick={() => { setA({ pick: i, t: k.t, play: false }); show(k.t); }} />)}
        </div>
        <span style={{ width: "44px", textAlign: "right", fontVariantNumeric: "tabular-nums" }}>{st.t.toFixed(1)}</span>
        <button class="chip" disabled={recording} onClick={addKey} title={R("Запомнить вид в этот момент: камеру, разнесение и движение", "Remember the view at this moment: camera, take-apart and motion")}><Icon n="plus" size={14} />{R("Ключ", "Key")}</button>
      </div>
      {pk && <div class="row" style={{ fontSize: "11px" }}>
        <span>{R("Ключ", "Key")} {st.pick + 1}:</span>
        <select value={pk.ease ?? "smooth"} onChange={e => setKey(k => (k.ease = e.currentTarget.value as any))}><option value="smooth">{R("плавно", "smooth")}</option><option value="linear">{R("равномерно", "steady")}</option></select>
        {hasParts() && !a.explode_view && <label>{R("разнесение", "apart")} <input type="number" step="0.1" min="0" max="5" style={{ width: "48px" }} value={pk.explode ?? ""} placeholder="—" onChange={e => setKey(k => { const v = e.currentTarget.value; if (v === "") delete k.explode; else k.explode = +v; })} /></label>}
        {a.motion && <label>{R("движение", "motion")} <input type="number" step="0.05" min="0" max="1" style={{ width: "48px" }} value={pk.motion ?? ""} placeholder="—" onChange={e => setKey(k => { const v = e.currentTarget.value; if (v === "") delete k.motion; else k.motion = +v; })} /></label>}
        <button class="chip" onClick={() => vp && setKey(k => Object.assign(k, keyOf(vp, k.t), { ease: k.ease }))} title={R("Взять камеру из текущего вида", "Take the camera from the view as it is")}>{R("Камера отсюда", "Camera from view")}</button>
        <span class="sp" />
        <button class="ib" aria-label={R("Удалить ключ", "Delete key")} disabled={a.keys.length < 2} onClick={delKey}><Icon n="close" size={13} /></button>
      </div>}
      <div class="row">
        <button class="chip" disabled={recording || d.may !== "edit"} onClick={keep}><Icon n="save" size={14} />{R("В документ", "Keep")}</button>
        <span class="sp" />
        <select value={opts.size} disabled={recording} onChange={e => setO({ size: e.currentTarget.value })}>{SIZES.map(([k]) => <option value={k}>{k === "window" ? R("как окно", "as the window") : k}</option>)}</select>
        <select value={opts.fps} disabled={recording} onChange={e => setO({ fps: +e.currentTarget.value })}>{[24, 30, 60].map(f => <option value={f}>{f} fps</option>)}</select>
        <select value={opts.spp} disabled={recording} onChange={e => setO({ spp: +e.currentTarget.value })} title={R("Быстро — сразу, фото — трассировка путей, кадр за кадром", "Fast draws at once; photo traces paths, frame by frame")}>{[[1, R("быстро", "fast")], [32, R("фото 32", "photo 32")], [128, R("фото 128", "photo 128")], [512, R("фото 512", "photo 512")]].map(([v, l]) => <option value={v}>{l}</option>)}</select>
        <select value={opts.env} disabled={recording} onChange={e => setO({ env: e.currentTarget.value })}>{ENVS.map(k => <option value={k}>{R(ENV_RU[k], ENV_EN[k])}</option>)}</select>
        {recording ? <button class="chip" onClick={() => (stopRec = true)}>{R("Стоп", "Stop")} · {st.rec}</button>
          : <button class="chip pri" onClick={() => record(opts.size, opts.fps, opts.spp, opts.env)}><Icon n="film" size={14} />{R("Видео MP4", "MP4 video")}</button>}
      </div>
    </div>
  );
}
const recOpts = signal<{ size: string; fps: number; spp: number; env: Env }>({ size: "1920×1080", fps: 30, spp: 1, env: "studio" });
