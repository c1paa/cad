// The 3D view. Draws only when something changed; picking reads an id buffer, so it is exact at any size.
import * as THREE from "three";
import { Line2 } from "three/examples/jsm/lines/Line2.js";
import { LineGeometry } from "three/examples/jsm/lines/LineGeometry.js";
import { LineMaterial } from "three/examples/jsm/lines/LineMaterial.js";
import { LineSegments2 } from "three/examples/jsm/lines/LineSegments2.js";
import { LineSegmentsGeometry } from "three/examples/jsm/lines/LineSegmentsGeometry.js";
import { signal } from "@preact/signals";
import * as api from "./api";
import type { BodyInfo, Comp, Doc, Frame, Sel, V3 } from "./store";

const V = (a: V3) => new THREE.Vector3(a[0], a[1], a[2]);
export const camTick = signal(0);

export interface CameraView {
  q: THREE.Quaternion; target: THREE.Vector3; half: number; persp: boolean;
}

export interface Geo {
  geo: THREE.BufferGeometry; edges: THREE.BufferGeometry; faceStart: Uint32Array; epos: Float32Array; edgeStart: Uint32Array;
  topo: Promise<any>; names: any | null; fat?: LineSegmentsGeometry;
}
interface Item { key: string; slot: string; comp: string; path: string; body: BodyInfo; xf: THREE.Matrix4; g: Geo; mesh: THREE.Mesh; back: THREE.Mesh | null; lines: THREE.Object3D; base: number; ebase: number }
interface Flat { id: string; comp: string; path: string; sketch: any; group: THREE.Group; base: number; count: number; kind: "ent" | "region"; list: any[] }

// The clipping chunks are what lets a section cut the picking buffer too: without them hidden walls are picked.
const PICK_V = `#include <clipping_planes_pars_vertex>
attribute float fid; uniform float base; varying vec3 vC;
void main(){ float i = base + fid; vC = vec3(mod(i,256.), mod(floor(i/256.),256.), mod(floor(i/65536.),256.))/255.; vec4 mvPosition = modelViewMatrix*vec4(position,1.); gl_Position = projectionMatrix*mvPosition;
#include <clipping_planes_vertex>
}`;
const PICK_F = `#include <clipping_planes_pars_fragment>
varying vec3 vC; void main(){
#include <clipping_planes_fragment>
  gl_FragColor = vec4(vC,1.); }`;

const GRID_F = `varying vec2 p; uniform float step; uniform vec3 col; uniform float alpha; uniform vec2 c; uniform float rad;
float g(float s){ vec2 q = p/s; vec2 d = fwidth(q); vec2 a = abs(fract(q-.5)-.5)/max(d,vec2(1e-6)); return 1.-min(min(a.x,a.y),1.); }
void main(){ float f = 1.-smoothstep(rad*.45, rad, length(p-c)); vec2 px = fwidth(p); float fine = 1.-smoothstep(.15,.55,max(px.x,px.y)/step); float a = max(g(step)*.22*fine, g(step*10.)*.75)*alpha*f;
vec2 d = fwidth(p); vec3 k = col; if(abs(p.y)<d.y){k=vec3(.83,.28,.28);a=alpha*f*1.6;} if(abs(p.x)<d.x){k=vec3(.26,.6,.34);a=alpha*f*1.6;} if(a<.01) discard; gl_FragColor = vec4(k,a); }`;

// Surface analysis: zebra stripes from the reflected view, or the curvature the pixels see, blue flat to red tight.
const LOOK_V = `#include <common>
#include <clipping_planes_pars_vertex>
varying vec3 vN; varying vec3 vP;
void main() { vec4 mvPosition = modelViewMatrix * vec4(position, 1.0); vN = normalize(normalMatrix * normal); vP = mvPosition.xyz; gl_Position = projectionMatrix * mvPosition;
#include <clipping_planes_vertex>
}`;
const LOOK_F = `#include <common>
#include <clipping_planes_pars_fragment>
uniform int mode; uniform float kmax; varying vec3 vN; varying vec3 vP;
void main() {
#include <clipping_planes_fragment>
  vec3 n = normalize(vN); if (!gl_FrontFacing) n = -n;
  float lit = 0.55 + 0.45 * abs(n.z);
  if (mode == 0) { vec3 r = reflect(normalize(vP), n); float v = smoothstep(-0.08, 0.08, sin(r.y * 18.0)); gl_FragColor = vec4(vec3(mix(0.07, 0.96, v)), 1.0); return; }
  float dp = length(fwidth(vP)), k = dp > 1e-6 ? length(fwidth(n)) / dp : 0.0, t = clamp(k / kmax, 0.0, 1.0);
  vec3 c = t < 0.5 ? mix(vec3(0.16, 0.38, 0.86), vec3(0.2, 0.75, 0.35), t * 2.0) : mix(vec3(0.2, 0.75, 0.35), vec3(0.9, 0.2, 0.15), t * 2.0 - 1.0);
  gl_FragColor = vec4(c * lit, 1.0);
}`;

export class Viewport {
  el: HTMLElement;
  r: THREE.WebGLRenderer;
  scene = new THREE.Scene();
  pickScene = new THREE.Scene();
  cam: THREE.OrthographicCamera = new THREE.OrthographicCamera();
  pcam = new THREE.PerspectiveCamera(30, 1, 0.1, 1e6);
  persp = false;
  target = new THREE.Vector3();
  q = new THREE.Quaternion();
  half = 60; // half of the visible height
  w = 1; h = 1;
  bodies = new THREE.Group(); flats = new THREE.Group(); marks = new THREE.Group(); hov = new THREE.Group(); datums = new THREE.Group(); paths = new THREE.Group(); dims = new THREE.Group();
  items: Item[] = []; fl: Flat[] = [];
  cache = new Map<number, Geo>(); loading = new Map<number, Promise<Geo | null>>();
  mats = new Map<string, THREE.Material>();
  /** surface analysis on the bodies: "", zebra or curvature */
  analysis = "";
  grid: THREE.Mesh;
  gridFrame: Frame = { o: [0, 0, 0], x: [1, 0, 0], y: [0, 1, 0], z: [0, 0, 1] };
  rt = new THREE.WebGLRenderTarget(17, 17, { depthBuffer: true });
  px = new Uint8Array(17 * 17 * 4);
  dirty = false;
  // Bounds displayed as a measurement; unlike navigation bounds, these must
  // not depend on tessellation density for axis-aligned body placements.
  displayBox = new THREE.Box3();
  displayBoxApproximate = false;
  private rotatedBounds = new Map<string, THREE.Box3>();

  box = new THREE.Box3();
  clip: THREE.Plane | null = null;
  anim: any = null;
  light = new THREE.Group();
  dark = false;
  onframe: (() => void)[] = [];
  private displayedRevision: { doc: string; rev: number } | null = null;
  private occurrenceXf = new Map<string, THREE.Matrix4>();
  private poseHandoff: { doc: string; rev: number } | null = null;
  private gen = 0;
  /** something was shown already, so the camera belongs to the person */
  seen = false;
  placed = false;
  /** how many times the scene was put together, so that others can tell it changed */
  built = 0;
  private pending: any = null;

  constructor(el: HTMLElement) {
    this.el = el;
    this.r = new THREE.WebGLRenderer({ antialias: true, alpha: true, powerPreference: "high-performance" });
    this.r.setPixelRatio(Math.min(devicePixelRatio, 2));
    this.r.localClippingEnabled = true;
    el.appendChild(this.r.domElement);
    this.scene.add(this.bodies, this.flats, this.datums, this.marks, this.hov, this.paths, this.dims, this.light);
    this.light.add(new THREE.HemisphereLight(0xffffff, 0x8d95a3, 1.7));
    for (const [x, y, z, i] of [[-0.5, 0.8, 1, 1.5], [0.9, -0.2, 0.7, 0.55]]) { const d = new THREE.DirectionalLight(0xffffff, i); d.position.set(x, y, z); this.light.add(d); }
    this.grid = new THREE.Mesh(new THREE.PlaneGeometry(2, 2), new THREE.ShaderMaterial({
      uniforms: { step: { value: 10 }, col: { value: new THREE.Color(0.5, 0.55, 0.62) }, alpha: { value: 0.5 }, c: { value: new THREE.Vector2() }, rad: { value: 100 } },
      vertexShader: "varying vec2 p; uniform float rad; uniform vec2 c; void main(){ p = position.xy*rad + c; gl_Position = projectionMatrix*modelViewMatrix*vec4(p,0.,1.); }",
      fragmentShader: GRID_F, transparent: true, depthWrite: false, side: THREE.DoubleSide,
    }));
    this.grid.frustumCulled = false; this.grid.renderOrder = -1;
    this.scene.add(this.grid);
    this.look([1, -1, 0.8], [0, 0, 1], false);
    new ResizeObserver(() => this.resize()).observe(el);
    this.resize();
  }

  resize() {
    this.w = Math.max(1, this.el.clientWidth); this.h = Math.max(1, this.el.clientHeight);
    this.r.setSize(this.w, this.h);
    this.marks.traverse(o => { const m = (o as any).material; if (m?.resolution) m.resolution.set(this.w, this.h); });
    for (const m of this.mats.values()) if ((m as any).resolution) (m as any).resolution.set(this.w, this.h);
    this.invalidate();
  }
  invalidate() { if (!this.dirty) { this.dirty = true; requestAnimationFrame(() => this.draw()); } }

  camera(): THREE.Camera {
    const a = this.w / this.h;
    const size = Math.max(this.box.isEmpty() ? 100 : this.box.getSize(new THREE.Vector3()).length(), this.half * 2);
    const far = size * 6 + (this.box.isEmpty() ? this.target.length() : this.box.distanceToPoint(this.target)) * 2 + 100;
    const back = new THREE.Vector3(0, 0, 1).applyQuaternion(this.q);
    if (this.persp) {
      const d = this.half / Math.tan((15 * Math.PI) / 180);
      this.pcam.aspect = a; this.pcam.near = Math.max(d - far, d * 0.01); this.pcam.far = d + far;
      this.pcam.position.copy(this.target).addScaledVector(back, d); this.pcam.quaternion.copy(this.q);
      this.pcam.updateProjectionMatrix(); this.pcam.updateMatrixWorld();
      return this.pcam;
    }
    const c = this.cam;
    c.left = -this.half * a; c.right = this.half * a; c.top = this.half; c.bottom = -this.half; c.near = 0; c.far = far * 2;
    c.position.copy(this.target).addScaledVector(back, far); c.quaternion.copy(this.q);
    c.updateProjectionMatrix(); c.updateMatrixWorld();
    return c;
  }

  draw() {
    this.dirty = false;
    if (this.anim) {
      const k = Math.min(1, (performance.now() - this.anim.t) / (this.anim.ms ?? 260)), e = 1 - Math.pow(1 - k, 3), a = this.anim;
      this.q.slerpQuaternions(a.q0, a.q1, e); this.target.lerpVectors(a.p0, a.p1, e); this.half = a.h0 * Math.pow(a.h1 / a.h0, e);
      if (k < 1) this.invalidate(); else this.anim = null;
    }
    const c = this.camera();
    this.light.quaternion.copy(this.q);
    const st = Math.pow(10, Math.floor(Math.log10(this.half / 4))), f = this.gridFrame, u = (this.grid.material as THREE.ShaderMaterial).uniforms;
    u.step.value = st; u.rad.value = this.half * Math.max(1, this.w / this.h) * 2.6;
    const rel = this.target.clone().sub(V(f.o));
    u.c.value.set(rel.dot(V(f.x)), rel.dot(V(f.y)));
    this.grid.matrixAutoUpdate = false;
    this.grid.matrix.makeBasis(V(f.x), V(f.y), V(f.z)).setPosition(V(f.o));
    this.r.render(this.scene, c);
    this.onframe.forEach(f => f());
    camTick.value++;
  }

  // --- camera
  private to(q1: THREE.Quaternion, p1: THREE.Vector3, h1: number, smooth: boolean, ms = 260) {
    if (smooth) this.anim = { t: performance.now(), q0: this.q.clone(), q1, p0: this.target.clone(), p1, h0: this.half, h1, ms };
    else { this.q.copy(q1); this.target.copy(p1); this.half = h1; this.anim = null; }
    this.invalidate();
  }
  resetPlacement() {
    this.occurrenceXf.clear();
    ++this.gen; // Ignore late meshes from the document that just left the viewport.
    this.anim = null;
    this.seen = this.placed = false;
  }
  /** A pending view-cube turn should return to its destination, not a frame halfway through. */
  captureView(): CameraView {
    const a = this.anim;
    return { q: (a?.q1 ?? this.q).clone(), target: (a?.p1 ?? this.target).clone(), half: a?.h1 ?? this.half, persp: this.persp };
  }
  restoreView(view: CameraView, smooth = false) {
    this.persp = view.persp;
    this.to(view.q, view.target, view.half, smooth);
  }
  static quat(dir: V3, up: V3) {
    const z = V(dir).normalize(), x = V(up).cross(z).normalize(), y = z.clone().cross(x);
    return new THREE.Quaternion().setFromRotationMatrix(new THREE.Matrix4().makeBasis(x, y, z));
  }
  look(dir: V3, up: V3, smooth = true) { this.to(Viewport.quat(dir, up), this.target.clone(), this.half, smooth); }
  lookAt(f: Frame, smooth = true, fit?: THREE.Box3) {
    const q = Viewport.quat(f.z, f.y);
    const b = fit && !fit.isEmpty() ? fit : null;
    if (!b) { this.to(q, V(f.o), this.half, smooth); return; }
    const h = this.halfFor(b, q);
    this.to(q, this.framed(b.getCenter(new THREE.Vector3()), q, h), h, smooth);
  }
  /** Pixels the overlay panels cover along each edge of the view, so fitting keeps the model in the free part. */
  insets() {
    const host = this.el.parentElement, r0 = this.el.getBoundingClientRect(), o = { l: 0, r: 0, t: 0, b: 0 };
    if (!host || !r0.width) return o;
    const side = (sel: string, f: (r: DOMRect) => void) => host.querySelectorAll(sel).forEach(e => { const r = (e as HTMLElement).getBoundingClientRect(); if (r.width && r.height) f(r); });
    side(":scope > .browser:not(.collapsed), :scope > * > .browser:not(.collapsed)", r => (o.l = Math.max(o.l, r.right - r0.left)));
    side(":scope .pane.dlg, :scope > .nav, :scope > .cube", r => (o.r = Math.max(o.r, r0.right - r.left)));
    side(":scope > .time", r => (o.b = Math.max(o.b, r0.bottom - r.top)));
    const cap = (v: number, n: number) => Math.min(v, n * 0.3);
    return { l: cap(o.l, this.w), r: cap(o.r, this.w), t: 0, b: cap(o.b, this.h) };
  }
  /** The target that puts point c in the middle of the free area for a view of the given half-height. */
  private framed(c: THREE.Vector3, q: THREE.Quaternion, half: number) {
    const i = this.insets(), k = (2 * half) / this.h;
    return c.clone()
      .addScaledVector(new THREE.Vector3(1, 0, 0).applyQuaternion(q), -((i.l - i.r) / 2) * k)
      .addScaledVector(new THREE.Vector3(0, 1, 0).applyQuaternion(q), -((i.b - i.t) / 2) * k);
  }
  halfFor(b: THREE.Box3, q: THREE.Quaternion, free = true) {
    const inv = q.clone().invert(), s = new THREE.Box3(), c = b.getCenter(new THREE.Vector3());
    for (let i = 0; i < 8; i++) s.expandByPoint(new THREE.Vector3(i & 1 ? b.max.x : b.min.x, i & 2 ? b.max.y : b.min.y, i & 4 ? b.max.z : b.min.z).sub(c).applyQuaternion(inv));
    const z = s.getSize(new THREE.Vector3());
    if (!free) return Math.max(z.y / 2, (z.x / 2) / (this.w / this.h), 0.5) * 1.35;
    const i = this.insets(), fw = Math.max(1, this.w - i.l - i.r), fh = Math.max(1, this.h - i.t - i.b);
    return Math.max((z.y / 2) * (this.h / fh), (z.x / 2) * (this.h / fw), 0.5) * 1.18;
  }
  /** Whether every corner of the box is on screen now. */
  inView(b: THREE.Box3) {
    const c = this.camera();
    for (let i = 0; i < 8; i++) {
      const p = new THREE.Vector3(i & 1 ? b.max.x : b.min.x, i & 2 ? b.max.y : b.min.y, i & 4 ? b.max.z : b.min.z).project(c);
      if (Math.abs(p.x) > 1 || Math.abs(p.y) > 1) return false;
    }
    return true;
  }
  /** Turn to a direction and fit the whole model in one move. */
  lookFit(dir: V3, up: V3, smooth = true, also?: THREE.Box3) {
    const u = this.box.clone(); if (also && !also.isEmpty()) u.union(also);
    const q = Viewport.quat(dir, up), b = u.isEmpty() ? new THREE.Box3(new THREE.Vector3(-40, -40, -10), new THREE.Vector3(40, 40, 30)) : u, h = this.halfFor(b, q);
    this.to(q, this.framed(b.getCenter(new THREE.Vector3()), q, h), h, smooth);
  }
  fit(smooth = true, b = this.box) {
    if (b.isEmpty()) b = new THREE.Box3(new THREE.Vector3(-40, -40, -10), new THREE.Vector3(40, 40, 30));
    const h = this.halfFor(b, this.q);
    this.to(this.q.clone(), this.framed(b.getCenter(new THREE.Vector3()), this.q, h), h, smooth);
  }
  /** The point the view turns about while a turn lasts (decisions/0025); null turns about the target. */
  pivot: THREE.Vector3 | null = null;
  private pivotMark: THREE.Points | null = null;
  /** Starts a turn at a screen point: about the model under it, or about the target when there is nothing there. */
  startOrbit(x: number, y: number) {
    this.endOrbit();
    this.pivot = this.hitPoint(x, y);
    if (this.pivot) {
      const g = new THREE.BufferGeometry().setFromPoints([this.pivot]);
      this.pivotMark = new THREE.Points(g, new THREE.PointsMaterial({ color: 0x3d8bfd, size: 7 * Math.min(devicePixelRatio, 2), sizeAttenuation: false, depthTest: false, transparent: true }));
      this.pivotMark.renderOrder = 10;
      this.scene.add(this.pivotMark);
      this.invalidate();
    }
  }
  endOrbit() {
    this.pivot = null;
    if (this.pivotMark) { this.scene.remove(this.pivotMark); this.pivotMark.geometry.dispose(); (this.pivotMark.material as THREE.Material).dispose(); this.pivotMark = null; this.invalidate(); }
  }
  orbit(dx: number, dy: number) {
    this.anim = null;
    const k = 0.0085, z = new THREE.Quaternion().setFromAxisAngle(new THREE.Vector3(0, 0, 1), -dx * k);
    const x = new THREE.Quaternion().setFromAxisAngle(new THREE.Vector3(1, 0, 0).applyQuaternion(this.q), -dy * k);
    // the camera turns with the view about the pivot, so the pivot keeps its place on the screen
    if (this.pivot) { const r = z.clone().multiply(x); this.target.sub(this.pivot).applyQuaternion(r).add(this.pivot); }
    this.q.premultiply(x).premultiply(z).normalize();
    this.invalidate();
  }
  /** Moves the view so that the model under a screen point comes to the middle, smoothly unless motion is reduced. */
  centerAt(x: number, y: number): boolean {
    const p = this.hitPoint(x, y);
    if (!p) return false;
    const still = typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
    this.to(this.q.clone(), p, this.half, !still, 200);
    return true;
  }
  pan(dx: number, dy: number) {
    this.anim = null;
    const s = (2 * this.half) / this.h;
    this.target.add(new THREE.Vector3(-dx * s, dy * s, 0).applyQuaternion(this.q));
    this.invalidate();
  }
  zoom(k: number, x: number, y: number) {
    this.anim = null;
    const h = Math.min(1e6, Math.max(0.05, this.half * k)), f = 1 - h / this.half, s = (2 * this.half) / this.h;
    this.target.add(new THREE.Vector3((x - this.w / 2) * s * f, -(y - this.h / 2) * s * f, 0).applyQuaternion(this.q));
    this.half = h;
    this.invalidate();
  }

  // --- conversions between the model and the screen
  project(p: V3 | THREE.Vector3): [number, number] {
    const v = (p instanceof THREE.Vector3 ? p.clone() : V(p)).project(this.persp ? this.pcam : this.cam);
    return [((v.x + 1) * this.w) / 2, ((1 - v.y) * this.h) / 2];
  }
  ray(x: number, y: number) {
    const n = new THREE.Vector2((x / this.w) * 2 - 1, 1 - (y / this.h) * 2), rc = new THREE.Raycaster();
    rc.setFromCamera(n, this.persp ? this.pcam : this.cam);
    return rc.ray;
  }
  onPlane(f: Frame, x: number, y: number): [number, number] | null {
    const r = this.ray(x, y), n = V(f.z), d = r.direction.dot(n);
    if (Math.abs(d) < 1e-6) return null;
    const p = r.origin.clone().addScaledVector(r.direction, V(f.o).sub(r.origin).dot(n) / d).sub(V(f.o));
    return [p.dot(V(f.x)), p.dot(V(f.y))];
  }
  /** Position along an axis that is closest to the pointer. */
  onAxis(o: V3, d: V3, x: number, y: number): number {
    const r = this.ray(x, y), u = V(d).normalize(), w = V(o).sub(r.origin), b = u.dot(r.direction), den = 1 - b * b;
    if (Math.abs(den) < 1e-6) return 0;
    return (b * w.dot(r.direction) - w.dot(u)) / den;
  }
  get scale() { return (2 * this.half) / this.h; }

  // --- content
  /** meshes by name, for pages that know them by contents */
  got = new Map<string, Geo>();
  /** The binary form that the server sends. */
  decode(b: ArrayBuffer): Geo {
    const n = new Uint32Array(b, 0, 5); let o = 20;
    const F = (k: number) => { const a = new Float32Array(b, o, k); o += k * 4; return a; }, U = (k: number) => { const a = new Uint32Array(b, o, k); o += k * 4; return a; };
    const pos = F(n[0] * 3), nrm = F(n[0] * 3), idx = U(n[1]), fs = U(n[2] + 1), ep = F(n[3] * 3), es = U(n[4] + 1);
    const geo = new THREE.BufferGeometry();
    geo.setAttribute("position", new THREE.BufferAttribute(pos, 3)); geo.setAttribute("normal", new THREE.BufferAttribute(nrm, 3)); geo.setIndex(new THREE.BufferAttribute(idx, 1));
    const fid = new Float32Array(n[0]);
    for (let f = 0; f < n[2]; f++) for (let i = fs[f]; i < fs[f + 1]; i++) fid[idx[i]] = f;
    geo.setAttribute("fid", new THREE.BufferAttribute(fid, 1));
    geo.setAttribute("color", new THREE.BufferAttribute(new Float32Array(n[0] * 3).fill(1), 3));
    geo.computeBoundingBox(); geo.computeBoundingSphere();
    const li: number[] = [], eid = new Float32Array(n[3]);
    for (let e = 0; e < n[4]; e++) for (let i = es[e]; i < es[e + 1]; i++) { eid[i] = e; if (i + 1 < es[e + 1]) li.push(i, i + 1); }
    const edges = new THREE.BufferGeometry();
    edges.setAttribute("position", new THREE.BufferAttribute(ep, 3)); edges.setAttribute("fid", new THREE.BufferAttribute(eid, 1)); edges.setIndex(li);
    const g: Geo = { geo, edges, faceStart: fs, epos: ep, edgeStart: es, topo: null as any, names: null };
    return g;
  }
  /** Darkens the walls of holes (inner cylinders and cones), so a hole reads as a hole and not as a flat disc on the
   *  face. Returns whether anything changed. */
  static shadeHoles(g: Geo): boolean {
    const faces: any[] = g.names?.faces ?? [], idx = g.geo.index!.array;
    const col = g.geo.attributes.color as THREE.BufferAttribute, c = col.array as Float32Array;
    let any = false;
    faces.forEach((f, k) => {
      if (!f.in || !f.ax || !f.o || (f.t !== "cylinder" && f.t !== "cone") || k + 1 >= g.faceStart.length) return;
      const vs = new Set<number>();
      for (let i = g.faceStart[k]; i < g.faceStart[k + 1]; i++) vs.add(idx[i]);
      for (const v of vs) c[v * 3] = c[v * 3 + 1] = c[v * 3 + 2] = 0.62;
      any = true;
    });
    if (any) col.needsUpdate = true;
    return any;
  }
  /** The edges as wide-line segments, made once per mesh. */
  static fat(g: Geo): LineSegmentsGeometry {
    if (!g.fat) {
      const ix = g.edges.index!.array, p = g.epos, a = new Float32Array(ix.length * 3);
      for (let i = 0; i < ix.length; i++) { a[i * 3] = p[ix[i] * 3]; a[i * 3 + 1] = p[ix[i] * 3 + 1]; a[i * 3 + 2] = p[ix[i] * 3 + 2]; }
      g.fat = new LineSegmentsGeometry().setPositions(a);
    }
    return g.fat;
  }
  load(uid: number): Promise<Geo | null> {
    const c = this.cache.get(uid);
    if (c) return Promise.resolve(c);
    let p = this.loading.get(uid);
    if (!p) {
      p = api.bin("/api/mesh/" + uid).then(b => {
        this.loading.delete(uid);
        if (!b) return null;
        const g = this.decode(b);
        g.topo = api.get("/api/topo/" + uid).then(t => { g.names = t; if (Viewport.shadeHoles(g)) this.invalidate(); return t; }).catch(() => null);
        this.cache.set(uid, g);
        return g;
      });
      this.loading.set(uid, p);
    }
    return p;
  }

  mat(kind: string, color: string, ghost: boolean, fresh = false): THREE.Material {
    const k = kind + color + ghost + fresh + !!this.clip + (kind === "body" && !ghost ? this.analysis : "");
    let m = this.mats.get(k);
    if (!m) {
      const cp = this.clip ? [this.clip] : [];
      // the result of a feature not yet accepted: see-through and tinted, over the faint model before it
      if (kind === "body" && fresh) m = new THREE.MeshPhongMaterial({ color: new THREE.Color(color).lerp(new THREE.Color("#3d8bfd"), 0.45), vertexColors: true, specular: 0x2a2d33, shininess: 45, polygonOffset: true, polygonOffsetFactor: 1.2, polygonOffsetUnits: 2, transparent: true, opacity: 0.6, side: THREE.FrontSide, clippingPlanes: cp });
      else if (kind === "body" && !ghost && this.analysis) m = new THREE.ShaderMaterial({ vertexShader: LOOK_V, fragmentShader: LOOK_F, uniforms: { mode: { value: this.analysis === "zebra" ? 0 : 1 }, kmax: { value: 0.25 } }, side: this.clip ? THREE.FrontSide : THREE.DoubleSide, clipping: true, clippingPlanes: cp, polygonOffset: true, polygonOffsetFactor: 1.2, polygonOffsetUnits: 2 });
      else if (kind === "body") m = new THREE.MeshPhongMaterial({ color, vertexColors: true, specular: 0x2a2d33, shininess: 45, polygonOffset: true, polygonOffsetFactor: 1.2, polygonOffsetUnits: 2, transparent: ghost, opacity: ghost ? 0.16 : 1, depthWrite: !ghost, side: this.clip ? THREE.FrontSide : THREE.DoubleSide, clippingPlanes: cp });
      else if (kind === "cap") m = new THREE.MeshBasicMaterial({ color: new THREE.Color(color).lerp(new THREE.Color("#e8590c"), 0.35), side: THREE.BackSide, clippingPlanes: cp });
      // edges a little over a pixel wide: a plain line is one device pixel, a hairline on a Retina screen
      else m = new LineMaterial({ color: this.dark ? 0x0b0d10 : 0x1d232c, linewidth: 1.3, transparent: true, opacity: ghost ? 0.18 : 0.8, clippingPlanes: cp, resolution: new THREE.Vector2(this.w, this.h) } as any);
      this.mats.set(k, m);
    }
    return m;
  }

  /** Brings the scene in line with the document. Old bodies stay until the new ones have arrived. */
  async update(d: Doc, o: { active: { comp: string; path: string }; override: any; hidden: Record<string, boolean>; opts: any; sketch: string | null; wantRegions: boolean; wantOrigin: boolean }) {
    const my = ++this.gen;
    // while a feature is being edited people see the result, but pick on the model before it
    const want: { slot: string; comp: string; path: string; body: BodyInfo; xf: THREE.Matrix4; ghost: boolean; show: boolean; pick: boolean; fresh?: boolean }[] = [];
    const sk: { id: string; comp: string; path: string; sketch: any; xf: THREE.Matrix4 }[] = [], dt: { id: string; comp: string; path: string; d: any; xf: THREE.Matrix4 }[] = [];
    const occurrences = new Map<string, THREE.Matrix4>();
    const walk = (cid: string, path: string, xf: THREE.Matrix4, depth: number) => {
      const c: Comp | undefined = d.components[cid];
      if (!c || depth > 30) return;
      // The node's frame exists even when this subassembly has no own mesh.
      occurrences.set(path, xf);
      const ov = o.override && o.override.comp === cid ? o.override : null, st = ov ? { ...c, ...ov.state } : c, bs = ov?.base ? { ...c, ...ov.base } : st;
      const inside = o.active.path === "" || path === o.active.path || path.startsWith(o.active.path + "/");
      const vis = (b: BodyInfo) => !b.hidden && !o.hidden[`b:${path}:${b.id}`] && !o.hidden["c:" + path];
      const put = (b: BodyInfo, show: boolean, pick: boolean, fresh = false, ghost = false) => want.push({ slot: `${path}|${cid}|${b.id}`, comp: cid, path, body: b, xf, ghost: ghost || !inside || !!b.reference, show, pick, fresh });
      if (bs === st) st.bodies.filter(vis).forEach((b: BodyInfo) => put(b, true, true));
      // a preview: the new result see-through, the model before it faint (and still the one that is picked on)
      else { st.bodies.filter(vis).forEach((b: BodyInfo) => put(b, true, false, inside && !b.reference)); bs.bodies.filter(vis).forEach((b: BodyInfo) => put(b, inside && !b.reference, true, false, true)); }
      if (path === o.active.path) {
        const used = JSON.stringify(c.features.filter(f => f.type !== "sketch").map(f => f.params));
        for (const [id, s] of Object.entries(bs.sketches as Record<string, any>)) {
          const h = o.hidden["s:" + id] ?? used.includes(id);
          if (id !== o.sketch && !h) sk.push({ id, comp: cid, path, sketch: s, xf });
        }
        for (const [id, v] of Object.entries(bs.datums as Record<string, any>)) if (!o.hidden["s:" + id]) dt.push({ id, comp: cid, path, d: v, xf });
      }
      for (const i of c.instances) if (!i.hidden && !o.hidden["c:" + (path ? path + "/" : "") + i.id]) {
        const m = new THREE.Matrix4().set(i.xf[0], i.xf[1], i.xf[2], i.xf[3], i.xf[4], i.xf[5], i.xf[6], i.xf[7], i.xf[8], i.xf[9], i.xf[10], i.xf[11], 0, 0, 0, 1);
        walk(i.component, path ? path + "/" + i.id : i.id, xf.clone().multiply(m), depth + 1);
      }
    };
    walk("root", "", new THREE.Matrix4(), 0);
    const geos = await Promise.all(want.map(w => this.load(w.body.mesh)));
    if (my !== this.gen) return;
    this.occurrenceXf = occurrences;
    const first = !this.seen;
    this.analysis = (o.opts as any).look ?? "";
    this.bodies.clear(); this.pickScene.clear(); this.items = [];
    this.box.makeEmpty(); this.displayBox.makeEmpty(); this.displayBoxApproximate = false;
    let base = 1;
    want.forEach((w, i) => {
      const g = geos[i];
      if (!g) return;
      const mesh = new THREE.Mesh(g.geo, this.mat("body", w.body.color, w.ghost, w.fresh)), lines = new LineSegments2(Viewport.fat(g), this.mat("line", "", w.ghost) as LineMaterial);
      let back: THREE.Mesh | null = null;
      const add = (o: THREE.Object3D, p: THREE.Object3D) => { o.matrixAutoUpdate = false; o.matrix.copy(w.xf); p.add(o); };
      if (!o.opts.wire && w.show) add(mesh, this.bodies);
      if (this.clip && !o.opts.wire && !w.ghost && w.show) { back = new THREE.Mesh(g.geo, this.mat("cap", w.body.color, false)); add(back, this.bodies); }
      if ((o.opts.edges || o.opts.wire) && w.show) add(lines, this.bodies);
      if (w.ghost) { mesh.renderOrder = 2; lines.renderOrder = 2; }
      if (w.fresh) { mesh.renderOrder = 3; lines.renderOrder = 3; }
      const nf = g.faceStart.length - 1, ne = g.edgeStart.length - 1;
      const it: Item = { key: w.slot + w.body.mesh, slot: w.slot, comp: w.comp, path: w.path, body: w.body, xf: w.xf, g, mesh, back, lines, base, ebase: base + nf };
      if (w.pick) {
        const pm = (b: number, off: boolean) => new THREE.ShaderMaterial({ vertexShader: PICK_V, fragmentShader: PICK_F, uniforms: { base: { value: b } }, side: THREE.DoubleSide, clipping: true, polygonOffset: off, polygonOffsetFactor: 2, polygonOffsetUnits: 4 });
        if (!o.opts.wire) add(new THREE.Mesh(g.geo, pm(it.base, true)), this.pickScene);
        add(new THREE.LineSegments(g.edges, pm(it.ebase, false)), this.pickScene);
      }
      base += nf + ne;
      if (w.pick) this.items.push(it);
      if (!w.ghost) {
        const meshBox = g.geo.boundingBox!.clone().applyMatrix4(w.xf);
        this.box.union(meshBox);
        const m = w.xf.elements;
        // A rotated local bounding box is exact only when its axes still align
        // with world axes. Otherwise retain the viewport estimate and label it.
        const aligned = [0, 4, 8].every(j => [0, 1, 2].filter(k => Math.abs(m[j + k]) > 1e-10).length === 1);
        if (aligned && w.body.min && w.body.max) this.displayBox.union(new THREE.Box3(
          new THREE.Vector3(...w.body.min), new THREE.Vector3(...w.body.max)).applyMatrix4(w.xf));
        else {
          // Rotating the *eight corners of a box* can wildly overstate a round
          // part (a rotated cylinder would appear up to √2 wider). Measure the
          // rendered vertices in world coordinates instead. Cache by immutable
          // mesh ID and placement, so panning/selection never repeats the scan.
          const key = w.body.mesh + ":" + m.join(",");
          let box = this.rotatedBounds.get(key);
          if (!box) {
            box = new THREE.Box3();
            const p = new THREE.Vector3(), pos = g.geo.getAttribute("position");
            for (let k = 0; k < pos.count; k++) box.expandByPoint(p.fromBufferAttribute(pos, k).applyMatrix4(w.xf));
            if (this.rotatedBounds.size >= 256) this.rotatedBounds.delete(this.rotatedBounds.keys().next().value!);
            this.rotatedBounds.set(key, box);
          }
          this.displayBox.union(box); this.displayBoxApproximate = true;
        }
      }
    });
    this.flats.traverse(x => (x as any).geometry?.dispose());
    this.flats.clear(); this.fl = [];
    for (const s of sk) base = this.flat(s, base, o.wantRegions);
    this.datums.clear();
    for (const x of dt) this.datum(x, base++);
    if (o.wantOrigin || o.hidden["origin"] === false) for (const [id, f] of Object.entries(ORIGIN)) this.datum({ id, comp: o.active.comp, path: o.active.path, d: { plane: f }, xf: this.xfOf(o.active.path) }, base++, true);
    // old meshes that nobody shows any more
    if (this.cache.size > 400) { const live = new Set(this.items.map(i => i.body.mesh)); for (const [k, g] of this.cache) if (!live.has(k)) { g.geo.dispose(); g.edges.dispose(); g.fat?.dispose(); this.cache.delete(k); } }
    if (first) {
      this.seen = !this.box.isEmpty();
      // The first solid of a session made while working (an extrude preview) keeps the user's view when it is already in sight.
      if (!this.placed) { this.placed = true; this.q.copy(Viewport.quat([1, -1, 0.8], [0, 0, 1])); this.fit(false); }
      else if (this.seen && !this.inView(this.box)) this.fit(true);
    }
    this.displayedRevision = { doc: d.id, rev: d.rev };
    if (this.poseHandoff && (this.poseHandoff.doc !== d.id || this.poseHandoff.rev <= d.rev)) this.pose(null);
    else if (this.posed) this.pose(this.posed);
    if (this.exploded) this.explode(this.exploded);
    this.built++;
    this.invalidate();
    this.pending?.();
  }

  posed: Record<string, number[]> | null = null;
  /** Plays a motion: every part goes where the frame puts it, without rebuilding the scene. null puts them back. */
  pose(f: Record<string, number[]> | null) {
    this.posed = f;
    if (!f) this.poseHandoff = null;
    for (const it of this.items) {
      const x = f?.[it.path], m = x ? new THREE.Matrix4().set(x[0], x[1], x[2], x[3], x[4], x[5], x[6], x[7], x[8], x[9], x[10], x[11], 0, 0, 0, 1) : it.xf;
      for (const o of [it.mesh, it.back, it.lines]) if (o) o.matrix.copy(m);
    }
    this.invalidate();
  }
  /** Hold the painted result until its matching model has reached the scene. */
  handoffPose(doc: string, rev: number) {
    if (this.displayedRevision?.doc === doc && this.displayedRevision.rev >= rev) this.pose(null);
    else this.poseHandoff = { doc, rev };
  }
  /** Local solved placements for direct children of the open assembly. */
  poseAssembly(path: string, local: Record<string, number[]>) {
    const prefix = path ? path + "/" : "", parent = this.occurrenceXf.get(path);
    if (!parent) return;
    const poses: Record<string, number[]> = {}, deltas = new Map<string, THREE.Matrix4>();
    for (const it of this.items) {
      if (!it.path.startsWith(prefix) || it.path === path || poses[it.path]) continue;
      const id = it.path.slice(prefix.length).split("/")[0], x = local[id];
      if (!Array.isArray(x)) continue;
      const previousChild = this.occurrenceXf.get(prefix + id);
      if (!previousChild) continue;
      let delta = deltas.get(id);
      if (!delta) {
        const world = new THREE.Matrix4().set(x[0], x[1], x[2], x[3], x[4], x[5], x[6], x[7], x[8], x[9], x[10], x[11], 0, 0, 0, 1);
        // Keep the descendant's rigid offset under the changed occurrence:
        // newWorldChild * inverse(oldWorldChild) * oldWorldDescendant.
        delta = parent.clone().multiply(world).multiply(previousChild.clone().invert());
        deltas.set(id, delta);
      }
      const m = delta.clone().multiply(it.xf).elements;
      poses[it.path] = [m[0], m[4], m[8], m[12], m[1], m[5], m[9], m[13], m[2], m[6], m[10], m[14]];
    }
    this.pose(poses);
  }

  exploded = 0;
  /** Pulls the parts of an assembly apart: each part under the top moves away from the middle by k times its distance. 0 puts them back. */
  explode(k: number) {
    this.exploded = k;
    const top = (p: string) => p.split("/")[0], mid = new Map<string, THREE.Box3>(), all = new THREE.Box3();
    for (const it of this.items) {
      if (!it.path) continue;
      const b = it.g.geo.boundingBox!.clone().applyMatrix4(it.xf);
      mid.set(top(it.path), (mid.get(top(it.path)) ?? new THREE.Box3()).union(b));
      all.union(b);
    }
    const c = all.getCenter(new THREE.Vector3());
    for (const it of this.items) {
      const b = it.path ? mid.get(top(it.path)) : null, x = this.posed?.[it.path];
      const m = x ? new THREE.Matrix4().set(x[0], x[1], x[2], x[3], x[4], x[5], x[6], x[7], x[8], x[9], x[10], x[11], 0, 0, 0, 1) : it.xf.clone();
      if (k && b) m.premultiply(new THREE.Matrix4().makeTranslation(b.getCenter(new THREE.Vector3()).sub(c).multiplyScalar(k)));
      for (const o of [it.mesh, it.back, it.lines]) if (o) o.matrix.copy(m);
    }
    this.invalidate();
  }
  /** Moves whole parts by kept offsets, keyed by instance id anywhere in their path. null puts them back. */
  /** The dimension line of a kept measurement: a line between two points with ticks, or a cross at one; null hides it. */
  dimension(pts: number[][] | null) {
    for (const o of [...this.dims.children]) { this.dims.remove(o); ((o as THREE.Line).geometry as THREE.BufferGeometry).dispose(); }
    if (pts?.length) {
      const m = new THREE.LineBasicMaterial({ color: 0xe8590c, depthTest: false, transparent: true });
      const s = Math.max(0.6, this.half * 0.012), seg: number[] = [];
      if (pts.length >= 2) seg.push(...pts[0], ...pts[1]);
      for (const p of pts) for (const k of [0, 1, 2]) { const a = [...p], b = [...p]; a[k] -= s; b[k] += s; seg.push(...a, ...b); }
      const l = new THREE.LineSegments(new THREE.BufferGeometry().setAttribute("position", new THREE.Float32BufferAttribute(seg, 3)), m);
      l.renderOrder = 5;
      this.dims.add(l);
    }
    this.invalidate();
  }
  /** Milling paths: cutting moves solid, rapid moves dashed; null hides them. */
  toolpaths(p: { cut: number[][]; rapid: number[][] } | null) {
    for (const o of [...this.paths.children]) { this.paths.remove(o); (o as THREE.Line).geometry.dispose(); }
    if (p) {
      const cut = new THREE.LineBasicMaterial({ color: 0x1f7ae0 }), fast = new THREE.LineDashedMaterial({ color: 0xd9534f, dashSize: 2, gapSize: 1.5, transparent: true, opacity: 0.7 });
      for (const [l, m] of [[p.cut, cut], [p.rapid, fast]] as const) for (const c of l) {
        if (c.length < 6) continue;
        const line = new THREE.Line(new THREE.BufferGeometry().setAttribute("position", new THREE.Float32BufferAttribute(c, 3)), m);
        if (m === fast) line.computeLineDistances();
        line.renderOrder = 3;
        this.paths.add(line);
      }
    }
    this.invalidate();
  }
  explodeBy(off: Record<string, number[]> | null) {
    this.exploded = 0;
    for (const it of this.items) {
      const x = this.posed?.[it.path], d = off && it.path ? it.path.split("/").map(p => off[p]).find(Boolean) : null;
      const m = x ? new THREE.Matrix4().set(x[0], x[1], x[2], x[3], x[4], x[5], x[6], x[7], x[8], x[9], x[10], x[11], 0, 0, 0, 1) : it.xf.clone();
      if (d) m.premultiply(new THREE.Matrix4().makeTranslation(d[0], d[1], d[2]));
      for (const o of [it.mesh, it.back, it.lines]) if (o) o.matrix.copy(m);
    }
    this.invalidate();
  }
  xfOf(path: string) { return this.occurrenceXf.get(path) ?? new THREE.Matrix4(); }

  private flat(s: any, base: number, regions: boolean): number {
    const f: Frame = s.sketch.frame, group = new THREE.Group();
    group.matrixAutoUpdate = false;
    group.matrix.copy(s.xf).multiply(new THREE.Matrix4().makeBasis(V(f.x), V(f.y), V(f.z)).setPosition(V(f.o)));
    const pm = (b: number, off = false) => new THREE.ShaderMaterial({ vertexShader: PICK_V, fragmentShader: PICK_F, uniforms: { base: { value: b } }, side: THREE.DoubleSide, polygonOffset: off, polygonOffsetFactor: 1, polygonOffsetUnits: 1 });
    const pg = group.clone(); pg.matrixAutoUpdate = false; pg.matrix.copy(group.matrix);
    const ents = s.sketch.entities;
    const pos: number[] = [], id: number[] = [], col: number[] = [];
    ents.forEach((e: any, k: number) => {
      const c = new THREE.Color(e.construction ? "#8f98a8" : s.sketch.dof === 0 ? (this.dark ? "#d7dde6" : "#20262e") : "#2f7be0");
      for (const l of e.lines) for (let i = 0; i + 1 < l.length; i++) { pos.push(l[i][0], l[i][1], 0, l[i + 1][0], l[i + 1][1], 0); id.push(k, k); col.push(c.r, c.g, c.b, c.r, c.g, c.b); }
    });
    if (pos.length) {
      const g = new THREE.BufferGeometry();
      g.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3)); g.setAttribute("fid", new THREE.Float32BufferAttribute(id, 1)); g.setAttribute("color", new THREE.Float32BufferAttribute(col, 3));
      group.add(new THREE.LineSegments(g, new THREE.LineBasicMaterial({ vertexColors: true, depthTest: true })));
      pg.add(new THREE.LineSegments(g, pm(base)));
      this.fl.push({ ...s, group, base, count: ents.length, kind: "ent", list: ents });
      base += ents.length;
    }
    if (regions && s.sketch.region_mesh) {
      s.sketch.region_mesh.forEach((m: any, k: number) => {
        if (!m) return;
        const g = new THREE.BufferGeometry(), p = new Float32Array((m.p.length / 2) * 3);
        for (let i = 0; i < m.p.length / 2; i++) { p[3 * i] = m.p[2 * i]; p[3 * i + 1] = m.p[2 * i + 1]; }
        g.setAttribute("position", new THREE.BufferAttribute(p, 3)); g.setAttribute("fid", new THREE.BufferAttribute(new Float32Array(m.p.length / 2).fill(k), 1)); g.setIndex(m.i);
        group.add(new THREE.Mesh(g, new THREE.MeshBasicMaterial({ color: "#4a90d9", transparent: true, opacity: 0.22, side: THREE.DoubleSide, depthWrite: false, polygonOffset: true, polygonOffsetFactor: -1 })));
        pg.add(new THREE.Mesh(g, pm(base, false)));
      });
      this.fl.push({ ...s, group, base, count: s.sketch.region_mesh.length, kind: "region", list: s.sketch.regions });
      base += s.sketch.region_mesh.length;
    }
    this.flats.add(group); this.pickScene.add(pg);
    return base;
  }

  private datum(x: any, base: number, origin = false) {
    const s = this.box.isEmpty() ? 30 : Math.max(10, this.box.getSize(new THREE.Vector3()).length() * (origin ? 0.3 : 0.36)), g = new THREE.Group();
    g.matrixAutoUpdate = false;
    const col = origin ? { XY: "#3b6fd0", XZ: "#3e9b57", YZ: "#cf4a4a" }[x.id as string] ?? "#888" : "#c9822b";
    let geo: THREE.BufferGeometry;
    if (x.d.plane) {
      const f: Frame = x.d.plane;
      g.matrix.copy(x.xf).multiply(new THREE.Matrix4().makeBasis(V(f.x), V(f.y), V(f.z)).setPosition(V(f.o)));
      const q = origin ? s : s * 0.8;
      geo = new THREE.PlaneGeometry(q, q);
      if (origin) geo.translate(q * 0.5, q * 0.5, 0);
      g.add(new THREE.Mesh(geo, new THREE.MeshBasicMaterial({ color: col, transparent: true, opacity: origin ? 0.16 : 0.13, side: THREE.DoubleSide, depthWrite: false })));
      g.add(new THREE.LineSegments(new THREE.EdgesGeometry(geo), new THREE.LineBasicMaterial({ color: col, transparent: true, opacity: 0.7 })));
    } else {
      const o: V3 = x.d.axis?.o ?? x.d.point, dir = x.d.axis ? V(x.d.axis.d) : new THREE.Vector3(0, 0, 1);
      g.matrix.copy(x.xf).multiply(new THREE.Matrix4().makeRotationFromQuaternion(new THREE.Quaternion().setFromUnitVectors(new THREE.Vector3(0, 1, 0), dir)).setPosition(V(o)));
      geo = x.d.axis ? new THREE.CylinderGeometry(s * 0.004, s * 0.004, s * 1.4, 6) : new THREE.SphereGeometry(s * 0.015, 10, 8);
      g.add(new THREE.Mesh(geo, new THREE.MeshBasicMaterial({ color: col })));
    }
    geo.setAttribute("fid", new THREE.BufferAttribute(new Float32Array(geo.attributes.position.count), 1));
    const p = new THREE.Mesh(geo, new THREE.ShaderMaterial({ vertexShader: PICK_V, fragmentShader: PICK_F, uniforms: { base: { value: base } }, side: THREE.DoubleSide }));
    p.matrixAutoUpdate = false; p.matrix.copy(g.matrix);
    this.datums.add(g); this.pickScene.add(p);
    this.fl.push({ id: x.id, comp: x.comp, path: x.path, sketch: null, group: g, base, count: 1, kind: "ent", list: [x] });
  }

  // --- picking
  /** The point on a body under the pointer, in view coordinates. */
  hitPoint(x: number, y: number, path?: string): THREE.Vector3 | null {
    const rc = new THREE.Raycaster(), r = this.ray(x, y);
    rc.ray.copy(r);
    // Fat edge lines are rendered over the face but are not the surface the
    // pointer grabbed. Their raycaster also requires a camera; don't visit
    // them at all. For a drag keep the hit on the picked occurrence.
    const surfaces: THREE.Mesh[] = [];
    for (const it of this.items) {
      if (path !== undefined && it.path !== path) continue;
      for (const mesh of [it.mesh, it.back]) {
        if (mesh?.parent === this.bodies && mesh.visible) surfaces.push(mesh);
      }
    }
    const h = rc.intersectObjects(surfaces, false).find(q => !(this.clip && this.clip.distanceToPoint(q.point) < 0));
    return h ? h.point.clone() : null;
  }
  /** Everything near the pointer, nearest first. */
  pick(x: number, y: number, allow: (k: Sel["kind"], s?: Sel) => boolean): Sel | null {
    const c = this.camera() as THREE.OrthographicCamera, n = 17, m = 8;
    c.setViewOffset(this.w, this.h, Math.round(x) - m, Math.round(y) - m, n, n);
    const old = this.r.getRenderTarget(), cc = this.r.getClearColor(new THREE.Color()), ca = this.r.getClearAlpha();
    this.r.setRenderTarget(this.rt); this.r.setClearColor(0, 0); this.r.clear();
    this.r.clippingPlanes = this.clip ? [this.clip] : [];
    this.r.render(this.pickScene, c);
    this.r.readRenderTargetPixels(this.rt, 0, 0, n, n, this.px);
    this.r.clippingPlanes = [];
    this.r.setRenderTarget(old); this.r.setClearColor(cc, ca); c.clearViewOffset();
    let best: { d: number; s: Sel } | null = null;
    const seen = new Set<number>();
    const cells: [number, number, number][] = [];
    for (let j = 0; j < n; j++) for (let i = 0; i < n; i++) cells.push([i, j, Math.hypot(i - m, j - m)]);
    cells.sort((a, b) => a[2] - b[2]);
    for (const [i, j, d] of cells) {
      const o = (j * n + i) * 4, id = this.px[o] + this.px[o + 1] * 256 + this.px[o + 2] * 65536;
      if (!id || seen.has(id)) continue;
      seen.add(id);
      const s = this.resolve(id, x, y);
      for (const q of s) {
        if (!allow(q.kind, q)) continue;
        // edges and points win over the faces behind them, as long as the pointer is close
        const pr = q.kind === "vertex" || q.kind === "sketch_pt" ? d - 14 : q.kind === "edge" || q.kind === "sketch_ent" ? (d > 8 ? 1e9 : d - 9) : d > 0.5 ? 1e9 : q.kind === "region" ? -0.5 : q.kind === "plane" ? 3 : 2;
        if (pr < 1e8 && (!best || pr < best.d)) best = { d: pr, s: q };
      }
    }
    return best?.s ?? null;
  }

  /** Everything under the pointer, nearest first: edges and points close to it, then every face the ray passes,
   *  also hidden ones, with their bodies. For choosing what lies behind what is in front (Alt+click). */
  pickAll(x: number, y: number, allow: (k: Sel["kind"], s?: Sel) => boolean): Sel[] {
    const out: Sel[] = [], key = (q: Sel) => q.kind + "|" + q.path + "|" + q.ref;
    const add = (q: Sel) => { if (allow(q.kind, q) && !out.some(o => key(o) === key(q))) out.push(q); };
    // what the picking buffer sees around the pointer: edges and points close to it
    const near = this.pick(x, y, k => k === "edge" || k === "vertex" || k === "sketch_ent" || k === "sketch_pt");
    if (near) add(near);
    const rc = new THREE.Raycaster(), cam = this.camera();
    rc.setFromCamera(new THREE.Vector2((x / this.w) * 2 - 1, -(y / this.h) * 2 + 1), cam);
    const meshes = this.items.map(i => i.mesh);
    for (const h of rc.intersectObjects(meshes, false)) {
      if (this.clip && this.clip.distanceToPoint(h.point) < 0) continue;
      const it = this.items.find(i => i.mesh === h.object);
      if (!it || h.faceIndex == null) continue;
      const fs = it.g.faceStart, o = h.faceIndex * 3;
      let lo = 0, hi = fs.length - 2;
      while (lo < hi) { const m = (lo + hi + 1) >> 1; if (fs[m] <= o) lo = m; else hi = m - 1; }
      const i = it.g.names?.faces[lo], b = { comp: it.comp, path: it.path, body: it.body.id, mesh: it.body.mesh };
      add({ kind: "face", ref: i?.n ?? "?", at: i?.c, idx: lo, info: i, ...b });
      add({ kind: "body", ref: it.body.id, info: it.body, ...b });
    }
    return out;
  }

  private resolve(id: number, x: number, y: number): Sel[] {
    for (const it of this.items) {
      const nf = it.g.faceStart.length - 1, ne = it.g.edgeStart.length - 1, t = it.g.names;
      const b = { comp: it.comp, path: it.path, body: it.body.id, mesh: it.body.mesh };
      if (id >= it.base && id < it.base + nf) {
        const f = id - it.base, i = t?.faces[f];
        return [{ kind: "face", ref: i?.n ?? "?", at: i?.c, idx: f, info: i, ...b }, { kind: "body", ref: it.body.id, info: it.body, ...b }];
      }
      if (id >= it.ebase && id < it.ebase + ne) {
        const e = id - it.ebase, i = t?.edges[e];
        if (!i || i.t === "seam") return [];
        const r: Sel[] = [{ kind: "edge", ref: i.n, at: i.m, idx: e, info: i, ...b }, { kind: "body", ref: it.body.id, info: it.body, ...b }];
        for (const p of [i.a, i.b] as V3[]) {
          const at = V(p).applyMatrix4(it.xf), q = this.project(at);
          if (this.clip && this.clip.distanceToPoint(at) < 0) continue;
          if (Math.hypot(q[0] - x, q[1] - y) < 8) {
            const v = t.verts.findIndex((v: any) => Math.hypot(v.p[0] - p[0], v.p[1] - p[1], v.p[2] - p[2]) < 1e-5);
            if (v >= 0 && t.verts[v].n) r.unshift({ kind: "vertex", ref: t.verts[v].n, at: t.verts[v].p, idx: v, info: t.verts[v], ...b });
          }
        }
        return r;
      }
    }
    for (const f of this.fl) if (id >= f.base && id < f.base + f.count) {
      const k = id - f.base, b = { comp: f.comp, path: f.path };
      if (!f.sketch) return [{ kind: f.list[0].d.plane ? "plane" : "axis", ref: f.id, info: f.list[0].d, ...b }];
      if (f.kind === "region") return [{ kind: "region", ref: f.id, region: { bounded_by: f.list[k].loops[0], at: f.list[k].point }, idx: k, info: f.list[k], ...b }, { kind: "sketch", ref: f.id, ...b }];
      const e = f.list[k], r: Sel[] = [{ kind: "sketch_ent", ref: `${f.id}.${e.id}`, idx: k, info: e, ...b }, { kind: "sketch", ref: f.id, ...b }];
      for (const [n, p] of Object.entries(e.points) as [string, [number, number]][]) {
        const q = this.project(new THREE.Vector3(p[0], p[1], 0).applyMatrix4(f.group.matrix));
        if (Math.hypot(q[0] - x, q[1] - y) < 8) r.unshift({ kind: "sketch_pt", ref: `${f.id}.${e.id}.${n}`, info: p, ...b });
      }
      return r;
    }
    return [];
  }

  /** Whether all of a selected thing shows inside a screen rectangle: window selection keeps only these. */
  insideBox(s: Sel, x0: number, y0: number, x1: number, y1: number): boolean {
    const v = new THREE.Vector3(), cut = s.kind !== "sketch" && s.kind !== "sketch_ent" && s.kind !== "region" ? this.clip : null, ok = (m: THREE.Matrix4, x: number, y: number, z: number) => { v.set(x, y, z).applyMatrix4(m); if (cut && cut.distanceToPoint(v) < 0) return true; const [px, py] = this.project(v); return px >= x0 && px <= x1 && py >= y0 && py <= y1; };
    const all = (m: THREE.Matrix4, p: ArrayLike<number>, from = 0, to = p.length / 3, step = 1) => { for (let i = from; i < to; i += step) if (!ok(m, p[3 * i], p[3 * i + 1], p[3 * i + 2])) return false; return true; };
    if (s.kind === "sketch" || s.kind === "sketch_ent" || s.kind === "region") {
      for (const f of this.fl.filter(f => f.id === s.ref.split(".")[0] && f.path === s.path)) {
        if (s.kind === "region") {
          const m = f.kind === "region" ? (f.group.children.filter(c => (c as THREE.Mesh).isMesh)[s.idx!] as THREE.Mesh | undefined) : undefined;
          if (m && !all(f.group.matrix, m.geometry.attributes.position.array as ArrayLike<number>)) return false;
          continue;
        }
        const l = f.kind !== "ent" ? [] : s.kind === "sketch" ? f.list : [f.list[s.idx!]];
        for (const e of l.filter(Boolean)) for (const p of e.lines) for (const q of p) if (!ok(f.group.matrix, q[0], q[1], 0)) return false;
      }
      return true;
    }
    for (const it of this.items) {
      if (it.path !== s.path || it.comp !== s.comp) { if (!(s.kind === "instance" && (it.path === s.path || it.path.startsWith(s.path + "/")))) continue; }
      if (s.body && it.body.id !== s.body) continue;
      const pos = it.g.geo.attributes.position.array as ArrayLike<number>, t = it.g.names;
      if (s.kind === "vertex" && s.at) return ok(it.xf, s.at[0], s.at[1], s.at[2]);
      if (s.kind === "edge") {
        const e = s.mesh === it.body.mesh ? s.idx! : t?.edges.findIndex((f: any) => f.n === s.ref) ?? -1;
        if (e >= 0 && e < it.g.edgeStart.length - 1) return all(it.xf, it.g.epos, it.g.edgeStart[e], it.g.edgeStart[e + 1]);
      } else if (s.kind === "face") {
        const f = s.mesh === it.body.mesh ? s.idx! : t?.faces.findIndex((f: any) => f.n === s.ref) ?? -1, ix = it.g.geo.index?.array;
        if (f >= 0 && f < it.g.faceStart.length - 1 && ix) { for (let i = it.g.faceStart[f]; i < it.g.faceStart[f + 1]; i++) { const k = ix[i]; if (!ok(it.xf, pos[3 * k], pos[3 * k + 1], pos[3 * k + 2])) return false; } return true; }
      } else if (!all(it.xf, pos, 0, pos.length / 3, Math.max(1, Math.floor(pos.length / 3 / 4000)))) return false;
    }
    return true;
  }

  // --- highlighting
  mark(into: THREE.Group, list: Sel[], color: string, opacity: number, width: number) {
    into.traverse(o => { if ((o as any).own) (o as any).geometry.dispose(); });
    into.clear();
    for (const s of list) {
      if (s.kind === "region" || s.kind === "sketch" || s.kind === "sketch_ent") {
        for (const f of this.fl.filter(f => f.id === s.ref.split(".")[0] && f.path === s.path && f.sketch)) {
          if (s.kind === "region" && f.kind === "region" && s.idx != null) {
            const m = f.group.children.filter(c => (c as THREE.Mesh).isMesh)[s.idx] as THREE.Mesh;
            if (m) { const c = new THREE.Mesh(m.geometry, new THREE.MeshBasicMaterial({ color, transparent: true, opacity: opacity + 0.15, side: THREE.DoubleSide, depthTest: false })); c.matrixAutoUpdate = false; c.matrix.copy(f.group.matrix); into.add(c); }
          } else if (s.kind !== "region" && f.kind === "ent") {
            const l = s.kind === "sketch" ? f.list : [f.list[s.idx!]].filter(Boolean);
            for (const e of l) for (const p of e.lines) this.line(into, p.flatMap((q: any) => [q[0], q[1], 0]), f.group.matrix, color, width);
          }
        }
        continue;
      }
      if (s.kind === "plane" || s.kind === "axis") {
        for (const f of this.fl.filter(f => f.id === s.ref && !f.sketch)) { const m = f.group.children[0] as THREE.Mesh, c = new THREE.Mesh(m.geometry, new THREE.MeshBasicMaterial({ color, transparent: true, opacity: 0.35, side: THREE.DoubleSide, depthWrite: false })); c.matrixAutoUpdate = false; c.matrix.copy(f.group.matrix); into.add(c); }
        continue;
      }
      for (const it of this.items) {
        const inst = s.kind === "instance" && (it.path === s.path || it.path.startsWith(s.path + "/")), whole = inst || (s.kind === "body" && it.path === s.path && it.comp === s.comp && it.body.id === s.ref) || (s.kind === "component" && it.comp === s.ref);
        if (!whole && (it.path !== s.path || it.comp !== s.comp)) continue;
        if (whole) { const m = new THREE.Mesh(it.g.geo, this.hi(color, opacity)); m.matrixAutoUpdate = false; m.matrix.copy(it.xf); into.add(m); continue; }
        if (s.body && it.body.id !== s.body) continue;
        const t = it.g.names;
        if (s.kind === "face") {
          const f = s.mesh === it.body.mesh ? s.idx! : t?.faces.findIndex((f: any) => f.n === s.ref) ?? -1;
          if (f >= 0 && f < it.g.faceStart.length - 1) {
            const g = new THREE.BufferGeometry(); g.attributes = it.g.geo.attributes; g.index = it.g.geo.index; g.setDrawRange(it.g.faceStart[f], it.g.faceStart[f + 1] - it.g.faceStart[f]); g.boundingSphere = it.g.geo.boundingSphere;
            const m = new THREE.Mesh(g, this.hi(color, opacity + 0.12)); m.matrixAutoUpdate = false; m.matrix.copy(it.xf); into.add(m);
          }
        } else if (s.kind === "edge") {
          const e = s.mesh === it.body.mesh ? s.idx! : t?.edges.findIndex((f: any) => f.n === s.ref) ?? -1;
          if (e >= 0 && e < it.g.edgeStart.length - 1) this.line(into, Array.from(it.g.epos.subarray(it.g.edgeStart[e] * 3, it.g.edgeStart[e + 1] * 3)), it.xf, color, width);
        } else if (s.kind === "vertex" && s.at) {
          const m = new THREE.Points(new THREE.BufferGeometry().setFromPoints([V(s.at)]), new THREE.PointsMaterial({ color, size: 9 * Math.min(devicePixelRatio, 2), sizeAttenuation: false, depthTest: false }));
          m.matrixAutoUpdate = false; m.matrix.copy(it.xf); m.renderOrder = 9; into.add(m);
        }
      }
    }
    this.invalidate();
  }
  private hi(color: string, opacity: number) { return new THREE.MeshBasicMaterial({ color, transparent: true, opacity, depthWrite: false, polygonOffset: true, polygonOffsetFactor: -0.5, side: THREE.DoubleSide }); }
  private line(into: THREE.Group, p: number[], m: THREE.Matrix4, color: string, width: number) {
    if (p.length < 6) return;
    const g = new LineGeometry(); g.setPositions(p);
    const l = new Line2(g, new LineMaterial({ color: new THREE.Color(color).getHex(), linewidth: width, depthTest: false, resolution: new THREE.Vector2(this.w, this.h) } as any));
    l.matrixAutoUpdate = false; l.matrix.copy(m); l.renderOrder = 8; l.frustumCulled = false; (l as any).own = true;
    into.add(l);
  }

  /** Colours of a strength result in place of the bodies. */
  field: THREE.Mesh | null = null;
  showField(b: ArrayBuffer | null, scale = 0) {
    if (this.field) { this.scene.remove(this.field); this.field.geometry.dispose(); this.field = null; }
    this.bodies.visible = !b;
    if (b) {
      const h = new Uint32Array(b, 0, 2), top = new Float32Array(b, 8, 2)[0], nv = h[0], nt = h[1];
      let o = 16;
      const F = (k: number) => { const a = new Float32Array(b.slice(o, o + k * 4)); o += k * 4; return a; };
      const pos = F(nv * 3), nrm = F(nv * 3), u = F(nv * 3), s = F(nv), idx = new Uint32Array(b.slice(o, o + nt * 12));
      if (scale) for (let i = 0; i < pos.length; i++) pos[i] += u[i] * scale;
      const col = new Float32Array(nv * 3), K = [[0, 40, 80, 220], [0.25, 30, 190, 230], [0.5, 60, 200, 80], [0.75, 245, 210, 40], [1, 225, 40, 30]];
      for (let i = 0; i < nv; i++) {
        const t = Math.min(1, Math.max(0, s[i] / top)), k = Math.min(3, Math.floor(t * 4)), f = (t - K[k][0]) * 4;
        for (let c = 0; c < 3; c++) col[i * 3 + c] = (K[k][c + 1] + (K[k + 1][c + 1] - K[k][c + 1]) * f) / 255;
      }
      const g = new THREE.BufferGeometry();
      g.setAttribute("position", new THREE.BufferAttribute(pos, 3)); g.setAttribute("normal", new THREE.BufferAttribute(nrm, 3)); g.setAttribute("color", new THREE.BufferAttribute(col, 3)); g.setIndex(new THREE.BufferAttribute(idx, 1));
      this.field = new THREE.Mesh(g, new THREE.MeshLambertMaterial({ vertexColors: true, side: THREE.DoubleSide }));
      this.scene.add(this.field);
    }
    this.invalidate();
  }

  setClip(f: Frame | null, flip = false) {
    this.clip = f ? new THREE.Plane(V(f.z).multiplyScalar(flip ? 1 : -1), V(f.o).dot(V(f.z)) * (flip ? -1 : 1)) : null;
    // a face lying exactly in the plane would be cut pixel by pixel and show as noise: keep it whole
    if (this.clip) this.clip.constant += 0.005;
    this.mats.clear();
  }
  setDark(d: boolean) { this.dark = d; this.mats.clear(); (this.grid.material as THREE.ShaderMaterial).uniforms.col.value.set(d ? 0x77808f : 0x7d8796); (this.grid.material as THREE.ShaderMaterial).uniforms.alpha.value = d ? 0.42 : 0.5; }
}

export const ORIGIN: Record<string, Frame> = {
  XY: { o: [0, 0, 0], x: [1, 0, 0], y: [0, 1, 0], z: [0, 0, 1] },
  XZ: { o: [0, 0, 0], x: [1, 0, 0], y: [0, 0, 1], z: [0, -1, 0] },
  YZ: { o: [0, 0, 0], x: [0, 1, 0], y: [0, 0, 1], z: [1, 0, 0] },
};
export { THREE, V as vec };
