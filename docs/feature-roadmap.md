# Feature roadmap (2026-12-05)

Every idea from the feature-ideas notes (kept private), cut into **steps that fit one agent
session** each (about one context window: read the step, the files it
names, build, test, check). Steps run in order; a step only starts when the
ones it depends on are merged.

## Session protocol (every step)

1. Read this file's step and only the files it names; grep for the rest.
2. Branch `feat/<step-id>-<name>` off `main`.
3. Build it with tests for the logic (model, parsing, DSP, undo). New
   fields `#[serde(default)]`; every composition change goes through history;
   REST / OSC follow the existing address shape.
4. `tools/check.sh`; report its summary as is.
5. UI: `LAVMFX_SCREENSHOT` shot (scratch `LAVMFX_HOME`, null sink).
6. Add the user's manual checks to STATUS.md › Manual checks; tick the step
   here (`[x]` + date + branch); note anything left over under the step.
7. Commit on the step branch, merge `--no-ff` into local `main` (never push),
   and go on with the next step (autonomous mode, user's call 2026-12-06; the
   manual checks are done together at the end).

If a step grows past one session: finish a working, tested part, write what's
left as a new sub-step here, and stop.

**Gate** = a decision the user makes before the step starts (licence, SDK,
hardware). Ask, record the answer under the step, then go.

## Step 0 — land the notes round
- [ ] User runs the 4 checks in STATUS.md (deferred by the user 2026-12-05: committed locally as `75b39e9`, later steps branch from it) (stills, autopilot, FFT panel, Dot Screen); commit + merge branch `notes-round`.

## Phase 1 — small, self-contained (1 session each)

### 1. BPM Rate drive
- [x] (2026-12-05, `feat/01-bpm-rate-drive`) New `drive::Source::BpmRate` (`crates/core/src/drive.rs`, `Source::ALL`): value = (tempo − Min BPM) / (Max BPM − Min BPM), Min / Max params (defaults 20 / 500, `serde(default)`). Menu entry comes from `Source::ALL`. Tests: mapping, clamping, tempo change.

### 2. More image formats
- [x] (2026-12-05, `feat/02-image-formats`; also `qoi`, `ppm / pgm / pbm / pam / pfm`; float images get the sRGB curve after clamping, since they hold linear light; PSD / DDS have no FFmpeg encoder, so their tests build tiny files by hand) Add `tga, exr, hdr, psd, sgi, pnm, dds` to `IMAGE_EXTENSIONS` (`crates/media/src/lib.rs`) where FFmpeg decodes them; float formats (EXR / HDR) convert to RGBA8 with clamping in `ffmpeg.rs`. Test: generate each with the ffmpeg CLI (skip when an encoder is missing), probe `is_still`, decode one frame.

### 3. OSC address wildcards
- [x] (2026-12-05, `feat/03-osc-wildcards`; `control/pattern.rs` expands a pattern to concrete addresses, the app sends each through `control()`; list numbers expand from counts, only wildcards below them walk the owner's JSON; queries with a pattern answer for every match; not done: OSC 1.1 `//` path wildcard) OSC 1.0 pattern matching (`*`, `?`, `[a-z]`, `[!…]`, `{a,b}`) for incoming messages in `crates/io/src/osc.rs` / the dispatch in `crates/core/src/control.rs`; one message can hit many targets (one undo step). Tests: pattern cases, fan-out to layers 1–4.

### 4. Autopilot under SMPTE
- [x] (2026-12-05, `feat/04-autopilot-smpte`; `Playback::count_played`: under SMPTE `played` grows by how far the timecode moved per tick, either direction; steps over 1 s are relocates and don't count; dropouts count nothing) Autopilot counts SMPTE-driven clips too (`played` doesn't advance under SMPTE today: `lavmfx/src/playback.rs` `tick`; `app/live.rs` `tick_autopilot`). Test the counter with `smpte_time` steps.

## Phase 2 — medium (1–2 sessions each)

### 5. Seamless loop play mode
- [x] (2026-12-05, `feat/05a-loop-crossfade`; mode is option 6 of `PLAY_MODES`, so REST indices stay put; `crossfade` (seconds of file time, default 1, max 60, capped at half the file) is an optional param added by `Transport::ensure_crossfade` when the mode is chosen; the first lap plays `0..dur`, later laps `xf..dur`; `Playhead::crossfade_head` gives the second decoder's position + mix while in the overlap (backward: the first `xf` s fade into the end); the wrap returns `Motion::Seek` until 5b swaps decoders; SMPTE follows the same laps; `follow` now takes `&TransportSettings`) 5a Core: new play mode "Loop Crossfade" + `crossfade` length param (`crates/core/src/transport.rs` `PlayMode`, `defaults.rs` play-mode list, `serde(default)`); playhead math for the overlap window. Tests.
- [x] (2026-12-05, `feat/05b-loop-crossfade-playback`; `Playback` opens a second decoder on the same file in the background (layer playback only, not the Preview Monitor), keeps it seeked to the next lap's start and swaps it in at the wrap, no seek; backward it seeks per frame; frames go to the compositor's outgoing slot, mixed as an Alpha transition with the clip's own effects; a real layer transition takes the slot first (no crossfade meanwhile); audio gets a second voice whose key alternates by lap, so it carries on after the wrap; Crossfade row under Duration; autopilot `due_with_overlap`) 5b Playback: a second `Player` on the same file decodes the clip start during the tail (`lavmfx/src/playback.rs`); mix the two frames by the overlap phase in the layer upload path; UI in the Clip panel's Transport section.
  - From 5a: pre-seek the second player to the overlap start (`crossfade_head`) before the playhead reaches it; at the wrap (playhead `lap` grows) swap it in as the main player instead of seeking. Crossfade length slider (`crossfade` param, Seconds) under Play mode, only for Loop Crossfade. Autopilot `due_secs` counts Loops × file length; in this mode a lap after the first is `dur − xf`.

### 6. Folder clip
- [x] (2026-12-06, `feat/06a-folder-clip-model`; `core/src/folder.rs`: `scan` (files directly in the folder, no hidden ones, filter passed in), `sort` (natural name order, date, seeded shuffle), `item_secs`, `Playlist` (advance, reshuffle per pass without repeating a file across the seam, `refresh` for watch folder); `ClipSource::Folder(path)` + `Clip::load_folder` / `FOLDER/` prefix; params Order, Image Beats in `sourceparams`; grid badge "FOLDER") 6a Model + scan: new clip source "Folder" (`crates/core/src/sources.rs`): folder path, order (name / random / date), step every N beats (images) or at each file's end (videos); scan with the media extension lists. Tests: ordering, filtering.
- [x] (2026-12-06, `feat/06b-folder-clip-playback`; `playback.rs` `FolderPlay`: background scan every 2 s (watch folder), the next item opens 0.75 s before the current one ends and takes over at its end; images last Image Beats at the tempo, videos play to their end at clip speed; files that fail to open are skipped; audio follows the current file; autopilot Loops counts passes through the folder; folder dropped on a slot or given on the command line → Folder clip; Clip panel Folder section (path, item n / m, Order, Image Beats)) 6b Playback: swap the player per item (`playback.rs`), reuse still / video timing; *watch folder* by polling every 2 s (no new crate); drop a folder on a slot → Folder clip (`app.rs` `put_file`).

### 7. Per-channel FFT
- [x] (2026-12-06, `feat/07a-per-channel-fft`; `analyzer::ChannelAnalyzers`: the mixed analyser as before plus one per input channel (up to 8), same gain / noise reduction; the input tap publishes them as `InputTap::channel_spectra`) 7a Audio: analyse each input channel separately (`crates/audio/src/analyzer.rs`), keep the mixed spectrum as today. Tests with a two-channel synthetic signal.
- [x] (2026-12-06, `feat/07b-fft-channel-drive`; `FftBand::channel` (0 = All, serde default, not written when All), `DriveFrame` / `Inputs::external_channels`; Channel menu beside L · M · H on External FFT drives; numbered channel strips in the External FFT panel when the input has 2+ channels) 7b Drive + UI: External FFT drive gets a Channel param (All / 1 / 2 / …) (`crates/core/src/fft.rs`, `drive.rs`); External FFT panel shows one strip per channel (`app/toolbar.rs`).

### 8. Beat detection
- [x] (2026-12-06, `feat/08a-beat-detection`; `audio::beat::BeatDetector` runs inside the mixed `Analyzer` on every hop: flux on the log spectrum, threshold max(mean + 2σ, 2.5 × mean, 0.02) over 0.5 s, peak picking, 100 ms gap; tempo 70–200 BPM from the envelope's autocorrelation (4-period comb, fastest peak within 80 % of the best, confidence ≥ 0.3); `InputTap::beat` (`SharedBeat`) publishes onsets / tempo / confidence. Click tracks read 90.00 / 128.03 / 173.86 BPM) 8a DSP: onset detection (spectral flux + adaptive threshold) on the FFT input (`crates/audio/src/analyzer.rs`), beat pulses + an estimated tempo. Tests with a synthetic click track at 90 / 128 / 174 BPM.
- [x] (2026-12-06, `feat/08b-beat-use`; drive source "Beat" (pulse to To, falls at the Fall knob's rate); layer autopilot `onbeat` (`BoolParam`, absent = off): a due change waits for the next detected beat, at most until 4 beats after the bar; toolbar AUTO = Preferences `audio.follow_tempo`: the tempo follows the detected one in ≥ 0.5 BPM steps) 8b Use: `drive::Source::Beat` (pulse / decay), layer autopilot option "On beat" (`crates/core/src/autopilot.rs`, `app/live.rs`), optional "follow detected tempo" in the BPM toolbar.

### 9. Cue points
- [x] (2026-12-06, `feat/09a-cue-points`; `core::cues` (`Cue { time, name }`, sorted, add / set / prev / next), `Clip::cues` (serde default, not written when empty); numbered ticks on the Clip panel timeline, Cues row with ◀ ▶ + Cue and per-cue buttons (right-click: rename / move / delete); undo via the history snapshot; `LAVMFX_SCREENSHOT_CUES` hook) 9a Model + UI: per-clip cue list (time, name; `serde(default)`) on `Clip`; markers on the Clip panel's transport bar; set / jump buttons; history. Tests.
- [x] (2026-12-06, `feat/09b-cue-control`; control actions `…/clips/{c}/cues/{n}/jump`, `…/cues/next|prev`, `…/cues/{n}/set`, `…/cues/add`, also on `/layers/{l}/cues/…` = the layer's playing clip; a jump on a clip that isn't playing starts it and seeks once it plays; learn targets on the Clip panel's cue buttons; MCP tool `cue`. The crossfade on jump is in the Deferred backlog) 9b Control: MIDI learn / OSC / REST set and jump (`crates/core/src/control.rs`, `app/agent_api.rs` + MCP tool); optional crossfade when jumping (reuses 5b's mixer if merged).

### 10. SVG import as slices / masks
- [x] Gate: `usvg` approved (2026-12-06).
- [x] (2026-12-06, `feat/10-svg-import`; `lavmfx_project::svg::import_svg` (usvg 0.50 without text / fonts: transforms applied, curves flattened to 1/2000 of the drawing, every closed subpath a polygon, fitted with aspect) + `largest`; Advanced Output › + › SVG › Slices… / Masks…, Input Mask › SVG…) Parse SVG paths, flatten curves, make polygon slices or input masks (`crates/project/src/screens.rs`, `app/screens_ui.rs` import button). Tests: square / circle / compound path → polygon points.

### 11. Bezier masks and mesh warp
- [x] (2026-12-06, `feat/11a-bezier-masks`; `core::bezier_mask` (`BezierMask` anchors + handles, Add / Subtract, feather; `feather_mesh` = triangulated shape at coverage 1 + outward ring to 0), `Slice::bezier_masks`; render `ScreenOp::MaskKey` draws coverage into the key texture (max / min blending), the slice reads it as alpha; Input tab › Bezier Masks rows + canvas editing of anchors / handles) 11a Bezier masks per slice (several, feather) (`crates/render/src/slices.rs`, `screens_ui`). Render test via `test_gpu::gpu()`.
- [x] (2026-12-06, `feat/11b-bezier-warp`; `PointMode::Handles` + `Warp::handles` (per point a row / column handle, mirrored; bicubic Bezier patch per cell, zero twist), started from the Catmull-Rom tangents so the shape doesn't jump; `Warp::reset`; Edit Points shows and drags the picked points' handles (`Grab::WarpHandle`); grid sizes up to 32 × 32 as before) 11b Bezier mesh warp (any grid size, curved handles) on output slices.

### 12. Stackable clips
- [x] (2026-12-06, `feat/12-stack-clips`; `ClipSource::Stack(Vec<String>)`, `Clip::load_stack` / `stack_files(_mut)`, Order List / Random (`folder::STACK_ORDERS`, `Order::List`), played by the folder clip code (`FolderSrc::Files`, list changes picked up each tick); autopilot Loops counts passes through the list as for folders; Clip panel › Stack (↑ ↓ ×, Add files…), Make stack on file clips, files dropped on a stack slot join it; hook `LAVMFX_SCREENSHOT_STACK`) Several media in one slot played in turn (a playlist clip; can share 6's playback code). Model + autopilot pass rules + UI.

### 13. Scheduled playback
- [x] (2026-12-06, `feat/13a-schedule`; `crates/core/src/schedule.rs`: `Entry` (time, weekdays, action Open / Column / Stop), `next_due` / `due` on `jiff` (already in the build via env_logger; adds only its Windows tz database crates, Unlicense OR MIT): a time skipped by the spring jump fires an hour later, a doubled time fires once, entries missed by over 60 s (sleep) are skipped, nothing due before start fires; `Checker` re-reads the system zone every 10 min; app `app/schedule.rs` runs them once a second and logs; Preferences › Schedule page; hook `LAVMFX_SCREENSHOT_PREFS=schedule`) 13a Schedule list (time / weekday → open composition, trigger column, stop) in Preferences; checked once a second; log what fired. Tests: next-due computation, DST.
- [x] (2026-12-06, `feat/13b-ics-import`; `crates/core/src/ics.rs`: unfolding, params, escapes; DTSTART in UTC / TZID / floating → local time; RRULE DAILY / WEEKLY with BYDAY, UNTIL, COUNT; the event title (else description, location) gives the action: Stop, Column n, Open path or a bare .lavmfx / .avc path; skipped with a reason: all-day, monthly / yearly, INTERVAL > 1, cancelled, changed occurrences, no action; past events left out; EXDATE dates are not left out (noted in the entry's name). Entries gained `name`, `date` (one-off), `from`, `until`. Preferences › Schedule › Import .ics…; hook `LAVMFX_SCREENSHOT_ICS`) 13b Import an `.ics` calendar (small own parser for VEVENT / RRULE basics). Tests with sample files we write.

### 14. OSC Query
- [x] Gate: `mdns-sd` approved (2026-12-06).
- [x] (2026-12-06, `feat/14-osc-query`; `crates/core/src/oscquery.rs`: tree from the param walk (`control::walk_params`, shared with `param_addresses`) plus action addresses (columns, layers, filled clip slots, tempo tap / resync…); range params as 0..1 with the real range in DESCRIPTION, choices by index, booleans T / F, strings / colours s, events write-only; `node`, `attribute`, `host_info`. Webserver: `GET /` and `/composition/…` answer OSC Query (`?HOST_INFO`, `?VALUE` etc.; 404 unknown address, 204 missing attribute); `HttpRequest.query` added. mDNS via `mdns-sd` 0.22 (deps MIT / Apache / BSD-3): `_oscjson._tcp` + `_osc._udp` when Preferences › Webserver › Announce is on (default off). Test: every read-write leaf reads back through `control::read`) Serve the OSC Query JSON tree (from the control addresses in `crates/core/src/control.rs`) on the REST server (`crates/io/src/web.rs`); `HOST_INFO`; optional mDNS `_oscjson._tcp`. Test: JSON shape for a small composition.

### 15. Game controller input
- [x] Gate: `gilrs` approved (2026-12-06).
- [x] (2026-12-06, `feat/15-gamepad`; mapping logic in `crates/core/src/gamepad.rs` (`PadShortcut`, `PadState`, `learn_mode`: buttons press commands / flip parameters, analog triggers set a parameter, sticks nudge it while held at 0.5 / s with a 0.15 dead zone; clip `connect` gets the release); device side `crates/io/src/gamepad.rs` on `gilrs` 0.11 (MIT / Apache; links the system libudev on Linux, so `libudev-dev` joined CI, the portable container and the build docs); `Shortcuts.pads`, Shortcuts › Edit Gamepad… (Ctrl+G); pads are only opened while a gamepad shortcut exists or its learn mode is open) Gamepad axes / buttons as learn targets, like MIDI (`crates/io/src/` new `gamepad.rs`, mapping table in control). Tests: mapping logic without hardware.

### 16. Stream Deck
- [x] Gate: `hidapi` not approved (2026-12-06): the step goes to STATUS.md › Deferred backlog.
- [ ] (deferred 2026-12-06: no HID crate approved; listed in STATUS.md › Deferred backlog) Buttons trigger columns / clips; show clip thumbnails on the keys. Logic tests without hardware.

## Phase 3 — large (several sessions each)

### 17. Cues / macros
- [x] (2026-12-06, `feat/17a-cue-model`; `crates/core/src/showcues.rs` (named apart from clip cue points): `CueList { cues, next_id }` in `Composition.cuelist` (saved only when not empty, left out of the REST view), `ShowCue { id, name, values: [CueEntry { address, value }], fade, curve }`, `CueValue` Bool / Int / Float (0..1 position) / Text, `Curve` Linear / Smooth / Ease In / Ease Out, `capture`, `Fade::start / step` through `control::apply` (ranges glide, the rest change at the start; a fade becomes one undo step when it settles). Tests) 17a Model: `Cue { name, values: [(control address, value)], transition s, curve }` in the composition; apply with interpolation through history. Tests.
- [x] (2026-12-06, `feat/17b-cue-record`; `showcues::edit_values` (param values from `history::undo_json`: no driven values, play positions, names) + `changed` find edits; the armed cue takes them every 0.5 s, not while a fade runs; `base_look` = composition, groups, layers and effects (not each clip slot); `app/cues_ui.rs`: docked Cues tab (View › Panels › Cues; hidden in the built-in layouts like SMPTE): + Cue (armed), Base look, per cue GO / REC / name / fade / curve / values list (× drops one) / ↑ ↓ ×, fade progress bar; cue state resets on load; hook `LAVMFX_SCREENSHOT_SOURCES=cues`) 17b Record: arm a slot, every parameter change (from the history diff) is captured; "base look" cue. Cues panel (`app/` new `cues_ui.rs`, docked).
- [x] 17c Control: MIDI / OSC / REST / MCP recall; cue list stepping (GO / back).

### 18. Show timeline
- [x] (2026-12-06, `feat/18a-timeline-model`; `crates/core/src/timeline.rs`: `Timeline { tracks, source Internal / Smpte / Beats, offset, region, looping, next_id }` in `Composition.timeline` (saved only when it has tracks, left out of the REST view and cue recording, `sanitize` on load), `Track { layer: Option<layer id>, mute, clips }` sorted by start, `TlClip { source File / Grid(clip id) / Generator, start, length, in_point, speed, fade_in, fade_out }`; `Track::at` (≤ 2 clips while they overlap = crossfade), gain, move / trim start (in point follows) / trim end / split, `wrap`, `snap`. the user's answers (2026-12-06, `feat/18a-timeline-answers`): layers without a track keep playing; no special audio track, audio-only files go on ordinary tracks; `Timeline.marks` (`CueMark` recalls a parameter cue: `marks_crossed`, `mark_in_force`) and cue-point snapping (`TlClip::show_time / cue_times`, `snap_to_points`)) 18a Design doc `docs/timeline.md` (model, engine, UI sketch) for the user to read; model types + serde (`crates/core/src/` new `timeline.rs`): tracks → clips (start, length, source = file / grid clip / source, in point, speed, fade in / out). Tests.
- [x] (2026-12-06, `feat/18b-timeline-engine`; core: `timeline::Transport` (play / stop / seek, Internal / SMPTE / Beats source, loop wrap, jump detection), `Timeline::plan` (per layer the clip on screen; first track wins a shared layer), `marks_for` (crossed marks with fades, after a jump the mark in force as a cut), `stage` = runtime clips in `Timeline.staged` (not saved) reached through deck index `STAGE_DECK` in `Composition::clip`; app `app/timeline_run.rs`: staged clips play through the normal playback path, position driven like SMPTE, fade gain on clip opacity and audio, the grid clip it replaced comes back on stop, a clip is started once per appearance (an ended clip or a hand-triggered grid clip isn't fought over); `/composition/timeline/play|stop|toggle|restart|loop`; hook `LAVMFX_SCREENSHOT_TIMELINE[=seconds later]`) 18b Engine: timeline time drives layers (reuse `Playback` with external time like `smpte_time`); transport (play / stop / loop region); SMPTE / Link as time source; audio-only clips play their sound; cue marks recall parameter cues (`marks_crossed`, `mark_in_force` after jumps); layers without a track untouched.
- [x] (2026-12-06, `feat/18b2-timeline-overlap`; `Timeline::plan` also gives the clip under the top one and the next clip within `PREOPEN_SECS` (0.75 s); `timeline::overlap_mix` = the later clip drawn over the earlier one at their fade gains (no fades: the later covers, a fade-in as long as the overlap: a clean dissolve); the earlier clip stays in the layer's outgoing slot driven by show time, sound at its gain × what the later leaves; timeline clips that leave without overlapping cut instead of using the layer's transition; next files open ahead and start from that player; the compositor now mixes transitions into any layer input, so video → generator / effect clip transitions fade in the grid too) 18b2 Engine polish: while two clips of a track overlap, mix both (the older in the layer's outgoing slot by gain; today the later one shows, fading in over black, and a clip change uses the layer's transition); open the next clip ~0.75 s before it starts so cuts land on time.
- [x] (2026-12-06, `feat/18c-timeline-panel`; `app/timeline_ui.rs`: docked Timeline tab (View › Panels; hidden in the built-in layouts), top bar (play / stop, restart, time, LOOP, source + offset, Snap Off / Bars / Beats / ½ / ¼, Fit, + Track), ruler (click = playhead, drag = loop region, beat ticks), Cues lane (right-click › Add mark, drag, right-click to change / delete; deleted cue in red), track headers (name, layer, Mute, ×), clips (drag = move, also across tracks; edges = trim; top corners = fades; Alt-click = split; right-click: split at playhead, name, speed, fades, Start at cue point, delete; Delete key), snapping to beats, other clip edges, marks, playhead and the file's cue points; files dropped from the system and grid clips dragged onto a track land there; `Timeline::move_to_track / remove_clip / remove_mark`; hook `LAVMFX_SCREENSHOT_SOURCES=timeline`. Not done: dragging a cue from the Parameter Cues panel onto the lane (right-click instead), clip thumbnails / waveforms, vertical scrolling for many tracks) 18c Timeline panel (egui painter in `widgets.rs` style): tracks, zoom / scroll, drag, trim, snapping to beats and cue points; Cues lane for cue marks (drag a cue from the Parameter Cues panel).
- [x] (2026-12-06, `feat/18d-timeline-lanes`; `timeline::Lane { address, mute, keys: [Key { time, value: CueValue, curve }] }` in `Timeline.lanes` (saved only when used): range values glide along the curve of the key they travel to, other kinds step; `value_at`, `add_key` (same time replaces), `move_key`, `lane_values`; the engine writes changed values through `control::apply_many` each tick (a hand edit on a held value stays); panel: + Lane (search the parameter addresses), lane rows under the tracks (curve for range parameters, labelled steps for the rest), + key at the playhead, double-click adds a key (range: at that height), drag keys in time / value, right-click: curve, value, delete; M, ×) 18d Parameter-animation clips: keyframes + curves bound to control addresses (reuses 17a's addressing). Tests: curve evaluation.
- [x] (2026-12-06, `feat/18e1-timeline-api`; `core::timeline_api` turns JSON bodies into timeline edits: tracks add / set / remove, clips add (file, generator or grid clip) / set (any field, or move to a track) / remove / split, marks, lanes and keys, `set` for time source, offset, loop region; `view` shows 1-based layer and cue numbers; REST `GET /api/v1/lavmfx/timeline` + `POST timeline/…` incl. play / stop / seek, each edit an undo step; MCP tools `get_timeline`, `edit_timeline`, `timeline_transport`. Tests: building a show, grid clips and key kinds, refusals, MCP paths) 18e1 REST + MCP tools to build and play a timeline.
- [x] (2026-12-06, `feat/18e2-render-show`; `app/show_render.rs`: Timeline › Render… runs the live engine on virtual time, one frame per step, taking a frame only when every clip shows the frame due (`Player::caught_up`) and all clip sound is decoded; `Clock::hold/advance/release`, `Transport::step_to`, `Timeline::render_range` (loop region while looping, else to the last clip / mark / key); sound mixed offline by `audio::mixer::Offline` (same mixer, exact samples per frame); Preferences › Recording format / fps / sound; progress modal with Cancel; result in the Render Queue; REST `timeline/render`, MCP render action. Also fixed: recordings and renders lost their last frame (packets had no duration). Tests: caught_up exact frames, offline mixer, held clock, render range, frame / sample counts, recorded length) 18e2 Render / record the whole show offline (`media/record.rs`, `app/render_ui.rs`): frame by frame at the output rate, not in real time.
- [x] (2026-12-06, `feat/18e3-proxies`; `media::proxy`: Motion JPEG `.mov` at 540 lines with the original's timestamps, video only, named by path + size + mtime, written via a `.part` file, skipped for stills and files ≤ 540 lines; `app/proxies.rs`: Timeline › Make proxies queues the timeline's files (2 at a time, progress + ×), PROXY toggle (session only, starts off) makes timeline clips open proxies; grid, sound and Render… use originals. Tests: sizes / names, proxy keeps frame times, small files skipped, failure leaves nothing) 18e3 Proxies: low-res transcodes of heavy files for editing; originals for render and show.
- [x] (2026-12-06, `feat/artnet-timecode`; ArtTimeCode (OpCode 0x9700) parsed by the Art-Net receiver into a timecode reading; `SmpteInput::ArtNet` ("Art-Net Timecode") as an SMPTE input, which keeps the Art-Net input open; so the show timeline (time source SMPTE) and SMPTE-transport clips follow a lighting desk. Tests: packet layout / parse / invalid frames, loopback receive) 18f Art-Net timecode as an SMPTE source (asked for 2026-12-06: run the timeline from a lighting desk).
- [x] (2026-12-06, `feat/18g-fixture-channels`; `Composition.dmx`: per fixture with plain channels (`Block::Param`) a `FixtureControls { fixture id, name, channels: [ChannelParam { name, RangeParam 0..255 }] }`, saved only when used, left out of the REST view like the timeline; `Composition::sync_dmx` mirrors the Advanced Output fixtures each frame (new channels start at the personality's value, kept ones keep theirs by name, else position; removed fixtures drop), also before every history reset so loading adds no undo step; `dmx::with_levels` writes the values into the lumiverses that are sent; addresses `/composition/dmx/<fixture>/channels/<channel>` (position when a name repeats; `Composition::dmx_address`) come from the generic JSON walk, so timeline lanes, parameter cues, OSC / MIDI / REST, MCP and drives see them; fixture panel › Live Channels sliders (address on hover; undo in the main window); hook `LAVMFX_SCREENSHOT_AO=dmx-par`) 18g Fixtures' plain DMX channels (dimmer, strobe, pan / tilt…) as control addresses, so timeline lanes and parameter cues can animate them (asked for 2026-12-06).

### 19. Laser output
- [x] (2026-12-06, `feat/19a-ilda-export`; `core/src/ilda.rs`: format 5 (2D, true colour), one frame per screen from the enabled slices' outlines (optionally output masks); the screen's longer side fills ±32767, y up; shapes drawn nearest-first, each from its vertex nearest the beam, closed; lines split to Max Step, dwell points at sharp corners and around blanked jumps, frame ends dark; Advanced Output › Presets › Export ILDA laser file (Output masks, Colour, Max step, Corner / Blank points, Export…)) 19a ILDA file export of slice outlines / line sources (no hardware, no dependency). Tests: ILDA format bytes.
  - Left for later: the line sources (Lines, Line Scape…) are raster generators with no vector geometry, so they aren't exported; one colour for all shapes; no animated (multi-frame) export.
- [x] (2026-12-06, `feat/19b-helios-dac`; the Helios host SDK is MIT (only its firmware / hardware are non-commercial), so the gate passed; `rusb` with libusb built in (`vendored`, LGPL-2.1, noted in `packaging/THIRD-PARTY.md`, its licence text collected by `collect-licenses.py`); `io/src/helios.rs`: frame encoding (12-bit points, thinning past 4095 points / 65535 pps, the DAC's dropped-length workaround), control messages, `LaserOut` thread (opens DACs only once a laser is enabled or the menu looks, rescans every 2 s for missing ones, waits for status ready, opens the shutter on the first frame, stops + closes it when a job goes away, on BLACKOUT and on quit); `ilda::Laser` in `AdvancedOutput.lasers` (screen, DAC name or first found, points / s, size, flip, path options; starts off); app `laser.rs`; Advanced Output › Lasers menu; `packaging/60-lavmfx-helios.rules` for Linux USB access) 19b Gate answer (2026-12-06): build only if the Helios SDK is open; else defer.
  - Left for later: Helios network (IDN) DACs, other DAC brands, the composition's colours on the outlines, safety zones / scan-angle limits, a laser preview in the editor. Helios DAC (SDK licence; USB via `rusb` MIT + libusb LGPL-2.1). Live output with point-rate / blanking settings.

### 20. Audio plugin hosting
- [x] Gate: skipped by the user (2026-12-06): to STATUS.md › Deferred backlog.
- **Cancelled** by the user (2026-12-06): 20a / 20b won't be built.
- [ ] 20a Scan + load one format; plugins as audio effects in `crates/audio/src/fx.rs`'s chain; parameters as normal params.
- [ ] 20b Plugin editor windows (only when the user opens them), presets, other formats.

### 21. NDI HX
- [x] Gate (2026-12-06): do 21a; sending HX (21b) goes to the Deferred backlog.
- [x] (2026-12-06, `feat/21a-ndi-hx`; finding: the standard NDI 6.4 runtime decodes HX2 / HX3 (H.264 / HEVC) itself, and with `RGBX_RGBA` it hands over RGBX / RGBA like any NDI source, so HX receive already worked; gap fixed: any other format the runtime gives (the SDK says formats vary by platform / decoder) was refused as "unsupported pixel format": `ndi.rs` now also reads UYVY, UYVA (alpha plane), NV12 and I420 (BT.709 for HD, BT.601 below), checks each buffer's size before reading; no automatic HX test: sending HX needs the Advanced SDK) 21a Check what the standard NDI 6 runtime already *receives* (HX2 / HX3 sources) through `media/ndi.rs`; fix gaps.
- [ ] 21b Sending HX, only if the gate allows.

### 22. Capture cards
- [x] Gate (2026-12-06): AJA NTV2 (MIT) with logic tests that skip without a card; DeckLink to the Deferred backlog.
- **Cancelled** by the user (2026-12-06): no AJA support for now (no card to test with; libajantv2 would need a CMake build); it can be added if someone needs it.
- [ ] 22a AJA input as a live source (`media/capture.rs` pattern); 22b output; 22c DeckLink if allowed. Hardware tests by the user only; logic tests skip without a card.

### 23. 3D object mapping
- [x] (2026-12-06, `feat/23a-object-mesh`; no new crate: `core/src/object3d.rs` reads OBJ itself (`v` / `vt` / `f`, polygons as fans, negative indices; box-mapped texture coordinates when the file has none) and holds `ObjectMap` (path, object position / rotation / scale, `Camera` position / look at / field of view / roll) in `Slice.object` (saved only when set); `Slice::object_mesh` projects on the CPU into the output quad (the camera picture fills it, so the quad corners keystone afterwards), depth + perspective divisor per vertex; renderer: `SliceVertex.depth`, screen depth-stencil now `Depth24PlusStencil8`, `ScreenOp::Object` draws depth-tested (nearer surfaces win, also across object slices) with perspective-correct texture; app `objects.rs` caches meshes per file and reloads when the file changes; Advanced Output › Output › 3D Object section (Load OBJ…, Change…, Frame, Remove, Object and Projector rows); warp and soft edge are off on object slices; hook `LAVMFX_SCREENSHOT_AO=object`) 23a Load OBJ (`tobj`, MIT), render the mesh with the composition as its texture in a slice (`crates/render`).
  - Left for later: triangles crossing the camera plane are dropped, not clipped; no lens distortion; normals / materials ignored.
- [x] (2026-12-06, `feat/23b-calibration`; no nalgebra: normalised DLT with a small Jacobi eigen solver in `object3d.rs` (`solve_projection`, `apply_projection`); `ObjectMap.points` (`CalPoint` mesh point ↔ screen px) and `ObjectMap.projection` (3 × 4, object space → output-quad picture, so lens shift / any intrinsics come along); `calibrate` gives the RMS error in px; refuses < 6 different points, points on one plane, and sets with no unique fit; while solved the projection replaces placement + camera; Advanced Output 3D Object › Calibration rows (points with screen X / Y, ×, Solve, Clear, error message); hook `LAVMFX_SCREENSHOT_AO=object-cal`) 23b Camera calibration: pick 6+ mesh points ↔ projector pixels, solve the projection (nalgebra). Tests with synthetic cameras.
- [x] (2026-12-06, `feat/23c-object-picking`; Calibration › Pick on canvas: the canvas shows the mesh's points as the projector shows them now (every n-th on big meshes); click or drag one to add it at its projected place, drag the numbered rings, arrows nudge the selected one (Shift 0.1 px), Delete removes, Esc ends; every change re-solves (6+ points; fewer keep the last projection) with the result in the canvas band; the same numbered marks are drawn on that screen's output window (`Overlay.marks`), so points are lined up on the real object; rows highlight / select the picked point; hook `LAVMFX_SCREENSHOT_AO=object-pick`. Left: hidden (occluded) mesh points show as dots too) 23c UI for point picking and live adjust on the projector.

## Order at a glance

0 → 1, 2, 3, 4 (any order) → 5, 6, 7, 9 → 8 (after 7) → 10, 11, 12 (after 6), 13, 14 (after 3), 15, 16 → 17 → 18 (after 17a) → 19–23 (gated, any order).

About 50 sessions in all; Phase 1 is four.

---

# Modular control (2026-12-20)

A second run, on its own long-lived branch **`modular`** (from `main`). Each
step branches `feat/<step>` off `modular` and merges `--no-ff` back **into
`modular`**, not `main`; `main` gets the work only when the user says so.
Merge `main` into `modular` at the start of a session if `main` moved.
Otherwise the session protocol above holds (autonomous; manual checks to
STATUS.md for the end).

Idea: a **signal bus**. Producers (LFOs, step sequencers, a gesture looper,
user-built control panels, formulas, MIDI / OSC inputs) publish named
signals; any range parameter can take **several inputs** from them (last one
to move wins by default, or add / multiply / max / min), each through its own
transform; any parameter or signal can be **sent** out over OSC / MIDI / DMX.
Signals are saved in the composition. Decisions (user, 2026-12-20): bus
first; in the composition; several inputs per param; own expression
evaluator (no crate); Media Bin as a separate dock panel, right after the
bus; vision / tracking skipped (package size).

## M1 — Signal bus
- [x] (2026-12-20, `feat/1a-signals-model`; `core/src/signal.rs`: `Signals { nodes }`, `SignalNode { id, name, kind, out }` (`out` runtime, `rt_out`), `NodeKind::Value` (tagged by `type`), unique formula-safe names (letters / digits / spaces / `_`, compared like addresses), add / remove / rename / reorder, `step` → `SignalFrame` (sorted by id); `Composition.signals` written only when not empty; the app steps the bus before `drive` and keeps `signal_frame`; undo is the snapshot history as for everything else; no UI yet) 1a Model + frame step: `crates/core/src/signal.rs` (`Signals`, `SignalNode { id, name, kind }`, `SignalFrame`), `Composition.signals` (`serde(default)`), a first simple node kind (Constant / manual value) so the bus is testable; `Signals::step` once a frame before `Composition::drive` (`lavmfx/src/app.rs`); history for add / remove / rename / edit. Tests: step, round trip, old files load.
- [x] (2026-12-20, `feat/1b-signal-formulas`; `core/src/signal/expr.rs`: lexer + recursive-descent parser → stack program, eval on a fixed 64-slot stack (no allocation); `$VAL $MIN $MAX $BEATS $TEMPO $DT`, `pi true false`, `&& || !` too; non-finite results read 0; errors carry a message and a position. `NodeKind::Expr { formula }` ("Formula n"): compiled when the text changes, refs resolved by name each frame, evaluated after what they read (DFS order); unknown names, syntax errors and cycles make the node output 0 with `SignalNode::error()`; `Signals::check_formula` for the UI to refuse a bad edit. Names are ASCII only, since addresses compare ASCII) 1b Expressions: `signal/expr.rs`, own parser → bytecode (numbers, `+ - * / % ^`, comparisons, `and or not`, `?:`, `min max clamp abs sin cos sqrt pow avg floor mix`, other signals by name, `$VAL $MIN $MAX`); Expr node kind; evaluation order by dependency, cycles refused. Tests: parse / eval / errors / cycles / no allocation per eval.
- [x] (2026-12-20, `feat/1c-param-inputs`; `core/src/signal/inputs.rs`: everything in one boxed `RangeParam.inputs: Option<Box<ParamInputs>>` (`bindings`, `combine`), so params without inputs keep their size and JSON; applied in `drive_step` after the drive, so every param the drive walk reaches can take inputs; the own value (hand, OSC / MIDI, cue, drive) is found by comparing with what the pass wrote last frame, no UI hooks; transform order curve → invert → steps → sub-range → formula (param units, can't read signals: `Transform::check_formula`) → smoothing, dead band on the signal; a deleted signal hands back the own value; history ignores the moving value of params with enabled inputs; `Inputs` / `DriveFrame` got a lifetime for `signals: Option<&SignalFrame>` (None = renders / tests leave bound params alone). `drive::Source::Signal` not built: a binding does the same) 1c Param inputs: `RangeParam.inputs: Vec<Binding>` + `combine` (`serde(default)`, skipped when empty so the REST shape is unchanged); `Binding { signal, transform, enabled }`; transform: invert, sub-range, smoothing, quantise, ignore small changes, optional expression, optional curve (`drive::Envelope`); LastChanged (a hand move counts) / Add / Multiply / Max / Min; `drive::Source::Signal` for the single-input case. Tests for every mode.
- [x] (2026-12-20, `feat/1d-signals-panel`; `app/signals_ui.rs`: dock `Tab::Signals` (hidden by default, View › Panels): + Value / + Formula, ≡ drag handle, double-click rename (checked with `Signals::rename` on a copy), live meter + value, slider for values, formula field applied only when `check_formula` passes (errors shown, the running formula kept), node errors in red; the app publishes the signal list into egui memory each frame for widgets; `param_row` is a drop target (outline, bind on release) and shows one line per input (name lit when it leads, meter, on / off, … transform popup, × unbind); cogwheel menu gains Bind signal / Combine / Remove all inputs and lights up for bound params. Change from the plan: **left**-drag from ≡, not right-drag, since right-click on a slider resets it. Knobs / faders / cap faders aren't drop targets yet (cogwheel only where they have one); hook `LAVMFX_SCREENSHOT_SOURCES=signals`) 1d UI: Signals dock panel (nodes with live meters, add / rename / remove), the P menu's Inputs section, a badge on params with inputs, right-click-drag from a meter onto a slider binds it (`shortcuts::learn_target` registry). Screenshot hook `LAVMFX_SCREENSHOT_SIGNALS`.
- [ ] 1e Addresses `/composition/signals/<name>` (OSC / REST / MCP), OSC Query listing, MCP tools.

## M2 — Media Bin
Clips on pages, not tied to layer rows; a bin targets layers. Plays through
the timeline's staged-clip path (`app/timeline_run.rs`, `timeline::STAGE_DECK`).
- [ ] 2a Model: `crates/core/src/bin.rs`, `Composition.bins: Vec<MediaBin>` (pages of ordinary `Clip`s, targets, voice Selected / Mono / Cycle / Poly, auto-eject, quantise, preload); page / clip edits with undo. Tests.
- [ ] 2b Triggering through staged clips with voice modes, quantised launch (`live::next_snap`), preload (open ahead).
- [ ] 2c Dock panel `Tab::Bin(n)` (one or more): page tabs, wrapping thumbnail wall, size, list view, search, sort, target / voice picker; drag bin ↔ grid, bin clip → layer header, files / folders → page.
- [ ] 2d Folder-synced pages (`core/src/folder.rs` scan).
- [ ] 2e Addresses `/composition/bins/<b>/…` (connect, page, next / previous / random, by index / float), learn, LED echo (`midi_feedback`), MCP tools.

## M3 — Generators
- [ ] 3a LFO node: waveforms, drawn curve (`Envelope`), seconds or beats, phase / rate / loop mode, record from a signal.
- [ ] 3b Step sequencer node: tracks of number / bool / index / colour, steps by beat or time, skip steps, interpolation (borrow from `chase.rs`).
- [ ] 3c Gesture looper: record a signal or param quantised to bars, play / overdub / replace / once.

## M4 — Control panels
- [ ] 4a Model: panels of controls (slider, button, toggle, XY pad, colour, multi-slider), each a signal; panel expressions.
- [ ] 4b Dock panel `Tab::Surface(n)`: edit / lock modes, layout grid, JSON import / export.
- [ ] 4c OSC Query publishing + an auto-made web page on the REST port.

## M5 — Live-control polish
- [ ] 5a Soft takeover (Off / Pickup / Fade) for MIDI / DMX / pad inputs.
- [ ] 5b Senders: param or signal → OSC / MIDI CC or note / DMX channel, echo to controller LEDs.
- [ ] 5c Snap marks on sliders; MIDI / OSC monitor panel.

## M6 — Clock and time
- [ ] 6a MIDI clock in / out.
- [ ] 6b MTC / LTC generation and sending.

## M7 — Triggering and mixing
- [ ] 7a Two-channel mixer between any two layers or groups: curves, Cut / Fade, auto-fade on launch.
- [ ] 7b Grid clips by index / float from a signal.

## M8 — Image tools
- [ ] 8a `.cube` LUT effect (WGSL).
- [ ] 8b Video scopes panel (waveform / parade, vectorscope) on the GPU.
- [ ] 8c OSC Query client: browse another app's tree, make panel controls for it.

Skipped (user, 2026-12-20): face / body / hand tracking and background removal (an ML runtime + models would add ~30–100 MB per package) → STATUS.md › Deferred backlog.
