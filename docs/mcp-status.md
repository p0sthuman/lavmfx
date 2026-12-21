# MCP server: status, gaps and open checks

Where the MCP server (`lavmfx-mcp`, see [mcp.md](mcp.md)) stands: what it
does and how each part was tested, what it can't do yet, and what still needs
to be checked by someone with the right machine. Anyone can pick an item up:
say in an issue or PR which one, and update this file with the result.

Code: `app/lavmfx-mcp/` (the MCP program), `app/lavmfx/src/app/agent_api.rs`
(the `/api/v1/lavmfx/…` endpoints it calls), `app/crates/core/src/control.rs`
(addresses).

## Features and how they were tested

"Unit" = `cargo test` (runs in CI on Linux and Windows). "Live" = run by
hand against a running LAVMFX on Linux through `lavmfx-mcp` over stdio, with
a scratch `LAVMFX_HOME` and a null audio sink. "Script" = `tools/mcp-check.py`,
which starts the app and calls every tool; it passes on Linux (2026-12-21) and
is ready to run on Windows. Run it after a change here:

```sh
cd app && cargo build --release -p lavmfx -p lavmfx-mcp && cd ..
python3 tools/mcp-check.py            # --claude: also a task done by Claude Code
```

| Area | Tools | Tested |
|---|---|---|
| Connection | MCP handshake, `tools/list`, errors when the app is closed or the webserver is off | Unit, live |
| Looking | `get_overview` (short; `layer` lists one layer's slots), `get_object`, `snapshot` | Unit, live (also on a 408-column, 8-layer composition) |
| Parameters | `list_parameters`, `get_parameters`, `set_parameter`, `patch_object` | Unit, live |
| Playing | `connect_clip`, `connect_column`, `disconnect_all`, `trigger` | Unit, live |
| Video effects | `list_effects`, `add_effect`, `remove_effect` | Unit, live, script (every effect added, drawn and removed) |
| Audio effects | `list_audio_effects`, `add_audio_effect`, `remove_audio_effect` | Unit, live, script (layer and clip chains) |
| Clip slots | `list_sources`, `load_clip` | Script: every source; H.264, HEVC, VP9, ProRes, HAP, MJPEG, GIF, PNG and WAV files |
| Grid | `add_layer`, `remove_layer`, `add_column`, `remove_column` | Live |
| Files | `open_composition`, `save_composition`, `new_composition` (refused with unsaved changes unless `discard_unsaved`; save-as needs `overwrite` to replace another file) | Live and script with `.lavmfx` files |
| Outputs | `get_outputs`, `set_outputs` | Live: reading, test card, mode `disabled`, a wrong screen number. Not the other modes (see below) |
| Cues | `cue`, `show_cue` | Unit, script |
| Show timeline | `get_timeline`, `edit_timeline`, `timeline_transport` | Unit, script (edit, play, render to a file) |
| Signals and senders | `get_signals`, `edit_signals`, `get_senders` | Unit, script (values, formula, math, LFO, sequencer, looper, panel, OSC sender) |
| Media Bins | `get_bins`, `edit_bins` | Unit, script |
| Mixers | `get_mixers`, `edit_mixers` | Unit, script |
| History | `undo`, `redo` (each change is its own undo step) | Live |
| Safety | `/api/v1/lavmfx/…` answers 403 to other computers; Arena-style endpoints unchanged | Live on Linux |
| Packages | `lavmfx-mcp` next to the app; AppImage `--mcp` | `build-linux-native.sh` only |

## Not built yet

| What | Notes |
|---|---|
| Snapshot of one layer, clip or output screen | `snapshot` reads only the composition texture (`Compositor::texture`). Screens are egui textures in `output.rs` (`screen_texture`), so they need their own readback. |
| Move layers, columns or effects | The app has `move_layer` (`structure.rs`) and `Composition::move_effect`; no endpoint yet. |
| Decks | `trigger` can select a deck (`/composition/decks/N/select`); there is no tool to add, remove or rename decks. |
| Layer groups | Add a layer to a group, ungroup, group effects: no tools. `fx_target` already accepts `/composition/layergroups/N`. |
| Effect presets | Built-in and user presets (`effects_ui.rs`, `presets.rs`) can't be applied. |
| Recording and rendering | Start / stop recording, render a clip: no tools. |
| Clip transport | Position, speed and play mode work as parameters (`set_parameter`); there is no "jump to" or "pause" tool. |
| Moving the grid on screen | The grid scrolls for the tablet (OSC), not for MCP. |
| Events from the app | The server only answers requests: it doesn't tell the assistant when a clip changes or a value moves (MCP notifications / resources). |
| Thumbnails | No clip thumbnails, only the composition snapshot. |
| Output setup editing | Slices can be turned on and off, but not created, moved or warped. |
| Clear answers | `connect_clip` and `cue` say "action" also for a layer, slot or cue that doesn't exist. `edit_timeline` accepts a generator name that doesn't exist; the clip then plays black. A second Transform effect can be added but not removed. |
| Making parameter cues | `show_cue` recalls them; recording one is only possible in the app. |
| macOS | Builds in CI; no macOS package yet, so nothing ships the MCP program there. |

## Needs checking

Each item says who can do it, how long it takes, and what should happen. When
you finish one, move it to the table above with the result, or open an issue
if it failed.

### On Linux (any contributor)

1. **Portable package and AppImage** (about 15 min, needs podman and the
   downloads listed in `packaging/README.md`). Run
   `packaging/build-linux-portable.sh`. Expect `lavmfx-mcp` in the `.tar.gz`,
   and `lavmfx-<v>-linux-x86_64.AppImage --mcp --version` to print
   `lavmfx-mcp <v>`. First move any existing package of that version out of
   `dist/`.
2. **Windows cross-build** (about 10 min). Run `packaging/build-windows.sh`.
   Expect `lavmfx-mcp.exe` in the `.zip`.
3. **`.avc` import** (about 5 min). `open_composition` with an Arena `.avc`
   file. Expect "Imported …" and the layers in `get_overview`.
4. **Undo with playing clips** (about 5 min). Play clips on two layers,
   `add_layer` at position 1, `remove_layer`, then `undo` twice. Expect the
   same clips to keep playing on the same layers.

5. **Signals from an assistant** (about 10 min). Ask it to build a control
   panel with a multi select that selects the layers. Expect the panel to
   appear and Ctrl+Z to undo each step. The same for a Media Bin and a mixer.

### With a display and a show (needs someone at the machine)

These change what an audience would see, so they weren't run unattended.

1. **Fullscreen and windowed** (about 5 min). `set_outputs` with
   `{"mode": "fullscreen", "display": 2}`, then `{"mode": "windowed"}`, then
   `{"mode": "disabled"}`. Expect the output to appear on display 2, then in
   a window, then close.
2. **Advanced output** (about 10 min, needs a saved output setup with
   screens and slices). `{"mode": "advanced"}`, then
   `{"screen": 1, "enabled": false}` and back, then
   `{"screen": 1, "slice": 1, "enabled": false}` and back. Expect the screen
   and the slice to go dark and come back.
3. **Stutter during a show** (about 5 min). While a large composition plays,
   call `snapshot` and `list_parameters` a few times. Both block the frame for
   a moment: the snapshot reads the frame back from the GPU, and the
   parameter list walks the whole composition. Watch the output for a visible
   hitch, and check the log for lines starting `watchdog: UI thread`.

### On Windows

0. **The script** (about 2 min). `python tools/mcp-check.py --outputs --claude`,
   then again with `--backend dx12` and `--backend vulkan`. It covers item 2
   and the output modes; the whole Windows list is in
   [windows-test-handoff.md](windows-test-handoff.md).

1. **Native build and installer** (about 30 min). Run
   `packaging/build-windows-native.sh` from Git Bash. Expect
   `lavmfx-mcp.exe` in the `.zip` and installed by the setup `.exe`.
2. **Use from an assistant** (about 10 min). Register `lavmfx-mcp.exe` (for
   example `claude mcp add lavmfx -- C:\path\to\lavmfx-mcp.exe`), turn on
   the webserver in LAVMFX, then run `get_overview` and `snapshot`. Try both
   GPU backends (`WGPU_BACKEND=dx12` and `vulkan`): the snapshot reads the
   frame back from the GPU.
3. **Requests from another computer** (about 5 min). With the webserver
   address `0.0.0.0`, request `http://<this PC's address>:<port>/api/v1/lavmfx/overview`
   from another computer. Expect 403, and `/api/v1/product` to answer 200.

### Other MCP clients

1. **Claude Desktop, or another client** (about 5 min). Set it up with the
   JSON config in [mcp.md](mcp.md) and call `get_overview`. Expect the
   composition summary. Note the client and version here.
