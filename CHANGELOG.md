# Changelog

What changed in each LAVMFX release. Downloads are on the
[Releases](https://github.com/p0sthuman/lavmfx/releases) page.

## Unreleased

### Fixed

- Dragging the playhead in the Clip panel hardly moved the picture with H.264
  and other files that take a moment to seek: it stood still until the mouse
  did. The picture now follows the drag. Files with many seconds between
  keyframes are still slow when dragged backward fast.

## 0.5.2 (pre-release)

Memory no longer grows during long shows, a compact Clip panel, layer groups
you can build and play without the grid, and drop-down lists that MIDI, keys,
OSC and signals can drive. (0.5.1 was not published: 0.5.2 brings its
changes.)
From 0.3.5, this update installs from the app.

### Changed

- **Compact Clip panel**: name, timeline with waveform, playback, speed, cue
  points, blend, size and autopilot in one block, beside upright Opacity and
  Volume faders. Rows for Random, BPM Sync, Loop Crossfade and SMPTE show only
  while they're in use.
- **Composition speed goes to 1000 %** (it ended at 100 %). Older shows play as
  fast as before. A fader mapped to it now covers 0 to 1000 %, so 100 % is a
  tenth of the way up. Changing the speed no longer makes sources and effects
  jump.
- **Media Bin, Play On**: the layer menu lists the layers, and below them how
  the bin picks one: Selected, One, Cycle or Poly. It replaces "Keep this bin
  on it"; bins with that box ticked open as One.
- A layer group always stays one block: a layer that joins moves next to the
  group, and one that leaves from the middle moves above it.
- The mouse wheel moves sliders, knobs and control panels twice as far: 8 % of
  the range per notch. With Shift it stays fine (0.4 %).

### Added

- **Layer groups without the grid**: the Group panel makes, fills, reorders and
  deletes groups, and a strip at its top selects one. The Composition panel
  lists the groups, and ▲ ▼ or dragging moves a whole group. All of it can be
  mapped to MIDI, keys, OSC and signals.
- **Mappable drop-downs**: preview monitor source, panel pickers, timeline and
  cue list settings, timecode out, signal settings and a parameter's animation.
  A fader sweeps the list and a button steps through it.
- Control panels: a multi select can stand for the layer groups ("Select
  groups"), with their names on its toggles.
- **Random play mode settings**: Interval (seconds, or beats with BPM Sync),
  Distance and Randomness. The clip plays on between jumps, with sound. They
  are also read from `.avc` files.
- Buttons beside the clip timeline set the in and out points at the playhead.
- The strips for groups, columns and clips show names in their cells, and each
  cell can be mapped on its own.
- Linux: the log says every 10 minutes how much memory is in use and how much
  is freed but kept, for finding growth in long shows.

### Fixed

- Memory grew with every edit in a big show, to 21 GB over one night: the
  background work after an edit kept its memory each time (3 GB for a minute
  of edits with 4000 clip slots). It now uses the same memory again.
- Undo took up to 5 GB of memory in a big show: each of its 100 steps was a
  full copy of the composition (about 50 MB with 4000 clip slots). A step now
  keeps only the clips that changed, about 1 MB in the same show.
- Linux: decoder threads keep less freed memory after clips close.
- A clip that had played faster than it can be decoded (BPM Sync at 1 beat, a
  high speed) kept racing after it was set back to a normal length, until it
  was paused. It is now back in time within a second or two, and stays closer
  to the beat while it is that fast.
- Sources (generators, cameras, NDI, …) and rendered files can be dragged into
  a Media Bin, onto a place on the page or onto a page's tab.

## 0.5.0 (pre-release)

One controller for whichever layer is selected, the composition on any
preview monitor, richer control panels, and fixes for a blackout and for
stutters with full Media Bins.
From 0.3.5, this update installs from the app.

### Changed

- **The composition is a choice of the preview monitors**: the separate
  Composition Monitor is gone. Pick Composition at the top of any preview
  monitor instead. Layouts saved with the Composition Monitor open with a
  preview monitor on the composition in its place.
- **Colour themes in a drop-down** (Preferences › Appearance) instead of a
  button each; it shows the theme the colours match, or Custom.

### Added

- Dashboards: double-click a knob's name to rename it (Enter keeps it, Esc cancels, empty goes back to "Link n"); double-clicking the knob itself still resets its value.
- An effect's opacity slider in its header band (any chain) takes a signal or control panel control dropped on it, can be learnt for MIDI / keys / OSC, shows its link mark, and right-click unlinks.
- The log names every step of a frame that takes over 50 ms ("hitch: 'publish signals' took 155 ms"), at most once every 5 s with a count of the rest, and the REST / MCP overview gives `performance`: the number of hitches since the start and the slowest step. `tools/mcp-check.py` checks 10 s of playback for hitches, and `--only <text>` runs just the matching checks.
- "Link to the selected layer" (Signals panel, a control panel's settings while editing, the Edit … Shortcuts window): a layer's buttons, switches and lists (Autopilot, dashboard switches…) that you then link a signal or control panel control to, or map a shortcut to, are saved as `/composition/selectedlayer/…`, so one controller button or panel button works on whichever layer is selected. Sliders a signal is dropped on still follow on their own layer.
- **Blend mode on the preview monitor**: a monitor showing a layer or group
  has its blend mode in the top right corner. It is the same setting as the
  one in the layer header, so both always agree.
- **Selected layer on the preview monitor**: a monitor can show whichever
  layer is selected, and changes with the selection (the layer a Media Bin
  plays on).
- **Steps for control panel sliders**: a slider can snap to a number of
  positions, e.g. one per entry of a Media Bin's layer list.
- **Mouse wheel on control panels**: the wheel moves the fader under the
  pointer of a multi-slider and an XY pad (Y; Shift: X), as it already did
  sliders; on a slider with steps, one step per notch.
- **Delete removes the selected control** while a control panel is being
  edited (with the pointer over the panel).

### Fixed

- The Windows program held the build machine's user folder in a few
  strings (from a bundled C library); it no longer does, and the package
  build now checks for it.
- The output went black and stayed black when a control panel button, a link, OSC, MIDI or REST changed a composition-level control (an effect's bypass on the composition, master, tempo…) while a Media Bin clip or timeline clip was playing: the change rebuilt the composition and dropped the clips staged for playback. Pressing the same button in the app was fine.
- OSC / MIDI / REST control of composition-level parameters (master, bypass, tempo buttons, the composition's effects) serialised every Media Bin each time: ~25 ms per message in a show with full bins. It now leaves the bins out (~1 ms).
- Playback stuttered once a second in compositions with signal links (a 24 MB composition with 24 links: a ~190 ms frame every second). The app looked up every link's parameter again on a timer; it now does so only when layers, clips, effects or signals change.
- Control panels' web page on phones: touching a control no longer draws the browser's blue highlight box around it (or around a whole multi-slider).
- The Layer panel's Autopilot buttons (◀ Prev, Off, Next ▶, Random, On beat) could not be linked to a signal or a control panel control, nor learnt. Each now can, and has its own address: `/composition/layers/N/autopilot/previous`, `off`, `next`, `random` (a press picks it) and `onbeat` (on / off).
- Linux: a display plugged in while the app runs now shows up in the Output menu and Advanced Output within about 2 s, and output windows can go full screen on it. Before, it needed a restart.
- Right-click › Unlink and Remove all inputs did nothing on lists (a Media
  Bin's layer, other drop-downs) that a signal drives.
- A toggle or button linked to a list (a Media Bin's layer) only reached its
  first and last entry; it now steps one entry per press.

## 0.4.1 (pre-release)

Modular control: signals that move any parameter, control panels you build
yourself, and a Media Bin next to the clip grid. (0.4.0 was not published:
its changes are all here.)
From 0.3.5, this update installs from the app.

### Added

- **Math signals**: change any signal step by step without writing a formula:
  add, multiply, divide, average, smooth, fall and more, with a number or another
  signal, and the result shown after every step. Right-click a signal ›
  Calculate with this, or a parameter's cogwheel › Calculate… to work on one
  of its inputs.
- **Signals**: values, formulas, LFOs, step sequencers and gesture loopers
  that parameters follow. Drag one onto any slider, button, clip or list. A
  parameter can follow several, each with its own range, curve, smoothing
  and formula. A value signal has its own Min and Max. Remove all inputs
  puts back the value the parameter had before.
- **Control panels**: build panels of sliders, buttons, toggles, XY pads,
  colours, multi-sliders, multi toggles and multi selects. A multi select can
  select the layers and shows which one is selected. A slider stands up,
  lies down or follows its shape. Panels also open as a
  web page on a phone or tablet, and export / import as files.
- **Media Bin**: clips outside the grid in bins and pages, with folders that
  update themselves, search, autopilot and MIDI / OSC control. Select clips
  with Ctrl / Shift-click, a box or Shift+arrows and remove them with Delete.
  Alt-click (or Alt+Enter) previews a clip on the Preview Monitor without
  playing it; a switch per bin makes a plain click preview instead. The arrow
  keys move through the clips and Enter plays one; while you work in a bin
  the arrow keys stay there. × stops the clip on the bin's layer, like the
  grid's ×.
- **Mixer**: fades between any two layers or groups, with curves, Cut and
  Fade buttons and Auto-fade.
- **MIDI clock** in and out, and **timecode out** (MIDI Timecode and LTC).
- **Senders**: any signal or slider goes out as OSC, MIDI or DMX.
- **OSC Query panel**: finds other apps' OSC addresses and makes controls for
  them.
- **Soft takeover** for MIDI, DMX and gamepad faders (Pickup or Fade).
- **Snap marks** on sliders, and clips or columns picked by a fader.
- **Low / Mid / High tracks** on the spectrum, saved with the composition.
  Drag one from the External FFT panel or the Signals list onto a parameter,
  button or clip; formulas can use them too. Add tracks of your own, each
  with its gain, **Smooth** and **Fall**. Parameters can also have a band of their own, and Smooth
  next to Fall. A handle under the spectrum sets its height.
- **Color LUT** effect for `.cube` files.
- **Reset Duration**: clips given another length than their file's play at normal
  speed again, all at once. Composition menu › Reset All Clip Durations, a layer's
  menu for its clips, or a clip's right-click menu for the selected ones.
- **Control Monitor**: incoming and outgoing messages, every mapping, and
  every OSC / REST address.
- **Timeline**: drag Media Bin clips onto a track, like grid clips.
- **View › Dashboards** hides the Dashboard sections of all panels.
- **Layouts** (View › Layouts): Clip Launcher, Modular and Hybrid, each a way
  of working.
- **Clock panel**: the toolbar's tempo controls as a panel you can dock.
- **Colour themes**: seven ship with the app (Preferences › Appearance):
  NeonDark, DeepPurple, CrimsonDark, MintDark, DarkFocus, MonoDark and
  LightMustard.
- The toolbar's −, +, <, >, /2, ×2, AUTO, PAUSE, LINK and REC buttons can be
  mapped to keys, MIDI and OSC, and have control addresses
  (`/composition/tempocontroller/tempominus`, `tempoplus`, `tempohalve`,
  `tempodouble`, `tempopull`, `tempopush` (held), `autotempo`, `pause`, `link`,
  and `/composition/record`).
- The grid's layer menu has the layer's Autopilot, with On beat.
- More Preview Monitors, Layer panels and Group panels (a pinned one stays
  with its layer or group when they move); panel sections you can sort;
  saved themes.
- MCP and REST: tools for signals, senders, Media Bins and mixers.
- **Copy clips between the grid and the Media Bin**: right-click selected bin clips ›
  Copy to layer puts them behind that layer's last clip; a layer's menu copies all
  its clips to a bin page, a grid clip's menu the selected ones. Copy, cut and paste
  work across both, and dragging a selected bin clip to the grid takes the whole
  selection.
- **Remove a stack**: the × on the Clip panel's Stack bar makes the clip an ordinary
  one again, playing the file it shows. Its effects stay.

### Changed

- A clip or column waiting for its **Beat Snap** says so in the status bar, and for
  how long.
- **Autopilot is one setting per layer**: the Layer panel, the grid's layer
  menu and the Media Bin all show and change the same one. On beat works for
  Media Bin clips too.
- Menus taller than the window scroll.
- Sliders and faders are filled up to their value, and a slider shows its
  value on it: longer sliders. Click one to type. Positions and counts have
  sliders too.
- **Layer and Group panels**: blend mode and the switches (I A V S B: Ignore
  column, Audio, Video, Solo, Bypass) are in the section's band, there when
  it's folded too. Fade Mode is
  at the end of the Transition row.
- **Clip panel**: Transport and Beat Snap are part of Video. Speed has /2 and
  *2 and says how long a pass takes; Duration is only there for still images,
  generators and clips given another length than their file's.
- Layer and Group panels: Transition is part of Layer / Group; On beat sits
  next to the other Autopilot buttons.
- **Make Stack** moved to a clip's right-click menu and the Clip menu.
- Effects take one row each, with a handle to drag them, and the Layer and
  Group panels are more compact. Audio effects look the same.
- When another clip starts on the selected layer (autopilot, its arrows, a
  column, MIDI), the grid selects it and scrolls to it.
- Panel tab bars bring the front tab into view, and the mouse wheel scrolls
  them.
- Parameter cues keep the effect chain of the composition, group or layer
  whose effects they changed.
- RESYNC also restarts LFOs and timed sequencers.
- Preferences › Audio picks the FFT input and its level; the tuning is in the
  External FFT panel.

### Fixed

- Opening a file dialog (a Color LUT, presets, folders…) could make the
  desktop end LAVMFX as not responding (seen on KDE). Dialogs no longer hold
  the app up.
- **Tempo nudge** (holding < or >) now works while following Ableton Link:
  it moves LAVMFX's beat against the others without changing the shared
  tempo. The same with MIDI clock in.
- Clicking a layer's V or A fader in the grid no longer switches its video or
  audio off: it opens the value box, like every slider.
- The Slices tab's scroll bar sits at the panel's edge, and long names end
  in "…".

- Plain PCM `.wav` files play with sound and show their waveform; they were silent
  when the file didn't name its speaker layout.
- Changing clips no longer freezes the app for a tenth of a second when H.264 /
  HEVC clips play on an NVIDIA GPU, and the next clip opens faster.
- The previous / next clip buttons act as the mouse goes down, and quick presses
  each move one clip on, also while a clip is opening or waits for its Beat Snap.
- Selecting a layer shows its playing clip in the Clip panel, from anywhere on the
  layer's header and for Media Bin clips too. A click in the Clip panel selects the
  layer a Media Bin clip plays on, as for grid clips.
- Loop Crossfade works between in / out points.
- Add files… works for a stack in the Media Bin.
- Windows: microphones and other sound inputs are no longer listed as capture devices.
- The buttons in the Timeline's track and lane headers no longer reach below their row.
- REST / MCP: a value a parameter can't use, a colour that can't be read, a cue,
  layer or column that isn't there, a wrong number of toggles or sliders and the
  same layer on both sides of a mixer get an error that says why. A choice can be
  set by its index. MCP tools refuse arguments they don't have.
- Clicking a slider always opens its value box with the whole value selected, so
  you can type the new number straight away.
- Autopilot and auto-eject count a clip's part between its in / out points as
  one pass, not the whole file.
- **Fan noise**: changing the FFT channel or input let the noise through for
  a few seconds. The channel now changes at once.
- **FFT gain** did only part of its work with Fan noise on.
- FFT and Beat drives stood still while the composition's Speed was 0, so a
  smoothed one could never bring Speed up again. They now run in real time.

## 0.3.6 (pre-release)

Quicker resets. From 0.3.5, this update installs from the app.

### Changed

- **Right-click reset** happens at once: no "Reset to default" menu any more.
- **Layer opacity in the grid**: right-click the V fader to set it to 50 %
  (double-click still sets 100 %).

## 0.3.5 (pre-release)

Updates install again. 0.3.3 and 0.3.4 can't update themselves: install this
one by hand.

### Fixed

- **Updates**: Install failed with "update key not usable: This signature
  algorithm is not supported". The app now verifies the release signatures
  (SLH-DSA, the default of minisign 2) as well as the older Ed25519 ones.

## 0.3.4 (pre-release)

Timeline fixes and a quicker way to reset parameters.

### Added

- **Right-click reset**: right-click a parameter (its name, value or slider),
  a knob or a mixer fader and pick "Reset to default". Mixer faders go back
  to the value their double-click gives (100 %, 0 dB, crossfader centre).
- **Timeline → Clip panel**: selecting a timeline clip that plays a grid clip
  selects that clip in the grid too, so the Clip panel shows it.

### Fixed

- **Looping on Beats / Link or SMPTE**: after the first pass through the loop
  region, clips restarted every frame, so fades didn't follow their ramp and
  cue marks fired over and over.
- **Loop region from 0 s**: dragging on the ruler from the very start now
  starts the region at 0:00 (it began a few pixels in).

## 0.3.3 (pre-release)

LAVMFX can now update itself.

### Added

- **Updates**: LAVMFX checks GitHub once a day for a newer release and shows a
  small "Update available" chip in the status bar (Preferences › General ›
  Updates turns it off; "Check now" asks right away). Install downloads the
  package, verifies its signature and checksum, and swaps the AppImage or runs
  the Windows installer. Restart now or later: nothing closes by itself.
  Zip / tar / distro builds get a link to the release page.

## 0.3.2 (pre-release)

A small update to 0.3.1: the timeline scrolls.

### Added

- **Timeline scroll bars**: a horizontal bar for time and a vertical bar for
  the tracks and animation lanes (rows below the panel's edge were out of
  reach before).
- **Middle-button drag** pans the timeline and the clip grid.

## 0.3.1 (pre-release)

A small update to 0.3.0: compositions reopen as you left them, clips get
in / out points, and some fixes for parameter cues.

### Added

- **Saved compositions reopen as you left them**: which panel sections and
  effects are folded or open, the selected clip, layer and group, and the
  timeline's zoom.
- **Clip in / out points**: drag the handles at the ends of the Clip panel's
  Transport bar to play only part of the file (double-click resets). Every
  play mode stays between them; BPM Sync fits the trimmed part into its
  beats.
- **Slice Chase › Cycle**: a chase effect can step through your saved
  sequences; Cycle Pos picks one and can be driven by the timeline, BPM,
  beat or FFT like any parameter.

### Changed

- Clicking anywhere on a layer's header, one of its clips or the Clip panel
  selects that layer.

### Fixed

- Parameter cues bring back effects you bypassed by hand during the show.
- Parameter cue AUTO: after RESYNC the "next in" countdown starts again from
  bar 1 instead of jumping up and coming late.

## 0.3.0 (pre-release)

The biggest release so far: a show timeline, parameter cues, 3D object
mapping, lasers and much more. Most of it is new, so please report what
doesn't work ([NEEDS-TESTING.md](docs/NEEDS-TESTING.md) lists what to try).
Everything the app can do is now listed in [FEATURES.md](docs/FEATURES.md).

### Added

- **Show timeline** (View › Panels › Timeline): files, grid clips and
  generators on tracks against show time, each track playing on a layer.
  Fades, dissolving overlaps, speed and in points per clip; move, trim and
  split with snapping to beats, clip edges and cue points. Drag clips from
  the grid or files from the file manager onto it. Cue marks recall
  parameter cues; animation lanes move any parameter between keyframes
  along curves. Time from its own clock, SMPTE timecode or the tempo clock
  (Ableton Link), with a loop region. **Render…** writes the show to a movie
  file frame by frame, with sound, never dropping a frame; **proxies** make
  heavy shows smooth to edit. REST and MCP can build and play shows. See
  [timeline.md](docs/timeline.md).
- **Parameter cues**: a cue stores a look (any parameters) and recalls it
  with a fade and a curve. REC records your edits into a cue, Base look
  captures everything; Next / Back step through the list from the panel,
  MIDI, keys, gamepad, OSC, REST or MCP; AUTO recalls cues every few bars
  in order, reverse or at random.
- **3D object mapping**: a slice shows an OBJ mesh textured with its input,
  as the projector sees it, with hidden parts removed. Place the projector
  by hand or calibrate it from 6+ points. See
  [object-mapping.md](docs/object-mapping.md).
- **Lasers**: export a screen's slice outlines as an ILDA `.ild` file, or
  draw them live on Helios laser DACs over USB (on Linux, install the
  `60-lavmfx-helios.rules` udev rule that comes in the Linux folders).
- **Cue points** in clips: named marks to jump between, learnable to MIDI,
  keys, OSC, REST and MCP.
- **Folder clips** (every file in a folder, watched for new files) and
  **stack clips** (a playlist in one slot), with Prev / Next.
- **Loop Crossfade** play mode: the clip's end fades into its start, picture
  and sound.
- **Beat detection** on the audio input: a Beat drive, an estimated tempo,
  and an option for the BPM to follow it. It locks onto music heard through
  a laptop microphone. Autopilot can wait for a detected beat.
- **Per-channel FFT**, and a **BPM Rate** drive (value follows the tempo).
- **Scheduled playback**: open a composition, launch a column or stop at set
  times and weekdays; import entries from an `.ics` calendar.
- **OSC 1.0 address wildcards** (`*`, `?`, `[a-z]`, `{a,b}`), one undo step
  per message, and **OSC Query** on the webserver port (mDNS announcement
  optional, off by default).
- **Game controller** learn: buttons, triggers as faders, sticks that nudge.
- **Live fixture channels**: a fixture's plain DMX channels (dimmer, strobe,
  pan / tilt…) are parameters you can move from OSC / MIDI / REST, cues and
  timeline lanes.
- **Art-Net timecode** as an SMPTE input.
- **NDI HX** sources (H.264 / HEVC) as input.
- **Bezier masks** on slices (add or cut, with feather), **Bezier warp**
  handles, and **SVG import** of shapes as slices or masks.
- More still formats: TGA, EXR, HDR, PSD, SGI, DDS, QOI and
  PPM / PGM / PBM / PAM / PFM; a still lasts a set number of beats.
- Status bar: CPU, GPU and RAM meters, and a warning when the app renders on
  the integrated GPU while a faster one exists.

### Changed

- With the pointer on a horizontal scroll bar (clip grid, panels) the
  mouse wheel scrolls sideways.
- Autopilot counts loops × clip length and changes on the next bar; it
  counts SMPTE-driven time too.
- Dot Screen's Scale goes up to 2.
- The external FFT panel fits a tall, narrow dock.

### Fixed

- Files dropped from the file manager land on the slot under the pointer
  (on X11 they went to layer 1, over the clip there).

## 0.2.8 (pre-release)

### Changed

- **Faster with big compositions**: a 400-column, 8-layer show with four
  1080p layers, NDI and PipeWire output and OSC feedback went from about
  20 fps to 60 fps. The clip grid only builds the slots on screen, frames
  for NDI / shared video / recording are copied out off the UI thread (they
  arrive one frame later), and OSC feedback and parameter animation no
  longer do work for every clip on each frame.

## 0.2.7 (pre-release)

### Added

- **Support LAVMFX**: Help › Support LAVMFX… and a link in About open the
  project's GitHub Sponsors page; the README has a Support section.

## 0.2.6 (pre-release)

### Added

- **MCP server** (`lavmfx-mcp`): AI assistants such as Claude Code can look at
  the open composition and control it: play clips and columns, read and set
  parameters, add and remove video and audio effects, layers and columns,
  load media or generated sources into slots, open and save compositions,
  look at the output (a PNG snapshot), switch outputs, undo / redo. It uses
  the REST webserver, through new `/api/v1/lavmfx/…` endpoints that answer
  only on the same computer. The packages include it (`lavmfx-mcp`; the
  AppImage runs it with `--mcp`). See [docs/mcp.md](docs/mcp.md).
- **Windows: Spout** video sharing: Spout senders show in Sources › Spout, and
  the composition can be sent as a Spout sender.
- **Windows: FFGL** 2.x effect and source plugins (`.dll`).
- **Windows**: `packaging/build-windows-native.sh` builds the portable `.zip`
  and a setup `.exe` on Windows.
- **Portable mode**: with a folder named `lavmfx-data` next to the program
  (or the `.AppImage`), settings, compositions, recordings and the log are
  kept in there, so a setup can be copied to another computer.
  `LAVMFX_HOME=<folder>` does the same for any folder.

### Changed

- **Appearance**: the colours set in Preferences › Appearance now apply to
  every panel (the Appearance header, the sidebar selection, play buttons and
  fader handles used to stay mint under another accent). Panels also tints
  fields, borders, the three button states and (unless set) the section bands,
  in shades of the one colour.

### Fixed

- **Windows**: a thin white line along the top of fullscreen outputs.
- **Linux portable package**: the app closed when it played an H.264 / HEVC /
  VP9 / AV1 clip on a system without libva (VA-API) installed. It now decodes
  those clips on the CPU there.

## 0.2.5 (pre-release)

### Added

- **Blackout**: a BLACKOUT button in the toolbar (and on the tablet) turns
  the picture black on every output; sound keeps playing. Over OSC / REST it
  is `/composition/bypassed`.
- **Tablet Chase tab** (Open Stage Control layout): control a Slice Chase
  effect from the tablet: pick the effect and its sequence, advance mode,
  step length or step time, direction, pattern, attack, trail and opacity,
  and Next / Previous / Blast / Reset.

### Changed

- **Tablet layout** (`remote/lavmfx-control.json`, reload it in Open Stage
  Control):
  - The Clip / Layer / Comp FX tabs with a small fader per effect parameter
    are gone; use the dashboards.
  - Faders are wide and the whole fader is the touch area. Names are written
    on the faders instead of taking rows of their own.
  - One Mixer page: a V fader per layer (the M V A switch adds master and
    audio volume), layer group strips, and the Composition, Layer, Group and
    Clip dashboards in a 2 × 2 grid.
  - Tap a layer or group name to select it in the app.
  - The top bar is shorter, has /2 and ×2 for the tempo, and BLACKOUT in
    place of CLEAR ALL.
  - The tablet's clip grid follows the app's grid when it scrolls, and
    paging on the tablet scrolls the app's grid.

### Fixed

- **Effect stacks forgot which effects were folded** when a project was
  opened again. The fold state is now saved with the project.

## 0.2.4 (pre-release)

### Added

- **Box selection**: drag from an empty slot or empty space in the clip grid
  to select every clip the box touches. The same works on the Advanced Output
  canvas and in its slice list for slices. Hold Ctrl or Shift when you start
  to add to the selection.
- **Shift+click in the Advanced Output slice list** selects every slice
  between the selected one and the clicked one (Ctrl+click still adds or
  removes one).

### Changed

- **Layer headers stay in view** when the clip grid scrolls sideways: the
  Composition row, group bands and layer controls stay at the left and the
  clips slide under them.
- **One beat counter in the toolbar**: the bar.beat number is gone (it looked
  like a second BPM); the four-square beat lamp is bigger and shows bar and
  beat on hover.

## 0.2.3 (pre-release)

### Added

- **Help menu**: the online read me, what's new in this version, releases,
  Report a Problem, Copy System Info (version, system and GPU for a report),
  Show Settings Folder, and **About LAVMFX** (version and build, licence,
  links). About is in the LAVMFX menu too.

### Fixed

- **Windows showed version 0.1.1** in lavmfx.exe's file properties. The
  version now comes from the build itself.

## 0.2.2 (pre-release)

### Fixed

- **Arrows and the record dot showed as empty boxes** (for example "Left →
  right" in Slice Chase). The UI font now falls back to egui's bundled Hack
  font, which has them.

## 0.2.1 (pre-release)

### Fixed

- **OBS showed no video format for the PipeWire output** (Video Capture
  Device (PipeWire)), so it couldn't receive the composition. The output now
  offers each pixel format on its own, as cameras do.

## 0.2.0 (pre-release)

The first release in this repository. LAVMFX is a live VJ and
projection-mapping app: a clip grid with layers, columns and decks, about 100
GPU video effects and 17 generators, ISF shaders, six audio effects,
audio-reactive and BPM-driven parameters, projection mapping, DMX / pixel
mapping, MIDI / OSC / REST control, NDI, recording, and import of `.avc`
compositions. Builds for Arch / CachyOS, other Linux (AppImage, tarball) and
Windows; on macOS, build from source.

New since the earlier 0.1 test builds:

### Added

- **Slice Chase**: a built-in step sequencer for Advanced Output slices.
  - **Output › Slice Chase…** window: sequences of steps, each step lighting
    some slices. A sequence comes from a rule (left → right, top → bottom,
    centre → out, clockwise, shuffle, rows / columns sharing a step, screen
    and name filters), so new slices join by themselves, or is hand-made by
    clicking slices on a map of the outputs. Hand-made steps keep renamed or
    moved slices and find them by name in another setup.
  - **Slice Chase Sequencer** effect: steps on the beat (BPM), every n
    seconds, by a Position slider, on FFT hits or with Next / Previous
    buttons; directions, random slices, fade in / trails, Blast, Reset,
    Auto Reset. Space Output dims whole slices on the outputs (for slices that
    all show the full frame); Space Input masks the layer inside each slice's
    input area.
  - **Slice Chase Wipe** (gradient wipes through each slice per step:
    direction, reveal / hide / bar, softness, wipes per step, odd / even
    alternation), **Runner** (lines running round each slice's outline, or
    the outline drawn / filled up), **Tiles** (squares, circles or diamonds in
    each slice, building up per step, in the layer's colours, one colour or a
    rainbow), **Sample** (each slice filled with the colour under it) and
    **Delay** (each step of the sequence a few frames later than the one
    before). They all step like the Sequencer and work in both spaces.
  - Sequences are saved in the `.lavmfx` file; every change can be undone.
- **Event buttons** in effects (such as Next or Reset) now work from the
  panel and from OSC, MIDI, REST and keyboard shortcuts.
- **Advanced Output: several slices at once.** Ctrl+click or Shift+click
  slices (on the canvas or in the list) to select more than one; dragging one
  of them, the arrow keys and Delete then act on all of them.

### Fixed

- **The app stopped when its window was hidden** (Linux: the screen went dark
  from energy saving, or the window was hidden while switching windows).
  Playback and the output windows froze until the window showed again. They
  now keep running.
- **`LAVMFX_PRESENT=mailbox` crashed at startup** on drivers without that
  present mode (NVIDIA on Linux). The app now starts with vsync and switches
  only to a mode the window supports; otherwise it logs a warning.

### Changed

- **Outputs start off.** Starting the app no longer opens the output windows
  of the last session (on a projector or over the screen). The setup is kept;
  turn the outputs on in the Output menu.

### Known issues

- DirectX 12 (`WGPU_BACKEND=dx12`) takes up to a minute to start on Windows,
  while it compiles the shaders. Vulkan, the default, starts in seconds.
- DMX / Art-Net output hasn't been tested with real hardware yet.
- No macOS package yet: build from source (see the README).
