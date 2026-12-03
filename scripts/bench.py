#!/usr/bin/env python3
"""Times typical work through the same interface that agents use. usage: scripts/bench.py [tenon binary]"""
import json, os, shutil, subprocess, sys, tempfile, threading, time, urllib.request
exe = os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else "target/release/tenon")
home = tempfile.mkdtemp(prefix="tenon-bench-")
env = dict(os.environ, TENON_HOME=home)
t0 = time.time()
p = subprocess.Popen([exe, "serve", "--port", "0"], env=env, stdout=subprocess.DEVNULL)
while not os.path.exists(home + "/server.json"): time.sleep(0.002)
print(f"start of the engine            {1e3*(time.time()-t0):7.0f} ms")
d = json.load(open(home + "/server.json"))
def call(tool, who="bench", **a):
    r = urllib.request.Request(f"http://127.0.0.1:{d['port']}/api/tool/{tool}", json.dumps(a).encode(), {"x-tenon-token": d["token"], "x-agent": who, "content-type": "application/json"})
    v = json.loads(urllib.request.urlopen(r).read())
    if "error" in v: raise SystemExit(f"{tool}: {v['error']}")
    return v["ok"]
def timed(name, f, n=1):
    b = 1e9
    for _ in range(n):
        t = time.time(); f(); b = min(b, time.time() - t)
    print(f"{name:30} {1e3*b:7.0f} ms")
try:
    call("doc_new", name="bench")
    call("params_set", set={"w": 100, "n": 10})
    call("component_add", name="Plate")
    s = call("sketch", component="Plate", shapes=[{"type": "rect", "center": [0, 0], "w": "w", "h": 100, "r": 5}])
    e = call("feature_add", component="Plate", type="extrude", params={"profile": s["id"], "distance": 8})
    h = call("feature_add", component="Plate", type="hole", params={"on": e["id"] + ".end", "at": [[-40, -40]], "d": 4})
    timed("pattern of 100 holes", lambda: call("feature_add", component="Plate", type="pattern_linear", params={"features": [h["id"]], "dir": "X", "count": "n", "spacing": 8, "dir2": "Y", "count2": "n", "spacing2": 8}))
    timed("fillet around the plate", lambda: call("feature_add", component="Plate", type="fillet", params={"edges": {"of": e["id"] + ".end", "length": {"gt": 12.6}}, "r": 1}))
    k = [100]
    def width(): k[0] += 1; call("params_set", set={"w": k[0]})
    timed("width changed, all rebuilt", width, 3)
    timed("picture 900x680, first", lambda: call("render", component="Plate"))
    timed("picture 900x680, again", lambda: call("render", component="Plate"))
    timed("STEP export", lambda: call("export_file", component="Plate", path=home + "/a.step"))
    timed("STEP import", lambda: call("import_file", path=home + "/a.step", new_doc=True))
    timed("recognition of 102 features", lambda: call("recognize_features"))
    call("doc_new", name="small")
    call("params_set", set={"w": 40})
    def small():
        s = call("sketch", shapes=[{"type": "rect", "center": [0, 0], "w": "w", "h": 30}, {"type": "circle", "center": [0, 0], "d": 10}])
        e = call("feature_add", type="extrude", params={"profile": s["id"], "distance": 8})
        call("feature_add", type="fillet", params={"edges": {"parallel": "Z", "convex": True, "feature": e["id"]}, "r": 3})
    timed("sketch, extrude, fillet", small)
    def agents(n):
        def one(i):
            who, c = f"a{i}", f"Part {n}-{i}"
            call("component_add", who, doc="small", name=c)
            s = call("sketch", who, doc="small", component=c, shapes=[{"type": "rect", "center": [0, 0], "w": 60, "h": 40, "r": 4}])
            e = call("feature_add", who, doc="small", component=c, type="extrude", params={"profile": s["id"], "distance": 10 + i})
            call("feature_add", who, doc="small", component=c, type="hole", params={"on": e["id"] + ".end", "at": [[x, y] for x in (-20, 0, 20) for y in (-10, 10)], "screw": "M4", "kind": "counterbore"})
            call("feature_add", who, doc="small", component=c, type="shell", params={"open": e["id"] + ".start", "t": 2})
        ts = [threading.Thread(target=one, args=(i,)) for i in range(n)]
        [t.start() for t in ts]; [t.join() for t in ts]
    timed("1 agent builds a part", lambda: agents(1))
    timed("8 agents build 8 parts", lambda: agents(8))
    rss = int(subprocess.check_output(["ps", "-o", "rss=", "-p", str(p.pid)])) // 1024
    print(f"memory of the engine           {rss:7} MB")
finally:
    p.terminate(); p.wait(); shutil.rmtree(home, ignore_errors=True)
