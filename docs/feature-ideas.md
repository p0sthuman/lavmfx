# Feature ideas (2026-12-05)

Ideas collected by comparing LAVMFX with the public feature lists of other
VJ / mapping apps (MadMapper, Resolume Avenue / Arena, twozero TIMELINE) and with feature
requests users posted on the Resolume forum. Ideas only, written in our own
words: no text, assets or presets from those products.

The forum refuses automated readers, so the threads were read through
search-engine summaries (first posts, some replies). 12 of the 22 threads on
the list were found; 29215, 21518, 28432, 34498, 34585, 34594, 34606, 34619,
34653, 34657 and 33584 weren't indexed yet: read those by hand.

Size: S = a day or less, M = a few days, L = a milestone.

## Ranked shortlist

| # | Idea | Have it? | Size | Where it came from |
|---|---|---|---|---|
| 1 | **Folder clip**: drop a folder of images or videos, it plays as one clip stepping through the files (images every N beats); optional *watch folder* that picks up new files while running | no (single stills since 2026-12-05) | M | MadMapper image-folder player; forum t=22159 (users script the REST API to play a folder, ask for daily-changing images) |
| 2 | **Seamless loop play mode**: crossfade the last N frames of a clip into its first N, for clips that don't loop cleanly | no | M | forum t=13695 (requested since 2016, still open) |
| 3 | **Per-channel FFT**: several FFT inputs at once (one per input channel or stem), each usable as a drive source | partial (one input / channel choice in External FFT) | M | forum t=19512 |
| 4 | **BPM Rate drive**: a parameter follows the tempo value itself (e.g. 20–500 BPM → 0–100 %), not the beat phase | no | S | forum t=28760 |
| 5 | **Cues / macros**: record changes to parameters into a slot, recall them with one button (MIDI / OSC), with a timed, animated transition and a "base look" to return to | no | L | MadMapper cues; forum t=26269 (macro recording) |
| 6 | **Show timeline** (arrangement view beside the clip grid): video, audio, image and source clips plus *parameter-animation clips* (keyframes) on tracks over time; trim, speed, fades, time-warp; proxies for heavy files; render / record the whole show; driven by its own transport, SMPTE or Link; every action reachable from REST / MCP so an agent can build a show | partial (clip grid, SMPTE transport, recording, MCP; no time arrangement or keyframes) | L | twozero TIMELINE for TouchDesigner (2026); MadMapper animated timelines |
| 7 | **More image formats**: TGA, EXR, HDR, PSD, SGI through FFmpeg's decoders (the bundled BtbN build has them) | partial (PNG/JPEG/BMP/GIF/TIFF/WebP) | S | MadMapper format list |
| 8 | **Cue points**: several per clip, MIDI-mappable set / jump, transitions between them, cue points per layer | no | M | forum t=22102 |
| 9 | **SVG / vector import as slices or masks** (paths → polygon slices, input masks) | no | M | MadMapper SVG lines; forum t=23716 (users try to bring Illustrator paths in) |
| 10 | **Beat detection** on the FFT input, as a drive source and an autopilot trigger | partial (3-band FFT, tap / Link tempo) | M | MadMapper; old forum request for line-in beat detection |
| 11 | **OSC wildcards** (`*`, `[1-4]`) in incoming addresses, and **OSC Query** so controllers discover our addresses | no | M | MadMapper OSC Query; forum "New Features" list |
| 12 | **Laser output** (ILDA / Helios DAC) from slices or line sources | no | L | MadMapper ILDA; forum t=29592 |
| 13 | **Bezier masks and bezier mesh warp** per slice, with feather | partial (polygon slices, Pen, warping) | M | MadMapper |
| 14 | **Game controller and Stream Deck input** as learn targets | no | M | MadMapper (check crate licences: `gilrs` is MIT / Apache-2.0) |
| 15 | **Scheduled playback** (compositions / columns at set times, ICS calendar) | no | M | MadMapper |
| 16 | **Autopilot under SMPTE timecode**; "stackable" clips (several clips in one slot played in turn) | no | M | forum "New Features" list; t=22102 |
| 17 | **Audio plugin hosting** (VST3 / CLAP / LV2 on layer audio) | no (in backlog) | L | Arena product page |
| 18 | **NDI HX3** (compressed NDI: a tenth of the bandwidth, for 4K / 8K back-to-back sets) | no (full-bandwidth NDI only) | L | forum t=31548; needs the NDI Advanced SDK: check licence terms first |
| 19 | **Capture cards** (Blackmagic / AJA) | no | L | Arena page, MadMapper; needs vendor SDKs: check licences |
| 20 | **3D object mapping** (OBJ surfaces, camera calibration) | no | L | MadMapper |

Small UX requests seen in passing (forum index): map menu commands to
shortcuts / MIDI; right-click a layer router → jump to its source; "Relocate
media…" to point all missing files at a new top folder; foldable layers.

## Already in LAVMFX (worth saying in posts)

- **Runs natively on Linux** — forum t=24807 ("Linux support", 16 posts,
  2024–2026) has users running Arena through Wine / Bottles because there's
  no Linux version.
- Clip grid with BPM sync, forward / back / scratch playback, effects and
  generators, ISF shaders, FFGL plugins, NDI in / out, Spout / PipeWire
  sharing, MIDI / OSC / REST control, Ableton Link, DMX (Art-Net / sACN) with
  a fixture library, soft-edge blending, slices and warping, recording, HAP,
  audio clips and effects, 3-band FFT, parameter animation, still images with
  beat-timed autopilot.
