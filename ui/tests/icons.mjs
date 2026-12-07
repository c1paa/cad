// Run with a fresh disposable server: node tests/icons.mjs <Tenon URL> [screenshots directory]
import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { join } from "node:path";
import { chromium } from "playwright";

const [, , url, shots] = process.argv;
assert.ok(url, "Pass the address printed by tenon serve");
if (shots) await mkdir(shots, { recursive: true });
const browser = await chromium.launch();
const rgb = s => {
  const values = s.match(/[\d.]+/g)?.map(Number);
  assert.ok(values?.length >= 3, s);
  return values.slice(0, 3);
};
const lightness = s => rgb(s).map(c => {
  const n = c / 255;
  return n <= .04045 ? n / 12.92 : ((n + .055) / 1.055) ** 2.4;
}).reduce((sum, n, i) => sum + n * [.2126, .7152, .0722][i], 0);
const ratio = (a, b) => {
  const x = lightness(a), y = lightness(b);
  return (Math.max(x, y) + .05) / (Math.min(x, y) + .05);
};
const glyphs = locator => locator.evaluateAll(icons => icons.map(svg => {
  const btn = svg.closest("button");
  const content = [...svg.querySelectorAll("path, circle")];
  const base = btn?.closest(".ribbon, .menu");
  const own = btn && getComputedStyle(btn).backgroundColor;
  const bg = own && own !== "rgba(0, 0, 0, 0)" ? own : getComputedStyle(base ?? document.body).backgroundColor;
  return {
    id: svg.getAttribute("data-icon"),
    solid: svg.dataset.depth === "layered",
    raster: !!svg.querySelector("image"),
    faces: content.filter(p => p.hasAttribute("fill")).map(p => getComputedStyle(p).fill).filter(c => c !== "none"),
    fill: content.find(p => p.hasAttribute("fill")) && getComputedStyle(content.find(p => p.hasAttribute("fill"))).fill,
    strokes: content.filter(p => p.hasAttribute("stroke")).map(p => getComputedStyle(p).stroke),
    outline: content.filter(p => p.hasAttribute("stroke")).map(p => p.getAttribute("d") ?? p.outerHTML).join(" "),
    bg,
  };
}));
const errors = [];
try {
  const page = await browser.newPage({ viewport: { width: 1400, height: 900 }, locale: "en-US", colorScheme: "light", deviceScaleFactor: 2 });
  page.on("pageerror", e => errors.push(e.message));
  await page.addInitScript(() => localStorage.setItem("theme", "system"));
  await page.goto(url);
  await page.locator(".top").getByRole("button", { name: "New", exact: true }).click();
  await page.locator(".browser").waitFor();
  const run = (tool, args) => page.evaluate(([n, a]) => window.__tenon.S.run(n, a), [tool, args]);
  const s = await run("sketch", { plane: "XY", name: "Bracket profile", shapes: [{ type: "rect", center: [0, 0], w: 70, h: 44 }, { type: "circle", center: [-17, 0], d: 12 }, { type: "circle", center: [17, 0], d: 12 }] });
  await run("feature_add", { type: "extrude", name: "Test bracket", params: { profile: "Bracket profile", distance: 9 } });
  await page.waitForFunction(() => window.__view?.bodies?.children?.length > 0);
  const detected = new Set(), layered = new Set();
  const expected = ["Solid", "Surfaces", "Sheet Metal", "Assemble", "Inspect", "Motion", "Simulation", "Render", "Manufacture", "Drawings"];
  for (const scheme of ["light", "dark"]) {
    await page.emulateMedia({ colorScheme: scheme });
    await page.waitForFunction(dark => document.documentElement.classList.contains("dark") === dark, scheme === "dark");
    let min = Infinity;
    const check = (set, group) => {
      assert.ok(set.length > 0, group);
      for (const { id, strokes, bg, fill, outline, solid, faces, raster } of set) {
        assert.ok(id && id !== "custom", group + ": " + id);
        detected.add(id);
        assert.ok(!raster, group + ": " + id + " must be vector artwork");
        assert.ok(outline && strokes.length, group + ": " + id);
        if (solid) {
          layered.add(id);
          const strongest = Math.max(...[...strokes, ...faces].map(c => ratio(c, bg)));
          min = Math.min(min, strongest);
          assert.ok(strongest >= 3, group + " / " + id + " has no clear feature against its background");
          continue;
        }
        for (const stroke of strokes) for (const against of [bg, fill].filter(c => c && c !== "none")) {
          const value = ratio(stroke, against);
          min = Math.min(min, value);
          assert.ok(value >= 3, group + " / " + id + " contrast " + value.toFixed(2) + " " + stroke + " on " + against);
        }
      }
      return set;
    };
    assert.equal(await page.locator(".design-switch").count(), 0, "Workspace tabs need no duplicate selector");
    await page.getByRole("tab", { name: "Assemble", exact: true }).click();
    assert.equal(await page.getByRole("tab", { name: "Assemble", exact: true }).getAttribute("aria-selected"), "true");
    assert.equal(await page.locator(".ws button svg").count(), 0, "Workspace tabs are text-only");
    for (const name of [...expected, "Sketch"]) {
      if (name === "Sketch") {
        await page.evaluate(id => window.__tenon.C.editSketch(id), s.feature ?? s.id);
        await page.getByRole("button", { name: "Finish Sketch", exact: true }).waitFor();
      } else {
        await page.getByRole("tab", { name, exact: true }).click();
      }
      const icons = check(await glyphs(page.locator(".ribbon .tb svg")), name);
      assert.equal(await page.locator(".ribbon .tb-label").count(), 0, "The compact reference keeps tool names in tooltips");
      assert.ok(await page.locator(".ribbon .tb").evaluateAll(buttons => buttons.every(b => b.getAttribute("aria-label") && b.title)));
      const variants = page.locator(".ribbon .vch");
      for (let i = 0; i < await variants.count(); i++) {
        await variants.nth(i).click();
        check(await glyphs(page.locator(".menu button svg")), name + " variants");
        await page.keyboard.press("Escape");
        await page.locator(".menu").waitFor({ state: "hidden" });
      }
      if (name === "Solid") {
        await page.locator('.tb[data-id="hole"]').getAttribute("title").then(title => assert.match(title, /diameter and depth/));
        for (const id of ["sketch", "hole", "extrude", "shell", "fillet", "chamfer", "revolve", "loft", "sweep", "mirror", "pattern_linear", "pattern_circular", "plane", "axis", "point", "library", "import"]) {
          const icon = icons.find(icon => icon.id === id);
          assert.ok(icon?.solid && !icon.raster, id + " is a layered vector");
        }
        const fillet = icons.find(icon => icon.id === "fillet");
        const chamfer = icons.find(icon => icon.id === "chamfer");
        assert.match(fillet.outline, /[Cc]/, "Fillet shows an obvious continuous round");
        assert.doesNotMatch(chamfer.outline, /[CcQqAa]/, "Chamfer shows straight edges and a single flat bevel");
        assert.notEqual(fillet.outline, chamfer.outline, "Edge treatments remain distinguishable without color");
        if (shots) {
          await page.getByRole("button", { name: "Fit", exact: true }).click();
          await page.waitForTimeout(300);
          await page.screenshot({path: join(shots, scheme + "-solid.png")});
          await page.locator(".ribbon").screenshot({path: join(shots, scheme + "-ribbon.png")});
          await page.addStyleTag({content: ".ribbon { filter: grayscale(1); }"});
          await page.locator(".ribbon").screenshot({path: join(shots, scheme + "-icons-grayscale.png")});
          await page.evaluate(() => { [...document.querySelectorAll("style")].find(x => x.textContent.includes(".ribbon { filter: grayscale(1); }"))?.remove(); });
        }
      }
      if (name === "Inspect") {
        assert.notEqual(icons.find(i => i.id === "check")?.outline, icons.find(i => i.id === "requirements")?.outline);
      }
      if (shots && name === "Simulation") await page.locator(".ribbon").screenshot({path: join(shots, scheme + "-simulation.png")});
      const caps = page.locator(".ribbon button.cap");
      for (let i = 0; i < await caps.count(); i++) {
        await caps.nth(i).click();
        check(await glyphs(page.locator(".menu button svg")), name + " menu");
        await page.keyboard.press("Escape");
        await page.locator(".menu").waitFor({state: "hidden", timeout: 5000});
        if (name === "Sketch") assert.ok(await page.getByRole("button", { name: "Finish Sketch", exact: true }).isVisible(), "Escape closes the menu, not the sketch");
      }
      if (name === "Sketch") {
        if (shots) await page.screenshot({path: join(shots, scheme + "-sketch.png")});
        await page.getByRole("button", { name: "Finish Sketch", exact: true }).click();
      }
    }
    console.log("ok   " + scheme + " / ten toolbars, overflow menus, " + detected.size + " icons (" + layered.size + " layered, " + "0 raster icons) / minimum distinguishing contrast " + min.toFixed(2) + ":1");
  }
  assert.ok(layered.size >= 25, "Layered glyphs must cover workspaces the reference did not show");
  assert.equal(await page.locator(".tn-icon image").count(), 0, "App icon elements must not embed raster assets");
  assert.ok(detected.size >= 75, "The test should exercise the majority of CAD glyphs");
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
}
