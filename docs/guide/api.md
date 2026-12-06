# Interfaces

## MCP

`tenon mcp` speaks the protocol on stdin and stdout and connects to the running application, or starts an engine in the
background. `--name NAME` sets the name shown in the history. While the application runs, `http://127.0.0.1:7717/mcp` takes
the same requests over HTTP. `tenon setup` prints ready-made settings.

Long calls (`analyze`, `import_file`, `export_file`, `cam`, `batch`, `script`) can run as tasks: send `tools/call` with
`"task": {"ttl": 600000}` and the answer is a task id at once; `tasks/get` tells whether it is still working,
`tasks/result` waits for the result, `tasks/cancel` stops it (an analysis stops within a round of its solver) and
`tasks/list` shows them all. The tool `jobs` shows and stops running analyses for clients without tasks.

## Command line

```
tenon call measure '{"component": "Lid"}'
tenon call render '{"views": ["iso"]}' --out lid.png
tenon call script @build.json          arguments from a file, - reads stdin
tenon run build.js                     a script that calls tools, as the tool `script` does
tenon tools [NAME]                     list tools, or show the schema of one
tenon convert part.FCStd part.step     works without a running engine
```

## HTTP

The server listens on 127.0.0.1 only. Programs on this computer may call it directly; web pages may not.

```
POST /api/tool/NAME     body: arguments        answer: {"ok": result, "images": [base64 png]} or {"error": text}
GET  /api/tools         all tools with JSON schemas
GET  /api/doc/ID        the document as the window sees it
GET  /api/mesh/UID      triangles and edges of a body, binary
WS   /ws                events: document changed, activity, presence
```

The header `X-Agent` names the caller. Port and token are in `server.json` in the data folder
(`~/Library/Application Support/Tenon` on a Mac; the variable `TENON_HOME` changes it).

## Document format

A `.tenon` file is JSON:

```json
{"tenon": 1, "id": "...",
 "objects": {
   "doc":  {"kind": "doc", "name": "Bracket", "units": "mm"},
   "root": {"kind": "component", "name": "Bracket"},
   "v1ab": {"kind": "param", "name": "width", "expr": "60", "pos": "1"},
   "f1ab": {"kind": "feature", "component": "root", "type": "sketch", "name": "Base", "pos": "1",
            "p.plane": "XY", "e.e1": {"type": "line", "a": [0, 0], "b": [60, 0]}, "c.c1": {"type": "horizontal", "of": ["e1"]}},
   "f2ab": {"kind": "feature", "component": "root", "type": "extrude", "pos": "2", "p.profile": "f1ab", "p.distance": 8}},
 "clock": {"...": "..."}, "blobs": {"...": "..."}}
```

`objects` is the whole model; `pos` orders features. `clock` holds the time and author of every field, which is what makes
merging possible; a file without it is valid too. `blobs` holds imported geometry, compressed. Geometry that can be
computed is never stored.

## Synchronisation

Replicas exchange JSON messages over a WebSocket at `/sync/DOC?key=KEY`:

```
{"t": "hello", "v": 1, "name": "Anna", "have": [blob hashes]}
{"t": "state", "doc": ID, "ops": [...], "blobs": {hash: base64}, "have": [...]}   everything, from both sides
{"t": "ops", "ops": [{"o": object, "k": field, "v": value, "t": [time, actor]}], "blobs": {}}
{"t": "presence", "who": {...}}     {"t": "bye", "peer": N}
```

An operation sets one field of one object. The one with the higher `[time, actor]` wins, so replicas agree whatever the
order of arrival. `tenon sync-server ADDR DIR` is the relay: it stores operations and passes them on, without a geometry
kernel. Put it behind a web server for `wss://`. With `TENON_SYNC_SECRET` set, creating a new document there needs
`?secret=...` in the address given to `host`; joining needs only the link.
