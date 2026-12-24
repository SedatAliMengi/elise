# Elise connector

Lets Claude (the desktop app or Claude Code) read and change your Elise calendar on this PC.

It is a small MCP server, `elise-mcp.mjs`: one file, Node 18 or newer, no packages to install.
Claude starts it and talks to it; it passes each request on to the Elise app, which does the work.

**Elise must be running** (she can stay in the tray). If she is not, every tool answers
"Elise isn't running. Start Elise (she can stay in the tray) and try again."

## Tools

| Tool | What it does |
|---|---|
| `elise_context` | Current date and time, the next 15 days with weekday names, upcoming events with their ids. Called first. |
| `elise_find_events` | Search events by text and/or date range. |
| `elise_create_event` | Add an event (all-day, timed, repeating, with reminders). |
| `elise_update_event` | Move, rename or otherwise change an event; one occurrence, this and following, or the whole series. |
| `elise_delete_event` | Delete an event or occurrences of a repeating one. |
| `elise_briefing` | Events, clashes and free time for a day or a week. |
| `elise_free_time` | Free gaps long enough for a new event. |
| `elise_projects` | Projects and task lists, **read only**. |
| `elise_products` | Products with their tag (live / not ready) and note, **read only**. |
| `elise_undo` | Undo the last calendar change. |

Changes show up in Elise straight away, reminders included, and Elise's own Undo can revert them too.

## Register it

Replace `<you>` with your Windows user name (or use wherever this folder really is).

**Claude Desktop:** Settings → Developer → Edit Config opens `claude_desktop_config.json`. Add the
`elise` entry under `mcpServers`, save, and restart Claude Desktop:

```json
{
  "mcpServers": {
    "elise": {
      "command": "node",
      "args": ["C:\\Users\\<you>\\Desktop\\Elise\\connector\\elise-mcp.mjs"]
    }
  }
}
```
If Claude says the connector failed to start, Node may not be on its PATH: use the full path to `node.exe` as the command (for example `C:\\Program Files\\nodejs\\node.exe`).


**Claude Code:**

```
claude mcp add --scope user elise -- node "C:\Users\<you>\Desktop\Elise\connector\elise-mcp.mjs"
```

## Safety

- **Local only.** Elise listens on `127.0.0.1` and nothing else; this program only ever connects there.
  Nothing leaves the PC through the connector.
- **Token.** Every time Elise starts she picks a new port and a new random token and writes them to
  `.elise\connector.json` in your user folder. A request without that token is refused. The file is read
  again on every call, so restarting Elise needs no reconfiguration. The token is never logged.
- **Projects and products are read only.** The task lists are yours to edit: there is no tool that adds, ticks,
  changes or removes a task. The same goes for products and their notes.
- **No file tools.** Nothing here can delete, move or uninstall files, change Elise's settings or
  touch her API key. The only things that can change are calendar events, and `elise_undo` reverts those.

## Tests

```
node connector/test-mcp.mjs
```

Runs the program against a fake Elise (no app needed) and prints PASS/FAIL per check.

```
node connector/test-e2e.mjs
```

Runs against the real, running Elise. Set `ELISE_CONNECTOR_FILE` to her `connector.json` first.
It adds one test event tomorrow at 03:15, moves it, deletes it, undoes that and removes it again,
so the calendar ends as it started (the steps do stay in Elise's undo history).

`ELISE_CONNECTOR_FILE` overrides where the discovery file is looked for; `ELISE_CONNECTOR_TIMEOUT_MS`
overrides the 10 second wait. Both exist for the tests.
