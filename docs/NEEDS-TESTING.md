# Needs testing

These features are built, and their logic is covered by automated tests,
but they haven't been tried by enough people, or on real hardware.

You can help by picking one, trying it and reporting what happened in an
issue. Please include:

- your system and GPU;
- the LAVMFX version (the release name, or the first line of the log);
- what you did, what you expected, and what happened.

A short screen recording helps a lot for anything visual.

When a check needs sound, start at a low volume.

## Hardware we don't have

- **Game controllers:**
  - Mappings are kept with the app, not the composition: open another
    composition and they still work there.
  - Scroll the clip grid down, then use the buttons in the Edit Gamepad
    window: they react, also where grid slots lie under the window.
  - Please try different pads, on Linux and Windows.
- **MIDI controllers:**
  - Learn on clip slots, column headers, cue buttons and the Parameter Cues
    panel's GO and Back.
  - Learn with Ableton Link running next to another Link app.
- **DMX / Art-Net:**
  - Real nodes and LED fixtures on a lumiverse.
  - Target IP, net, subnet and universe.
  - Art-Net input from a lighting desk.
  - sACN output to a receiver.
- **SMPTE timecode:**
  - LTC into the audio input and MTC over MIDI.
  - Clips following the timecode.
  - Autopilot moving on under timecode.
- **Multi-channel audio inputs:**
  - The per-channel FFT strips in the External FFT panel.
  - A drive set to "Ch 2" following only that channel.
- **Capture devices:** webcams and capture cards on Linux (V4L2 / PipeWire),
  Windows (DirectShow) and macOS.

- **Helios laser DAC:** live outlines on a real laser (Advanced Output ›
  Lasers): drawing follows slice edits, BLACKOUT and unticking go dark,
  unplug / replug recovers. Linux: install `packaging/60-lavmfx-helios.rules`.

## Networks and other apps

- **OSC Query:**
  - Point an OSC Query client at port 8080: it should list the layers, clips,
    effects and parameters, and moving one should move the app.
  - Turn on Preferences › Webserver › Announce: clients should find "LAVMFX"
    by themselves. On Windows, check that the firewall lets mDNS (UDP 5353)
    through.
- **OSC wildcards:**
  - `/composition/layers/*/video/opacity 0.3` sets every layer at once, and
    one undo restores them.
  - `{1,3}` and `[1-2]` patterns hit only the matching layers or columns.
- **NDI:**
  - Receiving from other senders, including HX2 / HX3 sources.
  - Sending into other apps.
  - Both on Windows.
- **Video sharing:**
  - PipeWire output into screen-capture and streaming apps on Linux.
  - Spout in and out on Windows, at 1080p and 4K: check the cost.
- **FFGL plugins:** real third-party plugins on Linux and Windows. None have
  run yet beyond the SDK samples.
- **The tablet layout** (`remote/lavmfx-control.json` in Open Stage
  Control): grid sync, mixer, dashboards and the Chase tab.
- **MCP:** an AI client using `lavmfx-mcp` from a packaged build (AppImage
  `--mcp`, the Windows zip). The tools `cue` and `show_cue` are new.

## New features to try

- **Compact Clip panel:** the faders, timeline and rows with video, audio,
  generator, folder and Media Bin clips, in wide and narrow panels.
- **Random play mode** (Clip panel › Play mode › Random): Interval, Distance
  and Random, on Timeline and BPM Sync clips, with long-GOP files (H.264)
  as well as HAP.
- **Composition speed above 100 %:** 4K and long-GOP clips at 500–1000 %, and
  shows saved with an older version (their speed should be as before).

- **Folder and stack clips:**
  - Drop a folder on a slot: files play in natural name order with no black
    gap. New files join within a few seconds, and deleting the playing file
    doesn't stop it.
  - The Prev / Next buttons in the Clip panel (Folder and Stack sections)
    skip to the previous or next file at once, while the clip plays.
  - In a stack clip, reorder and remove files while it plays. Removing the
    playing file should switch straight to the file that followed it, and the
    rest of the list should still play in its new order.
- **Cue points:**
  - Add, jump to, rename and move cue points.
  - Jump while the clip plays backward or is paused.
  - On a clip that isn't playing, a jump starts it at that cue.
- **In / out points** (Clip panel, the handles at the timeline's ends and the
  buttons beside it, which set them at the playhead):
  - Drag both in while the clip plays: Loop, Bounce, Play Once, Random and
    backward play stay between them; the sound follows.
  - BPM Sync: the trimmed part fills the beats.
  - Save, reopen, undo; double-click a handle to reset it.
  - Loop Crossfade on a trimmed clip loops without the crossfade.
- **Live fixture channels** (Advanced Output › DMX fixture › Live Channels):
  with a real fixture that has plain channels (dimmer, strobe, pan / tilt),
  move them from the sliders, a timeline lane and a parameter cue, and check
  the fixture follows smoothly.
- **3D object mapping** (Advanced Output › slice › 3D Object):
  - Load OBJ files exported from different modelling apps (with and without
    texture coordinates, triangles and polygons, big meshes) and report any
    that don't load or look wrong.
  - Try it on a real object with a projector: line the picture up with the
    Object and Projector rows, then calibrate it with Pick on canvas (6 or
    more points spread over the object) and report the error it shows.
- **Wheel on horizontal scroll bars:** the wheel on the bottom scroll bar of
  the clip grid or a panel scrolls sideways, now twice as far per notch. Is
  the speed right?
- **Slice Chase › Cycle:** save three or more sequences, turn Cycle on
  in a chase effect and drive Cycle Pos (P menu ›
  Timeline over 16 beats, or BPM / Beat / FFT): the effect steps through
  the sequences. Older compositions open with the two new parameters off.
- **Show timeline** (View › Panels › Timeline):
  - Build a show of a few minutes from files, grid clips and generators on
    two or three tracks, with fades and overlaps; save, reopen and play it.
  - Drop files from your file manager onto a track, and drag grid clips
    onto it.
  - Drag one grid clip, then several selected ones, from the clip grid onto
    a track and onto the "new track" row under the tracks, also with the
    grid scrolled so its lower layers sit behind the timeline panel.
  - Select a timeline clip and press + Lane: the list shows only that
    clip's parameters (a grid clip's own, a file clip's layer); "This clip"
    off shows all. Long lists scroll.
  - Try SMPTE timecode and Ableton Link as the time source. Also Art-Net
    timecode from a lighting desk or media server (SMPTE 1 › Art-Net
    Timecode).
  - Animation lanes on different kinds of parameters: opacity, effect
    values, switches and choices.
  - Render… a show of a few minutes with heavy files (4K, long-GOP H.264)
    and several layers: no frame jumps, and the sound stays in sync to the
    end. Try it with the loop region on.
  - Make proxies for a show with 4K files, edit with PROXY on (scrubbing
    and cuts stay smooth), then Render…: the file is full resolution.
  - Ask an AI assistant (MCP) to build a short show on the timeline and
    play it; the panel shows its edits, and Ctrl+Z undoes them.
- **Parameter cues:**
  - Record a cue that changes an effect's values (REC), bypass that effect
    by hand, then recall the cue: the effect comes back on. The same for
    clip effects and audio effects.
  - Record with REC, then press GO with a fade. On a big composition (1000+
    clips) the frame rate should hold while REC is armed and during the fade.
  - Ctrl+Z undoes a whole recall in one step.
  - Base look restores many changes at once. It no longer stores render
    sizes (composition, group and layer width / height).
  - Next and Back step through the list.
  - AUTO recalls the cues by itself every few bars, on the downbeat: try In
    order (back to the first after the last), Reverse (back to the last
    before the first) and Random (never the same cue twice in a row), and
    change the number of bars while it runs.
  - Hit RESYNC while AUTO runs: "next in" starts again from the full
    number of bars and the cues keep coming on that new grid.
  - `/composition/cuelist/go` and `/composition/cuelist/auto` work over OSC
    and REST, and AUTO can be learnt to a MIDI pad.
  - The cue list survives save and reopen.
- **Beat detection:**
  - The "Beat" drive should pulse on kicks and claps, with no false beats in
    a quiet room.
  - The detected tempo should be right for 4-on-the-floor tracks (128, not 64
    or 256).
  - The "On beat" autopilot option.
- **BPM Rate drive:** a parameter follows tempo changes between Min and Max
  BPM.
- **Schedule:**
  - An entry a minute from now fires on time.
  - Weekdays and "Next: …" are right.
  - Behaviour across a daylight-saving change.
  - `.ics` import from your calendar app, with weekly repeats, UNTIL and
    COUNT.
- **Bezier masks:** check the result on a real projector.
- **Image formats:** EXR and HDR photos should look the way they do in an
  image viewer. Also try TGA, PSD, DDS and QOI files from different tools.
- **Audio effects:** each of the six, on clip, layer, group and composition
  audio. Listen for clicks while you change values.
- **Layer transitions into generators and effect clips:** with a
  transition duration set, switching from a video to a generator (or an
  effect clip) now fades the video out under it instead of cutting. Try
  the different transition blend modes.
- **ILDA laser export:** open an exported `.ild` in laser software, or play
  it on a laser: outlines in the right place, sharp corners, no lines between
  shapes.
- **Slice Chase:**
  - Every rule, the hand-made sequences and all six effects on a real slice
    wall.
  - Stepping on FFT hits, on the beat and by MIDI.

- **Signals** (View › Panels › Signals):
  - Add a Value and a Formula that reads it (e.g. `fader * 0.5`); the
    meters follow the slider.
  - Drag a signal by its ≡ handle onto a parameter row: the parameter
    follows it. Try two signals on one parameter with each Combine mode,
    and the … transform (invert, range, steps, smoothing).
  - Limit a signal: Min and Max on its row (in the parameter's units), or
    the two handles on top of the slider (drag, or click to type).
  - Give a value its own Min and Max in the Signal Editor: its slider, a
    MIDI fader and OSC then move between those two.
  - A broken formula shows its error and keeps the last good one running.
  - `/composition/signals/<name>` over OSC and REST, and MIDI / key learn
    on a value's slider.
  - Save, reopen, undo / redo.
- **Step sequencer** (Signals › + Add › Sequencer):
  - Draw number bars, switch bool steps, step through index choices, pick
    colours; each track drives a parameter it's dropped on, on the beat.
  - Click step numbers to skip steps; try every direction, Seconds,
    Position (bind a signal to it) and Manual with a learned MIDI pad on
    Next.
  - Right-click an effect's colour (e.g. Colorize) › Follow a colour track:
    the colour changes with the steps; picking a colour by hand wins until
    the next step.
  - Save, reopen, undo / redo.
- **Gesture looper** (Signals › + Add › Gesture Looper, or a parameter's
  cogwheel › Loop this parameter):
  - Learn a MIDI fader onto the looper's Input, press Rec, move the fader
    for a bar or two, press Rec again: the loop plays from the bar line and
    a parameter bound to the looper follows it.
  - Loop this parameter on a layer's Master or an effect parameter: record
    a move by hand, then it plays back by itself; during Overdub, grab the
    parameter and change one part of the loop.
  - Replace, Once, Stop; Bars 1 / 2 / 4 (recording ends by itself) and
    Quantise Beat / Off; learn MIDI pads onto Rec / Play / Overdub / Stop.
  - Save, reopen (the take is kept), undo / redo a take.
- **Control panels** (View › Panels › Control Panel):
  - Build a panel with every kind of control; move, resize, duplicate and
    remove them; bind them to parameters; save, reopen, undo / redo.
  - Export a panel and import it into another composition.
  - Multi Toggle and Multi Select: change the count and the labels. In a
    multi select only one stays on, also when a pad or OSC turns it on.
  - Multi Select › Select layers: a press selects the layer; selecting a
    layer in the grid lights its button, and a mapped pad's LED.
  - Hold a button with a MIDI pad, a DMX channel, a gamepad button and a key:
    on while held, off on release.
  - The web page on a real phone and tablet (iOS and Android): two fingers at
    once, turning the device, locking the screen while a button is held.
  - An OSC Query app lists the controls under `/composition/signals/<panel>`.
- **Mixer** (View › Panels › Mixer): fades between two layers and between two
  groups, picture and sound; each curve; Cut, Fade and Auto-fade while clips
  launch.
- **MIDI clock** (Preferences › MIDI) with real gear or a DAW: following its
  tempo and Start, and running it from LAVMFX for a few minutes without
  drifting apart.
- **Timecode out** (SMPTE panel): MTC and LTC into another app or a lighting
  desk, also while the show timeline stops, jumps and loops.
- **Soft takeover:** with a MIDI fader away from the value, try Pickup and
  Fade; nothing should jump.
- **Senders:** a slider and an LFO as OSC, a MIDI CC and a DMX channel to a
  real receiver.
- **Low / Mid / High tracks** (External FFT panel): drag them while music
  plays; parameters set to L, M or H follow. Compare Smooth with Fall.
- **Color LUT effect:** `.cube` files exported by different grading apps; the
  picture should match a still graded with the same table in that app.
- **OSC Query panel** (View › Panels › OSC Query) with real apps: they show up
  under Apps, the tree is complete, made controls move the parameter over its
  whole range, buttons, switches and colours too.
- **Drop a signal on any control:** faders and buttons in the grid, clips,
  columns, decks, toolbar, cue list, timeline and effect switches; right-click
  to unlink; save, reopen, undo / redo.
- **Media Bin** (View › Panels › Media Bin; passed on Linux 2026-12-20):
  - On Windows and macOS: right-click a clip › Show in file manager selects
    the file; dropping files and folders from the file manager.
  - A MIDI pad controller: learn pads to bin slots (Ctrl+M, click a clip),
    to < > ? and to page tabs. The pad LEDs light while their clip plays and
    follow when the page changes; a removed clip's pad goes dark.
  - A MIDI fader learnt to the free space of the clip wall
    (`/composition/bins/1/clip`): sweeping plays each slot once; one learnt
    to the free space of the page tabs row flips pages.
  - An OSC app (TouchOSC or similar) reading the OSC Query tree: the bin
    commands are listed under `/composition/bins/1`.
- **NDI HX sources** (phone camera apps, HX cameras, Screen Capture HX):
  received like any NDI source; check the colours and that 4K HX keeps up.

## Platforms and packages

- **AppImage on other distributions:**
  - Ubuntu 22.04+, Debian 12+, Fedora and others.
  - The build now links the system libudev for game controllers, so check
    that it starts.
- **Windows 10 / 11:**
  - The portable zip on AMD and Intel GPUs: Vulkan and DirectX 12, fullscreen
    on a second display, sound (WASAPI), MIDI and the log file. On an NVIDIA
    laptop (Windows 11, 2026-12-21) `tools/mcp-check.py` passes with both;
    DirectX 12 took 78 to 107 s to start.
- **macOS:**
  - Building from source on Intel and Apple silicon, and reporting what
    fails.
- **Portable mode:** a `lavmfx-data` folder next to the program (or the
  AppImage) keeps everything there, and still works when copied to another
  machine.
- **Big shows:** compositions with many layers and effects, plus NDI and
  PipeWire output: report the fps with `LAVMFX_PROFILE=1`.
