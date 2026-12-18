// Real browser gestures against the embedded UI of a local tenon executable.
// Usage: node ui/tests/cylindrical-intent.mjs <binary>; creates only a temp profile.
import assert from "node:assert/strict";
import { mkdtemp, readFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawn } from "node:child_process";
import { chromium } from "playwright";

const [, , file] = process.argv;
assert.ok(file, "Pass a tenon executable with the embedded UI");
const profile = await mkdtemp(join(tmpdir(), "tenon-cylinder-"));
const server = spawn(file, ["serve", "--port", "0"], {
  env: { ...process.env, TENON_HOME: profile }, stdio: "ignore",
});
let browser;
try {
  let session;
  for (let k=0;k<80;k++) {
    try { session = JSON.parse(await readFile(join(profile,"server.json"),"utf8")); break; }
    catch { await new Promise(resolve=>setTimeout(resolve,200)); }
  }
  assert.ok(session?.port);
  browser = await chromium.launch({executablePath:process.env.TENON_TEST_CHROMIUM,
    args:["--use-gl=angle","--use-angle=swiftshader","--enable-unsafe-swiftshader"]});
  const page = await browser.newPage({viewport:{width:1280,height:850},locale:"en-US"});
  const errors = [];
  page.on("pageerror", e=>errors.push(e.message));
  await page.goto(`http://127.0.0.1:${session.port}/?t=${session.token}`);
  await page.waitForFunction(()=>window.__tenon?.C.vp.value);
  const tool=(n,a)=>page.evaluate(([n,a])=>window.__tenon.S.run(n,a),[n,a]);
  await page.locator(".top").getByRole("button",{name:"New",exact:true}).click();
  await page.waitForFunction(()=>window.__tenon.S.doc.value?.components.root);
  await tool("component_add",{name:"Base"});
  await tool("feature_add",{component:"Base",type:"box",params:{at:[0,0,-12],size:[30,24,4]}});
  await tool("instance_edit",{instance:"Base",fixed:true});
  await tool("component_add",{name:"Arm"});
  await tool("feature_add",{component:"Arm",type:"box",params:{at:[14,0,12],size:[16,8,8]}});
  const joint=await tool("joint_add",{name:"Cylindrical",type:"cylindrical",a:{on:"Base",ref:"XY"},b:{on:"Arm",ref:"XY"},flip:true,limits:{rot:[-30,55],z:[-5,14]}});
  assert.ok(joint?.id);
  await page.evaluate(async () => { const {C,S}=window.__tenon; await S.refresh(); C.vp.value.lookFit([1,-1,.8],[0,0,1],false); });
  await page.waitForFunction(()=>window.__tenon.C.vp.value.items.length===2);
  await page.evaluate(()=>new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r))));
  const get=()=>page.evaluate(()=>{
    const {S}=window.__tenon, d=S.doc.value;
    const j=d.components.root.joints[0];
    return {rev:d.rev,rot:j.params.rot??0,z:j.params.z??0};
  });
  const drag=async (from,to)=>{
    const start=await get();
    const [a,b]=await page.evaluate(([from,to])=>{
      const v=window.__tenon.C.vp.value, rect=document.querySelector(".view").getBoundingClientRect();
      return [from,to].map(p=>v.project(p).map((w,i)=>w+(i?rect.top:rect.left)));
    },[from,to]);
    await page.mouse.move(...a); await page.mouse.down(); await page.mouse.move(...b,{steps:10}); await page.mouse.up();
    await page.waitForFunction(rev=>window.__tenon.S.doc.value.rev>rev,start.rev,{timeout:10000});
    await page.waitForFunction(()=>window.__tenon.C.vp.value.posed===null);
    return get();
  };
  const inRange=await drag([18,-4,19.2],[18,-4,27.2]);
  const limit=await drag([18,-4,27.2],[18,-4,57.2]);
  console.log(JSON.stringify({inRange,limit}));
  if (process.env.TENON_TEST_OBSERVE_ONLY!=="1") {
    const near=(a,b)=>assert.ok(Math.abs(a-b)<0.06,`${a} != ${b}`);
    near(inRange.z,8); near(inRange.rot,0);
    near(limit.z,14); near(limit.rot,0);
    await tool("undo",{});
    await page.waitForFunction(()=>Math.abs((window.__tenon.S.doc.value.components.root.joints[0].params.z??0)-8)<.06);
    const g=24*Math.PI/180;
    const mixed=await drag([18,-4,27.2],[18*Math.cos(g)+4*Math.sin(g),18*Math.sin(g)-4*Math.cos(g),22.2]);
    console.log(JSON.stringify({mixed}));
    near(mixed.z,3); near(mixed.rot,24);
    assert.deepEqual(errors,[]);
  }
} finally {
  await browser?.close();
  server.kill();
}
