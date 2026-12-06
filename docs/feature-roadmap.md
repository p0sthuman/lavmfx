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
- [ ] 18g Fixtures' plain DMX channels (dimmer, strobe, pan / tilt…) as control addresses, so timeline lanes and parameter cues can animate them (asked for 2026-12-06).

### 19. Laser output
- [ ] 19a ILDA file export of slice outlines / line sources (no hardware, no dependency). Tests: ILDA format bytes.
- [ ] 19b Gate answer (2026-12-06): build only if the Helios SDK is open; else defer. Helios DAC (SDK licence; USB via `rusb` MIT + libusb LGPL-2.1). Live output with point-rate / blanking settings.

### 20. Audio plugin hosting
- [x] Gate: skipped by the user (2026-12-06): to STATUS.md › Deferred backlog.
- [ ] 20a Scan + load one format; plugins as audio effects in `crates/audio/src/fx.rs`'s chain; parameters as normal params.
- [ ] 20b Plugin editor windows (only when the user opens them), presets, other formats.

### 21. NDI HX
- [x] Gate (2026-12-06): do 21a; sending HX (21b) goes to the Deferred backlog.
- [ ] 21a Check what the standard NDI 6 runtime already *receives* (HX2 / HX3 sources) through `media/ndi.rs`; fix gaps.
- [ ] 21b Sending HX, only if the gate allows.

### 22. Capture cards
- [x] Gate (2026-12-06): AJA NTV2 (MIT) with logic tests that skip without a card; DeckLink to the Deferred backlog.
- [ ] 22a AJA input as a live source (`media/capture.rs` pattern); 22b output; 22c DeckLink if allowed. Hardware tests by the user only; logic tests skip without a card.

### 23. 3D object mapping
- [ ] 23a Load OBJ (`tobj`, MIT), render the mesh with the composition as its texture in a slice (`crates/render`).
- [ ] 23b Camera calibration: pick 6+ mesh points ↔ projector pixels, solve the projection (nalgebra). Tests with synthetic cameras.
- [ ] 23c UI for point picking and live adjust on the projector.

## Order at a glance

0 → 1, 2, 3, 4 (any order) → 5, 6, 7, 9 → 8 (after 7) → 10, 11, 12 (after 6), 13, 14 (after 3), 15, 16 → 17 → 18 (after 17a) → 19–23 (gated, any order).

About 50 sessions in all; Phase 1 is four.
