# Known issues and limits

Problems and gaps we know about. If you run into one, a comment on its issue
(or a new issue that links to this page) helps us decide what to fix first.
If you want to work on one, open an issue first so we can agree on the
approach. See [CONTRIBUTING.md](../CONTRIBUTING.md).

## Playback

- **Loop Crossfade during a layer transition:** while a layer transition
  runs, the transition uses the compositor slot, so that clip's loop
  crossfade is skipped.
- **Jumping to a cue point cuts.** There is no crossfade, because the loop
  crossfade only works across the loop point.
- **Decoder name after a fallback:** when the GPU decoder falls back to
  software, the Clip panel's info line still says "cuda". The log has the
  right decoder.
- **Folder and stack clips** don't show in the Preview Monitor.
- **The Media Manager doesn't list or relink the files inside a stack
  clip.**
- **Some DXV3 HQ files** can't be decoded by FFmpeg. Convert them for now.
- **Hardware decoding isn't zero-copy.** Frames go from the GPU to system
  memory and back.
- Not built yet: beat-sliced loops; crossfader modes other than Cut; the
  "relative" play-mode-away option, which acts as Continue for now.

## Mapping

- **Bezier mask feather** grows outward from the outline only; it isn't
  centred on it.
- **A slice uses either its Bezier masks or the key slice below it,** not
  both.
- The Preview Monitor has no slices, so Slice Chase effects there show only
  their "outside" look.
- Slice Chase on a Slice Outline layer sees that pass's own slice list, so
  the step numbers don't match.
- Polygon slices are matched by their input quad in the chase shaders.
- Slice Chase stacks well with colour, distortion and transform effects, but
  not as intended with particle sources and effects.

## Show cues and schedule

- A cue stores parameter values, and the effect chains it changed: not which
  clips play, not each clip slot's own settings, and not animated (driven)
  parameters.
- Bringing back a layer group's own effects with a cue doesn't always work.
- `.ics` import: EXDATE (left-out dates) is not applied; it is noted in the
  entry's name. Monthly and yearly rules, INTERVAL above 1, all-day events
  and changed single occurrences are skipped, each with a reason.

- **Show render:** live inputs (cameras, NDI, shared video) are taken as
  they arrive, so they aren't in step with the rendered time. The second
  decoder of a Loop Crossfade overlap isn't waited for, so its frames can
  be a frame or two off in a render. Output windows show the render while it
  runs.
- **Proxies:** with PROXY on, a clip set to Fit = Original shows at the
  proxy's size, and effects sized in pixels look stronger. Proxies aren't
  deleted by the app; the folder is `<data folder>/proxies`.

## Audio

- The audio effects' 0..1 parameter mapping is our own guess and hasn't been
  checked by ear against other tools.
- Layer and composition FFT are taken before effects.
- Not built yet: audio plugin hosting, level meters, choosing the output
  channel pair, a master output delay, audio in the Preview Monitor,
  group-level FFT, and a waveform on the Clip panel timeline.

## Live control

- Not built yet: ready-made presets for common MIDI
  controllers; OSC learn; Link start / stop sync; OSC 1.1 `//` path
  wildcards.
- REST gaps: thumbnails, and adding, moving or removing effects, layers,
  columns and decks over REST. The MCP server can do some of these through
  its own endpoints.
- **MIDI clock out** sends Start but no song position. While the app follows
  a MIDI clock, TAP doesn't move the beat (RESYNC does).
- **Timecode out** is MTC and LTC only (no OSC or Art-Net), and never runs
  backwards.
- **Senders** send signals and range parameters, not switches, lists or
  colour parameters.
- **MIDI port names on Linux** carry a number that can change after
  replugging, so a sender or feedback output can lose its device.
- **Snap marks:** knobs, grid faders and control-panel sliders don't stop at
  them.
- USB button decks (HID) aren't supported yet: we haven't picked a HID
  library under a compatible licence.

## Signals, control panels and mixers

- **Renaming changes the address** of a signal, panel, control or mixer, so
  MIDI, OSC and other mappings made before still point at the old name.
  Formulas don't follow a rename either.
- **Parameters read a signal as 0..1 of their range.** A value signal set to
  0..10 is meant for formulas; bound straight to a parameter it stops at the
  parameter's maximum from 1 up.
- Mixer curves are picked from a list, not drawn.
- **OSC Query panel:** parameters with several values at once can't be made
  into a control, and controls don't follow changes made in the other app.
- **Extra Layer and Group panels** are pinned by position: after moving or
  deleting layers a panel can show another one.

## Effects and ISF

- ISF: transitions, extra image inputs, the audio waveform input, events as
  one-frame pulses and auto-reload on file change aren't supported.
- Some ISF shaders need a private include library from another app, so they
  don't load.
- FFGL: plugin names are cut to FFGL's 16 characters; text and file
  parameters, mixers, thumbnails and macOS aren't supported; frames go
  through the CPU between OpenGL and Vulkan.

## Video I/O

- NDI: no audio; no per-layer or per-screen outputs; no NDI groups or extra
  IPs; no HX sending.
- Spout (Windows) passes frames through system memory, not GPU to GPU, and
  sender names outside ASCII may not match in other apps.
- Syphon (macOS) isn't built.
- Capture: only the device's default resolution and format can be used; the
  DirectShow and AVFoundation paths haven't been tested.
- Recording: there's no DXV 3 encoder, and you can't record a single layer
  or screen. Renders leave out audio, clip speed and direction, and animated
  parameters.
- Capture cards from other vendors aren't supported.

## DMX

- No sACN input (Art-Net input only), no ArtSync, and no list of the Art-Net
  nodes found on the network.
- Fixtures can't be copied and pasted, snapped or rotated on the canvas.
- Each pixel samples one point, not the average of an area. Several pixel
  blocks in one fixture all sample the same input area.
- A pixel row can straddle two universes.

## Interface

- Panels pulled out of the main window are egui windows, not separate OS
  windows.
- Undo on very large compositions can block for 0.2–0.5 s.

## Platforms

- **Windows:** packages aren't code-signed. The DirectX 12 backend compiles
  the shaders slowly at every start (a minute or two); Vulkan is the default.
  FFGL plugins on Windows haven't been tried by hand.
- **Linux:** with all screens off (DPMS), the app slows
  to about 16 fps until the screens wake.
- **macOS:** no package, only a CI compile check.
- CI's Windows machine has no GPU, so render tests run only on Linux CI and
  on real machines.

## Updates

- **0.3.3 and 0.3.4 can't install updates.** They reject every release
  signature with "update key not usable: This signature algorithm is not
  supported": the release key is an SLH-DSA key (minisign 2's default), and
  their verifier only knows Ed25519. They still show "Update available";
  install the next version by hand once, and later updates install from the
  app.
- **AppImage managers keep showing the old version.** The in-app update
  replaces the AppImage file in place (same path, same name; it works, tried
  from 0.3.5 to 0.3.6). A manager that installed it, such as Shelly, Gear
  Lever or AppImageLauncher, keeps its own record and file name, so it still
  lists the version it installed and may offer the same update again.
  Harmless; to keep the manager in step, update through the manager instead.
