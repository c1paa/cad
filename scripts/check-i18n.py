#!/usr/bin/env python3
"""Finds texts of the window without a Russian translation: t("...") calls, toolbar labels, and the labels and
options of features that the core sends. Run from the repository root; exits with 1 when something is missing."""
import glob, re, sys

src = open("ui/src/i18n.ts").read()
body = src[src.index("const RU"):src.index("export function t")]
keys = set(re.findall(r'"((?:[^"\\]|\\.)*)"\s*:', body)) | set(re.findall(r'(?:^|[ {,])([A-Za-z_][A-Za-z0-9_]*)\s*:', body))
used = {}
for f in glob.glob("ui/src/*.ts*"):
    s = open(f).read()
    for pat in [r'\bt\("((?:[^"\\]|\\.)*)"\)', r'\b[AK]\("[a-z0-9_]+",\s*"([^"]+)"', r'label: "([^"]+)"', r'\bhint: "([^"]+)"']:
        for m in re.findall(pat, s):
            used.setdefault(m, f)
spec = open("crates/core/src/spec.rs").read()
for m in re.findall(r'label: "([^"]+)"', spec) + re.findall(r'(?:p|req)\("\w+", Ty::\w+(?:\([^)]*\))?, "([^"]+)"', spec):
    used.setdefault(m, "spec.rs")
for _, label, opts in re.findall(r'en\("(\w+)", "([^"]+)", "([^"]*)"', spec):
    used.setdefault(label, "spec.rs")
    for o in filter(None, opts.split(",")):
        used.setdefault(o, "spec.rs")
missing = sorted(k for k in used if k not in keys)
for k in missing:
    print(f"no Russian for {k!r} ({used[k]})")
sys.exit(1 if missing else 0)
