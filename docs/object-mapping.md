# 3D object mapping

Project video onto a real 3D object (a box, a stack of cubes, a sculpture,
a stage set piece) so the picture sticks to its surfaces. You give LAVMFX
a 3D model of the object as an OBJ file. LAVMFX draws the model the way your
projector sees the real object, textured with your composition. Once the
virtual projector and the real one agree, every face of the object gets the
right part of the picture, at the right size and angle.

![A 3D object slice in Advanced Output: two stacked boxes textured with the composition](images/object.png)

- [What you need](#what-you-need)
- [How it works](#how-it-works)
- [Prepare the model](#prepare-the-model)
- [Step by step](#step-by-step)
- [Calibrate the projector](#calibrate-the-projector)
- [Tips](#tips)
- [Saving, moving and updating files](#saving-moving-and-updating-files)
- [Troubleshooting](#troubleshooting)
- [Limits](#limits)
- [Reference](#reference)

## What you need

- **A 3D model of the object** as a Wavefront `.obj` file. Any modelling app
  can export one (Blender, SketchUp, Fusion, Cinema 4D, Maya…). It only has
  to match the real object's shape. A rough model of a simple shape (boxes,
  prisms, cylinders) is often enough.
- **A projector** set up as an output in Advanced Output (Output › Advanced),
  and the object standing where the projector lights it.
- **The object and the projector must stay still** once you've calibrated.
  If either moves, calibrate again.

## How it works

A 3D object slice is an ordinary slice with a model attached. Three things
decide what you see:

1. **Texture.** The model's texture coordinates (its UV map) choose which
   part of the slice's input each face shows. The input is whatever the
   slice is set to show: its Input Source (the whole composition, or one layer
   or group) and its Input Selection crop, with Flip applied. So you lay
   your content out once in the model's UV map, then change it live by
   playing clips.
2. **The virtual projector.** It is a camera looking at the model. Its
   picture is what LAVMFX sends to the real projector. You can set it by
   hand (position, look-at point, field of view, roll), or LAVMFX can work it
   out from points you pick ([calibration](#calibrate-the-projector)).
3. **The output quad.** The camera's picture fills the slice's output quad
   (the whole screen by default). Leave the quad on *Fill screen* for
   object mapping. Moving its corners keystones the projected picture on
   top of the 3D projection.

LAVMFX hides the parts of the object that are behind other parts, the way
the projector's light can't reach them either. This also works between
several object slices on one screen.

## Prepare the model

**Units and size.** Use any units, but keep the proportions true to the real
object. Measure the real object and model it at that size, so a 40 × 40 × 60 cm
box is 40 × 40 × 60 in the file. Calibration then works in the same units.

**Orientation.** Y up, like most apps export by default. It only matters
when you place the projector by hand.

**Texture coordinates (UVs).**

- *With a UV map:* each face shows the part of the input its UVs cover. To
  give every face its own content, unwrap the model so the faces sit side by
  side in the 0..1 square, then build a composition with the same layout. A
  render of the UV layout makes a good template.
- *Without a UV map:* LAVMFX makes one. Each face is projected along the
  axis it faces most (box mapping), so every side of a box shows the whole
  input, upright. That's a quick way to start.

**Vertices at points you can find.** Calibration pairs points of the model
with the same points on the real object, and those points have to be
vertices of the model. Corners are ideal. On a smooth object (a sphere, a
head), add a few marked points to both the model and the real object, for
example small stickers.

**Keep it light.** A few hundred to a few thousand triangles is plenty. Big
scanned meshes work but slow the editor down; decimate them first.

**Export.** File › Export › Wavefront (.obj). Triangles or polygons are both
fine. Normals, materials (`.mtl`) and groups are ignored.

## Step by step

1. **Turn the projector output on.** Output › Advanced, with the screen for
   your projector set to its display. Work with the output visible on the
   object from the start.
2. **Make a slice for the object.** Open the Advanced Output editor, select
   the screen and add a slice (or use the one that's there). Go to the
   **Output Transformation** tab and press **Fill screen**.
3. **Load the model.** In the slice's properties, open **3D Object** and
   press **Load OBJ…**. The model appears textured with the slice's input, and
   the camera is placed so all of it is in view. The line under the file name
   shows its vertex and triangle counts, or why it couldn't be read.
4. **Choose the content.** Pick the slice's **Input Source**. On the
   **Input Selection** tab, set which part of it the model's UV square
   covers (usually the whole composition: *Full composition*).
5. **Line it up.** Either:
   - **by hand**: set the **Projector** rows (position, look at, field of
     view, roll) and the **Object** rows (position, rotation, scale) until the
     picture sits on the real object. **Frame** brings the whole object back
     into view if you get lost. This is good enough for a quick show, and a
     good start before calibrating; or
   - **by calibration**: see the next section. It's faster and more exact,
     and it is the only way to match a projector with lens shift (almost
     every projector has some).

## Calibrate the projector

Calibration pairs points on the model with the screen pixels where they land
on the real object, then works out where the projector is and how its lens
behaves.

![Picking calibration points: the model's points as dots, numbered rings for the picked points](images/object-pick.png)

1. **Rough placement first.** The model should show roughly where the object
   is (Frame, plus a few Object / Projector moves). The model's points
   start where the projector draws them now, so a rough start means less
   dragging.
2. **Press Pick on canvas** (3D Object › Calibration). The canvas shows the
   model's points as dots, and a band at the top says what to do.
3. **Add a point.** Click a dot (for example a top corner). It becomes
   point **1**: a numbered ring on the canvas, and the same ring on the
   projector.
4. **Move it onto the real point.** Look at the object, not the screen.
   Drag the ring, or nudge it with the **arrow keys** (1 px; **Shift**:
   0.1 px), until the ring's centre on the projector sits exactly on that
   corner of the real object. Dragging a dot adds it and moves it in one go.
5. **Repeat for more points.** You need **at least 6 different points**,
   and they must **not all lie on one plane**: use points on several faces
   and at different depths (front and back corners, top and bottom). 8 to
   12 points spread over the whole object give a steadier result than the
   minimum.
6. **Watch it snap.** From the 6th point on, every change works the
   projector out again. The picture jumps onto the object and the band shows
   **Solved · error … px**: how far, on average, the solved projector misses
   your points.
7. **Refine.** Nudge points until the picture's edges sit on the object's
   edges. A point with a much bigger miss than the others was probably
   placed on the wrong corner: select it in the list and fix or delete it
   (**Delete**, or **×** in the list).
8. **Finish.** Press **Esc** or **Pick on canvas** again. The marks leave
   the projector.

While a calibration is in use, the hand placement rows are hidden: the
calibration decides everything. **Clear** forgets it and brings the hand
placement back; the points stay, so pressing **Solve** brings the calibration
back. Every step can be undone (Ctrl+Z in the editor), and **Cancel** throws
away everything since the editor opened.

**What error is good?** Under 1 px is excellent, and 1 to 3 px is fine for
most shows. More than that means a point is on the wrong spot, the model
doesn't match the real object, or the points don't cover enough of it.

## Tips

- **Content to calibrate with.** A clip with clear edges (a grid, a
  checkerboard, solid colours per face) shows misalignment much better than
  soft footage. Output › Show Test Card helps too.
- **Find screen positions.** Output › Show Mouse Pointer draws a crosshair
  on the projector that follows the mouse over the canvas.
- **Black around the object.** Only the model is drawn, so everything around
  it stays black, apart from other slices.
- **Combine slices.** A screen can hold several object slices (each with its
  own model, content and calibration, hiding each other where they overlap),
  next to flat slices and output masks. Order in the slice list sets which is
  drawn on top, as for any slice; between object slices, the nearer surface
  wins.
- **Per-face content without UV work.** Use separate object slices, one per
  part of the object, each with its own Input Source (a layer or group).
- **Colour and keys.** Brightness, contrast, colour, Black BG, Is Key and
  input masks work on object slices as on any slice. Soft edge and warping are
  switched off for them.
- **Keep the output quad.** The calibration is worked out inside the slice's
  output quad, so leave the quad alone after calibrating. Moving its
  corners afterwards warps the whole projection.

## Saving, moving and updating files

- The object, its placement, its calibration points and the solved projector
  are saved with the Advanced Output setup (Save & Close, and in Advanced
  Output presets).
- LAVMFX remembers the model's **path**, not the model itself. If you move
  or rename the file, the slice shows *Can't load: …* and draws nothing:
  press **Change…** and pick the file again. Calibration points refer to
  model coordinates, so they stay valid if the new file is the same model.
- **Live updates:** re-export the OBJ over the same file while LAVMFX is
  running, and the new shape shows within a second or two. If you moved
  vertices you used as calibration points, re-check those points.

## Troubleshooting

| What you see | Why, and what to do |
|---|---|
| *Can't load: no faces* | The file has no `f` lines (a point cloud or only lines). Export the mesh with faces. |
| *Can't load: line N: …* | Something on that line of the file isn't valid OBJ. Re-export; check that the app exported OBJ and not another format with an `.obj` name. |
| *Can't load: No such file…* | The file was moved or renamed: **Change…**. |
| Nothing drawn, no error | The camera doesn't see the object (it's behind or beside the camera). Press **Frame**, or **Clear** a bad calibration. |
| *The object isn't in the picture* (when picking) | Same as above: **Frame** first, then pick. |
| *needs 6 different mesh points or more* | Add points. The same model point picked twice counts once. |
| *the points are all on one plane* | All your points are on one face (or one flat level). Add points on other faces, at a different depth. |
| *the points don't pin the projector down* | The points are spread badly (for example a flat set plus points on a line toward the projector). Add points elsewhere on the object. |
| Large error after solving | A point is on the wrong spot or the wrong corner; or the model doesn't match the real object (wrong proportions, a part missing). |
| Picture fits at the points but slides off in between | The model's shape differs from the object there; fix the model, or add points in that area to see where it disagrees. |
| Texture looks stretched on some faces | Those faces' UVs are squeezed in the UV map; unwrap them with the real proportions, or let LAVMFX box-map (export without UVs). |
| Faces show the wrong part of the content | The UV layout and the composition layout don't match; render the UV layout as a template and build the content on it. |
| Editor gets slow | The model is very dense: decimate it. With many points, only every few points is shown as a dot. |

## Limits

- **Lens distortion** isn't modelled: the projector is treated as a perfect
  pinhole with lens shift. Calibration absorbs most of a normal projector
  lens; strong wide-angle or fisheye lenses won't line up everywhere.
- Triangles that reach behind the projector are left out, not cut at the
  lens. Only matters when the projector is inside or very close to the model.
- Hidden model points still show as dots while picking.
- Normals, materials, and smoothing groups aren't used. There's no lighting
  or shading: the content is shown as it is.
- One projector per screen. For several projectors on one object, make one
  screen per projector, each with its own object slice and calibration.

## Reference

**3D Object section** (Advanced Output › slice › Output Transformation):

| Control | What it does |
|---|---|
| Load OBJ… / Change… | Pick the model file. Loading places the camera so the whole object is in view. |
| Frame | Point the camera at the object so all of it is in the picture (hand placement only). |
| Remove | Back to a flat slice. |
| Object › Position X / Y / Z | Move the model (model units). |
| Object › Rotation X / Y / Z | Turn the model, in degrees, about X, then Y, then Z. |
| Object › Scale | Uniform scale. |
| Projector › Position X / Y / Z | Where the projector's lens is. |
| Projector › Look at X / Y / Z | The point the projector aims at. |
| Projector › Field of view | Vertical opening angle in degrees (smaller = more zoom). |
| Projector › Roll | Turn the picture around the viewing direction. |
| Calibration › Pick on canvas | Pick and move calibration points on the canvas (see above). |
| Calibration › point rows | Model point (X, Y, Z) and screen pixel (X, Y) of each pair; click a row to select it, drag the numbers to move it, × removes it. |
| Solve | Work the projector out from the points (6 or more). Picking solves on its own after each change. |
| Clear | Forget the solved projector; back to the hand placement. |

**Keys while picking:** arrows nudge the selected point by 1 px (Shift:
0.1 px) · Delete / Backspace removes it · Esc ends picking.

**OBJ support:** `v` (positions), `vt` (texture coordinates), `f` (faces,
any number of corners; `v`, `v/vt`, `v/vt/vn` and `v//vn` forms; negative
indices). Everything else is ignored. Faces without texture coordinates are
box-mapped.
