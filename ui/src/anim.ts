// Animations: key moments of the camera, the parts taken apart and a motion study playing, eased into each other.
// The same keys as the animation tool keeps in the document.
import * as THREE from "three";
import type { Viewport } from "./viewport";

export interface Key { t: number; yaw: number; pitch: number; size?: number; target?: number[]; explode?: number; step?: number; motion?: number; ease?: "smooth" | "linear" }
export interface Anim { id?: string; name: string; component?: string; seconds: number; keys: Key[]; motion?: string | null; explode_view?: string | null; look?: any }
/** Where everything is at one moment. Missing channels are not driven. */
export interface State { yaw: number; pitch: number; size?: number; target?: number[]; explode?: number; step?: number; motion?: number }

const CH = ["yaw", "pitch", "size", "explode", "step", "motion", "tx", "ty", "tz"] as const;
type Ch = typeof CH[number];
const val = (k: Key, c: Ch): number | undefined => (c === "tx" ? k.target?.[0] : c === "ty" ? k.target?.[1] : c === "tz" ? k.target?.[2] : (k as any)[c]);

/** in at rest, out at full speed, and the reverse; with both, smoothstep */
const easeIn = (u: number) => 2 * u * u - u * u * u, easeOut = (u: number) => 1 - easeIn(1 - u), both = (u: number) => u * u * (3 - 2 * u);

/** The state at time t (seconds). Between smooth keys a Catmull-Rom curve, which starts and ends at rest; linear keys go straight. */
export function sample(a: Anim, t: number): State {
  const ks = [...a.keys].sort((x, y) => x.t - y.t), o: any = {};
  if (!ks.length) return { yaw: -45, pitch: 25 };
  for (const c of CH) {
    // the keys that give this channel; the others hold it. Taking apart and motions start from rest unless a key says
    const l = ks.filter(k => val(k, c) != null).map(k => ({ t: k.t, v: val(k, c)!, ease: k.ease }));
    if (!l.length) continue;
    if ((c === "explode" || c === "step" || c === "motion") && l[0].t > ks[0].t) l.unshift({ t: ks[0].t, v: 0, ease: ks[0].ease });
    const n = l.length, v = (i: number) => l[Math.max(0, Math.min(n - 1, i))].v, tt = (i: number) => l[Math.max(0, Math.min(n - 1, i))].t;
    if (t <= l[0].t || n === 1) { o[c] = v(0); continue; }
    if (t >= l[n - 1].t) { o[c] = v(n - 1); continue; }
    let i = 0; while (t > l[i + 1].t) i++;
    const dt = Math.max(1e-9, tt(i + 1) - tt(i));
    let u = (t - tt(i)) / dt;
    if (l[i].ease === "linear" && l[i + 1].ease === "linear") { o[c] = v(i) + (v(i + 1) - v(i)) * u; continue; }
    const first = i === 0 || l[i].ease === "linear", last = i === n - 2 || l[i + 1].ease === "linear";
    u = first && last ? both(u) : first ? easeIn(u) : last ? easeOut(u) : u;
    // tangents at the keys, in value per unit of u: none where the curve turns back or stands still (no overshoot)
    const slope = (j: number) => (v(j + 1) - v(j)) / Math.max(1e-9, tt(j + 1) - tt(j));
    const tan = (j: number) => { const a = slope(j - 1), b = slope(j), m = (v(j + 1) - v(j - 1)) / Math.max(1e-9, tt(j + 1) - tt(j - 1)); return a * b <= 0 ? 0 : Math.sign(m) * Math.min(Math.abs(m), 3 * Math.min(Math.abs(a), Math.abs(b))) * dt; };
    const p0 = v(i), p1 = v(i + 1), m0 = first ? 0 : tan(i), m1 = last ? 0 : tan(i + 1);
    const u2 = u * u, u3 = u2 * u;
    o[c] = first && last ? p0 + (p1 - p0) * u : (2 * u3 - 3 * u2 + 1) * p0 + (u3 - 2 * u2 + u) * m0 + (-2 * u3 + 3 * u2) * p1 + (u3 - u2) * m1;
  }
  const s: State = { yaw: o.yaw ?? -45, pitch: o.pitch ?? 25 };
  if (o.size != null) s.size = o.size;
  if (o.tx != null) s.target = [o.tx, o.ty ?? 0, o.tz ?? 0];
  for (const k of ["explode", "step", "motion"] as const) if (o[k] != null) s[k] = o[k];
  return s;
}

/** The camera turn for a yaw and pitch in degrees, Z up. */
export function quatOf(yaw: number, pitch: number) {
  const y = (yaw * Math.PI) / 180, p = (pitch * Math.PI) / 180;
  const z = new THREE.Vector3(Math.cos(p) * Math.cos(y), Math.cos(p) * Math.sin(y), Math.sin(p)).normalize();
  const x = new THREE.Vector3(0, 0, 1).cross(z);
  if (x.lengthSq() < 1e-9) x.set(Math.sin(y), -Math.cos(y), 0);
  x.normalize();
  const yy = z.clone().cross(x);
  return new THREE.Quaternion().setFromRotationMatrix(new THREE.Matrix4().makeBasis(x, yy, z));
}

/** A key of the view as it is now, the turn taken the short way from the key before. */
export function keyOf(vp: Viewport, t: number, prev?: Key): Key {
  const b = new THREE.Vector3(0, 0, 1).applyQuaternion(vp.q);
  let yaw = (Math.atan2(b.y, b.x) * 180) / Math.PI;
  const pitch = (Math.asin(Math.max(-1, Math.min(1, b.z))) * 180) / Math.PI;
  if (prev) yaw += Math.round((prev.yaw - yaw) / 360) * 360;
  const r = (x: number) => Math.round(x * 100) / 100;
  return { t: r(t), yaw: r(yaw), pitch: r(pitch), size: r(vp.half * 2), target: [r(vp.target.x), r(vp.target.y), r(vp.target.z)], ease: "smooth" };
}

/** Placements of a motion study at a fraction 0..1 of the way, turns slerped between its frames. */
export function motionAt(frames: Record<string, number[]>[], k: number): Record<string, number[]> | null {
  if (!frames?.length) return null;
  const x = Math.max(0, Math.min(1, k)) * (frames.length - 1), i = Math.min(frames.length - 2, Math.floor(x)), u = x - i;
  if (frames.length === 1 || u < 1e-6) return frames[Math.max(0, i)];
  const a = frames[i], b = frames[i + 1], o: Record<string, number[]> = {};
  const M = (x: number[]) => new THREE.Matrix4().set(x[0], x[1], x[2], x[3], x[4], x[5], x[6], x[7], x[8], x[9], x[10], x[11], 0, 0, 0, 1);
  for (const p of Object.keys(a)) {
    if (!b[p]) { o[p] = a[p]; continue; }
    const pa = new THREE.Vector3(), qa = new THREE.Quaternion(), sa = new THREE.Vector3(), pb = new THREE.Vector3(), qb = new THREE.Quaternion(), sb = new THREE.Vector3();
    M(a[p]).decompose(pa, qa, sa); M(b[p]).decompose(pb, qb, sb);
    const m = new THREE.Matrix4().compose(pa.lerp(pb, u), qa.slerp(qb, u), sa.lerp(sb, u)).elements;
    o[p] = [m[0], m[4], m[8], m[12], m[1], m[5], m[9], m[13], m[2], m[6], m[10], m[14]];
  }
  return o;
}

/** Ready-made animations, the same as the tool's presets. */
export function preset(kind: "turntable" | "explode" | "motion", seconds: number, steps?: number): Key[] {
  const s = seconds, p = 22;
  if (kind === "turntable") return [{ t: 0, yaw: -45, pitch: p, ease: "linear" }, { t: s, yaw: 315, pitch: p, ease: "linear" }];
  if (kind === "motion") return [{ t: 0, yaw: -50, pitch: p, motion: 0 }, { t: s, yaw: -20, pitch: p, motion: 1 }];
  const lo = steps != null ? { step: 0 } : { explode: 0 }, hi = steps != null ? { step: steps } : { explode: 1 };
  return [{ t: 0, yaw: -60, pitch: p, ...lo }, { t: s * 0.1, yaw: -55, pitch: p, ...lo }, { t: s * 0.45, yaw: -20, pitch: p, ...hi }, { t: s * 0.6, yaw: 0, pitch: p, ...hi }, { t: s * 0.95, yaw: 30, pitch: p, ...lo }, { t: s, yaw: 32, pitch: p, ...lo }];
}
