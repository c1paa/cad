#!/usr/bin/env python3
"""Writes catalog/index.json from the packages in catalog/. Run it after adding or changing a package."""
import hashlib, json, os, re, sys, time

root = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "catalog")
old = {}
try:
    old = {p["name"]: p for p in json.load(open(os.path.join(root, "index.json")))["packages"]}
except (OSError, ValueError, KeyError):
    pass
out = []
for f in sorted(os.listdir(root)):
    if not f.endswith(".js"):
        continue
    src = open(os.path.join(root, f), "rb").read()
    text = src.decode()
    name = f[:-3]
    get = lambda k: (re.search(r'\b' + k + r':\s*"([^"]*)"', text) or [None, ""])[1]
    feats = re.findall(r'feature\(\{\s*name:\s*"([a-z0-9_]+)"', text)
    sha = hashlib.sha256(src).hexdigest()
    prev = old.get(name, {})
    ver = prev.get("version", 0) + (0 if prev.get("sha256") == sha else 1)
    out.append({"name": name, "label": get("label"), "doc": get("doc"), "group": get("group"), "features": feats, "author": "tenon",
                "version": ver, "license": "MIT", "file": f, "sha256": sha,
                "updated": prev.get("updated") if prev.get("sha256") == sha else int(time.time() * 1000)})
json.dump({"tenon_catalog": 1, "packages": out}, open(os.path.join(root, "index.json"), "w"), indent=2)
print(f"{len(out)} packages", file=sys.stderr)
