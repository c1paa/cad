// Bundles the interface into dist/, which the application embeds.
import { build, context } from "esbuild";
import { cpSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
rmSync("dist", { recursive: true, force: true });
mkdirSync("dist/assets", { recursive: true });
const watch = process.argv.includes("--watch");
const opt = {
  entryPoints: ["src/main.tsx"], bundle: true, format: "esm", target: "safari16", outfile: "dist/assets/app.js",
  jsx: "automatic", jsxImportSource: "preact", minify: !watch, sourcemap: watch ? "inline" : false, legalComments: "none",
  loader: { ".svg": "text" }, logLevel: "info", metafile: true,
};
writeFileSync("dist/index.html", `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Tenon</title><link rel="stylesheet" href="/assets/app.css"></head>
<body><div id="app"></div><script type="module" src="/assets/app.js"></script></body></html>
`);
try { cpSync("public", "dist/assets", { recursive: true }); } catch {}
if (watch) { const c = await context(opt); await c.watch(); } else await build(opt);
