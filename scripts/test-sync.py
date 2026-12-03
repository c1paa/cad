#!/usr/bin/env python3
"""End-to-end check of live collaboration: three separate installations on one machine.

usage: scripts/test-sync.py [path to tenon]
"""
import json, os, shutil, signal, subprocess, sys, tempfile, time

exe = os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else "target/debug/tenon")
tmp = tempfile.mkdtemp(prefix="tenon-sync-")
procs = []

class Person:
    def __init__(self, name):
        self.env = dict(os.environ, TENON_HOME=os.path.join(tmp, name), TENON_AGENT=name)
        self.name = name
        os.makedirs(self.env["TENON_HOME"])
        self.p = None
    def start(self):
        self.p = subprocess.Popen([exe, "serve", "--port", "0"], env=self.env, stdout=subprocess.DEVNULL)
        procs.append(self.p)
        f = os.path.join(self.env["TENON_HOME"], "server.json")
        while not os.path.exists(f): time.sleep(0.05)
    def stop(self):
        self.p.send_signal(signal.SIGTERM); self.p.wait()
    def call(self, tool, **a):
        r = subprocess.run([exe, "call", tool, json.dumps(a)], env=self.env, capture_output=True, text=True)
        if r.returncode: raise RuntimeError(f"{self.name} {tool}: {r.stderr}")
        return json.loads(r.stdout)
    def volume(self, doc):
        try: return round(self.call("measure", doc=doc)["volume_mm3"], 2)
        except RuntimeError: return None

def wait(what, f, want, t=10):
    end = time.time() + t
    while time.time() < end:
        v = f()
        if v == want: print("ok  ", what); return
        time.sleep(0.1)
    raise SystemExit(f"FAIL {what}: {v} instead of {want}")

try:
    anna, boris = Person("anna"), Person("boris")
    anna.start(); boris.start()
    doc = anna.call("doc_new", name="Shared")["doc"]
    anna.call("feature_add", type="box", params={"size": [10, 10, 10]}, name="Cube")
    url = anna.call("share", action="host")["shared"][0]["url"]
    bad = subprocess.run([exe, "call", "share", json.dumps({"action": "join", "url": url[:-4] + "xxxx"})], env=boris.env, capture_output=True, text=True)
    assert "wrong key" in bad.stderr, bad.stderr
    print("ok   a wrong key is refused")
    assert boris.call("share", action="join", url=url)["name"] == "Shared"
    wait("guest sees the model", lambda: boris.volume(doc), 1000.0)
    boris.call("feature_add", doc=doc, type="hole", params={"on": {"faces": {"normal": "Z"}}, "at": [[0, 0]], "d": 4})
    wait("host sees the guest's hole", lambda: anna.volume(doc), 874.34)
    anna.call("feature_edit", doc=doc, feature="Cube", params={"size": [20, 10, 10]})
    wait("guest sees the host's change", lambda: boris.volume(doc), 1874.34)
    # imported geometry travels too
    step = os.path.join(tmp, "x.step")
    anna.call("export_file", doc=doc, path=step)
    anna.call("component_add", doc=doc, name="Imported", at=[50, 0, 0])
    anna.call("import_file", doc=doc, path=step, into="Imported")
    wait("imported solids arrive", lambda: boris.volume(doc), 3748.67)
    boris.call("undo", doc=doc)
    wait("undo of the guest touches only their work", lambda: anna.volume(doc), 3874.34)

    # the same through a relay, with work done while offline
    relay = subprocess.Popen([exe, "sync-server", "127.0.0.1:17719", os.path.join(tmp, "relay")], stdout=subprocess.DEVNULL)
    procs.append(relay); time.sleep(0.7)
    d2 = anna.call("doc_new", name="Relayed")["doc"]
    anna.call("feature_add", doc=d2, type="box", params={"size": [10, 10, 10]}, name="A")
    link = anna.call("share", doc=d2, action="host", url="ws://127.0.0.1:17719")["shared"][0]["url"]
    boris.call("share", action="join", url=link)
    wait("relay passes the model on", lambda: boris.volume(d2), 1000.0)
    relay.send_signal(signal.SIGINT); relay.wait()
    anna.call("feature_edit", doc=d2, feature="A", params={"size": [10, 10, 20]})
    boris.call("params_set", doc=d2, set={"offline": 5})
    relay = subprocess.Popen([exe, "sync-server", "127.0.0.1:17719", os.path.join(tmp, "relay")], stdout=subprocess.DEVNULL)
    procs.append(relay)
    wait("offline work of both is merged after reconnecting", lambda: (boris.volume(d2), [p["name"] for p in anna.call("params_set", doc=d2)["params"]]), (2000.0, ["offline"]), 25)
    carl = Person("carl"); carl.start()
    boris.call("share", doc=d2, action="leave"); anna.call("share", doc=d2, action="leave")
    time.sleep(2.5)
    carl.call("share", action="join", url=link)
    wait("the relay keeps the document when everybody left", lambda: carl.volume(d2), 2000.0)
    print("all good")
finally:
    for p in procs:
        if p.poll() is None: p.terminate()
    shutil.rmtree(tmp, ignore_errors=True)
