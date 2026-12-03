// Bundles the interface into dist/, which the application embeds, and the web pages of the server into dist-web/.
import { build, context } from "esbuild";
import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
for (const d of ["dist", "dist-web"]) rmSync(d, { recursive: true, force: true });
mkdirSync("dist/assets", { recursive: true }); mkdirSync("dist-web/assets", { recursive: true });
const watch = process.argv.includes("--watch");
const opt = {
  bundle: true, format: "esm", target: "safari16", jsx: "automatic", jsxImportSource: "preact", minify: !watch, sourcemap: watch ? "inline" : false, legalComments: "none",
  loader: { ".svg": "text" }, logLevel: "info", metafile: true,
};
const page = (title, css, js, body, lang = "en") => `<!doctype html>
<html lang="${lang}"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>${title}</title>${css}</head>
<body>${body}${js}</body></html>
`;
const css = n => `<link rel="stylesheet" href="/assets/${n}.css">`, js = n => `<script type="module" src="/assets/${n}.js"></script>`;
writeFileSync("dist/index.html", page("Tenon", css("app"), js("app"), '<div id="app"></div>'));
writeFileSync("dist-web/view.html", page("Tenon", css("viewer"), js("viewer"), '<div id="gl"></div><div id="app"></div>'));
writeFileSync("dist-web/home.html", page("Tenon", css("home"), js("home"), '<div id="app"></div>'));
writeFileSync("dist-web/lan.html", page("Tenon", "", "", "<p style='font:16px system-ui;margin:15vh auto;max-width:34em;text-align:center'>Somebody shares a model from this computer with Tenon.<br>Open the link you were given.</p>"));
try { cpSync("public", "dist/assets", { recursive: true }); } catch {}
const app = { ...opt, entryPoints: ["src/main.tsx"], outfile: "dist/assets/app.js" };
const web = { ...opt, entryPoints: { viewer: "src/web/viewer.tsx", home: "src/web/home.tsx" }, outdir: "dist-web/assets" };
if (watch) { for (const o of [app, web]) await (await context(o)).watch(); }
else {
  await build(app); await build(web);
  // everything in one file, for models that travel as a file
  const r = f => readFileSync("dist-web/assets/" + f, "utf8");
  writeFileSync("dist-web/standalone.html", page("<!--TITLE-->", `<style>${r("viewer.css")}</style>`, `<!--MODEL--><script type="module">${r("viewer.js").replaceAll("</script", "<\\/script")}</script>`, '<div id="gl"></div><div id="app"></div>'));
}
