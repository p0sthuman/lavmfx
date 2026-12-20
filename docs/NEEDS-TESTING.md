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
- **In / out points** (Clip › Transport, the handles at the bar's ends):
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
  - A broken formula shows its error and keeps the last good one running.
  - `/composition/signals/<name>` over OSC and REST, and MIDI / key learn
    on a value's slider.
  - Save, reopen, undo / redo.
- **Media Bin** (View › Panels › Media Bin):
  - Drop files from the file manager onto it; drag grid clips in, and bin
    clips onto grid slots, layer headers, page tabs and other bins' tabs.
  - Bins (+, rename, remove) and pages (+, rename, move, remove).
  - Each voice mode with two or three layers ticked under Layers.
  - Quantise 1 Bar with the clock running: a clip waits (amber) until the bar.
  - Preload on: launches start at once.
  - Auto-eject on a clip set to play once.
  - Click a bin clip: it shows in the Clip panel; add an effect and change
    its settings there while it plays.
  - Search, sort, Wall / List, thumbnail size.
  - Folder pages: drop a folder on the bin (or right-click a page › Follow
    a folder…), then add, remove and rename files in it from the file
    manager: the page follows within a few seconds. Also a folder on a USB
    drive that gets unplugged.
  - Trigger: Immediately, Composition and 1 Bar with the clock running.
  - < > ? buttons, also with gaps on the page.
  - Ctrl-click and Shift-click selection; right-click: Duplicate, Remove
    (leaves gaps), Move to page, Show in file manager (on Linux, Windows and
    macOS), Sort page by, Close gap, Close all gaps.
  - Drop a clip or a file on a gap: it fills the gap.
  - Save, reopen, undo / redo of page and clip edits. Opening the panel on a
    new composition doesn't mark it as unsaved.
- **NDI HX sources** (phone camera apps, HX cameras, Screen Capture HX):
  received like any NDI source; check the colours and that 4K HX keeps up.

## Platforms and packages

- **AppImage on other distributions:**
  - Ubuntu 22.04+, Debian 12+, Fedora and others.
  - The build now links the system libudev for game controllers, so check
    that it starts.
- **Windows 10 / 11:**
  - The portable zip on different GPUs: Vulkan and DirectX 12, fullscreen on
    a second display, sound (WASAPI), MIDI and the log file.
- **macOS:**
  - Building from source on Intel and Apple silicon, and reporting what
    fails.
- **Portable mode:** a `lavmfx-data` folder next to the program (or the
  AppImage) keeps everything there, and still works when copied to another
  machine.
- **Big shows:** compositions with many layers and effects, plus NDI and
  PipeWire output: report the fps with `LAVMFX_PROFILE=1`.
