# Show timeline: design

Status: model built (step 18a). Engine, panel, parameter animation and
show rendering follow in steps 18b–18e (`docs/feature-roadmap.md`).

## What it is for

The clip grid is for playing live: you trigger clips by hand. Some shows
are planned to the second instead, like a theatre piece, a fixed installation
or a set synced to a music track. For those, the timeline lays media out on
tracks against **show time**. When you press play, every layer shows what
its track has at the playhead. The grid and the timeline can be used in the
same composition: a layer follows its track only while the timeline plays.

## Model (`app/crates/core/src/timeline.rs`)

```
Composition.timeline: Timeline          saved only when it has tracks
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
  next_id                               id source for tracks and clips
```

- **Times are seconds**, not beats. A show synced to a recording or
  timecode needs fixed times. Beats come in through snapping (beat grid
  from the current tempo, beat 0 = show time 0) and through the `Beats`
  time source.
- **A track drives one layer, by the layer's id**, so moving layers around
  doesn't rewire the show. A track without a layer plays nothing.
- **Sources.** `File` plays a media file directly. `Grid` plays a clip of
  the grid by its id, with that clip's effects, mask and settings, so a look
  built in the grid can be put on the timeline as it is. `Generator` plays a
  source (Gradient, Solid Color, …) with default settings.
- **Overlaps are crossfades.** Clips on one track may overlap. While they
  do, both show, each at its fade gain. At most two clips show at a time
  (the two that started last). That fits the layer's second slot, which
  the loop crossfade (step 5b) already mixes.
- **Fades** fade the clip's opacity from 0 and back to 0. When the fade-in
  and fade-out together are longer than the clip, both shrink in proportion.
- Clips may run past their file's end. Playback then does what the clip's
  play mode does at the end (hold the last frame or loop).
- Files are checked when they load (`Timeline::sanitize`): values out of
  range are clamped, clips are put back in order, ids stay unique.
- The timeline isn't part of the REST composition view, so the
  controller-compatible JSON shape stays as it is. Step 18e adds its own
  endpoints.

### Edits (all through the history, so every edit is undoable)

| Edit | Rule |
|---|---|
| Move | `start` changes; nothing before 0 |
| Trim start | the end stays; `in_point` follows, so the same frames play there; stops at file time 0 |
| Trim end | `length` changes; at least 0.04 s |
| Split | two clips; the picture is continuous across the cut; the left half keeps the fade-in, the right half the fade-out |
| Snap | to the nearest beat / bar / division within a tolerance (pixels on screen → seconds) |

## Engine (step 18b)

Each frame while the timeline plays:

1. **Show time** comes from the time source:
   - `Internal`: the timeline's own clock, started and stopped from the
     panel. Speed follows the composition speed.
   - `Smpte`: incoming timecode seconds − `offset`. The timeline stops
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
   comes back when the timeline stops.

The next clip is opened about 0.75 s before it starts, the way folder
clips (step 6b) open their next item, so cuts land on time.

## Panel (step 18c)

```
┌ Timeline ───────────────────────────────────────────────────────────────┐
│ ▶ ■ ⟲  00:01:12.40  Source [Internal▾] Offset [0.00]  Snap [Beat▾]  Zoom ─○─│
├──────────┬──────────────────────────────────────────────────────────────┤
│          │ 0:00    0:10    0:20    0:30    0:40    0:50    1:00   1:10  │  ruler (beats faint)
│          │            [=========loop region=========]                   │
├──────────┼──────────────────────────────────────────────────────────────┤
│ Track 1  │ [intro.mov    ◢][◣ city.mov                ]       │         │
│ L1 ▾ M   │                                                    │         │
├──────────┼────────────────────────────────────────────────────┼─────────┤
│ Track 2  │        [Gradient    ]     [◣ grid: Strobe ◢]       │playhead │
│ L2 ▾ M   │                                                    │         │
├──────────┼──────────────────────────────────────────────────────────────┤
│ + Track  │                                                              │
└──────────┴──────────────────────────────────────────────────────────────┘
```

- A docked tab (View › Panels › Timeline), drawn with the painter in the
  style of `widgets.rs`. Colours come from `theme.rs`.
- Drag a clip body to move it, drag its edges to trim, drag the corner
  handles (◣ ◢) to set the fades. Alt-click splits at the pointer. Snap
  works on all of these.
- Drop files or grid clips onto a track to add them there.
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
Track.lanes: [Lane]                    only on animation tracks
  address: "/composition/layers/1/video/opacity"
  keys: [{ time, value: CueValue, curve: Curve }]   sorted by time
```

- Range parameters glide between keys along each key's curve (Linear,
  Smooth, Ease In, Ease Out: the same curves as cues). Switches, choices
  and text change when a key is reached.
- While the timeline plays, values are written the way cue fades write
  them, so the composition shows them, but they make one undo step only
  when an edit stops.
- Tests: evaluating curves between keys, before the first key and after
  the last one.

## Render and control (step 18e)

- **Render the show:** play the timeline from start to end (or over the
  loop region) without a clock, frame by frame at the output frame rate,
  into the recorder (`media/record.rs`). It doesn't need to run in real
  time.
- **Proxies:** an optional low-resolution copy of heavy files (made in the
  background with FFmpeg), used while editing. The originals are used for
  rendering and for shows.
- **REST + MCP:** endpoints under `/api/v1/lavmfx/timeline` to list,
  add, move and remove tracks and clips and to play / stop / seek, plus the
  matching MCP tools. Every one goes through the history.
- OSC / MIDI learn targets: play, stop, loop on/off, go to region start.

## Open questions (for the user)

- Should the timeline also stop clips on layers that have no track, or
  leave them alone? Plan: leave them alone. The grid can keep playing
  next to the show.
- Audio: a file clip's sound plays with it (as in the grid). A separate
  audio-only track for a show soundtrack is not planned yet.
