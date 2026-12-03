#!/usr/bin/env python3
"""Generates crates/kernel/src/ffi.rs from crates/kernel/cpp/shim.h, so that the two cannot drift apart."""
import os, re
os.chdir(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
h = open("crates/kernel/cpp/shim.h").read()
T = {"double": "f64", "int": "c_int", "float": "f32", "uint32_t": "u32", "uint8_t": "u8", "size_t": "usize",
     "char": "c_char", "TnShape": "TnShape", "TnMesh": "TnMesh", "void": "c_void"}

def ty(t):
    cur, pend = None, False
    for k in re.findall(r"const|\*|\w+", t):
        if k == "const": pend = True
        elif k == "*": cur = ("*const " if pend else "*mut ") + cur; pend = False
        else: cur = T[k]
    return cur

out = ["// Generated from cpp/shim.h by scripts/gen-ffi.py. Do not edit.", "#![allow(dead_code)]",
       "use std::os::raw::{c_char, c_int, c_void};", "", "#[repr(C)]", "pub struct TnShape {", "    _p: [u8; 0],", "}", "",
       "#[repr(C)]", "pub struct TnMesh {"]
for m in re.finditer(r"(\w+)(\*?)\s+(\w+);", re.sub(r"//[^\n]*", "", re.search(r"struct TnMesh \{(.*?)\};", h, re.S).group(1))):
    out.append(f"    pub {m[3]}: {'*mut ' if m[2] else ''}{T[m[1]]},")
out += ["}", "", 'extern "C" {']
body = re.sub(r"//[^\n]*", "", h[h.index('extern "C" {') + 12:h.rindex("}")])
for d in body.split(";"):
    m = re.match(r"(.+?[\s\*])(\w+)\((.*)\)$", " ".join(d.split()))
    if not m: continue
    args = []
    for n, a in enumerate(x.strip() for x in m[3].split(",") if x.strip()):
        am = re.match(r"(.+?)(\w+)\[\d+\]$", a)
        if am:
            args.append(f"{am[2]}: {'*const ' if 'const' in am[1] else '*mut '}{T[am[1].replace('const', '').strip()]}")
            continue
        mm = re.match(r"^(.*[\s\*])(\w+)$", a)
        t, nm = (mm[1], mm[2]) if mm and mm[2] not in T and mm[2] != "const" else (a, f"a{n}")
        args.append(f"{nm}: {ty(t)}")
    r = m[1].strip()
    out.append(f"    pub fn {m[2]}({', '.join(args)}){'' if r == 'void' else ' -> ' + ty(r)};")
out.append("}")
open("crates/kernel/src/ffi.rs", "w").write("\n".join(out) + "\n")
