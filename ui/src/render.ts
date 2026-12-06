// Photo-real pictures: the parts as the view shows them, with materials that look like what they are made of, lit by a
// studio and traced path by path on the graphics card. The picture gets cleaner with every sample.
import * as THREE from "three";
import { WebGLPathTracer, GradientEquirectTexture } from "three-gpu-pathtracer";
import type { Viewport } from "./viewport";
import type { Doc } from "./store";

export type Env = "studio" | "daylight" | "dark" | "sunset";
export const ENVS: Env[] = ["studio", "daylight", "dark", "sunset"];
/** sky above, ground below, how bright, the background, the key light's colour and strength */
const LIGHT: Record<Env, { top: string; bottom: string; k: number; bg: [string, string]; key: string; ki: number }> = {
  studio: { top: "#ffffff", bottom: "#8c9099", k: 0.9, bg: ["#f4f5f7", "#c9ccd2"], key: "#ffffff", ki: 9 },
  daylight: { top: "#9cc4ff", bottom: "#b8a98f", k: 1.1, bg: ["#cfe3ff", "#eef2f6"], key: "#fff3e0", ki: 12 },
  dark: { top: "#3a3f48", bottom: "#0b0c0e", k: 0.5, bg: ["#23262c", "#08090b"], key: "#ffffff", ki: 16 },
  sunset: { top: "#ffb37a", bottom: "#3b2a40", k: 0.8, bg: ["#ffcf9e", "#5a3d55"], key: "#ffb070", ki: 14 },
};

/** How a part looks, from the name of what it is made of. */
export function surface(material: string, color: string): THREE.MeshPhysicalMaterial {
  const m = (material || "").toLowerCase(), c = new THREE.Color(color || "#9aa3ad");
  const has = (...w: string[]) => w.some(x => m.includes(x));
  const metal = (tint: string, rough: number) => new THREE.MeshPhysicalMaterial({ color: c.clone().lerp(new THREE.Color(tint), 0.75), metalness: 1, roughness: rough });
  if (has("stainless", "нерж")) return metal("#c9ccd0", 0.18);
  if (has("steel", "iron", "сталь", "чугун")) return metal("#a9adb3", 0.3);
  if (has("alumin", "алюмин")) return metal("#d3d7dc", 0.34);
  if (has("titan", "титан")) return metal("#b7b3ab", 0.32);
  if (has("brass", "латун")) return metal("#d8b46a", 0.22);
  if (has("bronze", "бронз")) return metal("#b8864b", 0.3);
  if (has("copper", "медь")) return metal("#d3895d", 0.22);
  if (has("gold", "золот")) return metal("#e6c35c", 0.15);
  if (has("glass", "стекл")) return new THREE.MeshPhysicalMaterial({ color: "#ffffff", metalness: 0, roughness: 0.02, transmission: 1, ior: 1.5, thickness: 2 });
  if (has("acrylic", "pmma", "polycarb", "акрил", "оргстек")) return new THREE.MeshPhysicalMaterial({ color: c.clone().lerp(new THREE.Color("#ffffff"), 0.6), metalness: 0, roughness: 0.05, transmission: 0.9, ior: 1.49, thickness: 3 });
  if (has("rubber", "tpu", "резин", "силикон", "silicone")) return new THREE.MeshPhysicalMaterial({ color: c, metalness: 0, roughness: 0.85 });
  if (has("oak", "pine", "wood", "birch", "walnut", "plywood", "mdf", "дуб", "сосн", "дерев", "берёз", "берез", "фанер")) return new THREE.MeshPhysicalMaterial({ color: c, metalness: 0, roughness: 0.62, sheen: 0.3 });
  // plastics and anything else: a little gloss
  return new THREE.MeshPhysicalMaterial({ color: c, metalness: 0, roughness: 0.42, clearcoat: 0.25, clearcoatRoughness: 0.35 });
}

function gradient(a: string, b: string) {
  const c = document.createElement("canvas"); c.width = 2; c.height = 256;
  const g = c.getContext("2d")!, l = g.createLinearGradient(0, 0, 0, 256);
  l.addColorStop(0, a); l.addColorStop(1, b); g.fillStyle = l; g.fillRect(0, 0, 2, 256);
  const t = new THREE.CanvasTexture(c); t.colorSpace = THREE.SRGBColorSpace; return t;
}

/** A scene of what the view shows right now, where it shows it (moved, taken apart), dressed for a photo. */
export function sceneOf(vp: Viewport, doc: Doc, env: Env, floor = true): THREE.Scene {
  const s = new THREE.Scene(), L = LIGHT[env], mats = new Map<string, THREE.Material>();
  const box = new THREE.Box3();
  for (const it of vp.items) {
    if (!it.mesh.parent) continue;
    const comp = doc.components[it.comp], k = (comp?.material ?? "") + "|" + it.body.color;
    let m = mats.get(k);
    if (!m) { m = surface(comp?.material ?? "", it.body.color); mats.set(k, m); }
    const g = it.g.geo.clone(); g.deleteAttribute("fid");
    const mesh = new THREE.Mesh(g, m);
    mesh.matrixAutoUpdate = false; mesh.matrix.copy(it.mesh.matrix); mesh.matrixWorldNeedsUpdate = true;
    s.add(mesh);
    box.union(g.boundingBox!.clone().applyMatrix4(it.mesh.matrix));
  }
  const env2 = new GradientEquirectTexture(512);
  env2.topColor.set(L.top); env2.bottomColor.set(L.bottom); env2.exponent = 1.6; env2.update();
  s.environment = env2; s.environmentIntensity = L.k;
  s.background = gradient(L.bg[0], L.bg[1]);
  const size = box.isEmpty() ? 100 : box.getSize(new THREE.Vector3()).length(), c = box.isEmpty() ? new THREE.Vector3() : box.getCenter(new THREE.Vector3());
  // a soft key light above and to the front left, as large as the model, so highlights are long and shadows soft
  const key = new THREE.RectAreaLight(L.key, L.ki, size * 0.9, size * 0.9);
  key.position.copy(c).add(new THREE.Vector3(-0.6, -0.8, 1.3).multiplyScalar(size)); key.lookAt(c);
  s.add(key);
  if (floor && !box.isEmpty()) {
    const f = new THREE.Mesh(new THREE.CircleGeometry(size * 6, 64), new THREE.MeshPhysicalMaterial({ color: env === "dark" ? "#1a1c20" : "#e9eaec", roughness: 0.9, metalness: 0 }));
    f.position.set(c.x, c.y, box.min.z - size * 0.0005);
    s.add(f);
  }
  s.updateMatrixWorld(true);
  return s;
}

/** A perspective camera that shows what the view shows (an orthographic view is matched at the middle). */
export function cameraOf(vp: Viewport, aspect: number): THREE.PerspectiveCamera {
  const fov = 30, d = vp.half / Math.tan((fov / 2) * Math.PI / 180);
  const c = new THREE.PerspectiveCamera(fov, aspect, Math.max(d * 0.01, 0.01), d * 50 + 1e4);
  c.position.copy(vp.target).add(new THREE.Vector3(0, 0, 1).applyQuaternion(vp.q).multiplyScalar(d));
  c.quaternion.copy(vp.q);
  c.updateProjectionMatrix(); c.updateMatrixWorld();
  return c;
}

/** The tracer with its own canvas. */
export class Tracer {
  canvas = document.createElement("canvas");
  r: THREE.WebGLRenderer;
  pt: WebGLPathTracer;
  cam = new THREE.PerspectiveCamera();
  scene: THREE.Scene | null = null;
  constructor() {
    this.r = new THREE.WebGLRenderer({ canvas: this.canvas, antialias: false, preserveDrawingBuffer: true, powerPreference: "high-performance" });
    this.r.toneMapping = THREE.ACESFilmicToneMapping; this.r.toneMappingExposure = 1;
    this.r.outputColorSpace = THREE.SRGBColorSpace;
    this.pt = new WebGLPathTracer(this.r);
    this.pt.bounces = 6; this.pt.transmissiveBounces = 8; this.pt.filterGlossyFactor = 0.5; this.pt.minSamples = 1; this.pt.renderDelay = 0; this.pt.fadeDuration = 0;
    this.pt.tiles.set(2, 2);
  }
  size(w: number, h: number, ratio = 1) { this.r.setPixelRatio(ratio); this.r.setSize(w, h, false); this.cam.aspect = w / h; this.cam.updateProjectionMatrix(); }
  /** Takes the scene (slow: the triangles are sorted for tracing) and the camera. */
  set(scene: THREE.Scene, cam: THREE.PerspectiveCamera) {
    this.disposeScene();
    this.scene = scene; this.view(cam, false);
    this.pt.setScene(scene, this.cam);
  }
  /** Only the camera moved: tracing starts over without sorting again. */
  view(cam: THREE.PerspectiveCamera, update = true) {
    const a = this.cam.aspect;
    this.cam.copy(cam); this.cam.aspect = a; this.cam.updateProjectionMatrix(); this.cam.updateMatrixWorld();
    if (update) this.pt.updateCamera();
  }
  sample() { this.pt.renderSample(); return this.pt.samples; }
  get samples() { return this.pt.samples; }
  png(): string { return this.canvas.toDataURL("image/png"); }
  private disposeScene() {
    const s = this.scene; if (!s) return;
    s.traverse(o => { const m = o as THREE.Mesh; if (m.isMesh) m.geometry.dispose(); });
    (s.background as THREE.Texture | null)?.dispose(); (s.environment as THREE.Texture | null)?.dispose();
    this.scene = null;
  }
  dispose() { this.disposeScene(); this.pt.dispose(); this.r.dispose(); this.canvas.remove(); }
}
