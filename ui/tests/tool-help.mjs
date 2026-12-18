// Run through the actual embedded UI of a local Tenon binary, in a fresh profile.
// node ui/tests/tool-help.mjs /path/to/tenon
import assert from "node:assert/strict";
import { mkdir, mkdtemp, readFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawn } from "node:child_process";
import { chromium } from "playwright";

const [, , file] = process.argv;
assert.ok(file, "Pass a tenon executable with bundled UI");
const profile = await mkdtemp(join(tmpdir(), "tenon-tool-help-"));
const server = spawn(file, ["serve", "--port", "0"], { env: { ...process.env, TENON_HOME: profile }, stdio: "ignore" });
const errors = [], external = [];
let browser;
try {
  let session;
  for (let k=0;k<80;k++) {
    try { session = JSON.parse(await readFile(join(profile,"server.json"),"utf8")); break; }
    catch { await new Promise(resolve=>setTimeout(resolve,200)); }
  }
  assert.ok(session?.port);
  const local = `http://127.0.0.1:${session.port}`;
  browser = await chromium.launch({executablePath:process.env.TENON_TEST_CHROMIUM,
    args:["--use-gl=angle","--use-angle=swiftshader","--enable-unsafe-swiftshader"]});
  const fresh = async (viewport,locale,colorScheme) => {
    const p = await browser.newPage({viewport,locale,colorScheme});
    await p.addInitScript(()=>localStorage.setItem("theme","system"));
    p.on("pageerror", e=>errors.push(e.message));
    p.on("request", r=>{ if (r.url().startsWith("http") && !r.url().startsWith(local+"/")) external.push(r.url()); });
    await p.goto(`${local}/?t=${session.token}`);
    await p.waitForFunction(dark=>window.__tenon?.S.app.value?.feature_types?.length && document.documentElement.classList.contains("dark")===dark,colorScheme==="dark");
    return p;
  };
  const page = await fresh({width:1280,height:840},"en-US","light");
  const card = page.getByRole("tooltip");
  const within = async (p,l) => {
    const b = await l.boundingBox(), v = p.viewportSize();
    assert.ok(b && b.x >= 0 && b.y >= 0 && b.x+b.width <= v.width+1 && b.y+b.height <= v.height+1, JSON.stringify(b));
  };
  const lookup = (p,id) => p.locator(`[data-tool-help="${id}"]`);
  if (process.env.TENON_HELP_SHOTS) await mkdir(process.env.TENON_HELP_SHOTS,{recursive:true});
  const shot = (p,name) => process.env.TENON_HELP_SHOTS && p.screenshot({path:join(process.env.TENON_HELP_SHOTS,name)});
  const coverage = await page.evaluate(()=>window.__tenon.toolHelpCoverage());
  assert.deepEqual(coverage.missing,[]);
  assert.deepEqual(coverage.unused,[]);
  assert.deepEqual(coverage.issues,[]);
  assert.equal(coverage.available.length,coverage.expected.length);
  assert.equal(Object.keys(coverage.byWorkspace).length,11);
  console.log(`coverage: ${coverage.available.length} unique EN/RU illustrated tools in ${Object.keys(coverage.byWorkspace).length} workspaces`);

  const disabled = lookup(page,"doc_save");
  assert.ok(await disabled.locator("button").isDisabled());
  await disabled.hover();
  await card.waitFor();
  assert.equal(await card.getAttribute("data-help-command"),"doc_save");
  assert.match(await card.textContent(),/Unavailable in the current context/);
  await page.locator(".top").getByRole("button",{name:"New",exact:true}).click();
  await card.waitFor({state:"hidden"});
  await page.waitForFunction(()=>window.__tenon.S.doc.value?.components.root);
  const extrude = page.locator('.tb[data-id="extrude"]');
  assert.equal(await extrude.getAttribute("title"),null);
  await extrude.hover();
  await page.waitForTimeout(360);
  assert.equal(await card.count(),0,"ribbon tooltip appeared before the hover dwell");
  await card.waitFor({timeout:1800});
  assert.equal(await card.getAttribute("data-help-command"),"extrude");
  assert.equal(await card.locator("kbd").textContent(),"E");
  assert.ok(await card.locator("ol li").count()>=2);
  assert.ok(await card.locator("svg g > *").count()>=3);
  assert.equal(await card.evaluate(node=>getComputedStyle(node).pointerEvents),"none");
  await within(page,card);
  await shot(page,"extrude-light.png");
  await page.keyboard.press("Escape");
  await card.waitFor({state:"hidden"});
  await page.evaluate(()=>window.__tenon.Keys.setOwn("extrude","shift+e"));
  await page.mouse.move(660,500);
  await extrude.hover();
  await card.waitFor();
  assert.equal(await card.locator("kbd").textContent(),"⇧E");
  await page.getByRole("tab",{name:"Surfaces",exact:true}).click();
  await card.waitFor({state:"hidden"});
  await page.getByRole("tab",{name:"Solid",exact:true}).click();

  const modify = page.getByRole("button",{name:"More commands: Modify",exact:true});
  await modify.click();
  const draft = page.locator('.menu [data-tool-help="draft"]');
  await draft.hover();
  await card.waitFor({timeout:500});
  assert.equal(await card.getAttribute("data-help-command"),"draft");
  assert.equal(await card.getAttribute("data-help-source"),"menu");
  assert.ok(await page.locator(".menu").isVisible());
  await within(page,card);
  await shot(page,"draft-menu-light.png");
  await draft.locator("button").click();
  await page.locator(".pane.dlg").waitFor();
  assert.equal(await card.count(),0,"card must not block selecting a menu row");
  await page.keyboard.press("Escape");
  const create = page.getByRole("button",{name:"More commands: Create",exact:true});
  await create.focus();
  await page.keyboard.press("Enter");
  await card.waitFor();
  assert.equal(await card.getAttribute("data-help-source"),"menu");
  const first = await card.getAttribute("data-help-command");
  await page.keyboard.press("ArrowDown");
  await page.waitForFunction(before=>document.querySelector('[role=tooltip]')?.getAttribute("data-help-command")!==before,first);
  await page.keyboard.press("Escape");
  await page.locator(".menu").waitFor({state:"hidden"});
  await card.waitFor({state:"hidden"});
  assert.ok(await create.evaluate(el=>document.activeElement===el));

  const sketch = await page.evaluate(async () => {
    const {S,C} = window.__tenon;
    const s = await S.run("sketch",{plane:"XY",name:"Tooltip test",shapes:[]});
    if (s?.id) { await S.refresh(); await C.editSketch(s.id); }
    return s?.id;
  });
  assert.ok(sketch);
  await page.getByRole("tab",{name:"Sketch",exact:true}).waitFor();
  await page.getByRole("button",{name:"Other forms: Circle",exact:true}).click();
  await page.locator('.menu [data-tool-help="circle3"]').hover();
  await card.waitFor({timeout:500});
  assert.equal(await card.getAttribute("data-help-command"),"circle3");
  assert.equal(await card.locator("header strong").textContent(),"3-Point Circle");
  await page.keyboard.press("Escape");
  await card.waitFor({state:"hidden"});
  await page.getByRole("button",{name:"Finish Sketch",exact:true}).click();
  await page.close();

  const ru = await fresh({width:760,height:480},"ru-RU","dark");
  const cardRu = ru.getByRole("tooltip");
  await ru.locator(".top").getByRole("button",{name:"Создать",exact:true}).click();
  await ru.waitForFunction(()=>!!window.__tenon.S.doc.value && document.documentElement.classList.contains("dark"));
  const ribbon = ru.locator(".ribbon-scroll");
  await ribbon.evaluate(el=>{el.scrollLeft=el.scrollWidth});
  await ru.locator("#ws-Solid").click();
  const pattern = ru.locator(".cap").filter({hasText:"Массив"}).first();
  await pattern.click();
  const mirror = ru.locator('.menu [data-tool-help="mirror"]');
  await mirror.hover();
  await cardRu.waitFor({timeout:500});
  assert.equal(await cardRu.getAttribute("data-help-command"),"mirror");
  assert.match(await cardRu.locator("ol li").first().textContent(),/[А-Яа-яЁё]/);
  assert.ok(await cardRu.locator("svg g > *").count()>0);
  await within(ru,cardRu);
  await shot(ru,"mirror-menu-ru-dark.png");
  await ru.mouse.move(50,350);
  await cardRu.waitFor({state:"hidden"});
  assert.deepEqual(errors,[]);
  assert.deepEqual(external,[]);
  console.log("PASS: delayed/disabled ribbon, live shortcut, instant menu, keyboard, Sketch forms, Russian/dark/narrow placement, no external traffic");
} finally {
  await browser?.close();
  server.kill();
}
