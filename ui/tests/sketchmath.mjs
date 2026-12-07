// Geometry of drawing in a sketch, without a browser: node tests/sketchmath.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { transformSync } from "esbuild";

const src = transformSync(readFileSync(new URL("../src/sketchmath.ts", import.meta.url), "utf8"), { loader: "ts", format: "esm" }).code;
const M = await import("data:text/javascript;base64," + Buffer.from(src).toString("base64"));
const near = (a, b, eps = 1e-9) => assert.ok(Math.hypot(a[0] - b[0], a[1] - b[1]) < eps, `${JSON.stringify(a)} != ${JSON.stringify(b)}`);
const test = (name, f) => { f(); console.log("ok   " + name); };

test("an arc leaves its end b along the counter-clockwise tangent", () => {
  // quarter arc around the origin from (10,0) to (0,10): at b it goes on in -x
  const arc = { id: "e1", type: "arc", points: { c: [0, 0], a: [10, 0], b: [0, 10] } };
  near(M.leaving([arc], "e1.b"), [-1, 0]);
  near(M.leaving([arc], "e1.a"), [0, -1]);
});

test("the pointer near the tangent is laid onto it, far from it is left alone", () => {
  const a = [0, 10], d = [-1, 0];
  const c = [-20, 10 + 20 * Math.tan((5 * Math.PI) / 180)]; // 5° off
  near(M.alongTangent(a, d, c), [-20, 10]);
  assert.equal(M.alongTangent(a, d, [-20, 10 + 20 * Math.tan((12 * Math.PI) / 180)]), null);
  assert.equal(M.alongTangent(a, d, [20, 10]), null, "backwards is not tangent");
});

test("Shift rounds the direction to 15° and keeps the length", () => {
  const s = M.stepAngle([0, 0], [10 * Math.cos(0.55), 10 * Math.sin(0.55)]); // 31.5°
  assert.equal(s.deg, 30);
  near(s.p, [10 * Math.cos(Math.PI / 6), 10 * Math.sin(Math.PI / 6)]);
  assert.equal(s.hv, undefined);
  const h = M.stepAngle([1, 2], [11, 2.9]);
  assert.equal(h.hv, "horizontal");
  assert.equal(h.p[1], 2);
  const v = M.stepAngle([1, 2], [0.5, -8]);
  assert.equal(v.hv, "vertical");
  assert.equal(v.deg, -90);
  assert.equal(v.p[0], 1);
});

test("lines within 3° of an axis are horizontal or vertical", () => {
  assert.equal(M.nearAxis([0, 0], [10, 0.4]), "horizontal");
  assert.equal(M.nearAxis([0, 0], [-10, 0.6]), null);
  assert.equal(M.nearAxis([0, 0], [0.3, -10]), "vertical");
});

test("the middle of a line and of an arc", () => {
  near(M.midOf({ type: "line", points: { a: [0, 0], b: [4, 2] } }), [2, 1]);
  // counter-clockwise from (10,0) to (0,10): the middle is at 45°
  near(M.midOf({ type: "arc", points: { c: [0, 0], a: [10, 0], b: [0, 10] } }), [10 * Math.SQRT1_2, 10 * Math.SQRT1_2]);
  // the long way round: from (0,10) counter-clockwise to (10,0) passes through 225°
  near(M.midOf({ type: "arc", points: { c: [0, 0], a: [0, 10], b: [10, 0] } }), [-10 * Math.SQRT1_2, -10 * Math.SQRT1_2]);
  assert.equal(M.midOf({ type: "circle", points: { c: [0, 0] } }), null);
});

test("a 3-point arc started at the end of a curve snaps onto the tangent arc", () => {
  const a = [0, 0], d = [1, 0], b = [10, 10];
  const m = M.tangentArcMid(a, d, b);
  // the arc leaving (0,0) along +x and ending at (10,10) has its centre at (0,10)
  near(m, [10 * Math.SQRT1_2, 10 - 10 * Math.SQRT1_2]);
  near(M.arcStartDir(a, m, b), d, 1e-9);
  // the long way: ending behind the start
  const m2 = M.tangentArcMid(a, d, [-10, 10]);
  near(m2, [10 * Math.SQRT1_2, 10 + 10 * Math.SQRT1_2]);
  near(M.arcStartDir(a, m2, [-10, 10]), d, 1e-9);
  assert.equal(M.tangentArcMid(a, d, [5, 0]), null);
});

test("a line drawn on from an arc's end carries coincident and tangent", () => {
  const b = M.build("line", [[0, 10], [-20, 10]], [{ ref: "e1.b", pt: true }, { tan: "e1" }], { sides: 6, count: 3, ty: {}, alt: false, sel: [], ents: [] });
  assert.deepEqual(b.link(["$1.1"]), [{ type: "coincident", of: ["$1.1.a", "e1.b"] }, { type: "tangent", of: ["$1.1", "e1"] }]);
  const m = M.build("line", [[2, 1], [2, 9]], [{ ref: "e2", mid: "line" }, { hv: "vertical" }], { sides: 6, count: 3, ty: {}, alt: false, sel: [], ents: [] });
  assert.deepEqual(m.link(["$1.1"]), [{ type: "midpoint", of: ["$1.1.a", "e2"] }, { type: "vertical", of: ["$1.1"] }]);
});
