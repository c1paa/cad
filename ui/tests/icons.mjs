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
  const content = [...svg.querySelectorAll("path")];
  const base = btn?.closest(".ribbon, .menu");
  const own = btn && getComputedStyle(btn).backgroundColor;
  const bg = own && own !== "rgba(0, 0, 0, 0)" ? own : getComputedStyle(base).backgroundColor;
  return {
    id: svg.getAttribute("data-icon"),
    solid: svg.dataset.depth === "layered",
    faces: content.filter(p => p.hasAttribute("fill")).map(p => getComputedStyle(p).fill).filter(c => c !== "none"),
    fill: content.find(p => p.hasAttribute("fill")) && getComputedStyle(content.find(p => p.hasAttribute("fill"))).fill,
    strokes: content.filter(p => p.hasAttribute("stroke")).map(p => getComputedStyle(p).stroke),
    outline: content.filter(p => p.hasAttribute("stroke")).map(p => p.getAttribute("d")).join(" "),
    bg,
  };
}));
const errors = [];
try {
  const page = await browser.newPage({ viewport: { width: 1400, height: 900 }, locale: "en-US", colorScheme: "light" });
  page.on("pageerror", e => errors.push(e.message));
  await page.goto(url);
  await page.locator(".top").getByRole("button", { name: "New", exact: true }).click();
  await page.locator(".browser").waitFor();
  const run = (tool, args) => page.evaluate(([n, a]) => window.__tenon.S.run(n, a), [tool, args]);
  const s = await run("sketch", { plane: "XY", name: "Bracket profile", shapes: [{ type: "rect", center: [0, 0], w: 70, h: 44 }, { type: "circle", center: [-17, 0], d: 12 }, { type: "circle", center: [17, 0], d: 12 }] });
  await run("feature_add", { type: "extrude", name: "Test bracket", params: { profile: "Bracket profile", distance: 9 } });
  await page.waitForFunction(() => window.__view?.bodies?.children?.length > 0);
  const detected = new Set(), layered = new Set();
  const expected = ["Solid", "Surfaces", "Sheet Metal", "Assemble", "Inspect", "Simulation", "Render", "Manufacture", "Drawings"];
  for (const scheme of ["light", "dark"]) {
    await page.emulateMedia({ colorScheme: scheme });
    await page.waitForFunction(dark => document.documentElement.classList.contains("dark") === dark, scheme === "dark");
    let min = Infinity;
    const check = (set, group) => {
      assert.ok(set.length > 0, group);
      for (const { id, strokes, bg, fill, outline, solid, faces } of set) {
        assert.ok(id && id !== "custom" && outline && strokes.length, group + ": " + id);
        detected.add(id);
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
    for (const name of [...expected, "Sketch"]) {
      if (name === "Sketch") {
        await page.evaluate(id => window.__tenon.C.editSketch(id), s.feature ?? s.id);
        await page.getByRole("button", { name: "Finish Sketch", exact: true }).waitFor();
      } else {
        await page.getByRole("tab", { name, exact: true }).click();
      }
      const icons = check(await glyphs(page.locator(".ribbon .tb svg")), name);
      assert.equal(await page.locator(".ribbon .tb-label").count(), 0, "Ribbon tools are icon-only");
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
        const gap = await page.locator('.tb[data-id="hole"] svg').evaluate(svg => {
          const [body, arrow] = [...svg.querySelectorAll("path[stroke]")].slice(-2);
          const points = path => Array.from({length: 240}, (_, i) => path.getPointAtLength(path.getTotalLength() * i / 239));
          return Math.min(...points(body).map(a => Math.min(...points(arrow).map(b => Math.hypot(a.x - b.x, a.y - b.y)))));
        });
        assert.ok(gap > 1.9, "The Hole direction arrow and material outline must not touch");
        const ids = ["hole", "shell", "fillet", "chamfer", "extrude", "revolve", "loft", "sweep"];
        for (const id of ids) {
          const icon = icons.find(icon => icon.id === id);
          assert.ok(icon?.solid && new Set(icon.faces).size >= 2, id + " should draw actual colored faces");
        }
        const signs = ids.map(id => icons.find(icon => icon.id === id)?.outline);
        assert.ok(signs.every(Boolean) && new Set(signs).size === ids.length, "Common tools must differ without color");
        if (shots) {
          await page.getByRole("button", { name: "Fit", exact: true }).click();
          await page.waitForTimeout(300);
          await page.screenshot({path: join(shots, scheme + "-solid.png")});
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
    console.log("ok   " + scheme + " / ten toolbars, overflow menus, " + detected.size + " icons (" + layered.size + " layered) / minimum distinguishing contrast " + min.toFixed(2) + ":1");
  }
  assert.ok(layered.size >= 37, "Layered glyphs must be used throughout the CAD workspaces");
  assert.ok(detected.size >= 75, "The test should exercise the majority of CAD glyphs");
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
}
