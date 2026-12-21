<p align="center"><img src="app/lavmfx/assets/lavmfx.svg" width="128" alt="LAVMFX icon: a heart split into colour channels"></p>

# LAVMFX

**Live Audio Visual Mapping FX Mixer**, say it **"love-me-FX"**.

LAVMFX is a **cross-platform**, free and open-source VJ and projection-mapping
app for live shows: trigger video clips from a grid, mix layers with blend
modes and transitions, stack real-time effects, drive any parameter from the
beat or the music, and map the result onto screens, slices and LED fixtures.
The M is for both *Mapping* and *Mixer*.

**One app on Linux, Windows and macOS**, with the same `.lavmfx`
show files and the same control over MIDI, OSC and REST, so a show moves
between machines as it is. A few extras are system-specific: video sharing is
PipeWire on Linux and Spout on Windows, and FFGL plugins run on both.

**Written from scratch in Rust** by VJ Kage Bunshin, with Claude Code. Every
feature is designed, tested and used live by a working VJ. LAVMFX is its own
code, not a fork or a port of another VJ app. The compositor and effects run on
the GPU through wgpu, the interface is egui, and video is decoded by FFmpeg. It
reads other apps' files, such as Resolume Arena's `.avc` compositions, but
shares no code with them.

> Early days: the app works and is used for testing. The latest pre-release,
> 0.3.6, is on the [Releases](https://github.com/p0sthuman/lavmfx/releases)
> page ([what changed](CHANGELOG.md)); features listed as Unreleased there
> need a build from source. Linux and Windows builds are tested;
> on macOS, build it from source for now.

![The main window: the clip grid with layers and columns, the composition and clip panels, an effect chain and the preview monitor](docs/images/main.png)

## What it does

- **Clips and layers**: decks of layers × columns, column launch, clip
  transport (loop, bounce, BPM sync, timeline, SMPTE), blend modes, transitions,
  groups, crossfader. Plays H.264 / HEVC / ProRes / HAP / DXV and more through
  FFmpeg, with hardware decoding where available; audio files and clip audio.
  Cue points, folder and stack clips (playlists), Loop Crossfade.
- **Show timeline**: files, grid clips and generators on tracks against show
  time, with fades, cue marks and keyframed parameter lanes; runs on its own
  clock, SMPTE timecode or Ableton Link, and renders the show to a movie file
  frame by frame ([docs/timeline.md](docs/timeline.md)).
- **Parameter cues**: store looks and recall them with fades, by hand, on
  the beat or from any controller. Scheduled playback by time and weekday.
- **Media Manager**: every file a composition uses, with the missing ones
  marked; relink them one by one, by searching a folder for the file names, or
  by swapping a path prefix (a show moved to another drive or machine).
- **Effects**: about 100 GPU video effects and 17 generators, ISF shaders,
  FFGL plugins (Linux, Windows), and six audio effects, on clips, layers, groups and the
  composition.
- **Audio-reactive and tempo-driven**: FFT from an audio input or the clips
  (per channel too), beat detection, envelopes, LFO-style timelines, BPM sync,
  tap tempo, Ableton Link, MIDI clock in and out.
- **Modular control**: signals (values, formulas, LFOs, step sequencers,
  gesture loopers) that move any parameter: drag one onto a slider, button or
  clip. Build your own control panels and play them on screen or from a phone
  or tablet. Send any signal or slider out as OSC, MIDI or DMX.
- **Media Bin and Mixer**: clips in bins and pages next to the grid, and
  fades between any two layers or groups.
- **Projection mapping**: multiple outputs and fullscreen per display, slices,
  input crop, corner-pin / bezier / grid warp, masks and Bezier masks, soft
  edges, polygon slices, SVG import, a test card. **3D object mapping** onto
  OBJ meshes with projector calibration
  ([docs/object-mapping.md](docs/object-mapping.md)). Lasers: ILDA export and
  Helios DACs.
- **Slice Chase**: a built-in step sequencer for slices. Sequences come from a
  rule (left → right, centre → out, clockwise, rows or columns together,
  shuffle) or are made by hand on a map of the outputs, and step on the beat,
  by time, on FFT hits or by button. Six effects play them: Sequencer, Wipe,
  Runner, Tiles, Sample and Delay.
- **DMX / pixel mapping**: Art-Net and sACN output, lumiverses and fixtures,
  fixture library and editor, Art-Net input for control, fixture channels as
  live parameters.
- **Your look and layout**: pick the accent, background, panel and text
  colours (panels, fields and buttons follow in shades of the panel colour),
  light or dark, and the UI scale. Five built-in panel layouts, drag any panel
  to dock it elsewhere or pull it out into its own window, and save your own
  layouts.
- **Live control**: keyboard, MIDI and game controller learn, OSC (with
  wildcards and OSC Query) and a REST API, an
  Open Stage Control tablet layout (`remote/`), an MCP server for AI
  assistants ([docs/mcp.md](docs/mcp.md)), undo for every change.
- **Interop**: NDI in / out (NDI HX input), timecode in (LTC, MTC, Art-Net)
  and out (LTC, MTC), video sharing (PipeWire on Linux, Spout on Windows), recording and clip
  rendering, and import of Resolume Arena `.avc` compositions.

## Screenshots

**Projection mapping**: slices of any shape (rectangles, triangles, circles,
polygons) placed on an output, next to a DMX lumiverse.

![Advanced Output: rectangle, triangle, hexagon and circle slices on one screen](docs/images/mapping.png)

**3D object mapping**: a slice shows a 3D model (OBJ) of a real object, as
your projector sees it, calibrated from a few points picked on the object.
How-to: [docs/object-mapping.md](docs/object-mapping.md).

![A 3D object slice: two stacked boxes textured with the composition](docs/images/object.png)

**Slice Chase**: step sequences over the slices, built from a rule or by hand,
played by the Slice Chase effects.

![The Slice Chase window: a rule-based sequence over a 3 × 5 grid of slices, numbered in step order](docs/images/slice-chase.png)

**DMX / pixel mapping**: fixtures patched into universes, with a live preview
of what each fixture outputs.

![Advanced Output in DMX mode: two universes of channels and an 8 × 8 LED matrix fixture with its output preview](docs/images/dmx-output.png)

**Your colours**: pick an accent, background, panel and text colour in
Preferences › Appearance. Panels, fields and buttons follow in shades of the
panel colour.

<img src="docs/images/appearance-pink.png" width="49%" alt="The main window themed pink on dark purple"> <img src="docs/images/appearance-red.png" width="49%" alt="The main window themed neon red on dark brown">

**Your layout**: five built-in layouts under View › Layouts, and any panel can
be docked somewhere else, pulled out into its own window, or saved in a layout
of your own.

<img src="docs/images/layout-big-monitor.png" width="49%" alt="The Big Monitor layout: the clip grid and composition panels on the left, a large monitor on the right"> <img src="docs/images/layout-monitor-top-left.png" width="49%" alt="The Monitor Top Left layout: the preview monitor and panels in a column on the left, the clip grid and clip panel on the right">

## Run a build

Builds come as portable folders: unpack and run, nothing is installed.

| System | Package | Needs |
|---|---|---|
| Arch / CachyOS | `lavmfx-<version>-linux-x86_64-arch.tar.gz` | `ffmpeg` 9.x, PipeWire or PulseAudio, Vulkan driver |
| Other Linux (glibc 2.35+, e.g. Ubuntu 22.04+, Debian 12+, Fedora 36+) | `lavmfx-<version>-linux-x86_64.AppImage` (one file, FFmpeg included) | Vulkan driver, ALSA / PipeWire |
| Windows 10 / 11 (64-bit) | `lavmfx-<version>-windows-x86_64.zip` (FFmpeg DLLs included) | DirectX 12 or Vulkan GPU |

Start `lavmfx` (or `lavmfx.exe`). In the Linux folders,
`./install-menu-entry.sh` adds LAVMFX to your application menu, and
`60-lavmfx-helios.rules` lets you use Helios laser DACs without root (the
file says how to install it; AppImage users find it in the `.tar.gz` or in
`packaging/` of the source).

Settings live in `~/.config/lavmfx` (Linux) or `%APPDATA%\lavmfx\config` (Windows);
Help › Show Settings Folder opens it. Compositions are saved as `.lavmfx` files.

**Portable mode:** make an empty folder named `lavmfx-data` next to the program
(for the AppImage: next to the `.AppImage` file). LAVMFX then keeps its
settings, compositions, recordings and log in there, so you can copy the
whole folder to another computer or a USB stick and keep your setup.
`LAVMFX_HOME=<folder>` does the same with any folder.

Optional at run time: the [NDI runtime](https://ndi.video/) for NDI sources and
outputs (Preferences › NDI).

### If something goes wrong

- **Log file**: Linux builds log to the terminal. Windows builds write
  `%APPDATA%\lavmfx\data\lavmfx.log` (portable: `lavmfx-data\data\lavmfx.log`); its first line names the build. A crash
  or a stuck screen (the "watchdog" lines) is recorded there. Attach it to
  [bug reports](https://github.com/p0sthuman/lavmfx/issues).
- **Graphics**: LAVMFX uses Vulkan by default. `WGPU_BACKEND=dx12` (Windows)
  or `WGPU_BACKEND=gl` picks another backend, and
  `LAVMFX_PRESENT=vsync|novsync|mailbox|immediate` changes how frames reach the
  screen. On Windows, the `troubleshooting` folder has double-click tests for
  these that save their own log. DirectX 12 compiles the shaders slowly on the
  first start (up to a minute).
- **Fresh start**: rename the settings folder above.

## Build from source

You need Rust 1.95 or newer, a C/C++ compiler, CMake, clang (for bindgen), and
the development files of FFmpeg 8 or 9, PipeWire, ALSA and udev (Linux).

```sh
cd app
cargo run --release -- [--output] [composition.lavmfx | media files…]
cargo test --workspace
```

Packages: see [`packaging/`](packaging/README.md).

## Get involved

What's done and what's planned: [ROADMAP.md](ROADMAP.md). Every feature,
what's known to be rough and what needs testers:
[docs/FEATURES.md](docs/FEATURES.md),
[docs/KNOWN-ISSUES.md](docs/KNOWN-ISSUES.md) and
[docs/NEEDS-TESTING.md](docs/NEEDS-TESTING.md). Bug reports and
code are welcome, see [CONTRIBUTING.md](CONTRIBUTING.md) (AI coding agents:
[AGENTS.md](AGENTS.md)). Security problems:
[SECURITY.md](SECURITY.md).

## Support LAVMFX

LAVMFX is free and stays free. If it helps your shows, you can support its
development through [GitHub Sponsors](https://github.com/sponsors/p0sthuman),
once or monthly. Thank you!

## Licence

Copyright (C) 2026 Kage Bunshin (p0sthuman). LAVMFX is free software under the
[GNU General Public License v3.0 or later](LICENSE). Packages also bundle
third-party software, see [`packaging/THIRD-PARTY.md`](packaging/THIRD-PARTY.md).
Resolume and Arena are trademarks of their owner; LAVMFX is an independent
project that can import Arena `.avc` files and is not affiliated with Resolume.
