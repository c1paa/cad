# Strength

`analyze` tells where a part or an assembly bends and how close it comes to breaking:

```json
{"supports": [{"faces": {"faces": {"normal": "-X", "type": "plane", "min": "X"}}}],
 "loads": [{"faces": "f3.end", "force": 500}],
 "save": "Bracket under load"}
```

- **Supports**: `fixed` (default) holds a face in place, `slide` lets it move along itself. In an assembly add `"on": instance`.
- **Loads**: `force` in newtons, a number pushes into the face, `[x, y, z]` gives a direction; `pressure` in MPa;
  `moment` `{axis, value}` in N mm; `gravity: true`.
- Materials come from the components (`component_edit {"material": "aluminium"}`); parts that touch are bonded.
- The answer gives the largest stress, the safety factor against the yield strength, the largest displacement, where they
  are, and a picture in stress colours. When something is missing it says what: "add a support", "can still turn about Z".
- `quality`: `draft` for a quick look, `fine` for numbers to rely on. The method is checked against a beam, a plate with
  a hole and a pipe under pressure to within 1 to 3 per cent.
- `save` keeps the study in the document; `analyze {"study": "Bracket under load"}` runs it again after changes.
