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

`share {"action": "host"}` returns an address for the local network; `share {"action": "join", "url": ...}` connects to it.
For work over the internet run the relay on any small server and pass its address to `host`:

```
tenon sync-server 0.0.0.0:7719 /var/lib/tenon
share {"action": "host", "url": "wss://sync.example.com"}
```

Everybody keeps a full copy. Work goes on without a connection and is merged when it returns.

## Branches without a server

A `.tenon` file is readable JSON and works in git. Copy it, edit both copies, and bring them together again with
`doc_merge`. When the file of an open document changes on disk (after `git pull`), the changes are merged by themselves.
