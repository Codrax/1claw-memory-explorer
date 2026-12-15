# 1claw-memory-explorer

See what your AI agents remember. A desktop app (and CLI) for [1Claw](https://1claw.co) agent memory: browse every agent's namespaces and entries, edit or delete them, search them by meaning, back them up, and manage which agents share a namespace.

![Entries](docs/screenshots/entries.png)

Agents that store memory in 1Claw keep facts about customers, repos and their own sessions. That's useful until something wrong or stale gets in. This app lets a human look inside and fix it.

## What it does

- **Browse:** agents on the left, their namespaces with entry counts, and each namespace's entries with size, last update and TTL ("expires in 2 h", "expired"). JSON values get a badge and open pretty-printed.
- **Edit:** change a value (JSON is checked as you type and saved compact), set it to forget after 1 h / 1 day / 7 days / 30 days, or create a new entry.
- **Delete:** one entry, or a whole namespace. Deleting a namespace means typing its name, because 1Claw deletes it with no undo.
- **Semantic search** over a namespace (`top k`, score bars). Ask "how do invoice refunds work" and find `refund-policy`. Click a hit to open it.
- **Shared namespaces:** see which agents share which notebook, create one, and edit its members with checkboxes.
- **Export** a namespace to JSON (to Downloads) and **import** it back with a preview (add / update / same / skip expired). Use it for backups before a cleanup, or to copy memory to another agent.
- Works with a personal key (every agent) or an agent key (`ocv_`, that agent's own memory). Light or dark theme, Material You.

| | |
|---|---|
| ![Session](docs/screenshots/session.png) | ![New](docs/screenshots/new.png) |
| Short-lived session memory with TTLs | New entry, JSON checked as you type |
| ![Search](docs/screenshots/search.png) | ![Shared](docs/screenshots/shared.png) |
| Semantic search | Shared namespaces |
| ![Members](docs/screenshots/members.png) | ![Delete](docs/screenshots/delete.png) |
| Who can use a shared namespace | Deleting a namespace needs its name typed |

![Light](docs/screenshots/light.png)

*(screenshots use a fake local 1Claw server with made-up data)*

## CLI

```sh
memory-explorer agents
memory-explorer ns support-bot
memory-explorer ls support-bot customers
memory-explorer get support-bot customers globex
echo '{"plan":"team"}' | memory-explorer put support-bot customers newco --ttl 3600
memory-explorer search support-bot playbooks "how do invoice refunds work" -k 5
memory-explorer export support-bot customers -o customers.json
memory-explorer import support-bot customers customers.json --dry-run
memory-explorer rm support-bot customers newco
```

Agents can be given by name or id. It uses `ONECLAW_API_KEY`, or the key saved with *Remember me* in the app (`~/.config/memory-explorer/settings.json`, `0600`).

## 1Claw endpoints it uses

| What | Endpoint |
|---|---|
| sign in | `POST /v1/auth/api-key-token` (or `agent-token`) |
| agents | `GET /v1/agents` |
| namespaces | `GET /v1/agents/{id}/memory`, `DELETE /v1/agents/{id}/memory/{ns}` |
| entries | `GET /v1/agents/{id}/memory/{ns}`, `GET/PUT/DELETE .../{ns}/{key}` (PUT takes `value`, `ttl_seconds`) |
| semantic search | `POST /v1/agents/{id}/memory/search` (`namespace`, `query`, `top_k`) |
| shared namespaces | `GET/POST /v1/memory/shared-namespaces`, `PATCH/DELETE .../{id}` |

The spec doesn't document the response body of the shared-namespaces list, so the app accepts a bare array or one wrapped in `shared_namespaces` / `namespaces`.

## Building

```sh
cargo build --release
```

Linux needs `libxkbcommon-dev libgl1-mesa-dev libwayland-dev`.

```
src/
  memory.rs  pretty json, ttl, export file + import plan (unit tested)
  cli.rs     agents / ns / ls / get / put / rm / search / export / import
  app.rs ui.rs  the GUI
  api.rs theme.rs  shared with the other 1claw-* apps
```

MIT licensed.
