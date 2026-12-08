// The table of what each dialog field takes from the view (decisions/0025), without a browser: node tests/pickfilter.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { transformSync } from "esbuild";

const src = transformSync(readFileSync(new URL("../src/pickfilter.ts", import.meta.url), "utf8"), { loader: "ts", format: "esm" }).code;
const F = await import("data:text/javascript;base64," + Buffer.from(src).toString("base64"));
const test = (name, f) => { f(); console.log("ok   " + name); };
const P = (type, name = "x") => ({ type, name });
const face = t => ({ kind: "face", info: { t } }), edge = t => ({ kind: "edge", info: { t } });

test("Edges take edges only: a face is not an edge", () => {
  assert.ok(F.accepts(P("edges"), edge("line")));
  assert.ok(F.accepts(P("edges"), edge("circle")));
  assert.ok(!F.accepts(P("edges"), face("plane")));
  assert.ok(!F.accepts(P("edges"), { kind: "body" }));
  assert.deepEqual(F.kindsOf(P("edges")), ["edge"]);
});

test("Faces take any face and nothing else", () => {
  for (const t of ["plane", "cylinder", "spline"]) assert.ok(F.accepts(P("faces"), face(t)));
  assert.ok(!F.accepts(P("faces"), edge("line")));
  assert.ok(!F.accepts(P("faces"), { kind: "vertex" }));
});

test("Axis: straight edges, cylindrical faces, sketch lines, axes", () => {
  const a = P("axis");
  assert.ok(F.accepts(a, edge("line")));
  assert.ok(!F.accepts(a, edge("circle")));
  assert.ok(F.accepts(a, face("cylinder")));
  assert.ok(!F.accepts(a, face("plane")));
  assert.ok(F.accepts(a, { kind: "sketch_ent", info: { type: "line" } }));
  assert.ok(!F.accepts(a, { kind: "sketch_ent", info: { type: "arc" } }));
  assert.ok(F.accepts(a, { kind: "axis" }));
  assert.ok(!F.accepts(a, { kind: "vertex" }));
});

test("Point: vertices, centres of circles, sketch points", () => {
  const p = P("point");
  assert.ok(F.accepts(p, { kind: "vertex" }));
  assert.ok(F.accepts(p, { kind: "sketch_pt" }));
  assert.ok(F.accepts(p, edge("circle")));
  assert.ok(F.accepts(p, edge("arc")));
  assert.ok(!F.accepts(p, edge("line")));
  assert.ok(!F.accepts(p, face("plane")));
});

test("Planes and profiles take flat faces only", () => {
  assert.ok(F.accepts(P("plane"), face("plane")));
  assert.ok(!F.accepts(P("plane"), face("cylinder")));
  assert.ok(F.accepts(P("profile"), { kind: "region" }));
  assert.ok(!F.accepts(P("profile"), face("cone")));
});

test("A rule that looks at the pick refuses it while its topology is unknown", () => {
  assert.ok(!F.accepts(P("axis"), { kind: "edge" }));
  assert.ok(F.accepts(P("edges"), { kind: "edge" }));
});

test("Fields of type any are found by name; others take nothing", () => {
  assert.ok(F.accepts(P("any", "path"), { kind: "sketch_ent", info: { type: "arc" } }));
  assert.ok(F.accepts(P("any", "by"), face("cylinder")));
  assert.ok(!F.accepts(P("any", "factor"), face("plane")));
  assert.deepEqual(F.kindsOf(P("length")), []);
  assert.equal(F.filterOf(P("length")), null);
});

test("Every filter says what to pick", () => {
  for (const f of [...Object.values(F.BY_TYPE), ...Object.values(F.BY_NAME)]) assert.match(f.hint, /^Pick /);
});
