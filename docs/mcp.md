# Controlling LAVMFX from an AI assistant (MCP)

`lavmfx-mcp` is a [Model Context Protocol](https://modelcontextprotocol.io)
server. It lets an assistant such as Claude Code, Claude Desktop or any other
MCP client look at the open composition and change it: play clips and
columns, set parameters, add and remove effects, load media or generated
sources into slots, undo and redo.

It runs as a separate small program that the assistant starts. It talks to
the running app through the app's REST webserver, so it changes nothing that
the REST API couldn't change already, and every change can be undone in the
app with Ctrl+Z.

```
assistant ──stdio (MCP)── lavmfx-mcp ──HTTP── LAVMFX (Preferences › Webserver)
```

## Set up

1. **Build it** (from `app/`):

   ```sh
   cargo build --release -p lavmfx-mcp
   ```

   The program is `app/target/release/lavmfx-mcp` (`lavmfx-mcp.exe` on
   Windows).

2. **Turn on the webserver in LAVMFX**: Preferences › Webserver › enabled.
   The default port is 8080. Setting the address to `127.0.0.1` keeps the
   whole REST API off the network.

3. **Register it with your assistant.** Claude Code:

   ```sh
   claude mcp add lavmfx -- /path/to/lavmfx-mcp
   # another port:
   claude mcp add lavmfx -- /path/to/lavmfx-mcp --url http://127.0.0.1:8081
   ```

   Clients configured with JSON (Claude Desktop's `claude_desktop_config.json`
   and others):

   ```json
   {
     "mcpServers": {
       "lavmfx": {
         "command": "/path/to/lavmfx-mcp",
         "args": ["--url", "http://127.0.0.1:8080"]
       }
     }
   }
   ```

   The URL can also come from the `LAVMFX_URL` environment variable.

LAVMFX doesn't have to be running when the assistant starts: a tool called
while the app is closed, or with the webserver off, answers with an error that
says so.

## Tools

| Tool | What it does |
|---|---|
| `get_overview` | Composition name, file, resolution, BPM, decks, number of columns, groups, selection; per layer the playing clip, opacity, bypass and the number of filled slots (`layer` lists one layer's slots) |
| `get_object` | Full REST JSON of the composition, a layer, clip, column, deck or group |
| `list_parameters` | Control addresses of all parameters, filtered by a substring |
| `get_parameters` | Parameters by address: value in its own units, range, options |
| `set_parameter` | Set one parameter (own units, or `normalized` 0..1) |
| `patch_object` | Set several values with partial REST JSON (the REST `PUT`) |
| `trigger` | A button press on any control address (`…/connect`, `…/clear`, `tempotap`…) |
| `connect_clip`, `connect_column`, `disconnect_all` | Play a clip / a column, stop everything |
| `list_effects`, `add_effect`, `remove_effect` | Video effects: built-in, ISF, FFGL |
| `list_sources`, `load_clip` | Put a media file or a generated source into a slot |
| `undo`, `redo` | As Ctrl+Z / Ctrl+Shift+Z |

Addresses are the same as for OSC and MIDI, e.g.
`/composition/layers/2/video/opacity`,
`/composition/layers/1/video/effects/blur/blurriness`,
`/composition/selectedclip/transport/position`. Layers, columns, clips and
effects count from 1.

## The REST endpoints behind it

Besides the Arena-compatible `/api/v1/composition/…` paths, the app answers
these under `/api/v1/lavmfx/` (JSON in and out, 1-based indices). Any other
HTTP client on the same computer can use them too. They answer only requests
from this computer (a loopback address such as `127.0.0.1`), even when the
webserver listens on the network: from elsewhere they answer 403.

| Method | Path | Body |
|---|---|---|
| GET | `overview`, `params`, `effects`, `sources` | |
| POST | `read` | `{"addresses": ["/composition/master"]}` |
| POST | `control` | `{"address": "…", "value": 0.5, "normalized": false}` (no value = button press) |
| POST | `effects/add` | `{"target": "/composition/layers/1", "effect": "Blur", "position": 2}` |
| POST | `effects/remove` | `{"target": "/composition/layers/1", "index": 2}` |
| POST | `clips/load` | `{"layer": 1, "column": 3, "file": "/abs/path.mov"}` or `"source": "Lines"`, `"play": true` |
| POST | `undo`, `redo` | |

## Safety

`lavmfx-mcp` and the assistant must run on the same computer as LAVMFX: the
`/api/v1/lavmfx/` endpoints, which can load any media file by its path, answer
only requests from this computer.

The Arena-compatible part of the REST API has no password: anyone who can
reach the webserver's port can play clips and change parameters (see
[SECURITY.md](../SECURITY.md)). Keep it on `127.0.0.1`, or on a network you
trust.
