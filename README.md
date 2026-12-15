# Tenon

A light, open CAD for the Mac that people and AI agents use together. [По-русски](README.ru.md)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/img/window-dark.jpg">
  <img alt="Tenon: a planetary gearbox on a stepper motor, lid and carrier hidden" src="docs/img/window-light.jpg">
</picture>

- **Parametric solids.** Sketches with constraints and dimensions (trim, extend, fillet, chamfer, offset, mirror, and "define fully" in one click), a history of features, parameters and expressions, configurations, parts, sheet metal with flanges and flat patterns, surfaces (extruded, revolved, lofted, patches, offset, trimmed and extended, checked with zebra stripes, curvature and G0/G1/G2 continuity) stitched into solids or thickened, pipes bent through points in space, assemblies with joints, parts built against their neighbours in the assembly, gears and belts between joints, motion studies with collision checks, exploded views kept as steps, photo-real renders traced on the graphics card and animations (a turntable, the parts coming apart and back, a motion study playing) written out as MP4 video, drawings with sections, detail views, size tolerances and fits, datums, geometric tolerance frames, surface finish and a title block, parts lists, 2.5D milling (facing, pockets, profiles, drilling) written as G-code for GRBL, LinuxCNC or Fanuc. DXF drawings come in as sketches.
- **Strength.** Supports and loads on faces, stresses in colour and a safety factor, checked against textbook cases to within a few per cent. Natural frequencies and mode shapes of a held part. Steady heat: faces at a temperature or in air, watts flowing in, temperatures in colour.
- **Made for agents.** 57 tools over MCP, HTTP and the command line. An agent reads the model in words (`describe`) or looks at pictures when looks matter, refers to faces by names that survive changes, and gets errors that say what to do instead ("try r = 2.9"). Answers are short text, so a session costs few tokens.
- **Checked against what was asked.** Requirements live in the document like tests in code (`holes(6.6) == 4`, `wall >= 1.5`, `mass < 120`) and are re-checked after every change, green or red in the window; `query` measures walls, gaps and overhangs; versions compare by geometry. A [benchmark](bench) of tasks with executable checks scores agents.
- **Many at once.** Several agents and you work in one document, each on their own part, each with their own undo. Everybody sees every change immediately.
- **Live collaboration.** Share a document in the local network without any account, or through a small server that you run yourself, with accounts and links that can only view, comment or edit. A `look` link shows the model in any web browser, without Tenon. Offline work is merged later.
- **Versions and branches.** Branch from any version, merge back three ways with conflicts listed, history drawn as a graph. A part can be taken out of an assembly into a document of its own and linked back.
- **Import with history.** FreeCAD files, Fusion timelines and Onshape feature lists arrive as editable features. Plain STEP can be turned back into features.
- **Open to extend.** A custom part or feature is one JavaScript file. The library (gears, screws, bearings, profiles, motors, enclosures) is written the same way, and catalogues share them: [catalog/](catalog), a folder, or your own server.
- **Small.** One application of 43 MB that runs on your computer and starts in about a second. Documents are readable JSON files that work in git.

See [what is not there yet](#what-is-not-there-yet).

## Install

GitHub Actions (`.github/workflows/release.yml`) publishes macOS, Linux and Windows builds for a version tag.
The Mac download must be Developer ID signed and notarized. Run the workflow manually with `verify_mac_signing`
before tagging to check the signing without publishing. Until a release exists, build it yourself. On a Mac you need the Xcode command line tools, [Rust](https://rustup.rs), [Node.js](https://nodejs.org)
20 or newer and CMake:

```
git clone https://github.com/c1paa/cad.git && cd cad
scripts/package-mac.sh
```

The Rust version comes from `rust-toolchain.toml` and rustup installs it by itself. On a Mac whose management software kills programs with "Opera" in their command line (some school devices do), the AppKit bindings cannot be compiled as they are: run `OBJC2_PATCHED=1 scripts/package-mac.sh`, which takes copies of them with that word removed from their feature names, from [objc2-patched](https://github.com/c1paa/objc2-patched). If that fails too, `NO_WINDOW=1 scripts/package-mac.sh` builds without the window, and Tenon opens its interface in the default browser (Safari) instead.
The first run compiles the geometry kernel, which takes 30 to 60 minutes; after that a build takes a few minutes. The results are
`dist/Tenon.app`, to be moved to Applications, and a disk image to give to others. If the build stops, the end of `dist/build.log`
says why. On Linux run `scripts/package-linux.sh` (needs `libwebkit2gtk-4.1-dev libgtk-3-dev libxdo-dev`), on Windows
`scripts/package-windows.ps1` (needs Visual Studio 2022 with C++).

The application is also the command line tool. To call it `tenon` in a terminal:

```
echo 'alias tenon=/Applications/Tenon.app/Contents/MacOS/tenon' >> ~/.zshrc
```

### Opening it the first time

A build signed with an Apple Developer ID and notarized opens everywhere: set `CODESIGN_IDENTITY` and `NOTARY_KEY`,
`NOTARY_KEY_ID`, `NOTARY_ISSUER` for `scripts/package-mac.sh`, or the secrets of the release workflow. Without them, the
application opens on the computer that built it; on another one macOS refuses at first: open System Settings, Privacy & Security,
scroll down and press Open Anyway next to Tenon.

### When something goes wrong

Tenon writes what it does, its errors and its crashes to `~/Library/Logs/Tenon/tenon.log` (on Linux and Windows `logs/` in the
data folder). Help → Show Logs opens the folder, `tenon logs` prints the end of the file. After a crash the window says so the next
time it opens. Send the file along with what you were doing.

## Connect an agent

Press **Agents** in the window, or run:

```
claude mcp add --scope user tenon -- /Applications/Tenon.app/Contents/MacOS/tenon mcp
```

Other clients (Claude Desktop, Cursor and so on) take the same command in their MCP settings; `tenon setup` prints them. Then ask
for what you need: "make a wall bracket for a 40 mm tube with two M5 screws". The agent works in the document that is open in front of you.
If the window is closed, the engine runs in the background by itself.

**Profiles.** To keep the list of tools short (and the tokens an agent spends before it starts), a client sees only the `model` tools by default: documents, parameters, sketches, features, `describe`, `require`, `check`, `query`, `batch`, export. The rest is one step away through `more` and can be put in the list with a profile: `assembly`, `sketch`, `render`, `sheet`, `cam`, `strength`, `drawing`, `team`, `import`, or `all`. Combine them with commas:

```
claude mcp add --scope user tenon -- /Applications/Tenon.app/Contents/MacOS/tenon mcp --profile model,assembly,render
```

Over HTTP: `http://127.0.0.1:7717/mcp?profile=model,cam`. The environment variable `TENON_MCP_PROFILE` does the same.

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

Steps that cannot be reproduced are kept as exact geometry, and the import tells you which ones. STL, OBJ and 3MF meshes from scanners are repaired on the way in (holes filled, flipped triangles turned back) so that they close into solids. Details: [docs/guide/import.md](docs/guide/import.md).
Export: STEP, IGES, STL, 3MF, OBJ, GLB, BREP, DXF, SVG and PDF drawings, and an HTML page that shows the model in any browser without Tenon or internet.

## Work together

Press **Share**.

- **In the same network** nobody needs an account. Share from this computer and send the link, `http://192.168.1.20:7718/v/…#key`.
  People nearby also see the document under Share and can ask to join; you let them in with a role.
- **Roles.** Each link has one: look (the model in a web browser, nothing to install), view, comment, edit, owner. Links can
  expire after some days and be withdrawn at once.
- **Over the internet** run a server on any machine, sign in from the Share window and put documents there. The server keeps them
  when everybody has left, has accounts by invitation, and shows look links to anybody with a browser:

```
tenon server --listen 0.0.0.0:7719 --data /var/lib/tenon
```

## Documentation

The guides are written for agents and people alike, are part of the program (tool `guide`), and their examples are tested.

- [Start](docs/guide/start.md), [coming from Fusion, Onshape or SolidWorks](docs/guide/coming-from.md), [checking what you built](docs/guide/checking.md), [references](docs/guide/references.md), [sketches](docs/guide/sketches.md), [assemblies, gears, motion, linked parts, configurations](docs/guide/assemblies.md), [strength](docs/guide/strength.md), [renders and animations](docs/guide/render.md)
- [Several agents and people, sharing, versions and branches](docs/guide/teamwork.md), [custom features](docs/guide/plugins.md), [import](docs/guide/import.md), [interfaces and file format](docs/guide/api.md)
- [How it is built, and what comes next](docs/architecture.md)

## What is not there yet

- Milling is 2.5D on one part: plunges are straight (no ramps), a pocket open on one side leaves stock on that side, and there is no 3D finishing. Surfaces are trimmed by one tool at a time and extended past the sides of their faces only. Sheet metal bends a chain of lines and takes flanges on edges; flanges along the sides of a sheet are not in the flat pattern yet, and corners get no reliefs. Strength analysis is linear: no contact or buckling; vibration gives natural frequencies and mode shapes, not the response to a given shaking; heat is steady conduction with a fixed air coefficient, no radiation or warming up over time.
- Motion studies find collisions between parts but do not compute forces.
- The Fusion add-in and the Onshape import are written to the published interfaces and tested on files made for that purpose. They
  have not been tried inside Fusion or with a real Onshape account yet. FreeCAD import was tested on real files.
- Only macOS on Apple silicon is built and tested by hand. The Linux and Windows builds and the notarized Mac build are set up in
  GitHub Actions but have not run yet.

## License

MIT. The geometry kernel is [OpenCASCADE](https://dev.opencascade.org) under LGPL 2.1 with an exception, see [LICENSE](LICENSE).
