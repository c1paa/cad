# Tenon

A light, open CAD for the Mac that people and AI agents use together. [По-русски](README.ru.md)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/img/window-dark.jpg">
  <img alt="Tenon: a planetary gearbox on a stepper motor, lid and carrier hidden" src="docs/img/window-light.jpg">
</picture>

- **Parametric solids.** Sketches with constraints and dimensions, a history of features, parameters and expressions, parts, assemblies with joints, drawings, parts lists.
- **Made for agents.** 42 tools over MCP, HTTP and the command line. An agent sees pictures of what it built, refers to faces by names that survive changes, and gets errors that say what to do instead.
- **Many at once.** Several agents and you work in one document, each on their own part, each with their own undo. Everybody sees every change immediately.
- **Live collaboration without an account.** Share a document in the local network, or through a small relay that you run yourself. Offline work is merged later.
- **Import with history.** FreeCAD files, Fusion timelines and Onshape feature lists arrive as editable features. Plain STEP can be turned back into features.
- **Open to extend.** A custom part or feature is one JavaScript file. The library (gears, screws, bearings, profiles, motors, enclosures) is written the same way.
- **Small.** One application of 38 MB that runs on your computer and starts in about a second. Documents are readable JSON files that work in git.

It is version 0.1: see [what is not there yet](#what-is-not-there-yet).

## Install

There is no ready download yet, so build it once on a Mac with Apple silicon. You need the Xcode command line tools, [Rust](https://rustup.rs),
[Node.js](https://nodejs.org) 20 or newer and CMake.

```
git clone https://github.com/c1paa/cad.git && cd cad
scripts/package-mac.sh
```

The first run compiles the geometry kernel, which takes 30 to 60 minutes; after that a build takes a few minutes. The results are
`dist/Tenon.app`, to be moved to Applications, and a disk image to give to others.

The application is also the command line tool. To call it `tenon` in a terminal:

```
echo 'alias tenon=/Applications/Tenon.app/Contents/MacOS/tenon' >> ~/.zshrc
```

### Opening it the first time

The application is not signed with a paid Apple certificate. On the computer that built it, it simply opens. On another one macOS
refuses at first: open System Settings, Privacy & Security, scroll down and press Open Anyway next to Tenon.

## Connect an agent

Press **Agents** in the window, or run:

```
claude mcp add --scope user tenon -- /Applications/Tenon.app/Contents/MacOS/tenon mcp
```

Other clients (Claude Desktop, Cursor and so on) take the same command in their MCP settings; `tenon setup` prints them. Then ask
for what you need: "make a wall bracket for a 40 mm tube with two M5 screws". The agent works in the document that is open in front of you.
If the window is closed, the engine runs in the background by itself.

What an agent sends looks like this: one call, several steps, and a picture to check the result.

```json
{"steps": [
  {"tool": "sketch", "as": "s", "args": {"plane": "XY", "shapes": [
    {"type": "rect", "center": [0, 0], "w": "width", "h": 40, "r": 4},
    {"type": "circle", "center": [0, 0], "d": 12}]}},
  {"tool": "feature_add", "as": "plate", "args": {"type": "extrude", "params": {"profile": "{s.id}", "distance": 8}}},
  {"tool": "feature_add", "args": {"type": "hole", "params": {"on": "{plate.id}.end", "at": [[20, 10], [-20, 10]], "screw": "M4", "kind": "counterbore"}}},
  {"tool": "render", "args": {"views": ["iso", "top"]}}
]}
```

Whole assemblies can be scripts. [examples/planetary_gearbox.js](examples/planetary_gearbox.js) builds a 4:1 gearbox for a stepper
motor with 13 parts and turns it with one parameter:

```
tenon run examples/planetary_gearbox.js
```

## Bring your models

| From | How |
|---|---|
| FreeCAD | Open the `.FCStd`. Each step is compared with the shape stored in the file. |
| Fusion | Run the add-in from `addons/fusion/TenonExport` inside Fusion, then open the `.json` it writes. The `.f3d` format is closed. |
| Onshape | `tenon onshape URL part.json` with your API keys |
| SolidWorks, Inventor, others | Export STEP, open it, then Recognize Features |

Steps that cannot be reproduced are kept as exact geometry, and the import tells you which ones. Details: [docs/guide/import.md](docs/guide/import.md).
Export: STEP, IGES, STL, 3MF, OBJ, GLB, BREP, DXF, SVG and PDF drawings.

## Work together

Press **Share**. Others join with the link. Over the internet, run the relay on any server and use its address:

```
tenon sync-server 0.0.0.0:7719 /var/lib/tenon
```

## Documentation

The guides are written for agents and people alike, are part of the program (tool `guide`), and their examples are tested.

- [Start](docs/guide/start.md), [references](docs/guide/references.md), [sketches](docs/guide/sketches.md), [assemblies](docs/guide/assemblies.md)
- [Several agents and people](docs/guide/teamwork.md), [custom features](docs/guide/plugins.md), [import](docs/guide/import.md), [interfaces and file format](docs/guide/api.md)
- [How it is built, and what comes next](docs/architecture.md)

## What is not there yet

- Surface modelling, sheet metal, simulation and CAM.
- The Fusion add-in and the Onshape import are written to the published interfaces and tested on files made for that purpose. They
  have not been tried inside Fusion or with a real Onshape account yet. FreeCAD import was tested on real files.
- Sharing has no user accounts and no rights: whoever has the link can edit.
- Only macOS on Apple silicon is built and tested. The code avoids Mac-only parts where it can.

## License

MIT. The geometry kernel is [OpenCASCADE](https://dev.opencascade.org) under LGPL 2.1 with an exception, see [LICENSE](LICENSE).
