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
