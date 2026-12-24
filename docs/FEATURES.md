# LAVMFX features

Everything LAVMFX can do today, grouped by area. The parts that are still
rough are in [KNOWN-ISSUES.md](KNOWN-ISSUES.md). The parts that have only
been tried on a few machines, or not at all on real hardware, are in
[NEEDS-TESTING.md](NEEDS-TESTING.md). Planned work is in
[ROADMAP.md](../ROADMAP.md).

Status words used below:

- **stable**: used in live testing.
- **new**: built and covered by automated tests, but few people have used it
  yet.
- **built, untested on hardware**: the logic is tested, but nobody has tried
  it with the real device.

## Clips and playback

- A grid of clips in decks of layers × columns. Clips launch one at a time,
  a whole column launches at once, and launches can be quantised to the beat.
  Thumbnails show in the slots. *stable*
- Video through FFmpeg: H.264, HEVC, ProRes, HAP, DXV and more, with hardware
  decoding where the system has it, and scrubbing. *stable*
- Stills: JPG and PNG, plus TGA, EXR, HDR, PSD, SGI, DDS, QOI and
  PPM / PGM / PBM / PAM / PFM. Float images are tone-clamped into the
  picture. A still lasts a set number of beats. *new*
- Audio files (MP3, WAV and others) as clips with a waveform, and the sound
  of video clips. *stable*
- Clip transport: play modes (loop, bounce, once and others), speed,
  direction, BPM sync, a timeline with scrubbing, and SMPTE-driven playback.
  *stable*
- **Loop Crossfade** play mode: the end of the clip fades into its start, for
  both picture and sound, so loops have no visible cut. *new*
- **Random** play mode with settings: how often the clip jumps (seconds, or
  beats with BPM Sync), how far, and how random the jumps are. It plays on
  between them, with sound. *new*
- Composition speed from 0 to 1000 %. *new*
- **Cue points** in a clip: named marks on the timeline. You can jump to the
  previous or next mark, set a mark at the playhead, and learn marks to MIDI,
  keys, OSC, REST and MCP. *new*
- **Compact Clip panel**: name, timeline with waveform, playback, speed, cue
  points, blend, size and autopilot in one block of rows, beside upright
  Opacity and Volume faders. Rows for Random, BPM Sync, Loop Crossfade and
  SMPTE show only while they're in use. *new*
- **In / out points** in a clip: drag the handles at the ends of the Clip
  panel's timeline, or press the buttons beside it to set them at the playhead,
  to play only part of the file; every play mode stays inside them, and
  BPM Sync fits that part into its beats. Double-click a handle to reset it.
  *new*
- **Folder clip**: plays every file in a folder, ordered by name (natural
  order), date or random. It watches the folder, so new files join while it
  plays. Prev / Next buttons skip files. *new*
- **Stack clip**: a list of files in one slot (a playlist), played in list
  order or random. You can reorder it while it plays, and skip files with
  Prev / Next. *new*
- Layer autopilot: plays the next, previous or a random clip after N loops,
  on the bar. It can wait for a detected beat, and it counts SMPTE-driven
  time. The Layer panel, the grid's layer menu and the Media Bin all set the
  same autopilot. *stable / new*
- **Media Bin** (View › Panels › Media Bin): collections of clips outside
  the grid, in bins and pages, shown as thumbnails or a list, with search
  and sort. A page can follow a folder. A click plays a clip on the bin's
  layer: the selected one, or a layer you keep the bin on. Launches can
  start at once or wait for the beat. < > ? play the previous, next or a
  random clip; × stops the bin's clips. Autopilot plays the next, previous
  or a random clip of the page on the same layer once a clip has played its
  Loops; it's the autopilot of the layer the bin plays on. Removed clips
  leave empty slots, so pads mapped to slots (MIDI, keys, OSC, REST, MCP)
  stay on the same clips, with LED feedback. The bar's layer, trigger,
  autopilot, < > ? ×, Auto-eject and Preload take MIDI / key learn, OSC and
  signals. Drag clips between the bin, the grid, layer headers and timeline
  tracks. Select clips with Ctrl / Shift-click or by dragging a box, and
  remove them with Delete. Alt-click previews a clip on the Preview Monitor
  without playing it (a per-bin switch makes a plain click preview instead).
  The arrow keys move through the clips, Enter plays the picked one and
  Alt+Enter previews it. *new*
- Media Manager: lists every file a composition uses and marks the missing
  ones. You can relink them one by one, search a folder for them, or swap a
  path prefix. *stable*
- Collect Project: copies every file and setting a show needs into one
  folder. *stable*
- Play grid clips by value: a fader, knob or signal sweeps over a layer's
  clips (Layer panel › Clips) or over the columns (Composition panel ›
  Columns); OSC takes a slot number or a clip's name too. *new*

## Mixing and compositing

- Layer opacity, blend modes, transitions, layer groups with their own
  master, a crossfader and a composition master. *stable*
- **Mixer** (View › Panels › Mixer): fades between any two layers or groups,
  video and audio, with a curve for each side, Cut and Fade buttons and a
  fade time. With Auto-fade on, launching a clip on one side fades to it.
  Several mixers can run at once, and every control takes MIDI, OSC, keys
  and signals. *new*
- Effect chains on clips, layers, groups and the composition. *stable*
- Undo and redo for every change, whether it came from the mouse, MIDI, OSC,
  REST or MCP. *stable*

## Effects and sources

- About 100 GPU video effects and 17 generators, written in WGSL. *stable*
- **Color LUT**: an effect that grades with a `.cube` colour table (1D, 3D, or
  both in one file). Its Opacity sets the amount. *built*
- ISF shaders, used as effects and sources. *stable*
- FFGL plugins on Linux and Windows. *built; few third-party plugins tried*
- Six audio effects: Bitcrusher, Distortion, EQ-3, Flanger, HighPass and
  LowPass. They work on clip, layer, group and composition audio. *built;
  listening tests open*
- User presets for effects. *stable*
- Video routing and feedback sources, and capture devices. *stable*

## Parameter animation and audio reactivity

- Any parameter can be driven by a timeline (LFO-style), BPM sync,
  envelopes or FFT bands. *stable*
- **Signals** (View › Panels › Signals): named values and formulas
  (`avg(fader_1, fader_2)`, `kick > 0.5 ? 1 : 0`, `sin($BEATS * pi)`) that
  parameters follow. Drag a signal onto any parameter row to bind it. A
  parameter can follow several signals: the one that moved last wins (your
  own slider, MIDI or OSC move counts too), or they add, multiply, or take
  the max / min. Each input has a min and max in the parameter's own units
  (on its row, or as two handles on the slider), invert, steps, smoothing,
  a dead band, a curve and a formula. A value signal also has a Min and Max
  of its own, 0 and 1 unless you change them. Saved with the composition.
  *new*
- **Math signals**: a list of steps on another signal, each picked from a
  menu: add, subtract, multiply, divide, average, highest, lowest, power,
  invert, absolute, wrap, limit, steps, above, smooth, fall. A step works with a
  number or with another signal (pick it, or drop it on the box), shows its
  result live, and can be switched off, moved or removed. Right-click a
  signal (an FFT track, an LFO, a slider on a control panel…) › Calculate
  with this. *new*
- **LFO signals**: sine, triangle, saw, square, random, smooth random or a
  drawn curve, over beats (on the clock's grid) or seconds; loop, bounce or
  once with a Restart button; length, phase and width are parameters (OSC,
  MIDI, drives, other signals). Record one cycle of another signal into the
  curve. The Signals panel lists them one per line; the Signal Editor
  panel shows the selected one with all its settings. *new*
- **Step sequencer signals**: up to 64 steps played by beat (on the clock's
  grid), by time, by a position (follow another signal) or by hand (Prev /
  Next), forward, backward, ping-pong or random, with steps to skip. Tracks
  of numbers (drawn as bars, gliding to the next step along a curve), on /
  off steps (with a gate), choices or colours; each track is a signal of its
  own. Colour parameters of effects and sources can follow a colour track:
  the gear next to a colour picks one, or makes a new sequencer with a
  colour track in one click.
  Step length, position, restart, next and previous work over OSC / MIDI.
  *new*
- **Gesture looper signals**: record a fader (MIDI / OSC learnable), another
  signal or any parameter on the beat grid, then loop it. Takes are whole
  bars (or beats, or free), set ahead or ended by a press; starts wait for
  the next bar, and a press just after the line still lands on it. Overdub
  writes only where you move the control, Replace writes everything, Once
  plays the take through and stops. A parameter's cogwheel › Loop this
  parameter makes a looper that records it and plays it back. Rec, Play,
  Once, Overdub, Replace and Stop work over OSC / MIDI. *new*
- **Control panels** (View › Panels › Control Panel): build your own panels
  of sliders, buttons (on while held), toggles, XY pads, colours and
  multi-sliders (standing or lying) on a grid. Edit moves and resizes the
  controls; with Edit off you play them. Every control is a signal: drag it
  onto a parameter, use it in a formula, or give it a formula of its own.
  Several panels, more than one view at once, duplicate, and export / import
  as a JSON file. OSC, MIDI, DMX, gamepads and keys reach every control.
  A slider can snap to a number of **Steps** (e.g. one per layer of a Media
  Bin's layer list). The mouse wheel moves sliders, the fader under the
  pointer of a multi-slider, and an XY pad (Y; Shift: X). While editing,
  Delete removes the selected control. *new*
- **Multi Toggle and Multi Select** controls: 2 to 32 on / off buttons with
  your own labels, each a signal. In a multi select, turning one on turns the
  others off. With Select layers its buttons select the layers and the lit
  one is the selected layer, wherever you selected it. *new*
- **Control panels in a browser**: the webserver has a page with your panels
  (`/panels`) for a phone or tablet in the same network, with multi-touch; a
  held button lets go when the device drops out. The panels are listed over
  OSC Query too. *new*
- **Drop a signal on any control**: drag a signal's ≡ onto a fader, button,
  clip, column, deck or list and it drives it. Faders follow it, switches turn
  on and off with it, buttons and clips are pressed when it rises. Everything
  that takes a drop is outlined while you drag; right-click unlinks (on lists
  too). A button or toggle steps a list one option per press. *new*
- **BPM Rate** drive: the value follows the tempo between a minimum and a
  maximum BPM. *new*
- **Low / Mid / High tracks** on the spectrum (External FFT panel): drag one
  left / right for its frequency, up / down for its width. Drag its handle
  (≡) onto any slider, button or clip and it follows the track; the tracks are
  also signals (FFT Low, FFT Mid, FFT High) in the Signals list and in
  formulas. Under a parameter: Low, Mid, High, or a band of its own, with
  Gain, **Smooth** (evens out the level both ways) and Fall (slows only the
  way down). Add tracks of your own (kick, voice…), each with a name; every
  track has its own gain, Smooth and Fall. The tracks are saved with the composition. *new*
- FFT from an audio input, from clips, from a layer or from the composition,
  with gain and fan-noise reduction. *stable*
- **Per-channel FFT**: each input channel is analysed on its own, and a
  drive can follow one channel. *new*
- **Beat detection** on the audio input: a "Beat" drive that pulses on each
  hit, an estimated tempo, and an optional mode where the BPM follows the
  detected tempo. *new*
- Tap tempo, ×2 and /2, and Ableton Link tempo sync. *stable*
- **MIDI clock** in and out: follow the tempo, beat and Start of a drum
  machine, DAW or DJ mixer, or run other gear on LAVMFX's beat. *new*
- SMPTE timecode input (LTC, MTC and Art-Net timecode from lighting desks). *stable*
- **Timecode out**: MIDI Timecode and LTC audio from a generator, the show
  timeline, the time of day or an incoming timecode, at any of the usual
  frame rates. *new*

## Projection mapping

- Several outputs, fullscreen per display or windowed. *stable*
- Slices of any shape: rectangles, triangles, polygons, circles and pen
  shapes. Each slice has an input crop and corner-pin, Bezier or grid warp.
  *stable*
- **Bezier warp handles**: each grid point gets curved handles. *new*
- Output masks, input masks, soft edges and key slices. *stable*
- **Bezier masks** on a slice: several masks that add or cut, with a feather.
  *new*
- **SVG import**: the shapes of an SVG file become polygon slices, output
  masks or a slice's input mask. *new*
- **3D object mapping**: a slice can show a 3D mesh (OBJ file), textured
  with its input, as a projector at a camera position sees it; parts behind
  other parts are hidden. Place the projector by hand, or calibrate it from
  6+ mesh points paired with where they show on the real object. How-to:
  [object-mapping.md](object-mapping.md). *new*
- **ILDA laser export**: a screen's slice outlines (and output masks) as an
  `.ild` laser file, with colour, point spacing and corner / blanking dwell.
  *new*
- **Helios laser DACs**: lasers draw a screen's slice outlines live over
  USB, with point rate, size, flip, colour and blanking settings; BLACKOUT
  darkens them. Linux needs `packaging/60-lavmfx-helios.rules` for USB access.
  *new*
- A test card, and a mouse-pointer cross shown on the projector. *stable*
- **Slice Chase**: a built-in step sequencer for slices. Sequences come from
  a rule (left to right, centre out, clockwise, rows, shuffle and others) or
  are made by hand on a map. They step on the beat, by time, on FFT hits or
  by button. Six effects play them: Sequencer, Wipe, Runner, Tiles, Sample and
  Delay. *built; being tuned*
  - **Cycle**: an effect can step through the saved sequences; its
    Cycle Pos picks one, and can be driven like any parameter
    (timeline, BPM, beat, FFT), put on a timeline lane or in a cue. *new*

## DMX and pixel mapping

- Art-Net and sACN output. *built; hands-on testing open*
- Lumiverses and fixtures placed over the composition, a fixture library and
  a fixture editor (width, colour space, snake path, DMX parameters).
- A live preview of what each fixture outputs, and a warning for channel
  clashes.
- Art-Net input, learnable as shortcuts.
- **Live fixture channels**: a fixture's plain channels (dimmer, strobe,
  pan / tilt, modes…) are composition parameters at
  `/composition/dmx/<fixture>/channels/<channel>`: move them from the fixture
  panel, OSC / MIDI / REST, parameter cues and timeline lanes. *new*

## Live control

- Keyboard and MIDI learn on almost every button and slider. *stable*
- **Game controller** learn: buttons can press commands or flip parameters,
  triggers set a value like a fader, and sticks nudge a value while held.
  *new; built, untested on most pads*
- **Soft takeover** for MIDI, DMX and gamepad faders: when a parameter isn't
  where the fader stands, it can wait to be picked up (Pickup) or move along
  until the two meet (Fade) instead of jumping. For all mappings, or one by
  one in the learn windows. *new*
- **Snap marks** on sliders (cogwheel › Marks): dragging stops at them, and a
  pad, key, signal or OSC message can jump to one, or to the next. *new*
- **Senders** (View › Panels): send any signal or slider out as OSC, a MIDI
  CC, note or pitch bend, or a DMX channel (Art-Net / sACN, 8 or 16 bit), each
  with its own range. MIDI senders can learn their control. *new*
- **OSC Query panel** (View › Panels): finds other apps on the network that
  list their OSC addresses, shows them as a tree with values and ranges, and
  makes control-panel sliders, buttons, switches and colours that move them.
  *new; not yet tried with real apps*
- OSC input and output. **OSC 1.0 address wildcards** (`*`, `?`, `[a-z]`,
  `{a,b}`) let one message reach many targets, as one undo step. *new*
- **OSC Query**: the parameter tree is served on the webserver port, so OSC
  Query clients can list and move parameters. It can optionally be announced
  on the network over mDNS (off by default). *new*
- **Control Monitor** (View › Panels): incoming OSC, MIDI, DMX and game
  controller messages as they arrive, and what senders send; every key, MIDI, DMX and pad shortcut
  and every signal link in one list, each with a remove button; and every
  OSC / REST address, searchable, click to copy. *new*
- A REST API with the JSON shape VJ controllers already use. *stable*
- A tablet layout for Open Stage Control (`remote/`): grid, mixer,
  dashboards and Slice Chase. *stable*
- An MCP server (`lavmfx-mcp`) so AI assistants can run a show: clips,
  parameters, effects, layers, outputs, cue points, parameter cues,
  snapshots and undo. See [mcp.md](mcp.md). *stable*
- **Parameter cues**: a cue stores a look (values of any parameters) and
  recalls it with a fade and a curve. A cue that recorded effect values of
  the composition, a group or a layer also keeps that effect chain, so
  effects added or removed later come and go with the cue. "REC" records your edits into a cue,
  and "Base look" captures the whole look at once. Next and Back step through
  the cue list from the Parameter Cues panel, MIDI, keys, gamepad, OSC, REST
  or MCP. "AUTO" recalls the cues by itself every few bars, in order, in reverse or at
  random. *new*
- **Scheduled playback**: at set times and weekdays, the app opens a
  composition, launches a column or stops everything. Entries can be
  imported from an `.ics` calendar. *new*
- **Show timeline** (View › Panels › Timeline): lay files, grid clips,
  Media Bin clips and generators out on tracks against show time; each track plays on a layer,
  and layers without a track keep playing their grid clips. Fades, overlaps
  that dissolve, speed and in points per clip; move, trim and split with
  snapping to beats, clip edges and cue points. Marks on the Cues lane
  recall parameter cues, and animation lanes move any parameter between
  keyframes along curves. Time comes from the timeline's own clock, SMPTE
  timecode or the tempo clock (Ableton Link), with a loop region. Play,
  stop, restart and loop over OSC / REST; REST and MCP can also build
  and edit the whole show (tracks, clips, marks, lanes). Render… writes the
  show (or its loop region) to a movie file frame by frame, with its sound,
  never dropping a frame however heavy the show is. Make proxies + PROXY
  edit heavy shows smoothly from low-res copies. *new*

## Interop

- NDI input and output, including NDI HX sources (H.264 / HEVC) as input. *stable on Linux*
- Video sharing: PipeWire on Linux, Spout on Windows. *stable / built*
- Recording the output with audio, snapshots, and rendering clips with their
  effects, with codec presets. *stable*
- Import of `.avc` compositions. *stable for the test set*

## Interface

- Docking panels: drag any panel elsewhere or pull it into its own window.
  There are seven built-in layouts, and you can save your own. *stable*
- **Three ways of working** (View › Layouts), each with its own panels, View
  switches and colours: **Clip Launcher** (the clip grid first, the
  toolbar on top), **Modular** (the Media Bin first, signals, a control
  panel and the Clock panel instead of the toolbar) and **Hybrid** (the Media
  Bin in front of the grid and the timeline, two preview monitors, signals
  and cues, the toolbar on top). A saved layout can keep your colours
  too (Save Layout As › Keep my colours with it). *new*
- **Clock panel** (View › Panels › Clock): the toolbar's tempo controls,
  big, with the beat in the bar and where the beat comes from (Link, MIDI
  clock, audio tempo or our own). The same mappings work on both. *new*
- A panel's tab bar scrolls to the tab brought to the front, and the mouse
  wheel scrolls tab bars sideways. *new*
- **Preview monitors**: View › Panels › New Preview Monitor adds up to
  seven more. Each picks what it shows at its top: the clip preview (a
  clicked thumbnail), the whole composition, the selected layer (follows the
  selection), or a layer or group as it plays, after its effects, e.g. the layer a Media Bin plays on. On a layer
  or group, the button in the top right corner sets its blend mode (how it
  mixes into the composition), the same setting as in the layer header and
  the Layer / Group panel. The choice is saved with the layout. The
  Composition Monitor is now a preview monitor set to Composition: layouts
  saved with it open that way. *new*
- **More Layer and Group panels**: View › Panels › New Layer Panel / New
  Group Panel add up to seven more of each. A picker at the top of every
  Layer / Group panel shows the selected layer (group), or always the one
  picked there, so several layers can be edited side by side. Saved with
  the layout. *new*
- **Hide what you don't use**: the View menu switches off the toolbar, audio
  controls, dashboards, layer transport and transition, and the crossfader.
- **Sort panel sections**: drag a grey section title in the Clip, Layer,
  Group or Composition panel to another place (a line shows where it
  lands), or right-click it to move it up, down, to the top or bottom, or
  to reset the order. The order is saved with the composition. *new*
- Themes: accent, background, panel and text colours, and a UI scale.
  Preferences › Appearance has a Dark and a Light theme, and saves, loads
  and deletes your own. *new*
- Long labels end in "…" and show their full text on hover.
- **A saved composition reopens as you left it**: folded and open panel
  sections (effects, Transform groups, Video, Audio…), the
  selected clip, layer and group, and the timeline's zoom. *new*

## Platforms and packages

- Linux: portable tarball (Arch / CachyOS) and an AppImage for glibc 2.35 and
  newer. *stable*
- Windows 10 / 11: a portable zip with the FFmpeg DLLs included. *stable*
- macOS: builds from source; CI runs a compile check. *no package yet*
- Portable mode: a `lavmfx-data` folder next to the program, or
  `LAVMFX_HOME`, keeps the settings, compositions, recordings and the log in
  one place. *stable*
