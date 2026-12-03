# Several agents and people at once

All programs on one computer talk to the same engine: the window, every agent, the command line. Everybody sees every
change at once, and each has their own undo.

- **Split work by component.** Components are computed on separate threads, so agents do not wait for each other.
  `component_claim {"component": "Lid", "note": "adding hinges"}` keeps others away from it until you release it or fall
  silent for ten minutes.
- **Agree on sizes through parameters**, not by copying numbers.
- **Several documents** can be open at the same time; pass `doc` to say which one you mean.
- `batch` with `parallel` runs independent groups of steps at the same time from one agent.
- `comment` leaves a note for people; `history` shows who did what; `version` saves a state to return to.
- Changes to different fields never conflict. When two change the same field, the later one wins.

## Other computers

**In one network.** `share {"action": "host"}` shares the document from this computer and returns a link like
`http://192.168.1.20:7718/v/DOC#KEY`. Whoever opens it with `share {"action": "join", "url": ...}` or in the app works
along. `share {"action": "nearby"}` finds documents that people in the same network share; joining one of those without a
link knocks, and the host lets them in with a role.

**Roles and links.** `share {"action": "link", "role": "view", "days": 7, "name": "client"}` makes a link of its own:
`look` (the model in any web browser, without Tenon), `view`, `comment`, `edit`, `owner`. `links` lists them, `revoke`
ends one at once. The key is the part after `#`; browsers do not send it to anybody.

**Over the internet.** Run a server anywhere: `tenon server --listen 0.0.0.0:7719 --data /var/lib/tenon`. It prints an
invitation for the first account. `share {"action": "host", "url": "https://tenon.example.com"}` puts the document there;
`share {"action": "member", "user": "Boris", "role": "comment"}` gives an account a role, and
`share {"action": "documents"}` lists what you may open. The server keeps the document when everybody has left and shows
`look` links in a browser.

Everybody keeps a full copy. Work goes on without a connection and is merged when it returns.

## Versions and branches

`version {"action": "save", "name": "v1"}` keeps a state. `branch {"action": "create", "name": "lighter", "from": "v1"}`
starts a branch: a document of its own that can be changed freely. `branch {"action": "merge", "from": "lighter"}`
brings its changes back, three ways against where they parted; where both sides changed the same thing the branch wins
(`"prefer": "mine"` keeps yours) and the answer lists the conflicts. `branch {"action": "list"}` shows the history as a
graph. A `.tenon` file is readable JSON and also works in git: when the file of an open document changes on disk, the
changes are merged by themselves.
