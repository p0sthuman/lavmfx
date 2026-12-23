//! The MCP tools: each one is a call to the app's REST API (the
//! Arena-shaped `/api/v1/composition/…` or LAVMFX's own `/api/v1/lavmfx/…`).

use serde_json::{Value as J, json};

/// Answers above this many characters are cut (a whole 10 000-slot
/// composition is several MB of JSON).
const MAX_TEXT: usize = 100_000;

/// Talks to the app. A trait so the tools can be tested without one.
pub trait Api {
    /// `(status, body)` of one request; `Err` when the app can't be reached.
    fn call(&self, method: &str, path: &str, body: Option<&J>) -> Result<(u16, String), String>;
}

struct Tool {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    read_only: bool,
    schema: fn() -> J,
}

fn no_args() -> J {
    json!({ "type": "object", "properties": {} })
}

fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "get_overview",
            title: "Composition overview",
            description: "Start here. Short summary of the open composition: name, file, resolution, BPM, decks, \
                number of columns, layer groups, the selected layer / clip, and per layer its name, the playing clip \
                (column and name), opacity, bypass and how many slots are filled. Give 'layer' to also list that \
                layer's filled slots (column and clip name). Layers, columns and clips are numbered from 1, as in \
                control addresses.",
            read_only: true,
            schema: || {
                json!({ "type": "object", "properties": {
                    "layer": { "type": "integer", "minimum": 1, "description": "List this layer's filled slots too." }
                }})
            },
        },
        Tool {
            name: "get_object",
            title: "Get composition object",
            description: "Full JSON of one object, in the REST shape VJ controllers use: '' or 'composition' (everything; \
                can be very large), 'layers/2', 'layers/2/clips/3', 'columns/1', 'decks/1', 'layergroups/1', \
                'layers/selected', 'clips/selected'. Each parameter shows value, min/max, options. Prefer \
                get_overview and get_parameters for big compositions.",
            read_only: true,
            schema: || {
                json!({ "type": "object", "properties": {
                    "path": { "type": "string", "description": "Object path below /composition, e.g. 'layers/1/clips/2'." }
                }})
            },
        },
        Tool {
            name: "list_parameters",
            title: "List parameter addresses",
            description: "Control addresses of the parameters in the active deck, e.g. \
                '/composition/layers/2/video/opacity' or '/composition/layers/1/video/effects/blur/blurriness'. \
                Filter with a case-insensitive substring; results are capped by 'limit'.",
            read_only: true,
            schema: || {
                json!({ "type": "object", "properties": {
                    "filter": { "type": "string", "description": "Substring to match, e.g. 'layers/2/' or 'opacity'." },
                    "limit": { "type": "integer", "minimum": 1, "default": 200 }
                }})
            },
        },
        Tool {
            name: "get_parameters",
            title: "Read parameters",
            description: "Current state of parameters by control address: value in the parameter's own units, \
                valuetype, min/max, choice options. 'selectedlayer' / 'selectedclip' may stand for a layer / clip. \
                null for an address that isn't a parameter.",
            read_only: true,
            schema: || {
                json!({ "type": "object", "required": ["addresses"], "properties": {
                    "addresses": { "type": "array", "items": { "type": "string" }, "minItems": 1 }
                }})
            },
        },
        Tool {
            name: "set_parameter",
            title: "Set a parameter",
            description: "Set one parameter by control address. Numbers are in the parameter's own units (BPM, \
                pixels, 0..1 opacity) unless normalized=true (then 0..1 over its min..max). Choices take the option \
                text or its index (from 0); booleans take true/false. The outcome 'ignored' means it had that value \
                already. Undoable.",
            read_only: false,
            schema: || {
                json!({ "type": "object", "required": ["address", "value"], "properties": {
                    "address": { "type": "string", "description": "e.g. '/composition/tempocontroller/tempo'" },
                    "value": { "type": ["number", "string", "boolean"] },
                    "normalized": { "type": "boolean", "default": false }
                }})
            },
        },
        Tool {
            name: "patch_object",
            title: "Patch composition object",
            description: "Write several parameter values at once with partial REST JSON, e.g. path 'layers/1' and \
                patch {\"video\": {\"opacity\": {\"value\": 0.5}}, \"bypassed\": {\"value\": false}}. Only values change \
                ('value', or 'index' of a choice); lists match by position. Undoable.",
            read_only: false,
            schema: || {
                json!({ "type": "object", "required": ["path", "patch"], "properties": {
                    "path": { "type": "string", "description": "Object path below /composition, as in get_object." },
                    "patch": { "type": "object" }
                }})
            },
        },
        Tool {
            name: "trigger",
            title: "Press a button",
            description: "Send a button press to a control address: '/composition/layers/2/clips/3/connect', \
                '/composition/columns/4/connect', '/composition/layers/1/clear', '/composition/disconnectall', \
                '/composition/decks/2/select', '/composition/tempocontroller/tempotap', \
                '/composition/tempocontroller/resync', '/composition/connectnextcolumn', Media Bin slots \
                '/composition/bins/1/clips/3/connect' (slot 3 of the page bin 1 shows) or \
                '/composition/bins/1/pages/2/clips/3/connect', '/composition/bins/1/connectnextclip' \
                (prev, random), '/composition/bins/1/pages/2/select', '/composition/bins/1/selectnextpage'. \
                '/composition/layers/1/connectnextclip' plays a layer's next clip. \
                A boolean parameter toggles.",
            read_only: false,
            schema: || {
                json!({ "type": "object", "required": ["address"], "properties": {
                    "address": { "type": "string" }
                }})
            },
        },
        Tool {
            name: "connect_clip",
            title: "Play a clip",
            description: "Play (connect) the clip at layer / column of the active deck.",
            read_only: false,
            schema: || {
                json!({ "type": "object", "required": ["layer", "column"], "properties": {
                    "layer": { "type": "integer", "minimum": 1 },
                    "column": { "type": "integer", "minimum": 1 }
                }})
            },
        },
        Tool {
            name: "connect_column",
            title: "Launch a column",
            description: "Play every clip of a column at once.",
            read_only: false,
            schema: || {
                json!({ "type": "object", "required": ["column"], "properties": {
                    "column": { "type": "integer", "minimum": 1 }
                }})
            },
        },
        Tool {
            name: "cue",
            title: "Jump to or set a cue point",
            description: "Cue points of a clip (positions in its file). action 'jump' goes to cue n (1-based), \
                'next' or 'prev'; 'set' puts cue n at the playhead (a new cue without n). Without column \
                it acts on the layer's playing clip. Jumping to a cue of a clip that isn't playing starts it.",
            read_only: false,
            schema: || {
                json!({ "type": "object", "required": ["layer", "action"], "properties": {
                    "layer": { "type": "integer", "minimum": 1 },
                    "column": { "type": "integer", "minimum": 1 },
                    "action": { "type": "string", "enum": ["jump", "next", "prev", "set"] },
                    "cue": { "type": "integer", "minimum": 1 }
                }})
            },
        },
        Tool {
            name: "show_cue",
            title: "Recall a parameter cue",
            description: "Parameter cues are stored looks: parameter values recalled with a fade (Parameter Cues \
                panel). action 'list' answers the cue list (names, \
                fade seconds, stored values); 'go' recalls cue n (1-based) with its fade, or without n the next \
                one after the last recalled (the first when none was); 'back' recalls the one before.",
            read_only: false,
            schema: || {
                json!({ "type": "object", "required": ["action"], "properties": {
                    "action": { "type": "string", "enum": ["list", "go", "back"] },
                    "cue": { "type": "integer", "minimum": 1 }
                }})
            },
        },
        Tool {
            name: "disconnect_all",
            title: "Stop all clips",
            description: "Stop (disconnect) every playing clip.",
            read_only: false,
            schema: no_args,
        },
        Tool {
            name: "list_effects",
            title: "List video effects",
            description: "Video effects that add_effect accepts: built-in, ISF shaders and FFGL plugins. 'renders' is \
                false for effects that load but don't draw yet.",
            read_only: true,
            schema: || {
                json!({ "type": "object", "properties": {
                    "filter": { "type": "string", "description": "Case-insensitive substring of the name." }
                }})
            },
        },
        Tool {
            name: "add_effect",
            title: "Add a video effect",
            description: "Add a video effect to a chain. target: '/composition', '/composition/layers/2', \
                '/composition/layers/2/clips/3', '/composition/layergroups/1', '/composition/selectedlayer' or \
                '/composition/selectedclip'. Answers the effect's 1-based index in the chain and its address; \
                its parameters are under that address (see list_parameters). Undoable.",
            read_only: false,
            schema: || {
                json!({ "type": "object", "required": ["target", "effect"], "properties": {
                    "target": { "type": "string" },
                    "effect": { "type": "string", "description": "Name or display name from list_effects." },
                    "position": { "type": "integer", "minimum": 1, "description": "1-based place in the chain; default: the end." }
                }})
            },
        },
        Tool {
            name: "remove_effect",
            title: "Remove a video effect",
            description: "Remove the effect at a 1-based index from a chain (target as in add_effect). The built-in \
                Transform effect can't be removed. Undoable.",
            read_only: false,
            schema: || {
                json!({ "type": "object", "required": ["target", "index"], "properties": {
                    "target": { "type": "string" },
                    "index": { "type": "integer", "minimum": 1 }
                }})
            },
        },
        Tool {
            name: "list_sources",
            title: "List video sources",
            description: "Generated video sources (built-in and ISF) that load_clip accepts as 'source'.",
            read_only: true,
            schema: no_args,
        },
        Tool {
            name: "load_clip",
            title: "Load a clip slot",
            description: "Put a media file (absolute path on the machine running LAVMFX) or a generated source into \
                the slot at layer / column of the active deck, replacing what is there. Columns are added when \
                needed. play=true also plays it. Undoable.",
            read_only: false,
            schema: || {
                json!({ "type": "object", "required": ["layer", "column"], "properties": {
                    "layer": { "type": "integer", "minimum": 1 },
                    "column": { "type": "integer", "minimum": 1 },
                    "file": { "type": "string" },
                    "source": { "type": "string" },
                    "play": { "type": "boolean", "default": false }
                }})
            },
        },
        Tool {
            name: "undo",
            title: "Undo",
            description: "Undo the last change to the composition (as Ctrl+Z in the app).",
            read_only: false,
            schema: no_args,
        },
        Tool {
            name: "redo",
            title: "Redo",
            description: "Redo the last undone change.",
            read_only: false,
            schema: no_args,
        },
        Tool {
            name: "open_composition",
            title: "Open a composition",
            description: "Open a .lavmfx composition, or import an Arena .avc, by absolute path on the machine running \
                LAVMFX. Stops what is playing. Refused when the open composition has unsaved changes, unless \
                discard_unsaved=true: ask the user before discarding.",
            read_only: false,
            schema: || {
                json!({ "type": "object", "required": ["file"], "properties": {
                    "file": { "type": "string" },
                    "discard_unsaved": { "type": "boolean", "default": false }
                }})
            },
        },
        Tool {
            name: "save_composition",
            title: "Save the composition",
            description: "Save to the current file, or to 'file' (absolute path; .lavmfx is added), which then becomes \
                the current file. An existing other file is only replaced with overwrite=true. Answers the file saved.",
            read_only: false,
            schema: || {
                json!({ "type": "object", "properties": {
                    "file": { "type": "string" },
                    "overwrite": { "type": "boolean", "default": false }
                }})
            },
        },
        Tool {
            name: "new_composition",
            title: "New composition",
            description: "Start an empty composition (3 layers, 8 columns). Stops what is playing. Refused with unsaved \
                changes unless discard_unsaved=true: ask the user before discarding.",
            read_only: false,
            schema: || {
                json!({ "type": "object", "properties": {
                    "discard_unsaved": { "type": "boolean", "default": false }
                }})
            },
        },
        Tool {
            name: "add_layer",
            title: "Add a layer",
            description: "Add an empty layer. position: the 1-based place it takes (1 = bottom); default: on top. \
                Answers its number. Undoable.",
            read_only: false,
            schema: position_schema,
        },
        Tool {
            name: "remove_layer",
            title: "Remove a layer",
            description: "Remove a layer with all its clips (in every deck); layers above move down one. The last \
                layer stays. Undoable.",
            read_only: false,
            schema: || {
                json!({ "type": "object", "required": ["layer"], "properties": {
                    "layer": { "type": "integer", "minimum": 1 }
                }})
            },
        },
        Tool {
            name: "add_column",
            title: "Add a column",
            description: "Add an empty column in the active deck. position: the 1-based place it takes; default: at \
                the end. Answers its number. Undoable.",
            read_only: false,
            schema: position_schema,
        },
        Tool {
            name: "remove_column",
            title: "Remove a column",
            description: "Remove a column of the active deck with its clips; later columns move left one. The last \
                column stays. Undoable.",
            read_only: false,
            schema: || {
                json!({ "type": "object", "required": ["column"], "properties": {
                    "column": { "type": "integer", "minimum": 1 }
                }})
            },
        },
        Tool {
            name: "list_audio_effects",
            title: "List audio effects",
            description: "Audio effects that add_audio_effect accepts.",
            read_only: true,
            schema: no_args,
        },
        Tool {
            name: "add_audio_effect",
            title: "Add an audio effect",
            description: "Add an audio effect to the audio chain of the composition, a layer group, a layer or a clip \
                (target as in add_effect; a clip needs audio). Answers its 1-based index and address; its \
                parameters (0..1) are under that address. Undoable.",
            read_only: false,
            schema: || {
                json!({ "type": "object", "required": ["target", "effect"], "properties": {
                    "target": { "type": "string" },
                    "effect": { "type": "string" },
                    "position": { "type": "integer", "minimum": 1 }
                }})
            },
        },
        Tool {
            name: "remove_audio_effect",
            title: "Remove an audio effect",
            description: "Remove the audio effect at a 1-based index from a target's audio chain. Undoable.",
            read_only: false,
            schema: || {
                json!({ "type": "object", "required": ["target", "index"], "properties": {
                    "target": { "type": "string" },
                    "index": { "type": "integer", "minimum": 1 }
                }})
            },
        },
        Tool {
            name: "get_outputs",
            title: "Outputs",
            description: "Where the video goes: output mode (disabled, fullscreen / windowed on a display, advanced), \
                the test card, the system's displays, and in advanced mode the screens with their slices.",
            read_only: true,
            schema: no_args,
        },
        Tool {
            name: "set_outputs",
            title: "Change outputs",
            description: "Change outputs: mode ('disabled', 'fullscreen', 'windowed' with display = 1-based display, \
                'advanced'), test_card on / off, or enable / disable a screen (screen + enabled) or one of its \
                slices (screen + slice + enabled). This changes what the audience sees and is NOT undoable: only \
                do it when the user asked. Answers the new state.",
            read_only: false,
            schema: || {
                json!({ "type": "object", "properties": {
                    "mode": { "type": "string", "enum": ["disabled", "fullscreen", "windowed", "advanced"] },
                    "display": { "type": "integer", "minimum": 1 },
                    "test_card": { "type": "boolean" },
                    "screen": { "type": "integer", "minimum": 1 },
                    "slice": { "type": "integer", "minimum": 1 },
                    "enabled": { "type": "boolean" }
                }})
            },
        },
        Tool {
            name: "snapshot",
            title: "Look at the output",
            description: "A picture of the composition as it is rendered now (before output mapping), as a PNG \
                image. width: pixels wide (default 512; larger costs more).",
            read_only: true,
            schema: || {
                json!({ "type": "object", "properties": {
                    "width": { "type": "integer", "minimum": 16, "maximum": 1920, "default": 512 }
                }})
            },
        },
        Tool {
            name: "get_signals",
            title: "Signals",
            description: "The signal bus: named values, math, formulas, LFOs, step sequencers, gesture loopers and control panels that \
                parameters can follow. Each has a name, type (value, math, formula, lfo, sequencer, looper or panel), its value (with min, max) or formula, \
                this frame's output 'out', an 'error' when a formula can't run (it outputs 0), and for values, \
                LFOs and sequencers the control address (set_parameter works on a value's address, an LFO's \
                <address>/length, /phase, /width and a sequencer's <address>/length, /position; trigger \
                <address>/restart, and a sequencer's /next, /prev). Math signals list from and math: the steps with each one's result. LFOs also list wave, unit, mode, length, \
                phase, width and a 'recording' {signal, done 0..1} while one runs. Sequencers list advance, \
                direction, steps, length, position, skip (step numbers), step (playing now, from 1) and tracks: \
                each track is a signal of its own {name, kind, out, values per step, glide, count (index), \
                gate (bool), colour (colour tracks)}. Loopers list source (input, a signal or a parameter \
                address), input (own fader), bars (0 = until the next press), quantise, state (Stopped, \
                Recording, Playing, Overdub, Replace), waiting {action, at_beat} while a press waits for its \
                line, and length_beats; their presses are <address>/record, /play, /playonce, /overdub, \
                /replace, /stop (trigger) and the fader <address>/input. Panels list cols, rows and controls {name, \
                kind, at, size, address (set_parameter works on it; pads: <address>/x, /y; multi-sliders: \
                <address>/sliders/<n>, <address>/toggles/<n>), value(s), expression, signals: the signals it gives with their out}.",
            read_only: true,
            schema: no_args,
        },
        Tool {
            name: "get_senders",
            title: "Senders",
            description: "What is sent out: each sender's number, its signal or parameter address, destination (osc, \
                midi or dmx with its settings), range and whether it's enabled. Edit with edit_signals (send, \
                set_sender, unsend).",
            read_only: true,
            schema: no_args,
        },
        Tool {
            name: "edit_signals",
            title: "Edit signals and bind them to parameters",
            description: "Edit the signal bus (undoable). Signals are named by name (case, spaces and _ ignored).\n\
                add {type: value | math | formula | lfo | sequencer | looper | panel, name?, value?, min?, max? (value signals: 0 and 1 unless set; parameters read 0..1, formulas any number), formula?, LFO keys?, \
                sequencer keys?, looper keys?} → {name} (a sequencer starts with one number track);\n\
                add {type: track, sequencer, kind? (number, bool, index, colour), name?, track keys?} → {name};\n\
                add {type: control, panel, kind? (slider, button, toggle, xy pad, colour, multi slider, multi toggle: each on or off, multi select: one on at most), name?, \
                control keys?} → {name}: a control on a panel; it is a signal (a pad gives '<name> x' and \
                '<name> y', a multi-slider '<name> s1'…, a multi toggle / select '<name> t1'…); a panel's own keys are cols, rows (grid cells);\n\
                control keys: value (slider, toggle), x, y (pad), values (multi-slider; multi toggle / select: true / false), toggles (how many, 2..32), labels (a text per toggle, \"\" = its number), layers (multi select: toggle n selects layer n, the lit one is the selected layer; it then shows the layers' names, not its labels), colour (\"#rrggbb\"), \
                sliders (2..32), horizontal (multi-slider: faders on their side), orientation (slider: auto by its shape, vertical, horizontal), snap (slider: how many positions it snaps to, e.g. one per option of a list it picks from; 0 = smooth), at [column, row] from 0, size [columns, rows], expression ($VAL is the \
                hand-set value, other signals by name; \"\" removes it);\n\
                export {name} → {panel}: a control panel as a file; import {panel} → {name};\n\
                remove {name} (a track or control too); set {name, value?, min?, max? | formula?, rename?, LFO, sequencer, track, control or \
                looper keys?};\n\
                looper keys: source (\"input\": its own fader; a signal name; a parameter address starting with \
                /), bars (take length, 0..64; 0 = until the next press), quantise (off, beat, bar: starts and \
                ends wait for the next line), input (0..1, its fader), press (record, play, once, overdub: \
                write where the input moves, replace: write everything, stop, clear: throw the take away). \
                Bind a parameter to the looper that records it to make it play the loop back;\n\
                sequencer keys: advance (beats: one step per length beats on the clock's grid; seconds; position: \
                position 0..1 across the steps; manual: next / prev), direction (forward, backward, ping-pong, \
                random), steps (1..64), length (one step, 0.01..16), position (0..1), skip (list of step numbers \
                to pass over, replaces), restart / next / prev: true;\n\
                track keys: kind, glide (hold, linear, smooth, ease in, ease out: number and colour tracks), \
                count (index tracks: choices; out = index / (count - 1)), gate (bool tracks: on part of the step), \
                values (from step 1: numbers, bools 0 / 1, indices from 0; colour tracks: \"#rrggbb\" texts);\n\
                math keys: from (a signal's name or a number) and math, the list of steps {op, by?, on?} worked through in \
                order (replaces all): op add, subtract, multiply, divide, average, highest, lowest, power, invert (1 - x), \
                absolute, wrap (the part after the point), limit (0..1), steps (that many levels), above (1 from 'by' up, \
                else 0), smooth ('by' seconds), fall (up at once, down from 1 to 0 in 'by' seconds); by: a number or a signal's name. Easier for people to edit than a formula;\n\
                LFO keys: wave (sine, triangle, saw up, saw down, square, random, smooth random, curve), \
                unit (beats: on the clock's grid; seconds), mode (loop, bounce, once: plays after a restart), \
                length (0.01..64 beats or seconds), phase (0..1 offset), width (0..1: triangle peak, square on \
                time), restart: true, record: signal name (one cycle of it becomes the curve; null stops);\n\
                bind {address (a range parameter, or a colour parameter with a colour track), signal, combine? (Last Changed, Add, Multiply, Max, Min), \
                transform? {invert, lo, hi (0..1 of the parameter's range the signal covers), steps, smooth \
                (seconds), deadband, formula (parameter units: $VAL, $MIN, $MAX)}} → {inputs}; \
                any other address (a command or switch, e.g. '/composition/bins/1/connectnextclip', \
                '/composition/bins/1/autoeject', a layer's bypassed) gets a link: mode? (press: pressed each \
                time the signal rises through 0.5; follow, default: its value sent when it changes) → {link};\n\
                unbind {address, signal? (none = all); the last one going puts back the value from before the inputs};\n\
                send {signal | address (a range parameter), to (osc, midi, dmx), sender keys?} → {sender}: send it \
                out to other apps, controllers or lights; set_sender {sender, to?, sender keys?} and unsend \
                {sender} take its number (get_senders);\n\
                sender keys: enabled, range [lo, hi] (what 0 and 1 are sent as: MIDI 0..127, pitch bend 0..16383, \
                DMX 0..255, 16 bit 0..65535, OSC any); osc: osc_address, host (\"ip:port\", \"\" = the app's OSC \
                output), argument (float by default; impulse = no value, once per press; colour and colour text need \
                a colour signal); midi: device (output port name, \"\" = all ticked in Preferences), message (cc, note, pitch \
                bend), channel (1..16), number; dmx: protocol (art-net, sacn), ip, universe, channel (1..512), \
                fine (16 bit).\n\
                Formulas: + - * / % ^, comparisons, and / or / not, a ? b : c, min max avg clamp mix step pow \
                abs sqrt sin cos tan exp log floor ceil round fract sign, pi, $BEATS, $TEMPO, other signals by \
                name with spaces as _. A parameter with several signals follows the one that moved last \
                (Last Changed, its own value included) unless combine says otherwise.\n\
                FFT Low, FFT Mid and FFT High (type fft, always there; the user's own tracks too, by their names) are the levels of the audio input's \
                tracks: bind makes the parameter follow one (no combine / transform), formulas read fft_low….",
            read_only: false,
            schema: || {
                let mut j = json!({ "type": "object", "required": ["action"], "properties": {
                    "action": { "type": "string", "enum": SIGNAL_EDITS },
                    "type": { "type": "string", "enum": ["value", "math", "formula", "lfo", "sequencer", "track", "looper",
                        "panel", "control"] },
                    "sequencer": { "type": "string" },
                    "advance": { "type": "string", "enum": ["beats", "seconds", "position", "manual"] },
                    "direction": { "type": "string", "enum": ["forward", "backward", "ping-pong", "random"] },
                    "steps": { "type": "integer", "minimum": 1, "maximum": 64 },
                    "position": { "type": "number", "minimum": 0, "maximum": 1 },
                    "skip": { "type": "array", "items": { "type": "integer", "minimum": 1 } },
                    "next": { "type": "boolean" },
                    "prev": { "type": "boolean" },
                    "kind": { "type": "string", "enum": ["number", "bool", "index", "colour",
                        "slider", "button", "toggle", "xy pad", "multi slider", "multi toggle", "multi select"] },
                    "glide": { "type": "string", "enum": ["hold", "linear", "smooth", "ease in", "ease out"] },
                    "count": { "type": "integer", "minimum": 2, "maximum": 64 },
                    "gate": { "type": "number", "minimum": 0, "maximum": 1 },
                    "values": { "type": "array" },
                    "wave": { "type": "string", "enum": ["sine", "triangle", "saw up", "saw down", "square",
                        "random", "smooth random", "curve"] },
                    "unit": { "type": "string", "enum": ["beats", "seconds"] },
                    "mode": { "type": "string", "enum": ["loop", "bounce", "once"] },
                    "length": { "type": "number", "minimum": 0.01, "maximum": 64 },
                    "phase": { "type": "number", "minimum": 0, "maximum": 1 },
                    "width": { "type": "number", "minimum": 0, "maximum": 1 },
                    "restart": { "type": "boolean" },
                    "record": { "type": ["string", "null"] },
                    "name": { "type": "string" },
                    "value": { "type": "number" },
                    "min": { "type": "number" },
                    "max": { "type": "number" },
                    "formula": { "type": "string" },
                    "rename": { "type": "string" },
                    "address": { "type": "string" },
                    "signal": { "type": "string" },
                    "combine": { "type": "string", "enum": ["Last Changed", "Add", "Multiply", "Max", "Min"] },
                    "transform": { "type": "object" }
                }});
                // A second table: one `json!` with everything hits the macro's recursion limit.
                let sender = json!({
                    "from": { "type": ["string", "number"] },
                    "math": { "type": "array", "items": { "type": "object", "required": ["op"] } },
                    "sender": { "type": "integer", "minimum": 1 },
                    "to": { "type": "string", "enum": ["osc", "midi", "dmx"] },
                    "enabled": { "type": "boolean" },
                    "range": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 },
                    "osc_address": { "type": "string" },
                    "host": { "type": "string" },
                    "argument": { "type": "string",
                        "enum": ["float", "int", "true / false", "impulse", "colour", "colour text"] },
                    "device": { "type": "string" },
                    "message": { "type": "string", "enum": ["cc", "note", "pitch bend"] },
                    "channel": { "type": "integer", "minimum": 1, "maximum": 512 },
                    "number": { "type": "integer", "minimum": 0, "maximum": 127 },
                    "protocol": { "type": "string", "enum": ["art-net", "sacn"] },
                    "ip": { "type": "string" },
                    "universe": { "type": "integer", "minimum": 0 },
                    "fine": { "type": "boolean" },
                });
                if let (Some(p), J::Object(sender)) = (j["properties"].as_object_mut(), sender) {
                    p.extend(sender);
                }
                // Panel and control keys.
                for (k, s) in [
                    // A panel's name, or (import) an exported panel.
                    ("panel", json!({ "type": ["string", "object"] })),
                    ("cols", json!({ "type": "integer", "minimum": 1, "maximum": 32 })),
                    ("rows", json!({ "type": "integer", "minimum": 1, "maximum": 32 })),
                    ("x", json!({ "type": "number", "minimum": 0, "maximum": 1 })),
                    ("y", json!({ "type": "number", "minimum": 0, "maximum": 1 })),
                    ("colour", json!({ "type": "string" })),
                    ("sliders", json!({ "type": "integer", "minimum": 2, "maximum": 32 })),
                    ("horizontal", json!({ "type": "boolean" })),
                    (
                        "orientation",
                        json!({ "type": "string", "enum": ["auto", "vertical", "horizontal"] }),
                    ),
                    ("snap", json!({ "type": "integer", "minimum": 0, "maximum": 128 })),
                    ("toggles", json!({ "type": "integer", "minimum": 2, "maximum": 32 })),
                    ("labels", json!({ "type": "array", "items": { "type": "string" } })),
                    ("layers", json!({ "type": "boolean" })),
                    (
                        "at",
                        json!({ "type": "array", "items": { "type": "integer", "minimum": 0 } }),
                    ),
                    (
                        "size",
                        json!({ "type": "array", "items": { "type": "integer", "minimum": 1 } }),
                    ),
                    ("expression", json!({ "type": "string" })),
                ] {
                    j["properties"][k] = s;
                }
                // Looper keys (apart: one json! this big passes the macro's recursion limit).
                j["properties"]["source"] = json!({ "type": "string" });
                j["properties"]["bars"] = json!({ "type": "integer", "minimum": 0, "maximum": 64 });
                j["properties"]["quantise"] = json!({ "type": "string", "enum": ["off", "beat", "bar"] });
                j["properties"]["input"] = json!({ "type": "number", "minimum": 0, "maximum": 1 });
                j["properties"]["press"] = json!({ "type": "string",
                    "enum": ["record", "play", "once", "overdub", "replace", "stop", "clear"] });
                j
            },
        },
        Tool {
            name: "get_bins",
            title: "Media Bins",
            description: "The Media Bins: clip collections that launch onto layers. Each bin has its number, name, \
                control address, shown page, voice (Selected: the selected layer; Mono: always the first target \
                layer; Cycle: the target layers in turn; Poly: a free target layer), trigger (Immediately, \
                Composition, or a beat length the launch waits for), target layers, auto_eject, preload, \
                click_previews (a click in the panel previews instead of playing), autopilot (Off, Next, Previous, Random: what plays, from the next bar on, when a clip has played its Loops; the setting of \
                the layer the bin plays on, so it moves grid clips there too), and \
                its pages. A page lists its clips by slot (null = an empty slot: removed clips leave one, so \
                slot numbers stay put for controllers), with name, file and playing. Play a slot with trigger \
                '/composition/bins/<bin>/clips/<slot>/connect'.",
            read_only: true,
            schema: no_args,
        },
        Tool {
            name: "edit_bins",
            title: "Edit Media Bins",
            description: "Edit the Media Bins (undoable). bin: number (from 1) or name; page: number, default the \
                shown page; slots: numbers from 1.\n\
                new {name?} → {bin}; remove {bin};\n\
                set {bin, name?, voice? (Selected, Mono, Cycle, Poly), trigger? (Immediately, Composition, \
                8 Bars … 1/4 Bar), layers? (layer numbers), auto_eject?, preload?, click_previews?, autopilot? (Off, Next, \
                Previous, Random), page? (the page shown)};\n\
                add_page {bin, name?} → {page}; remove_page {bin, page};\n\
                add_files {bin, page?, files (media file paths)} → {page, slots, skipped};\n\
                copy_clip {bin, page?, layer, column} (a grid clip) → {page, slot};\n\
                remove_clips {bin, page?, slots} (leaves empty slots) → {removed};\n\
                close_gaps {bin, page?} (closes up the empty slots; later slots move) → {closed}.",
            read_only: false,
            schema: || {
                json!({ "type": "object", "required": ["action"], "properties": {
                    "action": { "type": "string", "enum": BIN_EDITS },
                    "bin": { "type": ["integer", "string"] },
                    "name": { "type": "string" },
                    "page": { "type": "integer", "minimum": 1 },
                    "voice": { "type": "string", "enum": ["Selected", "Mono", "Cycle", "Poly"] },
                    "trigger": { "type": "string" },
                    "layers": { "type": "array", "items": { "type": "integer", "minimum": 1 } },
                    "auto_eject": { "type": "boolean" },
                    "preload": { "type": "boolean" },
                    "click_previews": { "type": "boolean" },
                    "autopilot": { "type": "string", "enum": ["Off", "Next", "Previous", "Random"] },
                    "files": { "type": "array", "items": { "type": "string" } },
                    "layer": { "type": "integer", "minimum": 1 },
                    "column": { "type": "integer", "minimum": 1 },
                    "slots": { "type": "array", "items": { "type": "integer", "minimum": 1 } }
                }})
            },
        },
        Tool {
            name: "get_mixers",
            title: "Two-channel mixers",
            description: "The two-channel mixers: each fades between two layers or groups, a and b (null = nothing), \
                video and audio. Lists number, name, control address, fader (0 = a, 1 = b), level_a and level_b \
                (what each side is multiplied by now), fading_to while a fade runs, curve_a, curve_b, time \
                (seconds a fade takes) and auto_fade.",
            read_only: true,
            schema: no_args,
        },
        Tool {
            name: "edit_mixers",
            title: "Edit two-channel mixers",
            description: "Add, change or remove two-channel mixers (undoable, except the fader). mixer: number \
                (from 1) or name.\n\
                add {name?, settings?} → {mixer}; set {mixer, rename?, settings?} → {mixer}; remove {mixer};\n\
                settings: a, b ({layer: n}, {group: n} or null), curve_a, curve_b (Linear, Gentle: equal power, \
                Fast: full from the middle, Late: starts in the middle, Cut, Hold: full until the other side is \
                fully in), time (seconds, 0..60), auto_fade (launching a clip on a side fades to it), fader \
                (0..1, jumps).\n\
                To fade, use trigger on '<address>/fade' (to the other side), '/fadea', '/fadeb'; '/cut', \
                '/cuta', '/cutb' switch at once. set_parameter works on '<address>/fader' and '/time'.",
            read_only: false,
            schema: || {
                let side = json!({ "type": ["object", "null"], "properties": {
                    "layer": { "type": "integer", "minimum": 1 },
                    "group": { "type": "integer", "minimum": 1 }
                }});
                let curve = json!({ "type": "string", "enum": ["Linear", "Gentle", "Fast", "Late", "Cut", "Hold"] });
                json!({ "type": "object", "required": ["action"], "properties": {
                    "action": { "type": "string", "enum": MIXER_EDITS },
                    "mixer": { "type": ["integer", "string"] },
                    "name": { "type": "string" },
                    "rename": { "type": "string" },
                    "a": side.clone(),
                    "b": side,
                    "curve_a": curve.clone(),
                    "curve_b": curve,
                    "time": { "type": "number", "minimum": 0, "maximum": 60 },
                    "auto_fade": { "type": "boolean" },
                    "fader": { "type": "number", "minimum": 0, "maximum": 1 }
                }})
            },
        },
        Tool {
            name: "get_timeline",
            title: "Show timeline",
            description: "The show timeline: tracks (each plays on a layer, 1-based) holding clips (id, source: \
                File / Grid clip id / Generator, start, length, in_point, speed, fade_in, fade_out, all in \
                seconds), cue marks (time, parameter cue number) and animation lanes (control address, keys of \
                time / value / curve), plus the time source, loop region, end, playing and the playhead time.",
            read_only: true,
            schema: no_args,
        },
        Tool {
            name: "edit_timeline",
            title: "Edit the show timeline",
            description: "Edit the show timeline (undoable). Tracks, layers, columns, lanes and cues are 1-based; \
                clips and marks by the id get_timeline shows. Actions and their fields:\n\
                add_track {layer?, name?} → {track}; set_track {track, layer? (null = none), name?, mute?}; \
                remove_track {track};\n\
                add_clip {track, one of file / source (generator name) / grid {layer, column}, start?, length?, \
                in_point?, speed?, fade_in?, fade_out?, name?} → {id}; set_clip {id, any clip field, track? to \
                move it}; remove_clip {id}; split_clip {id, time} → {id of the right half};\n\
                add_mark {time, cue} → {id}; remove_mark {id};\n\
                add_lane {address} → {lane}; set_lane {lane, mute}; remove_lane {lane}; \
                add_key {lane, time, value (0..1 for range parameters, true / false, text; int: true for a \
                choice index), curve? (Linear, Smooth, Ease In, Ease Out)}; remove_key {lane, time};\n\
                set {source? (internal, smpte, beats), offset?, looping?, region? {start, end} or null}.",
            read_only: false,
            schema: || {
                json!({ "type": "object", "required": ["action"], "properties": {
                    "action": { "type": "string", "enum": TIMELINE_EDITS.iter().map(|(a, _)| *a).collect::<Vec<_>>() },
                    "track": { "type": "integer", "minimum": 1 },
                    "layer": { "type": ["integer", "null"], "minimum": 1 },
                    "lane": { "type": "integer", "minimum": 1 },
                    "cue": { "type": "integer", "minimum": 1 },
                    "id": { "type": "integer" },
                    "name": { "type": "string" },
                    "mute": { "type": "boolean" },
                    "file": { "type": "string" },
                    "source": { "type": "string" },
                    "grid": { "type": "object", "properties": {
                        "layer": { "type": "integer", "minimum": 1 },
                        "column": { "type": "integer", "minimum": 1 }
                    }},
                    "start": { "type": "number", "minimum": 0 },
                    "length": { "type": "number", "minimum": 0 },
                    "in_point": { "type": "number", "minimum": 0 },
                    "speed": { "type": "number" },
                    "fade_in": { "type": "number", "minimum": 0 },
                    "fade_out": { "type": "number", "minimum": 0 },
                    "time": { "type": "number" },
                    "address": { "type": "string" },
                    "value": {},
                    "int": { "type": "boolean" },
                    "curve": { "type": "string" },
                    "offset": { "type": "number" },
                    "looping": { "type": "boolean" },
                    "region": { "type": ["object", "null"] }
                }})
            },
        },
        Tool {
            name: "timeline_transport",
            title: "Play or stop the show",
            description: "Play, stop or seek the show timeline (time = show seconds), or render it to a movie file \
                (action 'render': frame by frame, with the format, frame rate and sound of Preferences › \
                Recording; get_timeline shows its progress as 'rendering' 0..1). Playing or rendering the show \
                takes over the layers its tracks play on, in front of the audience: only do it when the user \
                asked.",
            read_only: false,
            schema: || {
                json!({ "type": "object", "required": ["action"], "properties": {
                    "action": { "type": "string", "enum": ["play", "stop", "seek", "render"] },
                    "time": { "type": "number", "minimum": 0 }
                }})
            },
        },
    ]
}

/// edit_timeline actions → REST paths below `/api/v1/lavmfx/timeline/`.
const TIMELINE_EDITS: [(&str, &str); 15] = [
    ("add_track", "tracks/add"),
    ("set_track", "tracks/set"),
    ("remove_track", "tracks/remove"),
    ("add_clip", "clips/add"),
    ("set_clip", "clips/set"),
    ("remove_clip", "clips/remove"),
    ("split_clip", "clips/split"),
    ("add_mark", "marks/add"),
    ("remove_mark", "marks/remove"),
    ("add_lane", "lanes/add"),
    ("set_lane", "lanes/set"),
    ("remove_lane", "lanes/remove"),
    ("add_key", "lanes/keys/add"),
    ("remove_key", "lanes/keys/remove"),
    ("set", "set"),
];

fn position_schema() -> J {
    json!({ "type": "object", "properties": {
        "position": { "type": "integer", "minimum": 1 }
    }})
}

/// Tools that throw away work (still undoable in the app, except opening /
/// new, which drop unsaved changes only when told to).
const DESTRUCTIVE: [&str; 7] = [
    "edit_timeline",
    "remove_effect",
    "remove_layer",
    "remove_column",
    "remove_audio_effect",
    "open_composition",
    "new_composition",
];

/// `edit_signals` actions, each a `signals/<action>` endpoint.
const SIGNAL_EDITS: &[&str] = &[
    "add",
    "remove",
    "set",
    "bind",
    "unbind",
    "export",
    "import",
    "send",
    "set_sender",
    "unsend",
];

/// `edit_bins` actions, each a `bins/<action>` endpoint.
const BIN_EDITS: &[&str] = &[
    "new",
    "remove",
    "set",
    "add_page",
    "remove_page",
    "add_files",
    "copy_clip",
    "remove_clips",
    "close_gaps",
];

/// `edit_mixers` actions, each a `mixers/<action>` endpoint.
const MIXER_EDITS: &[&str] = &["add", "set", "remove"];

/// `tools/list` result.
pub fn list() -> J {
    let tools: Vec<J> = tools()
        .into_iter()
        .map(|t| {
            json!({
                "name": t.name,
                "title": t.title,
                "description": t.description,
                "inputSchema": (t.schema)(),
                "annotations": {
                    "title": t.title,
                    "readOnlyHint": t.read_only,
                    "destructiveHint": DESTRUCTIVE.contains(&t.name),
                    "openWorldHint": false,
                },
            })
        })
        .collect();
    json!({ "tools": tools })
}

/// `tools/call` result: text content, `isError` when the call failed.
pub fn call(api: &dyn Api, name: &str, args: &J) -> J {
    if let Err(e) = known_args(name, args) {
        return json!({ "content": [{ "type": "text", "text": e }], "isError": true });
    }
    if name == "snapshot" {
        return snapshot(api, args);
    }
    let (text, is_error) = match run(api, name, args) {
        Ok(t) => (t, false),
        Err(e) => (e, true),
    };
    let text = clip(text);
    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
}

/// Refuse arguments the tool doesn't have: a typo would be dropped silently.
fn known_args(name: &str, args: &J) -> Result<(), String> {
    let (Some(tool), Some(args)) = (tools().into_iter().find(|t| t.name == name), args.as_object()) else {
        return Ok(());
    };
    let schema = (tool.schema)();
    let Some(known) = schema["properties"].as_object() else {
        return Ok(());
    };
    let wrong: Vec<String> = args
        .keys()
        .filter(|k| !known.contains_key(*k))
        .map(|k| format!("'{k}'"))
        .collect();
    if wrong.is_empty() {
        return Ok(());
    }
    let known: Vec<&str> = known.keys().map(String::as_str).collect();
    let takes = if known.is_empty() {
        "no arguments".to_owned()
    } else {
        known.join(", ")
    };
    Err(format!("{name} has no {} (it takes {takes})", wrong.join(", ")))
}

/// `snapshot`: the app's PNG as MCP image content.
fn snapshot(api: &dyn Api, args: &J) -> J {
    let width = args.get("width").and_then(J::as_u64).unwrap_or(512);
    let got = send(api, "POST", "/api/v1/lavmfx/snapshot", Some(&json!({ "width": width })))
        .and_then(|t| serde_json::from_str::<J>(&t).map_err(|e| e.to_string()));
    match got {
        Ok(v) if v["png_base64"].is_string() => json!({
            "content": [
                { "type": "image", "data": v["png_base64"], "mimeType": "image/png" },
                { "type": "text", "text": format!("Composition output, {}×{} px", v["width"], v["height"]) },
            ],
            "isError": false,
        }),
        Ok(_) => json!({ "content": [{ "type": "text", "text": "no image in the answer" }], "isError": true }),
        Err(e) => json!({ "content": [{ "type": "text", "text": e }], "isError": true }),
    }
}

fn clip(mut text: String) -> String {
    if text.len() > MAX_TEXT {
        let mut cut = MAX_TEXT;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push_str("\n… (cut: ask for a smaller object, e.g. one layer or clip)");
    }
    text
}

fn str_arg<'a>(args: &'a J, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(J::as_str)
        .ok_or_else(|| format!("'{key}' (text) is required"))
}

fn flag(args: &J, key: &str) -> bool {
    args.get(key).and_then(J::as_bool).unwrap_or(false)
}

/// Control address of a `cue` tool call.
fn cue_address(args: &J) -> Result<String, String> {
    let layer = int_arg(args, "layer")?;
    let base = match args.get("column") {
        Some(_) => format!("/composition/layers/{layer}/clips/{}/cues", int_arg(args, "column")?),
        None => format!("/composition/layers/{layer}/cues"),
    };
    let cue = args.get("cue").map(|_| int_arg(args, "cue")).transpose()?;
    Ok(match (str_arg(args, "action")?, cue) {
        ("jump", Some(n)) => format!("{base}/{n}/jump"),
        ("jump", None) => return Err("'jump' needs 'cue' (or use 'next' / 'prev')".into()),
        ("next", _) => format!("{base}/next"),
        ("prev", _) => format!("{base}/prev"),
        ("set", Some(n)) => format!("{base}/{n}/set"),
        ("set", None) => format!("{base}/add"),
        (a, _) => return Err(format!("unknown action '{a}' (jump, next, prev, set)")),
    })
}

/// Control address of a show_cue go / back (None for 'list').
fn show_cue_address(args: &J) -> Result<Option<String>, String> {
    let cue = args.get("cue").map(|_| int_arg(args, "cue")).transpose()?;
    Ok(Some(match (str_arg(args, "action")?, cue) {
        ("list", _) => return Ok(None),
        ("go", Some(n)) => format!("/composition/cuelist/{n}/go"),
        ("go", None) => "/composition/cuelist/go".into(),
        ("back", _) => "/composition/cuelist/back".into(),
        (a, _) => return Err(format!("unknown action '{a}' (list, go, back)")),
    }))
}

fn int_arg(args: &J, key: &str) -> Result<u64, String> {
    args.get(key)
        .and_then(J::as_u64)
        .filter(|&n| n > 0)
        .ok_or_else(|| format!("'{key}' must be a whole number from 1"))
}

/// `composition/layers/1` from 'layers/1', '/composition/layers/1', ''.
fn object_path(path: &str) -> String {
    let p = path.trim().trim_matches('/');
    let p = p.strip_prefix("composition").unwrap_or(p).trim_matches('/');
    if p.is_empty() {
        "/api/v1/composition".into()
    } else {
        format!("/api/v1/composition/{p}")
    }
}

fn run(api: &dyn Api, name: &str, args: &J) -> Result<String, String> {
    let lav = |m: &str, p: &str, b: Option<&J>| send(api, m, &format!("/api/v1/lavmfx/{p}"), b);
    let press = |address: String| lav("POST", "control", Some(&json!({ "address": address })));
    match name {
        "get_overview" => {
            let full: J = serde_json::from_str(&lav("GET", "overview", None)?).map_err(|e| e.to_string())?;
            let n = full["layers"].as_array().map_or(0, Vec::len);
            let addrs: Vec<String> = (1..=n)
                .map(|l| format!("/composition/layers/{l}/video/opacity"))
                .collect();
            // Opacity is extra: an overview without it beats no overview.
            let opacity: Vec<J> = lav("POST", "read", Some(&json!({ "addresses": addrs })))
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            let layer = args.get("layer").and_then(J::as_u64);
            Ok(pretty(&short_overview(full, &opacity, layer)))
        }
        "get_object" => send(
            api,
            "GET",
            &object_path(args.get("path").and_then(J::as_str).unwrap_or("")),
            None,
        ),
        "list_parameters" => {
            let all: Vec<String> = serde_json::from_str(&lav("GET", "params", None)?).map_err(|e| e.to_string())?;
            let f = args.get("filter").and_then(J::as_str).unwrap_or("").to_lowercase();
            let limit = args.get("limit").and_then(J::as_u64).unwrap_or(200) as usize;
            let hits: Vec<&String> = all.iter().filter(|a| a.to_lowercase().contains(&f)).collect();
            let shown: Vec<&String> = hits.iter().take(limit).copied().collect();
            Ok(pretty(
                &json!({ "total": hits.len(), "shown": shown.len(), "addresses": shown }),
            ))
        }
        "get_parameters" => {
            let a = args
                .get("addresses")
                .filter(|a| a.is_array())
                .ok_or("'addresses' (a list) is required")?;
            let vals: Vec<J> = serde_json::from_str(&lav("POST", "read", Some(&json!({ "addresses": a })))?)
                .map_err(|e| e.to_string())?;
            let map: serde_json::Map<String, J> = a
                .as_array()
                .into_iter()
                .flatten()
                .zip(vals)
                .map(|(k, v)| (k.as_str().unwrap_or_default().to_owned(), v))
                .collect();
            Ok(pretty(&J::Object(map)))
        }
        "set_parameter" => {
            let address = str_arg(args, "address")?;
            let value = args
                .get("value")
                .filter(|v| !v.is_null())
                .ok_or("'value' is required")?;
            let normalized = args.get("normalized").and_then(J::as_bool).unwrap_or(false);
            lav(
                "POST",
                "control",
                Some(&json!({ "address": address, "value": value, "normalized": normalized })),
            )
        }
        "patch_object" => {
            let patch = args
                .get("patch")
                .filter(|p| p.is_object())
                .ok_or("'patch' (an object) is required")?;
            send(api, "PUT", &object_path(str_arg(args, "path")?), Some(patch))
                .map(|t| if t.is_empty() { "ok".into() } else { t })
        }
        "trigger" => press(str_arg(args, "address")?.to_owned()),
        "connect_clip" => press(format!(
            "/composition/layers/{}/clips/{}/connect",
            int_arg(args, "layer")?,
            int_arg(args, "column")?
        )),
        "connect_column" => press(format!("/composition/columns/{}/connect", int_arg(args, "column")?)),
        "cue" => press(cue_address(args)?),
        "show_cue" => match show_cue_address(args)? {
            Some(a) => press(a),
            None => send(api, "GET", "/api/v1/composition/cuelist", None),
        },
        "disconnect_all" => press("/composition/disconnectall".into()),
        "get_timeline" => lav("GET", "timeline", None),
        "get_signals" => lav("GET", "signals", None),
        "get_senders" => lav("GET", "senders", None),
        "edit_signals" => {
            let action = str_arg(args, "action")?;
            if !SIGNAL_EDITS.contains(&action) {
                return Err(format!("unknown action '{action}' ({})", SIGNAL_EDITS.join(", ")));
            }
            let mut body = args.clone();
            if let Some(o) = body.as_object_mut() {
                o.remove("action");
            }
            lav("POST", &format!("signals/{action}"), Some(&body))
        }
        "get_mixers" => lav("GET", "mixers", None),
        "edit_mixers" => {
            let action = str_arg(args, "action")?;
            if !MIXER_EDITS.contains(&action) {
                return Err(format!("unknown action '{action}' ({})", MIXER_EDITS.join(", ")));
            }
            let mut body = args.clone();
            if let Some(o) = body.as_object_mut() {
                o.remove("action");
            }
            lav("POST", &format!("mixers/{action}"), Some(&body))
        }
        "get_bins" => lav("GET", "bins", None),
        "edit_bins" => {
            let action = str_arg(args, "action")?;
            if !BIN_EDITS.contains(&action) {
                return Err(format!("unknown action '{action}' ({})", BIN_EDITS.join(", ")));
            }
            let mut body = args.clone();
            if let Some(o) = body.as_object_mut() {
                o.remove("action");
            }
            lav("POST", &format!("bins/{action}"), Some(&body))
        }
        "edit_timeline" => {
            let action = str_arg(args, "action")?;
            let (_, path) = TIMELINE_EDITS
                .iter()
                .find(|(a, _)| *a == action)
                .ok_or_else(|| format!("unknown timeline action '{action}'"))?;
            let mut body = args.clone();
            if let Some(o) = body.as_object_mut() {
                o.remove("action");
            }
            lav("POST", &format!("timeline/{path}"), Some(&body))
        }
        "timeline_transport" => match str_arg(args, "action")? {
            a @ ("play" | "stop") => lav("POST", &format!("timeline/{a}"), None).map(|_| "ok".into()),
            "render" => lav("POST", "timeline/render", None),
            "seek" => {
                let t = args
                    .get("time")
                    .and_then(J::as_f64)
                    .filter(|t| t.is_finite() && *t >= 0.0)
                    .ok_or("'time' (show seconds, 0 or more) is required")?;
                lav("POST", "timeline/seek", Some(&json!({ "time": t }))).map(|_| "ok".into())
            }
            a => Err(format!("unknown action '{a}' (play, stop, seek, render)")),
        },
        "list_effects" => {
            let all: J = serde_json::from_str(&lav("GET", "effects", None)?).map_err(|e| e.to_string())?;
            Ok(pretty(&filter_names(all, args)))
        }
        "list_sources" => lav("GET", "sources", None),
        "add_effect" => {
            let mut b = json!({ "target": str_arg(args, "target")?, "effect": str_arg(args, "effect")? });
            if let Some(p) = args.get("position") {
                b["position"] = p.clone();
            }
            lav("POST", "effects/add", Some(&b))
        }
        "remove_effect" => lav(
            "POST",
            "effects/remove",
            Some(&json!({ "target": str_arg(args, "target")?, "index": int_arg(args, "index")? })),
        ),
        "load_clip" => {
            let mut b = json!({
                "layer": int_arg(args, "layer")?,
                "column": int_arg(args, "column")?,
                "play": args.get("play").and_then(J::as_bool).unwrap_or(false),
            });
            match (
                args.get("file").and_then(J::as_str),
                args.get("source").and_then(J::as_str),
            ) {
                (Some(f), None) => b["file"] = json!(f),
                (None, Some(s)) => b["source"] = json!(s),
                _ => return Err("give exactly one of 'file' or 'source'".into()),
            }
            lav("POST", "clips/load", Some(&b))
        }
        "undo" => lav("POST", "undo", None),
        "redo" => lav("POST", "redo", None),
        "open_composition" => {
            let b = json!({ "file": str_arg(args, "file")?, "discard_unsaved": flag(args, "discard_unsaved") });
            lav("POST", "composition/open", Some(&b))
        }
        "save_composition" => {
            let mut b = json!({ "overwrite": flag(args, "overwrite") });
            if let Some(f) = args.get("file").and_then(J::as_str) {
                b["file"] = json!(f);
            }
            lav("POST", "composition/save", Some(&b))
        }
        "new_composition" => lav(
            "POST",
            "composition/new",
            Some(&json!({ "discard_unsaved": flag(args, "discard_unsaved") })),
        ),
        "add_layer" | "add_column" => {
            let mut b = json!({});
            if args.get("position").is_some() {
                b["position"] = json!(int_arg(args, "position")?);
            }
            let path = if name == "add_layer" {
                "layers/add"
            } else {
                "columns/add"
            };
            lav("POST", path, Some(&b))
        }
        "remove_layer" => lav(
            "POST",
            "layers/remove",
            Some(&json!({ "layer": int_arg(args, "layer")? })),
        ),
        "remove_column" => lav(
            "POST",
            "columns/remove",
            Some(&json!({ "column": int_arg(args, "column")? })),
        ),
        "list_audio_effects" => lav("GET", "audio-effects", None),
        "add_audio_effect" => {
            let mut b = json!({ "target": str_arg(args, "target")?, "effect": str_arg(args, "effect")? });
            if args.get("position").is_some() {
                b["position"] = json!(int_arg(args, "position")?);
            }
            lav("POST", "audio-effects/add", Some(&b))
        }
        "remove_audio_effect" => lav(
            "POST",
            "audio-effects/remove",
            Some(&json!({ "target": str_arg(args, "target")?, "index": int_arg(args, "index")? })),
        ),
        "get_outputs" => lav("GET", "outputs", None),
        "set_outputs" => {
            let keys = ["mode", "display", "test_card", "screen", "slice", "enabled"];
            let b: serde_json::Map<String, J> = keys
                .iter()
                .filter_map(|k| args.get(*k).map(|v| (k.to_string(), v.clone())))
                .collect();
            if b.is_empty() {
                return Err(format!("give at least one of {}", keys.join(", ")));
            }
            lav("POST", "outputs/set", Some(&J::Object(b)))
        }
        _ => Err(format!("unknown tool {name}")),
    }
}

/// The app's overview without its long lists: per layer the playing clip and
/// a count of filled slots instead of every slot (a big composition lists
/// thousands), the number of columns instead of their names. `layer` keeps
/// that layer's slot list. `opacity[i]` is layer i+1's opacity param JSON.
fn short_overview(mut full: J, opacity: &[J], layer: Option<u64>) -> J {
    if let Some(cols) = full.get("columns").and_then(J::as_array).map(Vec::len) {
        full["columns"] = json!(cols);
    }
    if let Some(layers) = full.get_mut("layers").and_then(J::as_array_mut) {
        for (i, l) in layers.iter_mut().enumerate() {
            let clips = match l.get_mut("clips").map(J::take) {
                Some(J::Array(a)) => a,
                _ => Vec::new(),
            };
            let playing = l.get("playing_column").and_then(J::as_u64).map(|c| {
                let name = clips
                    .iter()
                    .find(|x| x["column"].as_u64() == Some(c))
                    .map(|x| x["name"].clone());
                json!({ "column": c, "name": name })
            });
            let Some(m) = l.as_object_mut() else { continue };
            m.remove("playing_column");
            m.remove("clips");
            m.insert("playing".into(), playing.unwrap_or(J::Null));
            if let Some(v) = opacity.get(i).and_then(|p| p.get("value")) {
                m.insert("opacity".into(), v.clone());
            }
            m.insert("filled_slots".into(), json!(clips.len()));
            if layer == Some(i as u64 + 1) {
                m.insert("clips".into(), J::Array(clips));
            }
        }
    }
    full
}

/// Keep entries whose name or display name contains `args.filter`.
fn filter_names(mut all: J, args: &J) -> J {
    let f = args.get("filter").and_then(J::as_str).unwrap_or("").to_lowercase();
    if f.is_empty() {
        return all;
    }
    if let Some(groups) = all.as_object_mut() {
        for list in groups.values_mut() {
            if let Some(a) = list.as_array_mut() {
                a.retain(|e| {
                    ["name", "display_name"]
                        .iter()
                        .filter_map(|k| e.get(k).and_then(J::as_str))
                        .any(|n| n.to_lowercase().contains(&f))
                });
            }
        }
    }
    all
}

fn pretty(v: &J) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

/// One request; the body (pretty JSON when it is JSON) or an error with the
/// app's message.
fn send(api: &dyn Api, method: &str, path: &str, body: Option<&J>) -> Result<String, String> {
    let (status, text) = api.call(method, path, body)?;
    match status {
        200..=299 => Ok(match serde_json::from_str::<J>(&text) {
            Ok(v) => pretty(&v),
            Err(_) if text.is_empty() => "ok".into(),
            Err(_) => text,
        }),
        503 => Err("LAVMFX is busy (no answer from its frame loop within 3 s); try again".into()),
        _ => Err(format!("LAVMFX answered {status}: {}", text.trim())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn unknown_arguments_are_refused() {
        let e = known_args(
            "edit_signals",
            &json!({ "action": "add", "type": "value", "nme": "typo" }),
        )
        .unwrap_err();
        assert!(e.contains("no 'nme'") && e.contains("name"), "{e}");
        assert!(
            known_args("undo", &json!({ "steps": 2 }))
                .unwrap_err()
                .contains("no arguments")
        );
        assert_eq!(known_args("undo", &J::Null), Ok(()));
        assert_eq!(known_args("cue", &json!({ "layer": 1, "action": "next" })), Ok(()));
    }

    #[test]
    fn show_cue_addresses() {
        let a = |v: J| show_cue_address(&v);
        assert_eq!(
            a(json!({"action": "go", "cue": 2})).unwrap().as_deref(),
            Some("/composition/cuelist/2/go")
        );
        assert_eq!(
            a(json!({"action": "go"})).unwrap().as_deref(),
            Some("/composition/cuelist/go")
        );
        assert_eq!(
            a(json!({"action": "back"})).unwrap().as_deref(),
            Some("/composition/cuelist/back")
        );
        assert_eq!(a(json!({"action": "list"})).unwrap(), None);
        assert!(a(json!({"action": "jump"})).is_err());
    }

    #[test]
    fn cue_addresses() {
        let a = |v: J| cue_address(&v);
        assert_eq!(
            a(json!({"layer": 2, "column": 3, "action": "jump", "cue": 4})).unwrap(),
            "/composition/layers/2/clips/3/cues/4/jump"
        );
        assert_eq!(
            a(json!({"layer": 1, "action": "next"})).unwrap(),
            "/composition/layers/1/cues/next"
        );
        assert_eq!(
            a(json!({"layer": 1, "action": "set"})).unwrap(),
            "/composition/layers/1/cues/add"
        );
        assert_eq!(
            a(json!({"layer": 1, "column": 1, "action": "set", "cue": 2})).unwrap(),
            "/composition/layers/1/clips/1/cues/2/set"
        );
        assert!(a(json!({"layer": 1, "action": "jump"})).is_err());
        assert!(a(json!({"layer": 1, "action": "dance"})).is_err());
    }

    /// Records requests; answers with a canned (status, body) per path.
    struct Fake {
        seen: RefCell<Vec<(String, String, Option<J>)>>,
        answer: fn(&str) -> (u16, String),
    }

    impl Api for Fake {
        fn call(&self, m: &str, p: &str, b: Option<&J>) -> Result<(u16, String), String> {
            self.seen.borrow_mut().push((m.into(), p.into(), b.cloned()));
            Ok((self.answer)(p))
        }
    }

    fn fake(answer: fn(&str) -> (u16, String)) -> Fake {
        Fake {
            seen: RefCell::default(),
            answer,
        }
    }

    fn text(r: &J) -> &str {
        r["content"][0]["text"].as_str().unwrap()
    }

    #[test]
    fn every_tool_has_an_object_schema() {
        let l = list();
        let tools = l["tools"].as_array().unwrap();
        assert!(tools.len() >= 30);
        let mut names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        for t in tools {
            assert_eq!(t["inputSchema"]["type"], "object", "{}", t["name"]);
        }
        names.sort();
        names.dedup();
        assert_eq!(names.len(), tools.len(), "tool names repeat");
    }

    #[test]
    fn clip_and_column_buttons() {
        let api = fake(|_| (200, r#"{"outcome":"action"}"#.into()));
        let r = call(&api, "connect_clip", &json!({ "layer": 2, "column": 3 }));
        assert_eq!(r["isError"], false);
        call(&api, "connect_column", &json!({ "column": 4 }));
        call(&api, "disconnect_all", &json!({}));
        let seen = api.seen.borrow();
        let addrs: Vec<&str> = seen
            .iter()
            .map(|(m, p, b)| {
                assert_eq!((m.as_str(), p.as_str()), ("POST", "/api/v1/lavmfx/control"));
                b.as_ref().unwrap()["address"].as_str().unwrap()
            })
            .collect();
        assert_eq!(
            addrs,
            [
                "/composition/layers/2/clips/3/connect",
                "/composition/columns/4/connect",
                "/composition/disconnectall"
            ]
        );
    }

    #[test]
    fn bad_arguments_are_tool_errors() {
        let api = fake(|_| (200, "{}".into()));
        for (tool, args) in [
            ("connect_clip", json!({ "layer": 0, "column": 1 })),
            ("set_parameter", json!({ "address": "/composition/master" })),
            ("load_clip", json!({ "layer": 1, "column": 1 })),
            (
                "load_clip",
                json!({ "layer": 1, "column": 1, "file": "a", "source": "b" }),
            ),
            ("nope", json!({})),
        ] {
            assert_eq!(call(&api, tool, &args)["isError"], true, "{tool} {args}");
        }
        assert!(api.seen.borrow().is_empty());
    }

    #[test]
    fn app_errors_are_tool_errors() {
        let api = fake(|_| (404, "unknown address /composition/x".into()));
        let r = call(&api, "trigger", &json!({ "address": "/composition/x" }));
        assert_eq!(r["isError"], true);
        assert!(text(&r).contains("404") && text(&r).contains("unknown address"));
    }

    #[test]
    fn signal_tools() {
        let api = fake(|_| (200, r#"{"name":"Fader"}"#.into()));
        let r = call(
            &api,
            "edit_signals",
            &json!({ "action": "add", "type": "value", "name": "Fader" }),
        );
        assert_eq!(r["isError"], false);
        call(
            &api,
            "edit_signals",
            &json!({ "action": "bind", "address": "/composition/master", "signal": "fader" }),
        );
        call(&api, "get_signals", &json!({}));
        call(
            &api,
            "edit_signals",
            &json!({ "action": "send", "signal": "fader", "to": "midi", "number": 7 }),
        );
        call(&api, "edit_signals", &json!({ "action": "export", "name": "Desk" }));
        call(&api, "get_senders", &json!({}));
        assert_eq!(call(&api, "edit_signals", &json!({ "action": "zap" }))["isError"], true);
        let seen = api.seen.borrow();
        let paths: Vec<(&str, &str)> = seen.iter().map(|(m, p, _)| (m.as_str(), p.as_str())).collect();
        assert_eq!(
            paths,
            [
                ("POST", "/api/v1/lavmfx/signals/add"),
                ("POST", "/api/v1/lavmfx/signals/bind"),
                ("GET", "/api/v1/lavmfx/signals"),
                ("POST", "/api/v1/lavmfx/signals/send"),
                ("POST", "/api/v1/lavmfx/signals/export"),
                ("GET", "/api/v1/lavmfx/senders"),
            ]
        );
        let body = seen[0].2.as_ref().unwrap();
        assert!(body.get("action").is_none(), "the action picks the path, it isn't sent");
        assert_eq!(body["name"], "Fader");
    }

    #[test]
    fn bin_tools() {
        let api = fake(|_| (200, r#"{"bin":2}"#.into()));
        assert_eq!(
            call(&api, "edit_bins", &json!({ "action": "new", "name": "Loops" }))["isError"],
            false
        );
        call(
            &api,
            "edit_bins",
            &json!({ "action": "add_files", "bin": 2, "files": ["/m/a.mov"] }),
        );
        call(&api, "get_bins", &json!({}));
        assert_eq!(call(&api, "edit_bins", &json!({ "action": "zap" }))["isError"], true);
        let seen = api.seen.borrow();
        let paths: Vec<(&str, &str)> = seen.iter().map(|(m, p, _)| (m.as_str(), p.as_str())).collect();
        assert_eq!(
            paths,
            [
                ("POST", "/api/v1/lavmfx/bins/new"),
                ("POST", "/api/v1/lavmfx/bins/add_files"),
                ("GET", "/api/v1/lavmfx/bins"),
            ]
        );
        let body = seen[1].2.as_ref().unwrap();
        assert!(body.get("action").is_none());
        assert_eq!(body["files"][0], "/m/a.mov");
    }

    #[test]
    fn mixer_tools() {
        let api = fake(|_| (200, r#"{"mixer":1}"#.into()));
        let add = json!({ "action": "add", "a": { "layer": 1 }, "b": { "group": 1 } });
        assert_eq!(call(&api, "edit_mixers", &add)["isError"], false);
        call(&api, "get_mixers", &json!({}));
        assert_eq!(call(&api, "edit_mixers", &json!({ "action": "zap" }))["isError"], true);
        let seen = api.seen.borrow();
        let paths: Vec<(&str, &str)> = seen.iter().map(|(m, p, _)| (m.as_str(), p.as_str())).collect();
        assert_eq!(
            paths,
            [("POST", "/api/v1/lavmfx/mixers/add"), ("GET", "/api/v1/lavmfx/mixers"),]
        );
        let body = seen[0].2.as_ref().unwrap();
        assert!(body.get("action").is_none());
        assert_eq!(body["b"]["group"], 1);
    }

    #[test]
    fn timeline_tools() {
        let api = fake(|_| (200, r#"{"id":7}"#.into()));
        let r = call(
            &api,
            "edit_timeline",
            &json!({ "action": "add_clip", "track": 1, "file": "a.mp4", "start": 2 }),
        );
        assert_eq!(r["isError"], false);
        call(
            &api,
            "edit_timeline",
            &json!({ "action": "add_key", "lane": 1, "time": 0, "value": 0.5 }),
        );
        call(&api, "timeline_transport", &json!({ "action": "seek", "time": 12.5 }));
        call(&api, "timeline_transport", &json!({ "action": "play" }));
        call(&api, "get_timeline", &json!({}));
        let seen = api.seen.borrow();
        let paths: Vec<(&str, &str)> = seen.iter().map(|(m, p, _)| (m.as_str(), p.as_str())).collect();
        assert_eq!(
            paths,
            [
                ("POST", "/api/v1/lavmfx/timeline/clips/add"),
                ("POST", "/api/v1/lavmfx/timeline/lanes/keys/add"),
                ("POST", "/api/v1/lavmfx/timeline/seek"),
                ("POST", "/api/v1/lavmfx/timeline/play"),
                ("GET", "/api/v1/lavmfx/timeline"),
            ]
        );
        assert_eq!(
            seen[0].2,
            Some(json!({ "track": 1, "file": "a.mp4", "start": 2 })),
            "the action isn't sent"
        );
        assert_eq!(seen[2].2, Some(json!({ "time": 12.5 })));
        drop(seen);
        for args in [json!({ "action": "dance" }), json!({ "action": "" }), json!({})] {
            assert_eq!(call(&api, "edit_timeline", &args)["isError"], true, "{args}");
        }
        assert_eq!(
            call(&api, "timeline_transport", &json!({ "action": "seek" }))["isError"],
            true
        );
    }

    #[test]
    fn object_paths() {
        assert_eq!(object_path(""), "/api/v1/composition");
        assert_eq!(object_path("/composition/"), "/api/v1/composition");
        assert_eq!(object_path("layers/2"), "/api/v1/composition/layers/2");
        assert_eq!(
            object_path("/composition/layers/2/clips/1"),
            "/api/v1/composition/layers/2/clips/1"
        );
    }

    #[test]
    fn parameter_list_filters_and_caps() {
        let api = fake(|_| {
            (
                200,
                r#"["/composition/master","/composition/layers/1/video/opacity","/composition/layers/2/video/opacity"]"#.into(),
            )
        });
        let r = call(&api, "list_parameters", &json!({ "filter": "OPACITY", "limit": 1 }));
        let v: J = serde_json::from_str(text(&r)).unwrap();
        assert_eq!(v["total"], 2);
        assert_eq!(v["addresses"], json!(["/composition/layers/1/video/opacity"]));
    }

    #[test]
    fn parameters_are_keyed_by_address() {
        let api = fake(|_| (200, r#"[{"value":120.0},null]"#.into()));
        let r = call(
            &api,
            "get_parameters",
            &json!({ "addresses": ["/composition/tempocontroller/tempo", "/x"] }),
        );
        let v: J = serde_json::from_str(text(&r)).unwrap();
        assert_eq!(v["/composition/tempocontroller/tempo"]["value"], 120.0);
        assert!(v["/x"].is_null());
    }

    #[test]
    fn overview_is_short() {
        let full = json!({
            "composition": "T",
            "columns": ["Column 1", "Column 2", "Column 3"],
            "layers": [
                { "layer": 1, "name": "A", "playing_column": 2, "bypassed": false,
                  "clips": [{ "column": 1, "name": "x" }, { "column": 2, "name": "y" }] },
                { "layer": 2, "name": "B", "playing_column": null, "bypassed": true,
                  "clips": [{ "column": 3, "name": "z" }] },
            ],
        });
        let op = [json!({ "value": 0.5 }), J::Null];
        let s = short_overview(full.clone(), &op, None);
        assert_eq!(s["columns"], 3);
        assert_eq!(s["layers"][0]["playing"], json!({ "column": 2, "name": "y" }));
        assert_eq!(s["layers"][0]["opacity"], 0.5);
        assert_eq!(s["layers"][0]["filled_slots"], 2);
        assert!(s["layers"][0].get("clips").is_none() && s["layers"][0].get("playing_column").is_none());
        assert!(s["layers"][1]["playing"].is_null() && s["layers"][1].get("opacity").is_none());
        let s = short_overview(full, &[], Some(2));
        assert!(s["layers"][0].get("clips").is_none());
        assert_eq!(s["layers"][1]["clips"], json!([{ "column": 3, "name": "z" }]));
    }

    #[test]
    fn snapshot_is_an_image() {
        let api = fake(|_| (200, r#"{"width":2,"height":1,"png_base64":"iVBO"}"#.into()));
        let r = call(&api, "snapshot", &json!({}));
        assert_eq!(r["isError"], false);
        assert_eq!(
            r["content"][0],
            json!({ "type": "image", "data": "iVBO", "mimeType": "image/png" })
        );
        assert_eq!(api.seen.borrow()[0].2, Some(json!({ "width": 512 })));
        let down = fake(|_| (503, String::new()));
        assert_eq!(call(&down, "snapshot", &json!({}))["isError"], true);
    }

    #[test]
    fn structure_and_file_tools() {
        let api = fake(|_| (200, "{}".into()));
        call(&api, "add_layer", &json!({}));
        call(&api, "add_column", &json!({ "position": 3 }));
        call(&api, "remove_layer", &json!({ "layer": 2 }));
        call(&api, "open_composition", &json!({ "file": "/x.lavmfx" }));
        call(&api, "set_outputs", &json!({ "screen": 1, "enabled": false }));
        let seen = api.seen.borrow();
        let got: Vec<(&str, J)> = seen.iter().map(|(_, p, b)| (p.as_str(), b.clone().unwrap())).collect();
        assert_eq!(
            got,
            [
                ("/api/v1/lavmfx/layers/add", json!({})),
                ("/api/v1/lavmfx/columns/add", json!({ "position": 3 })),
                ("/api/v1/lavmfx/layers/remove", json!({ "layer": 2 })),
                (
                    "/api/v1/lavmfx/composition/open",
                    json!({ "file": "/x.lavmfx", "discard_unsaved": false })
                ),
                ("/api/v1/lavmfx/outputs/set", json!({ "screen": 1, "enabled": false })),
            ]
        );
        drop(seen);
        assert_eq!(call(&api, "set_outputs", &json!({}))["isError"], true);
        let l = list();
        let destructive = |n: &str| {
            l["tools"].as_array().unwrap().iter().find(|t| t["name"] == n).unwrap()["annotations"]["destructiveHint"]
                .clone()
        };
        assert_eq!(destructive("remove_layer"), true);
        assert_eq!(destructive("add_layer"), false);
    }

    #[test]
    fn effects_filter() {
        let all = json!({ "builtin": [{ "name": "Blur", "display_name": "Blur" }, { "name": "Invert", "display_name": "Invert RGB" }], "isf": [] });
        let f = filter_names(all, &json!({ "filter": "rgb" }));
        assert_eq!(f["builtin"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn long_answers_are_cut() {
        let t = clip("é".repeat(MAX_TEXT));
        assert!(t.len() < MAX_TEXT + 100 && t.ends_with("clip)"));
    }
}
