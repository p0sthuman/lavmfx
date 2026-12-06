# Show timeline: design

Status: model (18a), engine (18b, 18b2), panel (18c) and parameter
animation (18d), REST + MCP (18e1), show rendering (18e2) and proxies (18e3)
built.

## What it is for

The clip grid is for playing live: you trigger clips by hand. Some shows
are planned to the second instead, like a theatre piece, a fixed installation
or a set synced to a music track. For those, the timeline lays media out on
tracks against **show time**. When you press play, every layer shows what
its track has at the playhead. The grid and the timeline can be used in the
same composition: a layer follows its track only while the timeline plays,
and layers without a track keep playing their grid clips next to the show.

Three tools share the word "cue", and each has its own job:

- **Cue points** mark spots inside one file (Clip panel). The timeline uses
  them as snap points.
- **Parameter cues** are stored looks, recalled with a fade (Parameter Cues
  panel). The timeline recalls them through **cue marks** at set times.
- **The timeline** puts clips and cue marks at fixed times in a show.

## Model (`app/crates/core/src/timeline.rs`)

```
Composition.timeline: Timeline          saved only when it has tracks or marks
  tracks: [Track]
    id, name, mute
    layer: Option<layer id>             the layer this track plays on
    clips: [TlClip]                     sorted by start, may overlap
      id, name
      source: File(path) | Grid(clip id) | Generator(name)
      start, length                     show seconds
      in_point                          file seconds shown at `start`
      speed                             file seconds per show second (0.01–100)
      fade_in, fade_out                 seconds (0 = cut)
  source: Internal | Smpte | Beats      where show time comes from
  offset                                external time − offset = show time
  region: Option<{start, end}>, looping loop region
  marks: [CueMark]                      sorted by time, one lane above the tracks
    id, time
    cue: parameter cue id               recalled with the cue's own fade
  next_id                               id source for tracks, clips and marks
```

- **Times are seconds**, not beats. A show synced to a recording or
  timecode needs fixed times. Beats come in through snapping (beat grid
  from the current tempo, beat 0 = show time 0) and through the `Beats`
  time source.
- **A track drives one layer, by the layer's id**, so moving layers around
  doesn't rewire the show. A track without a layer plays nothing.
- **Video and audio go on the same kind of track.** A track holds any
  clips: videos (with their sound), images, generators and audio-only files
  (mp3, wav, …), as a grid layer does. A track plays its clips one after
  another, not on top of each other. A soundtrack running under several
  video cuts goes on a second track, which is an ordinary track playing on
  a layer of its own. There is no special audio track.
- **Sources.** `File` plays a media file directly. `Grid` plays a clip of
  the grid by its id, with that clip's effects, mask and settings, so a look
  built in the grid can be put on the timeline as it is. `Generator` plays a
  source (Gradient, Solid Color, …) with default settings.
- **Overlaps mix.** Clips on one track may overlap. While they do, the
  later clip is drawn over the earlier one, each at its fade gain. With no
  fades the later clip simply covers the earlier one. For a clean dissolve,
  give the later clip a fade-in as long as the overlap. At most two clips
  show at a time (the two that started last). The earlier clip plays on in
  the layer's second slot, which the loop crossfade (step 5b) also uses.
- **Fades** fade the clip's opacity and its sound from 0 and back to 0.
  When the fade-in and fade-out together are longer than the clip, both
  shrink in proportion.
- **Cue marks** recall a parameter cue when the playhead passes them, with
  that cue's fade and curve, so looks built live go into the show as they
  are. Changing a cue changes every mark that uses it. A mark whose cue was
  deleted does nothing.
- Clips may run past their file's end. Playback then does what the clip's
  play mode does at the end (hold the last frame or loop).
- Files are checked when they load (`Timeline::sanitize`): values out of
  range are clamped, clips are put back in order, ids stay unique.
- The timeline isn't part of the REST composition view, so the
  controller-compatible JSON shape stays as it is. It has its own endpoints
  (18e1).

### Edits (all through the history, so every edit is undoable)

| Edit | Rule |
|---|---|
| Move | `start` changes; nothing before 0 |
| Trim start | the end stays; `in_point` follows, so the same frames play there; stops at file time 0 |
| Trim end | `length` changes; at least 0.04 s |
| Split | two clips; the picture is continuous across the cut; the left half keeps the fade-in, the right half the fade-out |
| Snap | to the nearest beat / bar / division, or to a cue point of the file under the pointer, other clips' edges, marks or the playhead, within a tolerance (pixels on screen → seconds) |
| Start at a cue point | a clip's in point set to one of its file's cue points (clip menu › Start at cue …) |

## Engine (step 18b)

Each frame while the timeline plays:

1. **Show time** comes from the time source:
   - `Internal`: the timeline's own clock, started and stopped from the
     panel. Speed follows the composition speed.
   - `Smpte`: incoming timecode seconds − `offset` (SMPTE 1: LTC, MIDI
     timecode or Art-Net timecode from a lighting desk). The timeline stops
     when the timecode stops.
   - `Beats`: tempo-clock beats × 60 / tempo − `offset`, so the show stays
     in phase with Ableton Link when Link is on.
2. Looping: times past the region's end wrap back into it (`Timeline::wrap`).
3. For each track with a layer that isn't muted, `Track::at(t)` gives the
   clips that show and, for each one, its file time and gain:
   - a clip that just became active is opened on the layer's `Playback`
     (the grid clip, or a temporary clip built from the file / generator);
   - its position is driven from outside, the way SMPTE drives clips today
     (`Playback::smpte_time`): the file time is the clip's position, so
     scrubbing and jumps seek;
   - the gain multiplies the layer's opacity for this frame. It isn't
     written into the parameter, so it doesn't make an undo step;
   - a second active clip goes in the layer's outgoing slot and is mixed
     by gain, the same way as the loop crossfade.
4. Tracks with nothing at `t` clear their layer. The layer's grid clip
   comes back when the timeline stops. Layers without a track (or with a
   muted one) aren't touched: their grid clips keep playing next to the show.
5. Cue marks: the marks passed since the last frame
   (`Timeline::marks_crossed`) recall their parameter cues. After a jump,
   a loop wrap or pressing play, the mark in force at the playhead
   (`Timeline::mark_in_force`) is recalled at once, without its fade, so the
   show looks as it would have when played through.

How it's built (18b): each clip on screen becomes a **staged clip**, a
runtime copy kept in `Timeline.staged` (not saved). A playback slot reaches
it through the reserved deck index `STAGE_DECK`, so the normal playback,
effects and audio code play it unchanged. The timeline starts a clip on a
layer once each time it comes up. A clip that has ended, or a grid clip
someone triggers on that layer by hand, isn't restarted every frame. A seek
or loop wrap starts the clips again.

While clips overlap (18b2), the earlier clip moves to the layer's outgoing
slot and keeps following show time. `timeline::overlap_mix` turns the two
fade gains into the transition's mix and the layer's opacity. The sound of
the earlier clip plays at its gain times what the later clip leaves of it.
A timeline clip that leaves without an overlap is cut: the timeline's fades
shape the show, not the layer's transition. The next clip's file is opened
0.75 s before it starts, the way folder clips (step 6b) open their next
item, and starts from that player, so cuts land on time.

Control addresses: `/composition/timeline/play`, `stop`, `toggle`,
`restart` (back to 0, or to the loop region's start while looping) and
`loop` (loop region on / off).

## Panel (step 18c)

```
┌ Timeline ───────────────────────────────────────────────────────────────┐
│ ▶ ■ ⟲  00:01:12.40  Source [Internal▾] Offset [0.00]  Snap [Beat▾]  Zoom ─○─│
├──────────┬──────────────────────────────────────────────────────────────┤
│          │ 0:00    0:10    0:20    0:30    0:40    0:50    1:00   1:10  │  ruler (beats faint)
│          │            [=========loop region=========]                   │
├──────────┼──────────────────────────────────────────────────────────────┤
│ Cues     │ ◆ Base look        ◆ Red strobe       ◆ Blackout     │         │  cue marks
├──────────┼──────────────────────────────────────────────────────────────┤
│ Track 1  │ [intro.mov    ◢][◣ city.mov  ¦     ¦       ]       │         │  ¦ = cue points
│ L1 ▾ M   │                                                    │         │
├──────────┼────────────────────────────────────────────────────┼─────────┤
│ Track 2  │        [Gradient    ]     [◣ grid: Strobe ◢]       │playhead │
│ L2 ▾ M   │                                                    │         │
├──────────┼────────────────────────────────────────────────────┼─────────┤
│ Track 3  │ [♪ soundtrack.wav                                         ]  │  audio-only file
│ L3 ▾ M   │                                                              │
├──────────┼──────────────────────────────────────────────────────────────┤
│ + Track  │                                                              │
└──────────┴──────────────────────────────────────────────────────────────┘
```

- A docked tab (View › Panels › Timeline), drawn with the painter in the
  style of `widgets.rs`. Colours come from `theme.rs`.
- Drag a clip body to move it, drag its edges to trim, drag the corner
  handles (◣ ◢) to set the fades. Alt-click splits at the pointer. Snap
  works on all of these.
- Drop files or grid clips onto a track to add them there; several
  selected grid clips go one after another. A drop on the row under the
  last track makes a new track (on the first layer no track uses). Over the
  timeline the timeline takes the drop, never the grid slots scrolled out of
  sight behind it. Audio-only clips show ♪ (a waveform can come later).
- Cue marks: right-click the Cues lane › Add mark › (cue). (Dragging a cue
  from the Parameter Cues panel onto the lane isn't built yet.) Drag a mark to move it;
  each mark shows its cue's name. A clip's file cue points show as ticks
  on the clip.
- Scroll the wheel to move in time, Ctrl + wheel zooms around the pointer.
  Click the ruler to place the playhead, drag on the ruler to set the loop
  region.
- Each track header has its name, a layer menu and Mute.
- Long clip names end in "…" and show the full name on hover.

## Parameter animation (step 18d)

Animation tracks hold keyframes for **control addresses**, the same
addresses parameter cues use (17a), so anything a cue or OSC can set can be
animated:

```
Timeline.lanes: [Lane]                 rows below the tracks
  id, mute
  address: "/composition/layers/1/video/opacity"
  keys: [{ time, value: CueValue, curve: Curve }]   sorted by time
```

- Range parameters glide between keys along the curve of the key they
  travel to (Linear, Smooth, Ease In, Ease Out: the same curves as cues).
  Before the first key the lane holds the first value, after the last key
  the last one. Switches, choices
  and text change when a key is reached.
- While the timeline plays, values are written through the control layer
  (`control::apply_many`), the way cue fades write them, and only when they
  change. A grid clip on the timeline plays as a staged copy, so writes to
  a grid clip's address (`/composition/layers/L/clips/C/…`) also go to its
  staged copies (`timeline::mirror_to_staged`). A hand edit made while a lane holds a value stays until the lane
  moves again. Playback alone makes no undo steps.
- In the panel: + Lane searches the parameter addresses. With a timeline
  clip selected it lists only that clip's parameters: a grid clip's own
  (`/composition/layers/L/clips/C/…`, `timeline::param_scope`), or for a
  file or generator clip, which has none of its own, its track's layer's.
  "This clip" / "This layer" off lists every parameter. The list scrolls; + key adds a key at
  the playhead with the current value; double-click adds a key (for range
  parameters at that height); keys drag in time and value; right-click sets
  the curve or value, or deletes the key.
- Tests: evaluating curves between keys, before the first key and after
  the last one.

## Render and control (step 18e)

- **Render the show (18e2, built; `app/show_render.rs`):** Timeline ›
  Render… plays the show from 0 to its end (the last clip end, mark or key),
  or over the loop region while looping, on virtual time, into a movie file
  with the format, frame rate and sound of Preferences › Recording. The live
  engine renders it, so grid layers next to the show, effects, groups, cue
  marks and lanes are all in it.
  - Each UI frame moves show time by exactly one frame. A frame is taken
    only when every playing clip shows the frame due at its position
    (`Player::caught_up`: the next decoded frame is already later) and the
    sound of every clip is decoded; until then time stands still. A frame
    that waits over 5 s is taken anyway and counted as late.
  - The tempo clock runs on the same virtual time (`Clock::hold`), Ableton
    Link is ignored meanwhile, and the sound is mixed offline
    (`mixer::Offline`, the live mixer's code without a device): exactly the
    samples of each frame, with every effect and bus. Audio-reactive
    parameters follow that offline mix. The speakers stay quiet.
  - A progress window shows the frame and the time left, with Cancel. The
    file goes into Preferences › Folders › Renders and the Render Queue.
    REST `POST timeline/render`, MCP `timeline_transport` › render.
- **Proxies (18e3, built; `media/proxy.rs`, `app/proxies.rs`):** Timeline ›
  Make proxies makes a low-res copy of each heavy video file on the
  timeline, in the background (two at a time) into `<data folder>/proxies`:
  Motion JPEG at 540 lines, every frame a key frame, with the original's
  timestamps, so any time shows the same picture. Stills and files of 540
  lines or less get none. A proxy is named after the original's path, size
  and modification time, so a changed file gets a new one. While PROXY is on,
  timeline clips open their proxy when there is one (switching it on or off
  reopens the clips on screen). Sound always comes from the original; the
  grid and Render… always use the originals. PROXY isn't saved, so the app
  starts with originals.
- **REST + MCP (18e1, built):** `GET /api/v1/lavmfx/timeline` and
  `POST /api/v1/lavmfx/timeline/…` (`core::timeline_api`, listed in
  `docs/mcp.md`) add, change and remove tracks, clips, marks, lanes and keys,
  set the time source and loop region, and play / stop / seek. Tracks,
  layers, lanes and cues are 1-based; clips and marks go by id. Each edit is
  an undo step. MCP: `get_timeline`, `edit_timeline`, `timeline_transport`.
- OSC / MIDI learn targets: play, stop, loop on/off, go to region start.

## Decided (2026-12-06, the user)

- Layers without a track keep playing next to the show; the timeline
  doesn't stop them.
- No special audio track: audio-only files go on ordinary tracks.
- Show cues are called "Parameter Cues" in the app; the timeline recalls
  them through cue marks, and snaps to clips' cue points.
