// Run against an isolated Tenon instance: node tests/workspace.mjs <serve URL> [screenshot directory]
import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { join } from "node:path";
import { chromium } from "playwright";

const [, , url, shots] = process.argv;
assert.ok(url, "Pass the address printed by tenon serve");
if (shots) await mkdir(shots, { recursive: true });
const browser = await chromium.launch();
const errors = [];
const run = (page, tool, args) => page.evaluate(([n, a]) => window.__tenon.S.run(n, a), [tool, args]);
const shot = (page, name) => shots && page.screenshot({ path: join(shots, name + ".png") });
const within = async (control, page) => {
  const b = await control.boundingBox(), viewport = page.viewportSize();
  assert.ok(b && b.x >= 0 && b.y >= 0 && b.x + b.width <= viewport.width + 1 && b.y + b.height <= viewport.height + 1, JSON.stringify(b));
};
try {
  const page = await browser.newPage({ viewport: { width: 1400, height: 900 }, locale: "en-US", colorScheme: "light" });
  page.on("pageerror", e => errors.push(e.message));
  await page.goto(url);
  const start = page.getByRole("button", { name: /New design/ });
  await start.waitFor();
  await shot(page, "01-start");
  await start.click();
  await page.getByText("New operations appear here").waitFor();
  assert.ok(await page.getByRole("button", { name: "Save", exact: true }).isEnabled());
  await page.evaluate(() => document.documentElement.classList.add("native"));
  const [logo, designTab, firstTool] = await Promise.all([
    page.locator(".brand-tenon").boundingBox(), page.getByRole("tab", { name: "Solid", exact: true }).boundingBox(),
    page.locator('.tb[data-id="newsketch"]').boundingBox(),
  ]);
  assert.ok(logo && logo.x < 24, "The native header has no traffic-light spacer");
  assert.ok(designTab && designTab.x < 24 && firstTool && firstTool.x < 28, "Tabs and tools start from the left");
  assert.equal(await page.locator(".design-switch").count(), 0);
  assert.equal(await page.locator(".top .homebtn").count(), 0, "Tenon is the only home button in the header");
  await page.getByRole("button", { name: "Tenon", exact: true }).click();
  await start.waitFor();
  await page.locator(".tabx").first().click();
  await start.waitFor({ state: "hidden" });
  console.log("ok   New design, empty timeline and Save");

  await page.getByRole("button", { name: "Search commands", exact: true }).click();
  await page.locator(".pal input").fill("extrude");
  await page.locator(".pal button").filter({ hasText: "Extrude" }).first().waitFor();
  await page.keyboard.press("Escape");
  await page.locator(".pal").waitFor({ state: "hidden" });
  const solid = page.getByRole("tab", { name: "Solid", exact: true });
  await solid.focus();
  await page.keyboard.press("ArrowRight");
  assert.equal(await page.getByRole("tab", { name: "Surfaces", exact: true }).getAttribute("aria-selected"), "true");
  await page.keyboard.press("Home");
  assert.equal(await solid.getAttribute("aria-selected"), "true");
  assert.equal(await page.locator('.tb[data-id="extrude"]').getAttribute("aria-label"), "Extrude");
  assert.match(await page.locator('.tb[data-id="extrude"]').getAttribute("title"), /^Extrude/);
  assert.equal(await page.locator('.tb[data-id="extrude"]').textContent(), "");
  await page.getByRole("button", { name: "More commands: Create", exact: true }).click();
  await page.locator(".menu").getByRole("button", { name: /Thicken/ }).waitFor();
  await page.keyboard.press("Escape");
  await page.locator(".menu").waitFor({ state: "hidden" });
  console.log("ok   Search, keyboard workspace navigation and ribbon overflow");

  const sketch = await run(page, "sketch", { plane: "XY", name: "Mount sketch", shapes: [{ type: "rect", center: [0, 0], w: 70, h: 45 }, { type: "circle", center: [17, 0], d: 12 }, { type: "circle", center: [-17, 0], d: 12 }] });
  await run(page, "feature_add", { type: "extrude", name: "Mount plate", params: { profile: "Mount sketch", distance: 9 } });
  await page.waitForFunction(() => window.__view?.bodies?.children?.length > 0);
  await page.locator('.fi[title^="Mount plate"]').waitFor();
  const collapse = page.getByRole("button", { name: "Collapse model tree", exact: true });
  await collapse.click();
  assert.equal(await page.getByRole("button", { name: "Expand model tree", exact: true }).getAttribute("aria-expanded"), "false");
  assert.ok(!(await page.locator("#model-tree").isVisible()));
  await page.getByRole("button", { name: "Expand model tree", exact: true }).click();
  assert.ok(await page.locator("#model-tree").isVisible());
  assert.ok(await page.locator(".tree .ey").first().evaluate(el => Number(getComputedStyle(el).opacity) >= .8));
  await page.getByRole("button", { name: "Fit", exact: true }).click();
  await page.waitForTimeout(350);
  await shot(page, "02-model");
  console.log("ok   Real geometry, model tree and timeline");

  await page.locator('.tb[data-id="extrude"]').click();
  const extrude = page.locator(".pane.dlg");
  const ops = extrude.getByRole("group", { name: "Operation", exact: true });
  const expectedOps = ["Join bodies", "Cut material", "Keep intersection", "New Body"];
  for (const name of expectedOps) {
    const button = ops.getByRole("button", { name, exact: true });
    await button.click();
    assert.equal(await button.getAttribute("aria-pressed"), "true");
    assert.ok((await button.textContent()).trim());
  }
  assert.equal(await ops.locator("svg").count(), 4);
  const outline = await ops.locator("svg").evaluateAll(icons => icons.map(svg => [...svg.querySelectorAll("path")].map(path => path.getAttribute("d")).filter(Boolean).join(" ")));
  assert.ok(outline.every(Boolean));
  assert.equal(new Set(outline).size, 4);
  const direction = extrude.getByRole("group", { name: "Direction", exact: true });
  await direction.getByRole("button", { name: "Two Sides" }).click();
  await extrude.locator('svg[data-icon="extent_two"]').waitFor();
  await direction.getByRole("button", { name: "Symmetric" }).click();
  await extrude.locator('svg[data-icon="extent_sym"]').waitFor();
  await shot(page, "02-extrude-reference");
  await extrude.locator(".foot").getByRole("button", { name: "Cancel", exact: true }).click();
  await extrude.waitFor({ state: "hidden" });
  console.log("ok   Four visually distinct operations and distinct symmetric / two-side extent glyphs");

  await page.locator('.tb[data-id="hole"]').click();
  await page.getByText("Click a flat face where you want the center of the hole.").waitFor();
  const viewport = await page.locator(".view").boundingBox();
  await page.mouse.click(viewport.x + viewport.width * .5, viewport.y + viewport.height * .44);
  await page.getByText("Click again on the same face to add another hole.").waitFor();
  await page.locator(".pane.dlg .foot").getByRole("button", { name: "OK", exact: true }).click();
  await page.waitForFunction(() => window.__tenon.S.doc.value.components.root.features.some(f => f.type === "hole"));
  console.log("ok   Hole guidance follows the actual face click and the operation commits");

  await page.getByRole("tab", { name: "Simulation", exact: true }).click();
  await page.locator('.tb[data-id="motion"]').waitFor();
  await page.locator('.tb[data-id="study"]').waitFor();
  await shot(page, "03-simulation");
  await solid.click();

  await page.setViewportSize({ width: 850, height: 640 });
  await page.evaluate(id => window.__tenon.C.editSketch(id), sketch.feature ?? sketch.id);
  const finish = page.getByRole("button", { name: "Finish Sketch", exact: true });
  await finish.waitFor();
  await within(finish, page);
  const forward = page.getByRole("button", { name: "Scroll tools right", exact: true });
  const back = page.getByRole("button", { name: "Scroll tools left", exact: true });
  await forward.click();
  await page.waitForFunction(() => document.getElementById("ribbon-tools").scrollLeft > 50);
  await back.click();
  await page.waitForFunction(() => document.getElementById("ribbon-tools").scrollLeft <= 2);
  await page.locator(".ribbon .grps").evaluate(e => e.scrollLeft = e.scrollWidth);
  await within(finish, page);
  await page.locator(".ribbon .grps").evaluate(e => e.scrollLeft = 0);
  await shot(page, "04-sketch");
  await finish.click();
  await finish.waitFor({ state: "hidden" });
  console.log("ok   Labeled Simulation, keyboard-accessible scrolling and pinned Finish Sketch at 850 px");

  // a line drawn on from the end of an arc, roughly along its tangent, becomes tangent to it (decisions/0016)
  const arcSketch = await run(page, "sketch", { plane: "XY", name: "Arc sketch", shapes: [{ type: "arc", c: [0, 0], r: 20, start: -90, end: 0 }, { type: "line", a: [-10, 40], b: [40, 40] }] });
  const arcId = arcSketch.feature ?? arcSketch.id;
  await page.waitForFunction(id => window.__tenon.S.comp.value?.sketches?.[id], arcId);
  await page.evaluate(id => window.__tenon.C.editSketch(id), arcId);
  await finish.waitFor();
  await page.evaluate(() => { const S = window.__tenon.S; S.sketching.value = { ...S.sketching.value, tool: "line" }; });
  const sk = page.locator("svg.sk");
  await sk.waitFor();
  const screen = (x, y) => sk.evaluate((el, [x, y]) => { const r = el.getBoundingClientRect(), q = window.__tenon.C.vp.value.project([x, y, 0]); return [r.left + q[0], r.top + q[1]]; }, [x, y]);
  // the view still turns towards the sketch plane for a moment: wait until the arc's end stays put
  for (let last = null, i = 0; i < 50; i++) { const now = JSON.stringify(await screen(20, 0)); if (now === last) break; last = now; await page.waitForTimeout(100); }
  const clickAt = async ([x, y]) => { await page.mouse.move(x - 6, y - 4); await page.mouse.move(x, y, { steps: 3 }); await page.mouse.down(); await page.mouse.up(); };
  const sketchView = () => page.evaluate(id => window.__tenon.S.comp.value.sketches[id], arcId);
  const before = await sketchView(), arcEnt = before.entities.find(e => e.type === "arc");
  await clickAt(await screen(...arcEnt.points.b));
  // 4° off the tangent, which runs in +y from (20, 0)
  await clickAt(await screen(20 + 6 * Math.tan((4 * Math.PI) / 180), 6));
  await page.waitForFunction(([id, n]) => window.__tenon.S.comp.value.sketches[id].entities.length > n, [arcId, before.entities.length]);
  const drawn = await sketchView(), line = drawn.entities.find(e => e.type === "line" && !before.entities.some(x => x.id === e.id));
  const has = (type, ...of) => drawn.constraints.some(c => c.type === type && of.every(r => c.of.includes(r)));
  assert.ok(has("tangent", line.id, arcEnt.id), JSON.stringify(drawn.constraints));
  assert.ok(has("coincident", line.id + ".a", arcEnt.id + ".b"), JSON.stringify(drawn.constraints));
  assert.ok(Math.abs(line.points.a[0] - line.points.b[0]) < 1e-6, "the line lies along the tangent");
  await page.keyboard.press("Escape");
  await finish.click();
  await finish.waitFor({ state: "hidden" });
  console.log("ok   A line from the end of an arc snaps to its tangent and is constrained tangent");

  await page.close();
  const dark = await browser.newPage({ viewport: { width: 1000, height: 720 }, locale: "ru-RU", colorScheme: "dark" });
  dark.on("pageerror", e => errors.push(e.message));
  await dark.goto(url);
  await dark.locator(".top").getByRole("button", { name: "Создать", exact: true }).click();
  const ruSolid = dark.getByRole("tab", { name: "Тело", exact: true });
  await ruSolid.waitFor();
  await dark.locator(".browser-hd").getByText("Браузер", { exact: true }).waitFor();
  await dark.waitForFunction(() => document.documentElement.classList.contains("dark") && !!window.__tenon?.C.vp.value && !!window.__tenon?.S.doc.value);
  await dark.locator('.tb[data-id="extrude"]').click();
  await dark.locator(".pane.dlg").waitFor();
  await within(dark.locator(".pane.dlg"), dark);
  await shot(dark, "05-dark-ru");
  assert.deepEqual(errors, []);
  console.log("ok   Russian dark theme and command panel laid out without page errors");
} finally {
  await browser.close();
}
