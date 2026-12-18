// Exercise document-unit formatting and mutually exclusive mode transitions, without a window.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { transformSync } from "esbuild";

async function load(file, prepare = x => x) {
  const src = prepare(readFileSync(new URL("../src/" + file + ".ts", import.meta.url), "utf8"));
  const { code } = transformSync(src, {loader: "ts", format: "esm"});
  return import("data:text/javascript;base64," + Buffer.from(code).toString("base64"));
}
const { modeOf, modeFields, modeReady } = await load("chamfer-mode");
assert.equal(modeOf({d: 1}), "equal");
assert.equal(modeOf({d2: 50}), "two");
assert.equal(modeOf({d2: 50, angle: 30}), "angle"); // legacy precedence
assert.deepEqual(modeFields("angle", {d:1, d2:50}), {angle:45, d2:null});
assert.deepEqual(modeFields("two", {d:1, angle:30}), {angle:null, d2:1});
assert.deepEqual(modeFields("equal", {d:1, angle:30}), {angle:null, d2:null});
assert.ok(!modeReady("angle", {angle:""}));
assert.ok(!modeReady("two", {d2:null}));
assert.ok(modeReady("angle", {angle:"angleParameter"}));
const U = await load("units", x => x.replace('import * as S from "./store";', 'const S = {doc: {get value(){ return globalThis.testUnits }}};'));
globalThis.testUnits = {units:"mm", angle_units:"deg", decimals:2};
assert.equal(U.fmtMeasurement(10, "mm"), "10 mm");
assert.equal(U.fmtMeasurement(30, "deg"), "30°");
globalThis.testUnits = {units:"in", angle_units:"rad", decimals:2};
assert.equal(U.fmtMeasurement(10, "mm"), "0.39 in");
assert.equal(U.fmtMeasurement([25.4,0,50.8], "mm"), "1, 0, 2 in");
assert.equal(U.fmtMeasurement(25.4**2, "mm2"), "1 in²");
assert.equal(U.fmtMeasurement(25.4**3, "mm3"), "1 in³");
assert.equal(U.fmtMeasurement(180, "deg"), "3.14 rad");
globalThis.testUnits = {units:"mm", decimals:3};
assert.equal(U.fmtMeasurement(10.1234, "mm"), "10.123 mm");
console.log("ok   Chamfer mode transitions, document length, angle, area, volume and vector units");
