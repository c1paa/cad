// The window in a real browser, against a running `tenon serve`: what people do first, and no errors on the way.
//   node tests/smoke.mjs "http://127.0.0.1:7717/?t=TOKEN"
import { chromium } from "playwright";

const url = process.argv[2];
if (!url) { console.error("usage: node tests/smoke.mjs <address printed by tenon serve>"); process.exit(2); }
const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1400, height: 900 } });
const errors = [];
page.on("pageerror", e => errors.push(e.message));
const calls = [];
page.on("response", async r => {
  const u = r.url();
  if (!u.includes("/api/tool/")) return;
  let e = ""; try { const j = await r.json(); e = j?.error ?? ""; } catch {}
  calls.push(u.split("/api/tool/")[1].split("?")[0] + " " + r.status() + (e ? " " + e : ""));
});
page.on("response", r => { if (r.status() >= 400) errors.push(r.status() + " " + r.url().replace(/t=\w+/, "t=…")); });
page.on("console", m => { if (m.type() === "error") errors.push(m.text()); });
const step = async (name, f) => {
  try { await f(); console.log("ok   " + name); }
  catch (e) {
    console.log("FAIL " + name + ": " + e.message);
    // what the page shows, so the log alone says why
    const st = await page.evaluate(() => { const S = window.__tenon?.S; return { docId: S?.docId?.value, docs: S?.app?.value?.docs?.map(d => d.id), doc: !!S?.doc?.value, dialog: S?.dialog?.value?.kind, toasts: S?.toasts?.value?.map(t => t.text), busy: S?.busy?.value }; }).catch(x => x.message);
    console.log("     state " + JSON.stringify(st));
    if (errors.length) console.log("     errors " + errors.join(" | "));
    console.log("     tool calls " + (calls.slice(-8).join(" | ") || "none"));
    await page.screenshot({ path: "tests/failure.png" }); await browser.close(); process.exit(1); }
};
const S = () => page.evaluate(() => !!window.__tenon);
const run = (tool, args) => page.evaluate(([n, a]) => window.__tenon.S.run(n, a), [tool, args]);

await step("the window opens", async () => {
  await page.goto(url);
  await page.waitForFunction(() => window.__tenon?.S?.app?.value, null, { timeout: 30000 });
  await S();
});
await step("New makes a document", async () => {
  await page.locator(".card").first().click();
  await page.waitForFunction(() => window.__tenon.S.doc.value?.components?.root, null, { timeout: 15000 });
});
await step("a part built with the tools shows in the tree and the view", async () => {
  await run("sketch", { plane: "XY", name: "Base", shapes: [{ type: "rect", center: [0, 0], w: 60, h: 40 }, { type: "circle", center: [15, 0], d: 6.6 }] });
  await run("feature_add", { type: "extrude", name: "Plate", params: { profile: "Base", distance: 5 } });
  await page.waitForFunction(() => window.__tenon.S.doc.value.components.root.bodies.length === 1, null, { timeout: 15000 });
  // the timeline shows icons, its entries carry the name in the title
  await page.locator('.fi[title^="Plate"]').first().waitFor({ timeout: 5000 });
  // the mesh comes after the document; bodies is a three.js group
  await page.waitForFunction(() => (window.__view?.bodies?.children?.length ?? 0) > 0, null, { timeout: 15000 }).catch(() => { throw new Error("no body in the 3D view"); });
});
await step("requirements show in the status bar", async () => {
  await run("require", { expr: "holes(6.6) == 1 && size_max <= 60" });
  await page.locator(".chip.req").waitFor({ timeout: 10000 });
  const t = await page.locator(".chip.req").textContent();
  if (!t.includes("1/1")) throw new Error("chip says " + t);
  await page.locator(".chip.req").click();
  await page.getByRole("dialog").waitFor();
  await page.keyboard.press("Escape");
});
await step("Shift+/ opens the keyboard shortcuts", async () => {
  await page.locator(".view").click({ position: { x: 5, y: 300 } });
  await page.keyboard.press("Shift+Slash");
  await page.locator(".keys").waitFor({ timeout: 5000 });
  await page.keyboard.press("Escape");
});
await step("a click on a face brings the commands next to it", async () => {
  const box = await page.locator(".view").boundingBox();
  for (const [dx, dy] of [[0, 0], [20, 20], [-30, 10], [40, -20]]) {
    await page.mouse.click(box.x + box.width / 2 + dx, box.y + box.height / 2 + dy);
    if (await page.locator(".ctxbar").isVisible()) return;
  }
  throw new Error("no bar after clicking the part");
});
await step("with the Onshape mouse a left drag selects in a box", async () => {
  await page.keyboard.press("Escape");
  await page.evaluate(() => window.__tenon.Keys.setMouse("onshape"));
  const box = await page.locator(".view").boundingBox(), cx = box.x + box.width / 2, cy = box.y + box.height / 2;
  // right to left: a crossing box takes whatever it touches (left to right takes only what is wholly inside)
  await page.mouse.move(cx + 250, cy + 200);
  await page.mouse.down();
  await page.mouse.move(cx, cy, { steps: 5 });
  await page.locator(".selbox.cross").waitFor({ timeout: 2000 });
  await page.mouse.move(cx - 250, cy - 200, { steps: 5 });
  await page.mouse.up();
  const n = await page.evaluate(() => window.__tenon.S.sel.value.length);
  await page.evaluate(() => window.__tenon.Keys.setMouse("tenon"));
  if (n < 1) throw new Error("nothing selected");
});
await step("the toolbar tabs switch, Manufacture has milling", async () => {
  await page.locator('.ws button', { hasText: /^(Manufacture|Производство)$/ }).click();
  await page.locator('.tb[data-id="cam"]').waitFor({ timeout: 3000 });
  await page.locator('.ws button', { hasText: /^(Solid|Тело)$/ }).click();
  await page.locator('.tb[data-id="extrude"]').waitFor({ timeout: 3000 });
});
await step("the render tab plays a turntable and closes it", async () => {
  await page.locator('.ws button', { hasText: /^(Render|Рендер)$/ }).click();
  await page.locator('.tb[data-id="turntable"]').click();
  await page.locator('.pane.anim').waitFor({ timeout: 3000 });
  await page.locator('.pane.anim input[type=range]').fill("4");
  await page.locator('.pane.anim button[aria-label="Закрыть"], .pane.anim button[aria-label="Close"]').click();
  await page.locator('.ws button', { hasText: /^(Solid|Тело)$/ }).click();
});
await step("zebra and curvature draw without shader errors", async () => {
  for (const look of ["zebra", "curvature", ""]) {
    await page.evaluate(l => { const S = window.__tenon.S; S.opts.value = { ...S.opts.value, look: l }; }, look);
    await page.waitForTimeout(400);
  }
});
await step("the drawing dialog shows a sheet with a roughness note", async () => {
  await page.evaluate(() => (window.__tenon.S.dialog.value = { kind: "drawing" }));
  await page.locator(".drw-sheet svg").waitFor({ timeout: 15000 });
  // Ra is the same in both languages; the placeholder is only a localized example.
  const roughness = page.locator(".drw-opts .fld").filter({ has: page.locator("label", { hasText: /, Ra$/ }) }).locator("input");
  await roughness.fill("1.6");
  await roughness.press("Tab");
  await page.locator(".drw-sheet svg text", { hasText: "Ra 1.6" }).waitFor({ timeout: 15000 });
  await page.evaluate(() => (window.__tenon.S.dialog.value = null));
});
await step("command search knows names from SolidWorks", async () => {
  await page.locator(".view").click({ position: { x: 5, y: 300 } });
  await page.keyboard.press(process.platform === "darwin" ? "Meta+k" : "Control+k");
  // a name Tenon does not use itself, so the match is shown with where it comes from
  await page.locator(".pal input").fill("extruded boss");
  await page.locator(".pal .l button", { hasText: "SolidWorks: Extruded Boss/Base" }).waitFor({ timeout: 3000 });
  await page.keyboard.press("Escape");
});
await step("undo takes the requirement back", async () => {
  await page.keyboard.press("Escape");
  await page.keyboard.press(process.platform === "darwin" ? "Meta+z" : "Control+z");
  await page.waitForFunction(() => (window.__tenon.S.doc.value.requirements ?? []).length === 0, null, { timeout: 10000 });
});
await step("the first lesson starts in a new document and lights the Sketch button", async () => {
  await page.evaluate(() => window.__tenon.Lesson.start("first_part"));
  await page.locator(".lesson").waitFor({ timeout: 10000 });
  const t = await page.locator(".lesson").textContent();
  if (!t.includes("1/7")) throw new Error("lesson says " + t);
  await page.locator('.tb.hl[data-id="newsketch"]').waitFor({ timeout: 3000 });
  await run("sketch", { plane: "XY", shapes: [{ type: "rect", center: [0, 0], w: 40, h: 30 }, { type: "circle", center: [0, 0], d: 10 }] });
  await page.waitForFunction(() => /4\/7/.test(document.querySelector(".lesson")?.textContent ?? ""), null, { timeout: 10000 });
});
await step("no errors in the page", async () => {
  if (errors.length) throw new Error(errors.join(" | "));
});
await browser.close();
