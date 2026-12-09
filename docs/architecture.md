# How Tenon is built

```
  window (TypeScript, three.js)     AI agents        command line, scripts, other programs
            │ HTTP + WebSocket          │ MCP                 │ HTTP
            └───────────────┬───────────┴─────────────────────┘
                     one process on 127.0.0.1                     ── WebSocket ──  other computers, relay
        ┌───────────────────┴──────────────────────┐
        │ tools      one table: name, schema, code │
        │ engine     documents, undo, claims, save │
        │ evaluation sketches → features → bodies  │
        │ kernel     OpenCASCADE behind a small C ABI
        └──────────────────────────────────────────┘
```

| Folder | Contents |
|---|---|
| `crates/kernel` | C++ shim over OpenCASCADE and its safe Rust side: shapes, booleans, fillets, names of faces, meshes, file formats |
| `crates/doc` | The document: a store of objects that merges like a CRDT, versions, expressions |
| `crates/fem` | Strength analysis on a regular grid of quadratic cells cut by the shape, and triangle trees for distances and collisions |
| `crates/core` | Constraint solver, features, assemblies, couplings, motion, linked documents, import, drawings, pictures, plugins, all tools |
| `crates/relay` | The server: rooms, accounts, roles and links, the web view, the catalogue |
| `crates/app` | Local server, MCP, synchronisation, command line, native window |
| `ui` | The interface and the web view, compiled into the binary |
| `catalog` | Custom features to install from inside Tenon |
| `libs` | Standard library of parts, in JavaScript |
| `addons/fusion` | Add-in that writes a Fusion timeline as JSON |

## Decisions

Each decision with its context and the alternatives that were rejected is recorded in [`decisions/`](../decisions/README.md).

**One table of tools.** Agents, scripts, the command line and the window call the same functions. Whatever the interface can do, an agent can
do too, and the documentation of a tool is the schema that checks its arguments. The same goes for features: `spec.rs` describes every
feature once, and validation, the text for agents and the dialogs in the window come from it.

**Names instead of numbers.** Faces are named after what made them: `f2.end` is the end of extrusion f2, `f2.e1` the wall over sketch line e1,
`f3.wall` the wall of a hole. Edges are pairs of faces. The kernel reports where each face of a result came from, so names survive booleans and
changes of size. When one face becomes two, a reference may carry a point that decides between them.

**The document is a set of fields.** Every object has an id and flat fields, and every field remembers the time and author of its last change.
The later one wins, on every computer alike. Undo, live collaboration, offline work, merging files and reloading after `git pull` are all this
one operation. Geometry is never stored, only imported shapes are.

**Failing early.** A feature that cannot be computed is not added. The error names the reason and the likely fix, because an agent acts on
nothing but this text.

**Computing only what changed.** Each feature has a key made of its inputs. Components are computed in parallel and independently, so
several agents do not slow each other down.

**Imports are proven, not trusted.** A foreign history is rebuilt step by step and compared with the shapes in the file, where it has them. A step
that differs is replaced by the original geometry, and the report says so.

**Local first.** The server listens on this computer only, refuses requests from web pages, and nothing leaves the machine unless a
document is shared.

## Numbers

Release build on an M4, from `scripts/bench.py`:

| | |
|---|---|
| Sketch, extrusion and fillet, each checked and reported | 36 ms |
| Plate with 100 holes, rebuilt after a parameter changed | 467 ms |
| Eight agents build eight parts at once | 0.6 s, against 0.18 s for one part |
| Recognising 102 features in a STEP plate | 3.3 s |
| Memory of the engine | about 70 MB |
| Assembly of 800 parts (400 plates, 400 screws): placing them | 0.47 s |
| ... measuring it, a parameter change, `check` without overlaps | 2 ms, 0.27 s, 5 ms |
| ... gaps under 2 mm between all parts | 1.5 s |
| Sketch of 2000 lines in one connected grid (4000 variables, 6009 constraints), solved and analysed (`big_sketch` example) | 0.13 s, 221 s before the sparse path |

## Working on it

```
scripts/build-occt.sh                     once
cd ui && npm ci && npm run build && cd ..
cargo run -p tenon -- serve               opens http://127.0.0.1:7717 without a window
cargo test                                model, tools, import, guides, example
python3 scripts/test-sync.py              two engines and a relay
scripts/package-mac.sh                    dist/Tenon.app and the disk image
```

`TENON_UI_DIR=ui/dist` serves the interface from disk while you change it. `TENON_HOME` keeps a test engine apart from your own.

## What comes next

Done since 0.1: strength analysis, rights by link and accounts on the server, a web view without Tenon, versions and branches as a
graph with three-way merges, parts in documents of their own, configurations, shared variables, gear, belt, rack and screw couplings,
motion studies with collision checks, a catalogue of custom features, build workflows for three systems.

Done in December 2026 (see the development plan): requirements in documents and `check` against them, `query` for walls, gaps
and overhangs, versions compared by geometry, failed sizes that name one that works, atomic batches, sketch trim / extend /
fillet / chamfer / offset / mirror and "define fully", DXF import, sheet metal with flat patterns, sections and a full title
block in drawings, keyboard layouts like Fusion and Onshape, commands next to the selection, a benchmark of agent tasks, and a
browser test of the window in CI. Then: pipes through points in space, mouse schemes like Fusion, Onshape and SolidWorks with
box selection, command search by their names and a guide for people coming from them, assemblies taken apart in the view,
more standard fasteners, and a first lesson inside the window. Then: sheet metal flanges on edges, exploded views kept as
steps (played in the window, drawn on sheets), parts built against their neighbours in the assembly, and the browser test of
the window passing end to end. Then: surfaces (extruded, revolved and lofted sheets, patches, trim and extend) stitched into solids
or thickened, and 2.5D milling: facing, pockets, profiles and drilling cut from sections of the part in the kernel
(`cam.cpp`), linked into paths in `core/src/cam.rs` and written as G-code for GRBL, LinuxCNC or Fanuc.

1. Try the Fusion add-in and the Onshape import on real projects and fix what they show.
2. Run the release workflow once on GitHub and fix what the Linux and Windows builds show; sign with a Developer ID.
3. Sheet metal corner reliefs; ramped entries and rest machining in milling.
4. Contact between parts in strength analysis; forces in motion studies.
5. Live presence in the web view (who looks where), comments there.
