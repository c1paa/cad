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

// --- the mouse: which button turns, moves and zooms the view, as in the program people come from
export type Mouse = "tenon" | "fusion" | "onshape" | "solidworks";
export const mouse = signal<Mouse>(load("mouse", "tenon"));
/** two fingers on a trackpad turn the view instead of moving it (Shift swaps); the key changed with the default (decisions/0067) */
export const padOrbit = signal<boolean>(load("pad.turn", false));
export function setMouse(m: Mouse) { mouse.value = m; localStorage.setItem("mouse", JSON.stringify(m)); }
export function setPadOrbit(on: boolean) { padOrbit.value = on; localStorage.setItem("pad.turn", JSON.stringify(on)); }
/** select: a part under the pointer is dragged along its joints, empty space draws a selection box */
export type Drag = "orbit" | "pan" | "zoom" | "box" | "select" | null;
/** How to turn and move the view with the current mouse scheme, for a hint to people who drag with the left button. */
export function navHint(m: Mouse): string {
  return { tenon: "Turn the view with the right mouse button or Shift and two fingers on a trackpad, move it with the middle button or two fingers. Change this in Settings.",
    onshape: "Turn the view with the right mouse button, move it with Ctrl + right or the middle one. Change this in Settings.",
    fusion: "Turn the view with Shift + middle mouse button, move it with the middle one. Change this in Settings.",
    solidworks: "Turn the view with the middle mouse button, move it with Ctrl + middle. Change this in Settings." }[m];
}
/** What dragging with a button does. button: 0 left, 1 middle, 2 right. */
export function dragMode(m: Mouse, button: number, k: { shift: boolean; ctrl: boolean; inCommand: boolean }): Drag {
  const left: Drag = k.inCommand ? null : "select";
  switch (m) {
    // Fusion: middle moves, Shift+middle turns, left drags a selection box
    case "fusion": return button === 1 ? (k.shift ? "orbit" : "pan") : button === 0 ? left : null;
    // Onshape: right turns, Ctrl+right or middle moves
    case "onshape": return button === 2 ? (k.ctrl ? "pan" : "orbit") : button === 1 ? "pan" : button === 0 ? left : null;
    // SolidWorks: middle turns, Ctrl+middle moves, Shift+middle zooms
    case "solidworks": return button === 1 ? (k.ctrl ? "pan" : k.shift ? "zoom" : "orbit") : button === 0 ? left : null;
    // Tenon: left selects or drags a part, right turns, middle moves, Shift swaps
    default: return button === 1 ? (k.shift ? "orbit" : "pan") : button === 2 ? (k.shift ? "pan" : "orbit") : k.shift && !k.inCommand ? "box" : left;
  }
}
export const MOUSE_HELP: Record<Mouse, [string, string][]> = {
  tenon: [["Right drag, Shift+two fingers", "Turn"], ["Middle drag, Shift+right, two fingers", "Move view"], ["Wheel, pinch", "Zoom"], ["Left drag", "Select in a box"], ["Left drag on a part", "Move it along its joints"], ["Middle double-click", "Centre the view there"]],
  fusion: [["Shift+middle drag", "Turn"], ["Middle drag", "Move view"], ["Wheel, pinch", "Zoom"], ["Left drag", "Select in a box"], ["Left drag on a part", "Move it along its joints"], ["Middle double-click", "Centre the view there"]],
  onshape: [["Right drag", "Turn"], ["Ctrl+right, middle drag", "Move view"], ["Wheel, pinch", "Zoom"], ["Left drag", "Select in a box"], ["Left drag on a part", "Move it along its joints"], ["Middle double-click", "Centre the view there"]],
  solidworks: [["Middle drag", "Turn"], ["Ctrl+middle drag", "Move view"], ["Shift+middle drag, wheel", "Zoom"], ["Left drag", "Select in a box"], ["Left drag on a part", "Move it along its joints"], ["Middle double-click", "Centre the view there"]],
};

// --- the toolbar: which variant of a tool sits on it, which commands are hidden, which ones are kept in sight
export const variant = signal<Record<string, string>>(load("tb.variant", {}));
/** commands taken off the toolbar (they stay in the search and in the menus) */
export const hidden = signal<string[]>(load("tb.hidden", []));
/** commands kept on the toolbar even where there is no room for them */
export const pinned = signal<string[]>(load("tb.pinned", []));
const save = (k: string, v: unknown) => { try { localStorage.setItem(k, JSON.stringify(v)); } catch { /* private window */ } };
export function setVariant(family: string, id: string) { variant.value = { ...variant.value, [family]: id }; save("tb.variant", variant.value); }
export function toggleHidden(id: string) { hidden.value = hidden.value.includes(id) ? hidden.value.filter(x => x !== id) : [...hidden.value, id]; save("tb.hidden", hidden.value); if (hidden.value.includes(id)) setPinned(id, false); }
export function setPinned(id: string, on: boolean) { pinned.value = on ? [...new Set([...pinned.value, id])] : pinned.value.filter(x => x !== id); save("tb.pinned", pinned.value); if (on && hidden.value.includes(id)) toggleHidden(id); }
export function resetToolbar() { hidden.value = []; pinned.value = []; variant.value = {}; for (const k of ["tb.hidden", "tb.pinned", "tb.variant"]) localStorage.removeItem(k); }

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
