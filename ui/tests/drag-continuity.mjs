// Usage: node ui/tests/drag-continuity.mjs <path to a locally built tenon binary>
// Tests only a new temporary profile; optionally set TENON_TEST_CHROMIUM.
import { chromium } from "playwright";
import { mkdtemp, readFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawn } from "node:child_process";
import assert from "node:assert/strict";
const [, , exec] = process.argv;
assert.ok(exec, "Pass a tenon binary compiled with the embedded UI");
const home = await mkdtemp(join(tmpdir(), "tenon-assembly-drag-"));
const server = spawn(exec, ["serve", "--port", "0"], { env: {...process.env, TENON_HOME: home}, stdio: "ignore" });
let browser;
try {
  let session;
  for (let i=0;i<80;i++) {
    try { session = JSON.parse(await readFile(join(home,"server.json"),"utf8")); break; }
    catch { await new Promise(r=>setTimeout(r,200)); }
  }
  assert.ok(session?.port);
  browser = await chromium.launch({ executablePath: process.env.TENON_TEST_CHROMIUM, args: ["--use-gl=angle","--use-angle=swiftshader","--enable-unsafe-swiftshader"] });
  const page = await browser.newPage({ viewport: {width:1180, height:800}, locale:"en-US" });
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));

  await page.goto(`http://127.0.0.1:${session.port}/?t=${session.token}`);
  await page.waitForFunction(()=>window.__tenon?.C.vp.value);
  const tool = (n,a) => page.evaluate(([n,a])=>window.__tenon.S.run(n,a),[n,a]);
  await page.locator(".top").getByRole("button",{name:"New", exact:true}).click();
  await page.waitForFunction(()=>window.__tenon.S.doc.value?.components.root);
  const nested = process.env.TENON_TEST_NESTED === "1";
  const observe = process.env.TENON_TEST_OBSERVE_ONLY === "1";
  for (const [name, size, at] of [["Base",[16,16,6],[-35,0,0]],["Carriage",[14,14,8],[0,0,0]],["Tip",nested?null:[12,12,10],[0,0,0]]]) {
    assert.ok(await tool("component_add",{name,at}));
    if (size) assert.ok(await tool("feature_add",{component:name,type:"box",params:{size}}));
  }
  if (nested) {
    assert.ok(await tool("component_add",{name:"Handle",parent:"Tip",at:[13,-8,4],rot:[0,0,25]}));
    assert.ok(await tool("feature_add",{component:"Handle",type:"box",params:{size:[12,12,10]}}));
  }
  await tool("instance_edit",{instance:"Base",fixed:true});
  await tool("joint_add",{name:"X drive",type:"slider",a:{on:"Base",ref:"YZ"},b:{on:"Carriage",ref:"YZ"},flip:true,offset:35,limits:{z:[-20,20]}});
  await tool("joint_add",{name:"Y drive",type:"slider",a:{on:"Carriage",ref:"Y"},b:{on:"Tip",ref:"Y"},flip:true,offset:nested?[9,4,11]:[0,0,0],limits:{z:[-20,20]}});
  await page.evaluate(async () => { const {C,S}=window.__tenon; await S.refresh(); C.vp.value.lookFit([0,0,1],[0,1,0],false); });
  await page.waitForFunction(()=>window.__tenon.C.vp.value.items.length===3);
  await page.evaluate(()=>new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r))));
  const get = () => page.evaluate(() => {
    const {S,C}=window.__tenon;
    const find=n=>S.doc.value.components.root.instances.find(i=>i.name===n).id;
    const item=n=>C.vp.value.items.find(i=>i.path===find(n)||i.path.startsWith(find(n)+"/"));
    const point=(n)=>item(n).mesh.matrix.elements.slice(12,15);
    return {rev:S.doc.value.rev,base:point("Base"),carriage:point("Carriage"),tip:point("Tip"),full:[...item("Tip").mesh.matrix.elements],
      path:item("Tip").path, tipOwnMesh:C.vp.value.items.some(i=>i.path===find("Tip")), posed:!!C.vp.value.posed};
  });
  const point=await page.evaluate(() => {
    const {C,S}=window.__tenon, v=C.vp.value, rect=document.querySelector(".view").getBoundingClientRect();
    const id=S.doc.value.components.root.instances.find(i=>i.name==="Tip").id;
    const m=v.items.find(i=>i.path===id||i.path.startsWith(id+"/")).xf.elements;
    const p=(dx,dy)=>v.project([m[12]+dx,m[13]+dy,m[14]+10]).map((w,i)=>w+(i?rect.top:rect.left));
    return { grab:p(0,0), aim:p(12,10), next:p(-8,-7) };
  });
  const initial=await get();
  if (nested) { assert.ok(initial.path.includes("/")); assert.equal(initial.tipOwnMesh,false); assert.ok(Math.hypot(...initial.tip)>1); }
  else assert.deepEqual(initial.tip,[0,0,0]);
  // Use real events. Delay viewport mesh resolution for only the new document
  // revision to expose any stale-frame snap while leaving the solver unchanged.
  await page.evaluate(() => {
    const v=window.__tenon.C.vp.value, s=window.__tenon.S;
    const old=v.load.bind(v), initial=s.doc.value.rev;
    v.load=async (...args)=>{ if(s.doc.value.rev>initial) await new Promise(r=>setTimeout(r,140)); return old(...args); };
    window.__dragFrames=[];
    const frame=()=>{ const id=s.doc.value.components.root.instances.find(j=>j.name==="Tip").id, it=v.items.find(i=>i.path===id||i.path.startsWith(id+"/"));
      if (it) window.__dragFrames.push({rev:s.doc.value.rev, xyz:it.mesh.matrix.elements.slice(12,15), posed:!!v.posed});
      requestAnimationFrame(frame); };
    requestAnimationFrame(frame);
  });
  await page.mouse.move(...point.grab); await page.mouse.down(); await page.mouse.move(...point.aim,{steps:8});
  await page.waitForFunction(()=>window.__tenon.C.vp.value.posed,null,{timeout:8000});
  await page.waitForTimeout(100);
  const preview=await get();
  await page.evaluate(()=>{window.__dragFrames.length=0;});
  await page.mouse.up();
  await page.waitForFunction(rev=>window.__tenon.S.doc.value.rev>rev,initial.rev);
  await page.waitForTimeout(240);
  const saved=await get();
  const frames=await page.evaluate(()=>window.__dragFrames);
  // Renderer transform is the matrix actually used for the rendered surface.
  const brief={initial,preview,saved, resetFrames:frames.filter(f=>f.rev>initial.rev&&Math.hypot(f.xyz[0]-initial.tip[0],f.xyz[1]-initial.tip[1])<.1).length};
  console.log(JSON.stringify(brief));
  const near = (a,b,eps=1e-8) => a.length===b.length && a.every((v,i)=>Math.abs(v-b[i])<eps);
  const target = (dx,dy) => [initial.tip[0]+dx,initial.tip[1]+dy,initial.tip[2]];
  if (!observe) {
    // Impose a reproducible roundtrip on the preview and release before it
    // returns. No old move may win over the final pointer, and no origin
    // frame may reappear between releasing and painting the matched model.
    await page.route("**/api/tool/instance_drag", async route=>{
      const args=route.request().postDataJSON();
      if(args.preview) await new Promise(r=>setTimeout(r,90));
      await route.continue();
    });
    await page.mouse.move(...point.aim);
    await page.mouse.down(); await page.mouse.move(...point.next,{steps:2}); await page.mouse.up();
    await page.waitForFunction(rev=>window.__tenon.S.doc.value.rev>rev,saved.rev);
    await page.waitForTimeout(240);
    const reverse = await get();
    console.log("fast reverse",JSON.stringify(reverse));
    assert.ok(near(reverse.tip,target(-8,-7),0.2));
    assert.deepEqual(reverse.base,initial.base);
    await tool("undo",{});
    await page.waitForFunction(rev=>window.__tenon.S.doc.value.rev>rev,reverse.rev);
    await page.waitForTimeout(240);
    assert.ok(near((await get()).tip,saved.tip));
  }
  if (!observe) {
    assert.ok(near(preview.tip,target(12,10),0.1));
    assert.ok(near(preview.full,saved.full));
    assert.deepEqual(preview.base,saved.base);
    assert.equal(brief.resetFrames,0);
    assert.deepEqual(errors,[]);
  }

} finally {
  await browser?.close();
  server.kill();
}
