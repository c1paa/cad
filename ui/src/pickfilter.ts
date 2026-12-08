// What a field of a feature dialog takes from the view: one table from the parameter type of crates/core/src/spec.rs (Ty)
// to the things that can be picked for it (decisions/0025). Idea from FreeCAD's selection filter
// (src/Gui/Selection/SelectionFilter.y), our own code. No imports besides types: tests/pickfilter.mjs loads it alone.
import type { Sel } from "./store";

type Kind = Sel["kind"];
/** One kind of thing, and when given, which of them: `only` looks at the pick's `info` (topology of a face or an edge,
 *  the sketch entity). A pick whose info is not known yet is refused by a rule with `only`. */
export interface Rule { kind: Kind; only?: (info: any) => boolean }
export interface Filter { rules: Rule[]; /** what to pick, shown in the empty field */ hint: string }

const flat = (f: any) => f?.t === "plane";
const straight = (e: any) => e?.t === "line";
const round = (e: any) => e?.t === "circle" || e?.t === "arc";

/** By parameter type (Ty in snake case, as the API sends it). */
export const BY_TYPE: Record<string, Filter> = {
  profile: { rules: [{ kind: "region" }, { kind: "sketch" }, { kind: "face", only: flat }], hint: "Pick a sketch, its regions or a flat face" },
  plane: { rules: [{ kind: "plane" }, { kind: "face", only: flat }, { kind: "sketch" }], hint: "Pick a plane, a flat face or a sketch" },
  axis: {
    rules: [{ kind: "axis" }, { kind: "edge", only: straight }, { kind: "face", only: (f: any) => f?.t === "cylinder" }, { kind: "sketch_ent", only: (e: any) => e?.type === "line" }],
    hint: "Pick a straight edge, a cylindrical face, a sketch line or an axis",
  },
  point: { rules: [{ kind: "vertex" }, { kind: "sketch_pt" }, { kind: "edge", only: round }], hint: "Pick a vertex, a circular edge (its centre) or a sketch point" },
  faces: { rules: [{ kind: "face" }], hint: "Pick faces" },
  edges: { rules: [{ kind: "edge" }], hint: "Pick edges" },
  bodies: { rules: [{ kind: "body" }], hint: "Pick bodies" },
  sketch: { rules: [{ kind: "sketch" }], hint: "Pick a sketch" },
  features: { rules: [{ kind: "feature" }], hint: "Pick features in the timeline" },
};
const curves: Filter = { rules: [{ kind: "sketch" }, { kind: "sketch_ent" }, { kind: "edge" }], hint: "Pick a sketch, sketch curves or edges" };
const planes: Filter = { rules: [{ kind: "plane" }, { kind: "face" }], hint: "Pick a plane or a face" };
/** Parameters of type `any` that still take picks, by name. */
export const BY_NAME: Record<string, Filter> = {
  path: curves, curves, boundary: curves, by: planes, planes,
  // datum modes (decisions/0042): a curve for normal_to, tangent and on; faces or a body for center_of
  normal_to: { rules: [...curves.rules, { kind: "axis" }], hint: "Pick an edge, a sketch curve or an axis" }, tangent: curves, on: { rules: [...curves.rules, { kind: "axis" }], hint: "Pick an edge, a sketch curve or an axis" },
  center_of: { rules: [{ kind: "face" }, { kind: "body" }], hint: "Pick faces or a body" },
  sections: { rules: [{ kind: "region" }, { kind: "sketch" }, { kind: "face", only: flat }, { kind: "vertex" }], hint: "Pick sketches or flat faces in order" },
  points: { rules: [{ kind: "vertex" }, { kind: "sketch_pt" }], hint: "Pick vertices or sketch points" },
};

export const filterOf = (p: { type: string; name: string } | null | undefined): Filter | null => (p ? BY_TYPE[p.type] ?? (p.type === "any" ? BY_NAME[p.name] : undefined) ?? null : null);
/** Kinds a parameter takes; empty when it is not picked in the view. */
export const kindsOf = (p: { type: string; name: string }): Kind[] => [...new Set(filterOf(p)?.rules.map(r => r.kind) ?? [])];
/** Whether a pick fits a parameter. */
export function accepts(p: { type: string; name: string } | null | undefined, s: { kind: Kind; info?: any }): boolean {
  return !!filterOf(p)?.rules.some(r => r.kind === s.kind && (!r.only || r.only(s.info)));
}
