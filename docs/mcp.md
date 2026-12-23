# Controlling LAVMFX from an AI assistant (MCP)

`lavmfx-mcp` is a [Model Context Protocol](https://modelcontextprotocol.io)
server. It lets an assistant such as Claude Code, Claude Desktop or any other
MCP client look at the open composition and change it: play clips and
columns, set parameters, add and remove video and audio effects, layers and
columns, load media or generated sources into slots, build signals and
control panels, open and save compositions, see the output as a picture,
switch outputs, undo and redo.

It runs as a separate small program that the assistant starts. It talks to
the running app through the app's REST webserver. Every change to the
composition can be undone in the app with Ctrl+Z. Output changes can't: they
belong to the app's settings, not the composition.

```
assistant ──stdio (MCP)── lavmfx-mcp ──HTTP── LAVMFX (Preferences › Webserver)
```

What has been tested, what isn't built yet, and what still needs checking:
[mcp-status.md](mcp-status.md).

## Set up

1. **Find the program.** The release packages carry it next to the app:
   `lavmfx-mcp` (Linux `.tar.gz`), `lavmfx-mcp.exe` (Windows). The AppImage
   runs it with `--mcp`: `/path/to/lavmfx.AppImage --mcp`. From source (in
   `app/`):

   ```sh
   cargo build --release -p lavmfx-mcp   # → app/target/release/lavmfx-mcp
   ```

2. **Turn on the webserver in LAVMFX**: Preferences › Webserver › enabled.
   The default port is 8080. Setting the address to `127.0.0.1` keeps the
   whole REST API off the network.

3. **Register it with your assistant.** Claude Code:

   ```sh
   claude mcp add lavmfx -- /path/to/lavmfx-mcp
   # another port:
   claude mcp add lavmfx -- /path/to/lavmfx-mcp --url http://127.0.0.1:8081
   # AppImage:
   claude mcp add lavmfx -- /path/to/lavmfx.AppImage --mcp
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
| `get_overview` | Composition name, file, resolution, BPM, decks, number of columns, groups, selection; per layer the playing clip, opacity, bypass and the number of filled slots (`layer` lists one layer's slots); `performance`: hitches (UI frame steps over `hitch_ms`, which also stall the outputs) since the app started, and the slowest step |
| `get_object` | Full REST JSON of the composition, a layer, clip, column, deck or group |
| `list_parameters` | Control addresses of all parameters, filtered by a substring |
| `get_parameters` | Parameters by address: value in its own units, range, options |
| `set_parameter` | Set one parameter (own units, or `normalized` 0..1) |
| `patch_object` | Set several values with partial REST JSON (the REST `PUT`) |
| `trigger` | A button press on any control address (`…/connect`, `…/clear`, `tempotap`…) |
| `connect_clip`, `connect_column`, `disconnect_all` | Play a clip / a column, stop everything |
| `cue` | Jump to a clip's cue point (n, next, prev) or set one at the playhead |
| `show_cue` | List the parameter cues, or recall one (n, GO = next, back) with its fade |
| `list_effects`, `add_effect`, `remove_effect` | Video effects: built-in, ISF, FFGL |
| `list_sources`, `load_clip` | Put a media file or a generated source into a slot |
| `add_layer`, `remove_layer`, `add_column`, `remove_column` | Grid structure |
| `list_audio_effects`, `add_audio_effect`, `remove_audio_effect` | Audio effects of the composition, a group, layer or clip |
| `open_composition`, `save_composition`, `new_composition` | Files; opening or starting a new one is refused while there are unsaved changes, unless `discard_unsaved` |
| `get_outputs`, `set_outputs` | Output mode, test card, screens and slices on / off (not undoable) |
| `snapshot` | A PNG of the composition as rendered now (512 px wide by default) |
| `get_timeline`, `edit_timeline`, `timeline_transport` | The show timeline: read it; add / change / remove tracks, clips, cue marks, animation lanes and keys; play, stop, seek, render to a file |
| `get_signals`, `edit_signals` | The signal bus: list the signals with their outputs; add, set, rename and remove them; bind them to parameters, buttons and switches; export and import control panels. See [Signals](#signals) |
| `get_senders` (and `edit_signals` with `send`, `set_sender`, `unsend`) | Signals and parameters sent out as OSC, MIDI or DMX: destination, kind of OSC argument, range, on / off |
| `get_bins`, `edit_bins` | The Media Bins: list bins, pages and clips by slot; add bins, pages, files and grid clips; set the layer it plays on, trigger; remove clips (their slots stay empty) and close the gaps |
| `get_mixers`, `edit_mixers` | The two-channel mixers: list them; add, set (sides, curves, time, auto-fade, fader) and remove them |
| `undo`, `redo` | As Ctrl+Z / Ctrl+Shift+Z |

Addresses are the same as for OSC and MIDI, e.g.
`/composition/layers/2/video/opacity`,
`/composition/layers/1/video/effects/blur/blurriness`,
`/composition/selectedclip/transport/position`. Layers, columns, clips and
effects count from 1.

Media Bins have commands under `/composition/bins/<bin>/` (the bin's number
or name): `clips/<slot>/connect` plays a slot of the page the bin shows,
`pages/<page>/clips/<slot>/connect` a slot of any page, `pages/<page>/select`
shows a page, `connectnextclip`, `connectprevclip`, `connectrandomclip`,
`clear` (stops the bin's clips on their layers),
`selectnextpage`, `selectprevpage`. `clip` and `page` take a value: a number
from 1 (or a name) picks that slot or page, 0..1 sweeps over them (a fader
plays each slot once as it passes), a bare press steps to the next. Removing a clip leaves its slot empty, so a pad
mapped to a slot keeps playing the same clip. The bin's bar has addresses
too: `layer` (the layer it plays on: a number, 0 or "selected" for the
selected layer), `trigger` (a number from 1, a name, 0..1 over the options, a
press: the next), `autopilot` (Off,
Next, Previous, Random, like `trigger`; it's the autopilot of the layer the
bin plays on), `autoeject`, `preload` and `clickpreview` (on / off;
a press flips them; `clickpreview` on: a click on a clip in the bin shows it
on the Preview Monitor instead of playing it). `voice` is the bar's Play On
(Selected: the selected layer, Mono: one pinned layer, Cycle: the ticked
layers in turn, Poly: a free one of them); a press on `voice/<name>` sets one
mode. `layer/<n>` pins the bin to layer n, and `layers/<n>` ticks a layer of
Cycle / Poly.

Grid clips can be picked by value too: `/composition/layers/<n>/clip` (and
`/composition/selectedlayer/clip`) takes a column number from 1 or a clip's
name, 0..1 sweeps over the layer's clips, playing each once as it passes, and
a bare press plays the next. `/composition/column` does the same for columns.
Layer groups are selected (shown in the Group panel) with
`/composition/layergroups/<n>/select`, or by value with `/composition/group`
(a number from 1, a name, 0..1 sweeps over the groups, a bare press selects
the next); `/composition/selectnextgroup` and `/composition/selectprevgroup`
step through them, wrapping round.
`/composition/selectedgroup/…` stands for the selected group, as
`selectedlayer` does for the layer. Groups are made and filled with presses:
`/composition/newgroup` (with the selected layer, which leaves its old group;
with none selected, with a new empty layer), `layergroups/<g>/ungroup` (its layers stay),
`layergroups/<g>/delete` (with its layers), `layergroups/<g>/newlayer`,
`layergroups/<g>/addlayer` (the selected layer moves in; already in: a new
layer) and `layergroups/<g>/addlayer/<n>`. Per layer: `layers/<n>/newgroup`,
`layers/<n>/ungroup`, and `layers/<n>/moveup` / `movedown` (inside its group,
or past a whole group when it's in none); `layergroups/<g>/moveup` /
`movedown` move a whole group past the group or layer beside it. A layer joining or leaving a group
moves next to it, so a group always stays one block in the grid.

Dropdowns take a value the same way: a number from 1 or an option's name
picks it, 0..1 sweeps over the options in menu order (send `"normalized":
true` over REST), a bare press steps to the next, wrapping round. A plain
number that is an option's name ("30" fps, "8" bars) means that option. In
the show:
`/composition/cuelist/autoorder` (In order, Reverse, Random),
`/composition/cuelist/<n>/curve` (cue n's fade curve),
`/composition/timeline/source`, `/composition/timeline/tracks/<n>/layer`
(option 1 = no layer, then layer 1, 2, …),
`/composition/timecode/source` and `…/fps` (Timecode out),
a signal's own lists `/composition/signals/<name>/<list>` (an LFO's `wave`,
`unit`, `mode`; a sequencer's `advance`, `direction`; a sequencer track's
`glide`; a looper's `source`, `bars`, `quantise`), and a parameter's
animation under its own address: `<parameter>/drive/source`, `…/drive/mode`,
`…/drive/direction` (with the presses `…/drive/backward`, `…/pause`,
`…/forward`), `…/drive/link` (Dashboard) and `…/drive/fftchannel`
(External FFT; option 1 = All). What the app shows is under `/lavmfx/`, not
saved in the show: `/lavmfx/previews/<m>/source` (Preview Monitor m: Clip,
Composition, the selected layer, each layer from the top, each group),
`/lavmfx/layerpanels/<m>/layer` and `/lavmfx/grouppanels/<m>/group` (option
1 = follow the selection), `/lavmfx/timeline/snap`, and
`/lavmfx/screens/<s>/slices/<n>/source` (what a slice of the output setup
shows). A signal dropped on a dropdown sweeps it.

Two-channel mixers have theirs under `/composition/mixers/<mixer>/` (its
number or name): `fader` (0 = A, 1 = B), `time`, `autofade`, `curvea`,
`curveb`, and the presses `cut` and `fade` (to the other side), `cuta`,
`cutb`, `fadea`, `fadeb`.

## Signals

A signal is a named value on the bus that parameters can follow. Names ignore
case, spaces and `_`. What `edit_signals` can set, by type:

| Type | Settings |
|---|---|
| value | `value`, `min`, `max` (0 and 1 unless set) |
| formula | `formula`, reading other signals by name |
| LFO | `wave`, `unit`, `mode`, `length`, `phase`, `width`, `restart`, `record` |
| sequencer | `advance`, `direction`, `steps`, `length`, `position`, `skip`, `restart` / `next` / `prev`; each track is a signal with `kind` (number, bool, index, colour), `glide`, `count`, `gate` and `values` per step |
| looper | `source` (its own fader, a signal or a parameter address), `bars`, `quantise`, `input`, `press` (record, play, once, overdub, replace, stop, clear) |
| panel | `cols`, `rows`; its controls are signals too |
| control | `kind` (slider, button, toggle, xy pad, colour, multi slider, multi toggle, multi select), `at`, `size`, `expression`, and its values: `value`, `x` / `y`, `colour`, or `values` with `sliders` or `toggles` (how many) |

Multi sliders take `horizontal`. A slider takes `orientation`: `"auto"`
(the default: it stands up when its cells are taller than wide), `"vertical"`
or `"horizontal"`, and `snap`: how many positions it snaps to, evenly from
0 to 1 (e.g. one per option of a list it picks from; 0 = smooth). Multi toggles and multi selects take
`labels`; a multi select also takes `layers`: toggle n then selects layer n,
and the one that is on is the selected layer; or `groups`, the same with the
layer groups (the toggles then carry the groups' names).

`bind` ties a signal to an address. A range parameter takes `combine` (Last
Changed, Add, Multiply, Max, Min) and `transform`; a colour parameter takes a
colour track or a colour control; any other address (a button, a switch, a
list) takes `mode`: `press`, `switch` or `follow`.

Signals have control addresses as well: `/composition/signals/<name>` for a
value, `/composition/signals/<name>/<setting>` for LFO, sequencer and looper
settings, and `/composition/signals/<panel>/<control>` for controls (`…/x`,
`…/y`, `…/sliders/<n>`, `…/toggles/<n>` where there are several).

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
| POST | `composition/open` | `{"file": "/abs/show.lavmfx", "discard_unsaved": false}` (409 with unsaved changes) |
| POST | `composition/save` | `{}` or `{"file": "/abs/new.lavmfx", "overwrite": false}` |
| POST | `composition/new` | `{"discard_unsaved": false}` |
| POST | `layers/add`, `columns/add` | `{"position": 1}` (optional) |
| POST | `layers/remove`, `columns/remove` | `{"layer": 2}` / `{"column": 2}` |
| GET | `audio-effects` | |
| POST | `audio-effects/add`, `audio-effects/remove` | as `effects/…` |
| GET | `outputs` | |
| POST | `outputs/set` | `{"mode": "fullscreen", "display": 2}`, `{"test_card": true}`, `{"screen": 1, "slice": 3, "enabled": false}` |
| POST | `snapshot` | `{"width": 512}` → `{"width", "height", "png_base64"}` |
| GET | `timeline` | → tracks, clips, marks, lanes, `end`, `playing`, `time` |
| POST | `timeline/play`, `timeline/stop` | |
| POST | `timeline/seek` | `{"time": 12.5}` |
| POST | `timeline/render` | (render the show to a file; progress in `GET timeline` › `rendering`) |
| POST | `timeline/tracks/add`, `…/set`, `…/remove` | `{"layer": 1, "name": "Main"}`, `{"track": 1, "layer": null, "mute": true}`, `{"track": 1}` |
| POST | `timeline/clips/add` | `{"track": 1, "file": "/abs/a.mov"}` or `"source": "Gradient"` or `"grid": {"layer": 1, "column": 2}`, plus `start`, `length`, `in_point`, `speed`, `fade_in`, `fade_out`, `name` → `{"id"}` |
| POST | `timeline/clips/set`, `…/remove`, `…/split` | `{"id": 7, "start": 4, "track": 2}`, `{"id": 7}`, `{"id": 7, "time": 6}` |
| POST | `timeline/marks/add`, `…/remove` | `{"time": 10, "cue": 2}` → `{"id"}`, `{"id": 3}` |
| POST | `timeline/lanes/add`, `…/set`, `…/remove` | `{"address": "/composition/master"}` → `{"lane"}`, `{"lane": 1, "mute": true}`, `{"lane": 1}` |
| POST | `timeline/lanes/keys/add`, `…/remove` | `{"lane": 1, "time": 4, "value": 0.5, "curve": "Smooth"}`, `{"lane": 1, "time": 4}` |
| GET | `bins` | → bins with settings and pages; a page's `clips` has one entry per slot, `null` for an empty one |
| POST | `bins/new`, `…/remove`, `…/set` | `{"name": "Loops"}` → `{"bin"}`, `{"bin": 2}`, `{"bin": "Loops", "voice": "Cycle", "trigger": "1 Bar", "layers": [1, 2], "page": 2}` |
| POST | `bins/add_page`, `…/remove_page` | `{"bin": 1, "name": "Intro"}` → `{"page"}`, `{"bin": 1, "page": 2}` |
| POST | `bins/add_files`, `…/copy_clip` | `{"bin": 1, "page": 1, "files": ["/abs/a.mov"]}` → `{"page", "slots", "skipped"}`, `{"bin": 1, "layer": 1, "column": 2}` → `{"page", "slot"}` |
| POST | `bins/remove_clips`, `…/close_gaps` | `{"bin": 1, "slots": [2, 3]}` → `{"removed"}`, `{"bin": 1}` → `{"closed"}` |
| GET | `signals` | → every signal with its settings, output and error |
| POST | `signals/add`, `…/set`, `…/remove` | `{"type": "value", "name": "Amount", "min": 0.2, "max": 0.8}` → `{"name"}`, `{"name": "Amount", "value": 0.5}`, `{"name": "Amount"}` |
| POST | `signals/add` (panels) | `{"type": "panel"}`, then `{"type": "control", "panel": "Panel 1", "kind": "multi select", "toggles": 3, "layers": true}` → `{"name"}` |
| POST | `signals/bind`, `…/unbind` | `{"address": "/composition/master", "signal": "Amount"}` → `{"inputs"}` or `{"link"}`; without `signal`, `unbind` removes them all; when the last input goes, the parameter returns to its own value (from before the inputs, or where a hand / OSC / cue put it since) |
| POST | `signals/export`, `…/import` | `{"name": "Panel 1"}` → `{"panel"}`, `{"panel": {…}}` → `{"name"}` |
| GET | `senders` | → what is sent out, numbered |
| POST | `signals/send`, `…/set_sender`, `…/unsend` | `{"signal": "Amount", "to": "osc", "osc_address": "/amount", "host": "127.0.0.1:9000"}` → `{"sender"}`, `{"sender": 1, "enabled": false}`, `{"sender": 1}` |
| GET | `mixers` | → the two-channel mixers: sides, fader, levels, curves, time, auto-fade |
| POST | `mixers/add`, `…/set`, `…/remove` | `{"a": {"layer": 1}, "b": {"group": 1}, "time": 2, "auto_fade": true}` → `{"mixer"}`, `{"mixer": 1, "curve_b": "Hold", "rename": "Main"}`, `{"mixer": 1}` |
| POST | `timeline/set` | `{"source": "smpte", "offset": 3600, "looping": true, "region": {"start": 0, "end": 30}}` |

## Safety

`lavmfx-mcp` and the assistant must run on the same computer as LAVMFX: the
`/api/v1/lavmfx/` endpoints, which can open and save files by path, answer
only requests from this computer.

The assistant can change what the audience sees. The server tells it the show
may be live and to change only what was asked; `set_outputs` is marked as not
undoable, and the removing tools are marked destructive, so clients that ask
before such calls will ask.

The Arena-compatible part of the REST API has no password: anyone who can
reach the webserver's port can play clips and change parameters (see
[SECURITY.md](../SECURITY.md)). Keep it on `127.0.0.1`, or on a network you
trust.
