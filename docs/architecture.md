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
| `crates/core` | Document, constraint solver, features, assemblies, import, drawings, pictures, plugins, all tools |
| `crates/app` | Server, MCP, synchronisation, command line, native window |
| `ui` | The interface, compiled into the binary |
| `libs` | Standard library of parts, in JavaScript |
| `addons/fusion` | Add-in that writes a Fusion timeline as JSON |

## Decisions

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

1. Try the Fusion add-in and the Onshape import on real projects and fix what they show.
2. A signed download, and automatic builds for Linux and Windows: the engine and the relay have no Mac-only parts.
3. Accounts and rights on the relay, so that a link can be read-only.
4. Configurations (one part in several sizes) and linked documents.
5. Gear and belt couplings between joints, contact, animation.
6. Surfaces and sheet metal.
7. A public catalogue of plugins.
