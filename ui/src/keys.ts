// Keyboard shortcuts: one key per action, ready-made layouts for people coming from other CAD, and own changes.
import { signal } from "@preact/signals";

export type Layout = "tenon" | "fusion" | "onshape";
const load = <T,>(k: string, d: T): T => { try { const v = localStorage.getItem(k); return v ? JSON.parse(v) : d; } catch { return d; } };
export const layout = signal<Layout>(load("keys.layout", "tenon"));
/** keys a person set: action id -> key such as "e" or "shift+e"; "" switches a key off */
export const own = signal<Record<string, string>>(load("keys.own", {}));

// Only what differs from Tenon's own keys. Ids are those of the toolbar.
const LAYOUTS: Record<Layout, Record<string, string>> = {
  tenon: {},
  // Autodesk Fusion: E extrude, Q press pull, F fillet, H hole, J joint, M move, I measure, S the shortcut box
  fusion: { newsketch: "", offset_face: "q", sfillet: "", project: "p", spoint: "", polygon: "", crect: "" },
  // Onshape: feature keys with Shift, sketch keys on their own, Q for construction, U to use (project)
  onshape: { newsketch: "shift+s", extrude: "shift+e", revolve: "shift+w", fillet: "shift+f", chamfer: "shift+c", hole: "shift+h", offset_face: "", sfillet: "shift+f", project: "u", construction: "q", joint: "shift+j", moveinst: "shift+m", measure: "shift+i" },
};

export function setLayout(l: Layout) { layout.value = l; localStorage.setItem("keys.layout", JSON.stringify(l)); }
export function setOwn(id: string, key: string | null) {
  const o = { ...own.value };
  if (key === null) delete o[id]; else o[id] = key;
  // a key does one thing: whoever had it loses it
  if (key) for (const [k, v] of Object.entries(o)) if (k !== id && v === key) o[k] = "";
  own.value = o;
  localStorage.setItem("keys.own", JSON.stringify(o));
}
export function resetOwn() { own.value = {}; localStorage.removeItem("keys.own"); }

/** The key of an action now. */
export function keyOf(id: string, base?: string): string | undefined {
  own.value; layout.value;
  const k = own.value[id] ?? LAYOUTS[layout.value][id] ?? base;
  return k || undefined;
}
/** "shift+e" from a key press; null for keys that are not shortcuts. */
export function pressed(e: KeyboardEvent): string | null {
  const k = e.key.toLowerCase();
  if (["shift", "control", "alt", "meta", "escape", "enter", "tab", "backspace", "delete"].includes(k)) return null;
  if (e.metaKey || e.ctrlKey || e.altKey) return null;
  const base = e.code.startsWith("Key") ? e.code.slice(3).toLowerCase() : e.code.startsWith("Digit") ? e.code.slice(5) : k;
  return (e.shiftKey && base.length === 1 && base !== "?" ? "shift+" : "") + base;
}
export const show = (k?: string) => (k ? k.split("+").map(x => (x === "shift" ? "⇧" : x.toUpperCase())).join("") : "");

/** Keys that are not tied to toolbar actions. */
export const FIXED: [string, string][] = [
  ["⌘K / S", "Search commands"], ["⇧/", "Keyboard shortcuts"], ["⌘Z", "Undo"], ["⇧⌘Z", "Redo"], ["⌘S", "Save"], ["⇧⌘S", "Save as"], ["⌘O", "Open"], ["⌘N", "New"], ["F6", "Fit view"],
  ["Enter", "OK"], ["Esc", "Cancel"], ["Delete", "Delete"], ["⌥ click", "Choose what lies under the pointer"],
];
