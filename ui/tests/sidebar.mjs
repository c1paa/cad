import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { join } from "node:path";
import { chromium } from "playwright";

const [, , url, evidence] = process.argv;
assert.ok(url, "Pass the address printed by tenon serve");
if (evidence) await mkdir(evidence, { recursive: true });
const browser = await chromium.launch();

try {
  const page = await browser.newPage({ viewport: { width: 1400, height: 900 }, locale: "en-US", colorScheme: "dark" });
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  await page.goto(url);
  await page.getByRole("button", { name: /New design/ }).click();
  const tree = page.getByRole("complementary", { name: "Model tree" });
  await tree.waitFor();
  assert.equal(await page.locator(".workspace-rail").count(), 0, "No vertical launcher");
  const act = async name => {
    await tree.getByRole("button", { name: "Browser options", exact: true }).click();
    await page.locator(".menu").getByRole("button", { name, exact: true }).click();
  };
  assert.equal(await tree.getByText("Units: mm", { exact: true }).count(), 0, "Units live in the toolbar, not the tree");
  await page.locator('.bar [data-id="params"]').waitFor();
  await page.locator('.bar [data-id="units"]').waitFor();
  await tree.getByRole("button", { name: "Named Views", exact: true }).click();
  await tree.getByRole("button", { name: "View from top", exact: true }).click();
  await tree.getByRole("button", { name: "Named Views", exact: true }).click();
  const origin = tree.locator(".ti").filter({hasText: /^Origin$/});
  await origin.getByRole("button", { name: "Show", exact: true }).click();
  await origin.getByRole("button", { name: "Hide", exact: true }).waitFor();
  await origin.getByRole("button", { name: "Hide", exact: true }).click();
  const shortTree = await tree.boundingBox();
  assert.ok(shortTree.height < 210 && shortTree.x < 10, "The empty tree hugs its rows and the left edge");
  const run = (tool, args) => page.evaluate(([tool, args]) => window.__tenon.S.run(tool, args), [tool, args]);
  await run("feature_add", { type: "box", name: "Base", params: { size: [45, 28, 8], op: "new" } });
  await run("sketch", { plane: "XY", name: "Mount profile", shapes: [{ type: "rect", center: [4, 3], w: 17, h: 12 }] });
  const comp = await run("component_add", { name: "Drive housing", at: [22, 7, 0] });
  await run("feature_add", { component: comp.component, type: "box", name: "Drive detail", params: { size: [14, 12, 12], op: "new" } });
  await act("Find in model");
  const search = tree.getByRole("searchbox", { name: "Find in model", exact: true });
  await search.fill("unknown");
  await tree.getByText("No matching model items").waitFor();
  await search.fill("mount profile");
  await tree.getByRole("button", { name: /Mount profile/ }).waitFor();
  await search.fill("drive housing");
  const result = tree.getByRole("button", { name: /Drive housing/ });
  await result.click();
  assert.equal(await result.getAttribute("aria-pressed"), "true");
  assert.ok(!(await page.locator(".ctxbar").isVisible()), "Tree selection must not put a context toolbar over the dock");
  console.log("ok   Model search finds nested components and sketches, with clear empty state and selection");

  const materials = page.getByRole("complementary", { name: "Materials", exact: true });
  await act("Materials");
  await materials.getByText("Drive housing", { exact: true }).waitFor();
  await materials.getByRole("combobox", { name: "Material", exact: true }).selectOption("aluminium");
  await page.waitForFunction(id => window.__tenon.S.doc.value.components[id].material === "aluminium", comp.component);
  assert.notEqual(await page.evaluate(() => window.__tenon.S.doc.value.components.root.material), "aluminium");
  console.log("ok   Material applies only to the shown selected component");

  await materials.getByRole("button", { name: "Close", exact: true }).click();
  await act("Display");
  const view = page.getByRole("complementary", { name: "Display", exact: true });
  await view.getByRole("checkbox", { name: "Grid", exact: true }).uncheck();
  await view.getByRole("combobox", { name: "Display style", exact: true }).selectOption("wire");
  await view.getByRole("button", { name: "View from top", exact: true }).click();
  await page.waitForFunction(() => window.__tenon.S.opts.value.wire && !window.__tenon.S.opts.value.grid);
  await view.getByRole("combobox", { name: "Display style", exact: true }).selectOption("edges");
  await view.getByRole("checkbox", { name: "Grid", exact: true }).check();
  await view.getByRole("button", { name: "Isometric", exact: true }).click();
  await view.getByRole("button", { name: "Close", exact: true }).click();
  await tree.waitFor();
  assert.equal(await search.inputValue(), "drive housing");
  console.log("ok   Display presets and toggles work; the model tree remembers the filter");

  for (const [label, dialog] of [["Library", "Library"], ["Settings", "Settings"]]) {
    await act(label);
    const modal = page.getByRole("dialog", { name: dialog, exact: true });
    await modal.waitFor();
    await modal.getByRole("button", { name: "Close", exact: true }).click();
    await modal.waitFor({ state: "hidden" });
  }
  await search.focus();
  await page.keyboard.press("Escape");
  await search.waitFor({ state: "hidden" });
  if (evidence) await page.screenshot({ path: join(evidence, "sidebar-dark.png") });

  await page.setViewportSize({ width: 660, height: 620 });
  const narrow = await tree.boundingBox();
  assert.ok(narrow && narrow.x < 10 && narrow.x + narrow.width < 330, "Browser stays compact at 660 px");
  await tree.getByRole("button", { name: "Collapse model tree", exact: true }).click();
  await page.locator("#model-tree").waitFor({ state: "hidden" });
  assert.ok((await tree.boundingBox()).height < 35);
  await tree.getByRole("button", { name: "Expand model tree", exact: true }).click();
  await page.locator("#model-tree").waitFor();
  assert.deepEqual(errors, []);
  console.log("ok   Browser menu actions and compact layout work without errors");
} finally {
  await browser.close();
}
