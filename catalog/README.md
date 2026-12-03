# Tenon catalogue

Custom features anybody can install from inside Tenon: `catalog {"action": "search"}` for agents, or Library → Catalogue in
the app. Each package is one JavaScript file written as described in `docs/guide/plugins.md`; `index.json` lists them with
their checksums, and Tenon refuses a file whose checksum does not match.

To add a package: put the file here, build its example once with `plugin_save`, run `scripts/catalog-index.py`, open a
pull request. Packages here are MIT licensed.

The same layout works anywhere: any web server, a folder on a shared drive (`catalog {"action": "sources", "add": "/path"}`),
or a Tenon server, which also accepts packages from its accounts (`catalog {"action": "publish", "name": ...}`).
