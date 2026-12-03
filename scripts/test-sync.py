#!/usr/bin/env python3
"""End-to-end check of live collaboration: three separate installations on one machine.

usage: scripts/test-sync.py [path to tenon]
"""
import json, os, re, urllib.error, urllib.request, shutil, signal, subprocess, sys, tempfile, time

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

def web(url, path="", method="GET", body=None, token=None):
    """a browser with a link"""
    base, rest = url.split("/v/"); doc, _, key = rest.partition("#")
    h = {"x-key": key, "content-type": "application/json"}
    if token: h["authorization"] = "Bearer " + token
    r = urllib.request.Request(f"{base}/api/doc/{doc}{path}" if not path.startswith("//") else base + path[1:], method=method, headers=h, data=json.dumps(body).encode() if body is not None else None)
    try:
        with urllib.request.urlopen(r, timeout=10) as f: return 200, json.loads(f.read())
    except urllib.error.HTTPError as e: return e.code, json.loads(e.read() or b"{}")

def fails(who, words, tool, **a):
    r = subprocess.run([exe, "call", tool, json.dumps(a)], env=who.env, capture_output=True, text=True)
    if r.returncode == 0 or words not in r.stderr: raise SystemExit(f"FAIL {tool} {a}: expected '{words}', got {r.stdout}{r.stderr}")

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
    url = anna.call("share", action="host")["url"]
    fails(boris, "key is wrong", "share", action="join", url=url[:-4] + "xxxx")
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

    # rights: a link for viewing, one for comments, one for a browser
    carl = Person("carl"); carl.start()
    view = anna.call("share", doc=doc, action="link", role="view")["url"]
    look = anna.call("share", doc=doc, action="link", role="look", name="customer", days=2)
    assert carl.call("share", action="join", url=view)["role"] == "view"
    wait("a viewer sees the model", lambda: carl.volume(doc), 3874.34)
    fails(carl, "link for viewing", "feature_add", doc=doc, type="box", params={"size": [1, 1, 1]})
    fails(carl, "link for viewing", "comment", doc=doc, text="hello")
    print("ok   a viewer cannot change anything")
    st, sc = web(look["url"], "/scene")
    assert st == 200 and sc["name"] == "Shared" and len(sc["meshes"]) >= 1 and "feature" not in json.dumps(sc), sc
    assert web(look["url"], "/links")[0] == 403 and web(look["url"], "/comments")[0] == 403 and web(look["url"][:-3] + "xxx", "/scene")[0] == 403
    print("ok   a browser gets the shape and nothing else")
    note = anna.call("share", doc=doc, action="link", role="comment")["url"]
    assert web(note, "/comments", "POST", {"text": "make it thicker", "name": "Customer"})[0] == 200
    wait("a comment from a browser arrives", lambda: [c["text"] for c in anna.call("comment", doc=doc)["comments"]], ["make it thicker"])
    anna.call("share", doc=doc, action="revoke", link=look["id"])
    assert web(look["url"], "/scene")[0] == 403
    lid = [l["id"] for l in anna.call("share", doc=doc, action="links")["links"] if l["role"] == "view"][0]
    anna.call("share", doc=doc, action="revoke", link=lid)
    wait("a withdrawn link ends the connection", lambda: carl.call("share", doc=doc)["shared"], [])
    copy = carl.call("doc_copy", doc=doc, name="Mine")["doc"]
    carl.call("feature_add", doc=copy, type="box", params={"size": [1, 1, 1], "at": [90, 0, 0]})
    print("ok   an own copy can be changed")
    # found in the local network, let in by the person there
    # other copies of Tenon in the same network may share documents too
    wait("documents nearby are found", lambda: "Shared" in [n["name"] for n in carl.call("share", action="nearby")["nearby"]], True)
    near = [n["url"] for n in carl.call("share", action="nearby")["nearby"] if n["name"] == "Shared"][0]
    near = near.replace(re.findall(r"//([^:/]+)", near)[0], "127.0.0.1")
    ask = subprocess.Popen([exe, "call", "share", json.dumps({"action": "join", "url": near})], env=carl.env, stdout=subprocess.PIPE, text=True)
    wait("somebody knocks", lambda: [k["name"] for k in anna.call("share")["knocking"]] != [], True)
    srv = json.load(open(os.path.join(anna.env["TENON_HOME"], "server.json")))
    k = anna.call("share")["knocking"][0]["knock"]
    urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:{srv['port']}/api/knock", method="POST", data=json.dumps({"knock": k, "role": "edit"}).encode()))
    assert json.loads(ask.communicate(timeout=20)[0])["role"] == "edit"
    print("ok   and is let in")
    carl.call("share", doc=doc, action="leave")
    # sharing goes on after a restart
    anna.stop(); anna.start()
    wait("sharing goes on after a restart", lambda: len(anna.call("share", doc=doc)["shared"]), 1)
    boris.call("params_set", doc=doc, set={"back": 1})
    wait("and the guest comes back", lambda: [p["name"] for p in anna.call("params_set", doc=doc)["params"]], ["back"], 25)

    # the same through a server, with work done while offline
    relay_cmd = [exe, "server", "--listen", "127.0.0.1:17719", "--data", os.path.join(tmp, "relay"), "--open"]
    relay = subprocess.Popen(relay_cmd, stdout=subprocess.PIPE, text=True)
    procs.append(relay); time.sleep(0.7)
    first = [relay.stdout.readline() for _ in range(4)]
    d2 = anna.call("doc_new", name="Relayed")["doc"]
    anna.call("feature_add", doc=d2, type="box", params={"size": [10, 10, 10]}, name="A")
    link = anna.call("share", doc=d2, action="host", url="ws://127.0.0.1:17719")["url"]
    boris.call("share", action="join", url=link)
    wait("relay passes the model on", lambda: boris.volume(d2), 1000.0)
    relay.send_signal(signal.SIGINT); relay.wait()
    anna.call("feature_edit", doc=d2, feature="A", params={"size": [10, 10, 20]})
    boris.call("params_set", doc=d2, set={"offline": 5})
    relay = subprocess.Popen(relay_cmd, stdout=subprocess.DEVNULL)
    procs.append(relay)
    wait("offline work of both is merged after reconnecting", lambda: (boris.volume(d2), [p["name"] for p in anna.call("params_set", doc=d2)["params"]]), (2000.0, ["offline"]), 25)
    wait("the server has a picture for browsers", lambda: web(link, "/scene")[0], 200)
    boris.call("share", doc=d2, action="leave"); anna.call("share", doc=d2, action="leave")
    time.sleep(2.5)
    carl.call("share", action="join", url=link)
    wait("the relay keeps the document when everybody left", lambda: carl.volume(d2), 2000.0)

    # accounts: the first one comes from the invitation that the server printed
    code = re.findall(r"#join=(\w+)", "".join(first))[0]
    s0 = "http://127.0.0.1:17719/v/x#"
    tok = web(s0, "//api/signup", "POST", {"invite": code, "name": "Anna", "password": "anna-secret"})[1]["token"]
    inv = web(s0, "//api/invite", "POST", {}, tok)[1]["code"]
    assert web(s0, "//api/invite", "POST", {})[0] == 401
    tb = web(s0, "//api/signup", "POST", {"invite": inv, "name": "Boris", "password": "boris-secret"})[1]["token"]
    assert web(s0, "//api/invite", "POST", {}, tb)[0] == 403
    def sign(p, n, w):
        s = json.load(open(os.path.join(p.env["TENON_HOME"], "server.json")))
        r = urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:{s['port']}/api/sign_in", method="POST", data=json.dumps({"server": "http://127.0.0.1:17719", "name": n, "password": w}).encode()))
        return json.loads(r.read())
    assert sign(anna, "Anna", "wrong-pass")["error"]
    assert sign(anna, "Anna", "anna-secret")["servers"] and sign(boris, "boris", "boris-secret")["servers"]
    d3 = anna.call("doc_new", name="Team")["doc"]
    anna.call("feature_add", doc=d3, type="box", params={"size": [10, 10, 10]}, name="A")
    anna.call("share", doc=d3, action="host", url="http://127.0.0.1:17719")
    assert boris.call("share", action="documents")["documents"] == []
    anna.call("share", doc=d3, action="member", user="Boris", role="comment")
    l = boris.call("share", action="documents")["documents"]
    assert [(x["name"], x["role"]) for x in l] == [("Team", "comment")], l
    assert boris.call("share", action="join", url=l[0]["url"])["role"] == "comment"
    boris.call("comment", doc=d3, text="looks fine")
    fails(boris, "comments only", "feature_edit", doc=d3, feature="A", params={"size": [1, 1, 1]})
    wait("an account with the right to comment does just that", lambda: [c["text"] for c in anna.call("comment", doc=d3)["comments"]], ["looks fine"])
    anna.call("share", doc=d3, action="member", user="Boris", role="edit"); time.sleep(0.5)
    boris.call("feature_edit", doc=d3, feature="A", params={"size": [10, 10, 30]})
    wait("a new role works at once", lambda: anna.volume(d3), 3000.0)

    # the catalogue of a server: Anna publishes a package of hers, Boris finds and installs it
    src = open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "catalog", "hex_standoff.js")).read()
    anna.call("plugin_save", source=src, file="hex_standoff")
    assert anna.call("catalog", action="publish", name="hex_standoff")["entry"]["author"] == "Anna"
    cat = "http://127.0.0.1:17719/catalog/"
    found = boris.call("catalog", query="standoff", source=cat)["packages"]
    assert [(x["name"], x["installed"]) for x in found] == [("hex_standoff", False)], found
    assert boris.call("catalog", action="install", name="hex_standoff", source=cat)["features"] == ["hex_standoff"]
    assert boris.call("catalog", query="standoff", source=cat)["packages"][0]["installed"]
    boris.call("plugin_save", source=src.replace("Hex standoff", "Boris standoff"), file="hex_standoff", overwrite=True)
    fails(boris, "belongs to Anna", "catalog", action="publish", name="hex_standoff")
    print("ok   a package goes through the catalogue of a server")
    print("all good")
finally:
    for p in procs:
        if p.poll() is None: p.terminate()
    shutil.rmtree(tmp, ignore_errors=True)
