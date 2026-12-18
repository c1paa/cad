// Units of the window (decisions/0051): the document keeps millimetres and degrees, the window shows and reads the units
// the document chose. A bare number typed in a field means the chosen unit; one with a unit means that unit.
import * as S from "./store";

export const LENGTHS: [string, number][] = [["mm", 1], ["cm", 10], ["m", 1000], ["in", 25.4], ["ft", 304.8]];
export const ANGLES: [string, number][] = [["deg", 1], ["rad", 180 / Math.PI]];
export type Dim = "length" | "angle";

export const lenUnit = () => S.doc.value?.units || "mm";
export const angUnit = () => S.doc.value?.angle_units || "deg";
export const decimals = () => S.doc.value?.decimals ?? 2;
const factor = (d: Dim) => (d === "length" ? LENGTHS.find(u => u[0] === lenUnit())?.[1] : ANGLES.find(u => u[0] === angUnit())?.[1]) ?? 1;
const unit = (d: Dim) => (d === "length" ? lenUnit() : angUnit());
/** The unit is the default one: numbers go as they are and nothing changes for old documents. */
const plain = (d: Dim) => factor(d) === 1;
const round = (x: number, n = decimals()) => +x.toFixed(n);

/** A length in mm (or an angle in degrees) as a number in the chosen unit. */
export const toUnit = (v: number, d: Dim = "length") => v / factor(d);
/** A length in mm shown in the chosen unit: "12.5 mm", "0.49 in". */
export const fmt = (v: number, d: Dim = "length", n = decimals()) => `${round(toUnit(v, d), n)}${d === "angle" && unit(d) === "deg" ? "°" : " " + unit(d)}`;
/** A length in mm squared or cubed: area 2, volume 3. */
export const fmtPow = (v: number, p: 2 | 3, n = decimals()) => `${round(v / factor("length") ** p, n)} ${lenUnit()}${p === 2 ? "²" : "³"}`;

/** Kept measures remain in model units for expressions; only their captions change. */
export function fmtMeasurement(value?: number | number[], source = "mm"): string {
  if (value == null) return "";
  const d = source === "deg" ? "angle" : "length", power = source === "mm2" ? 2 : source === "mm3" ? 3 : 1;
  const known = ["mm", "deg", "mm2", "mm3"].includes(source);
  const scale = known ? factor(d) ** power : 1;
  const suffix = !known ? (source ? " " + source : "") : d === "angle" && unit(d) === "deg" ? "°" : " " + unit(d) + (power === 2 ? "²" : power === 3 ? "³" : "");
  return (Array.isArray(value) ? value : [value]).map(x => round(x / scale)).join(", ") + suffix;
}

/** What a field shows for a stored value: numbers are mm or degrees, so they are converted; expressions stay as written. */
export function shown(v: any, d?: Dim): string {
  if (v == null) return "";
  if (!d) return String(v);
  // defaults come as "1 mm" or "118 deg": in other units they are shown converted, like any stored number
  const q = typeof v === "string" ? /^\s*(-?[\d.]+)\s*(mm|deg|°)?\s*$/.exec(v) : null;
  if (q && (q[2] || !plain(d))) v = +q[1];
  if (typeof v !== "number") return String(v);
  return fmt(v, d);
}
/** What a field sends for what was typed: a bare number gets the chosen unit, so the document still reads it right. */
export function typed(s: string, d?: Dim): any {
  s = s.trim();
  if (s === "") return null;
  if (isNaN(+s)) return s;
  return !d || plain(d) ? +s : `${+s} ${unit(d)}`;
}
/** A dimension typed in the sketcher, as a number in mm or degrees for the solver; null when it is not a plain number. */
export function fromUnit(s: string, d: Dim = "length"): number | null {
  s = s.trim();
  return s !== "" && !isNaN(+s) ? +s * factor(d) : null;
}
