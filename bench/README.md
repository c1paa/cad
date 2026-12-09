# Tenon benchmark for CAD agents

Studies of CAD agents (CAD-bench, CADTESTBENCH, Text2CAD-Bench) agree: a model that builds without
errors is often not the part that was asked for. This benchmark asks for parts in plain words and
checks the result with numbers.

Every task in `tasks/` is a JSON file:

- `prompt` — what a person would ask, in words;
- `checks` — conditions the model must meet, in the language of Tenon's requirements (`require`):
  `abs(size_x - 80) < 0.01`, `holes(6.6) == 4`, `wall >= 1.95`, `mass < 60`;
- `solution` — a reference: tool calls that build a correct part. `{Name}` stands for the id of the
  feature a step named so;
- `level` — 1 for one or two features, 2 for patterns, materials or revolved parts, 3 for assemblies.

`cargo test -p tenon-core --test bench` builds every reference solution and runs its checks: a check
that its own solution fails is a broken check, and a solution that stops working is a regression.

## Running an agent

1. Connect the agent to Tenon (see the main README, `tenon mcp`).
2. For each task, give it the prompt and ask it to save the document as `results/<task id>.tenon`.
   Do not show it the checks.
3. Score: `cargo run -p tenon-core --release --example bench_check -- bench/tasks results`

The last line of the output is a JSON summary: tasks solved, their share and the failed checks.
Publish it with the model, the date and the Tenon version.

## Large assemblies

`cargo run -p tenon-core --release --example big_assembly -- 500 20` builds an assembly of 500 instances of 20
different plates (box, four holes, rounded corners), then measures saving, opening, describing, the mass of everything,
recomputing after one change and meshing everything for the window. The last line is a JSON summary to compare
between versions. On an M-series Mac with Tenon 0.1: open 0.2 s, describe 0.85 s, mass 0.73 s, a change 0.07 s,
meshes 0.19 s. Frame rate in the window is not measured here.

## Large sketches

`cargo run -p tenon-core --release --example big_sketch -- 500 1000 2000 [conflicts]` solves one connected grid of
rectangles with that many lines (sizes, horizontals, verticals, each placed from its neighbour, a few redundant
constraints; with `conflicts` a few that cannot hold) and times the solve with its rank analysis and `analyse`. It also
times a small sketch of 32 lines, which must not get slower. Components of 60 variables or more take the sparse path
(decisions/0049): 2000 lines take about 0.1 s, against 221 s with the dense one.
