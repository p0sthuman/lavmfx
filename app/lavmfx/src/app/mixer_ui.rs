//! Two-channel mixers ([`lavmfx_core::mixer`]): the Mixer panel, the fades'
//! frame step, and the auto-fades that wait for a launched clip to start.

use eframe::egui::{self, RichText};
use lavmfx_core::Id;
use lavmfx_core::mixer::{self, CURVE_HELP, CURVES, LaunchFades, MixSide, Mixer};

use super::shortcuts::LearnTarget;
use super::widgets::{self, RowOpts, Wheel};
use super::{LavmfxApp, live, theme};

/// Runtime state; the mixers themselves are in the composition.
#[derive(Default)]
pub struct MixerState {
    armed: Vec<Armed>,
    /// A note in the Layer / Group panel was clicked: show the Mixer panel.
    open: bool,
}

/// Auto-fades of one launch (a clip, or a column's clips), started when the
/// first of its clips does: a clip can wait for the beat, or for its file.
struct Armed {
    /// (layer, clip).
    clips: Vec<(Id, Id)>,
    fades: LaunchFades,
}

impl MixerState {
    /// Lines under a layer's or group's Master for the mixers it's on
    /// ([`LavmfxApp::mixer_notes`]); a click opens the Mixer panel.
    pub fn notes(&mut self, ui: &mut egui::Ui, notes: &[String]) {
        for n in notes {
            let r = ui
                .add(
                    egui::Label::new(RichText::new(n).weak().small())
                        .truncate()
                        .sense(egui::Sense::click()),
                )
                .on_hover_text("This mixer sets the level too. Click: show the Mixer panel");
            self.open |= r.clicked();
        }
    }
}

impl LavmfxApp {
    /// A launch of `clips` (layer, clip) by hand, a controller or a signal:
    /// mixers with Auto-fade on go to its side once a clip starts.
    pub(super) fn arm_fades(&mut self, clips: &[(usize, Id)]) {
        let layers: Vec<usize> = clips.iter().map(|c| c.0).collect();
        let fades = self.comp.launch_fades(&layers);
        if fades.is_empty() {
            return;
        }
        // The newest launch has the say.
        for a in &mut self.mixer.armed {
            a.fades.retain(|(m, _)| !fades.iter().any(|(n, _)| n == m));
        }
        self.mixer.armed.retain(|a| !a.fades.is_empty());
        let clips = clips
            .iter()
            .filter_map(|&(l, c)| Some((self.comp.layers.get(l)?.id, c)))
            .collect();
        self.mixer.armed.push(Armed { clips, fades });
    }

    /// Once a frame, after launches: start the auto-fades whose clip plays
    /// now, move running fades on.
    pub(super) fn tick_mixers(&mut self) {
        if std::mem::take(&mut self.mixer.open) {
            self.edit_dock(super::dock::open_mixer);
        }
        for a in std::mem::take(&mut self.mixer.armed) {
            let (mut started, mut waiting) = (false, false);
            for &(layer, clip) in &a.clips {
                let Some(li) = self.comp.layers.iter().position(|l| l.id == layer) else {
                    continue;
                };
                let opening = self.opening.get(li).and_then(Option::as_ref);
                if self.launch_waits(clip) || opening.is_some_and(|o| o.slot.clip == clip) {
                    waiting = true;
                } else if let Some(pb) = self.playing.get(li).and_then(Option::as_ref) {
                    started |= pb.slot.clip == clip;
                }
            }
            if started {
                self.comp.start_fades(&a.fades);
            } else if waiting {
                self.mixer.armed.push(a);
            }
        }
        // Real time: a composition at speed 0 still fades.
        self.comp.step_mixers(self.last_wall_dt);
    }

    /// Clip `clip` waits for its beat (grid or Media Bin).
    fn launch_waits(&self, clip: Id) -> bool {
        self.launch_queue
            .iter()
            .any(|(_, l)| matches!(l, live::Launch::Clip { clip: c, .. } if *c == clip))
            || self.bin_clip_waits(clip)
    }

    /// What the mixers do to layer or group `id`, a line each.
    pub(super) fn mixer_notes(&self, id: Id) -> Vec<String> {
        let mut out = Vec::new();
        for m in &self.comp.mixers {
            for (side, name) in [(MixSide::A, "A"), (MixSide::B, "B")] {
                if m.side(side) == Some(id) {
                    out.push(format!("{} · side {name} · {:.0} %", m.name, m.gain(side) * 100.0));
                }
            }
        }
        out
    }

    /// Debug hook: a mixer from layer 1 to layer 2 part way over, and an
    /// empty one.
    pub(super) fn debug_mixer(&mut self) {
        self.comp.add_mixer();
        let ids: Vec<Id> = self.comp.layers.iter().map(|l| l.id).collect();
        let m = &mut self.comp.mixers[0];
        (m.a, m.b) = (ids.first().copied(), ids.get(1).copied());
        m.fader.set(0.3);
        m.curve_b.select(1);
        self.comp.add_mixer();
        self.selected_layer = Some(0);
        self.edit_dock(super::dock::open_mixer);
        self.edit_dock(move |d| super::dock::focus_tab(d, super::dock::Tab::Layer));
    }

    pub(super) fn mixer_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui
                .button("+ Add")
                .on_hover_text("A mixer that fades between any two layers or groups")
                .clicked()
            {
                self.comp.add_mixer();
                // The two bottom layers no mixer has yet.
                let free: Vec<Id> = self
                    .comp
                    .layers
                    .iter()
                    .map(|l| l.id)
                    .filter(|id| !self.comp.mixers.iter().any(|m| m.a == Some(*id) || m.b == Some(*id)))
                    .collect();
                if let (Some(m), [a, b, ..]) = (self.comp.mixers.last_mut(), free.as_slice()) {
                    (m.a, m.b) = (Some(*a), Some(*b));
                }
            }
        });
        if self.comp.mixers.is_empty() {
            let t = "Fade between any two layers or groups: video and audio go along. + Add makes a mixer.";
            ui.add(egui::Label::new(RichText::new(t).weak()).wrap());
            return;
        }
        // Top layer first, as in the grid.
        let layers = self.comp.layers.iter().rev().map(|l| (l.id, l.name.value.clone()));
        let groups = self
            .comp
            .layergroups
            .iter()
            .map(|g| (g.id, format!("Group: {}", g.name.value)));
        let sources: Vec<(Id, String)> = layers.chain(groups).collect();
        let addresses: Vec<String> = (0..self.comp.mixers.len())
            .map(|i| mixer::address(&self.comp.mixers, i))
            .collect();
        let (mut remove, mut rename) = (None, None);
        for (i, m) in self.comp.mixers.iter_mut().enumerate() {
            ui.push_id(("mixer", m.id), |ui| {
                let title = m.name.clone();
                widgets::section(ui, &title, |ui| {
                    let (name, gone) = mixer_rows(ui, m, &sources, &addresses[i]);
                    if gone {
                        remove = Some(i);
                    }
                    if name != m.name {
                        rename = Some((i, name));
                    }
                });
            });
        }
        if let Some((i, name)) = rename
            && let Err(e) = self.comp.rename_mixer(i, &name)
        {
            self.status = e;
        }
        if let Some(i) = remove {
            self.comp.mixers.remove(i);
        }
    }
}

/// One mixer; (its name as typed, remove it).
fn mixer_rows(ui: &mut egui::Ui, m: &mut Mixer, sources: &[(Id, String)], address: &str) -> (String, bool) {
    let mut name = m.name.clone();
    let mut remove = false;
    let command = |c: &str| LearnTarget::Address(format!("{address}/{c}"));
    ui.horizontal(|ui| {
        ui.label(RichText::new("Name").weak());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let x = widgets::icon_button(ui, widgets::Icon::Close, false, egui::vec2(18.0, 18.0), true);
            remove = x.on_hover_text("Remove this mixer (both sides show again)").clicked();
            let w = ui.available_width();
            super::senders::typed_field(ui, "name", &mut name, "Mixer name", w);
        });
    });
    for (side, label, cut) in [(MixSide::A, "A", "cuta"), (MixSide::B, "B", "cutb")] {
        let mut pick = m.side(side);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let r = ui
                .add_sized(
                    [24.0, theme::ROW_H],
                    egui::Button::new(label).selected(m.heading() == side),
                )
                .on_hover_text(format!("Cut to {label}"));
            super::signals_ui::button_target(ui, &r, command(cut));
            if r.clicked() {
                m.cut_to(side);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_sized(
                    [40.0, theme::ROW_H],
                    egui::Label::new(RichText::new(format!("{:.0} %", m.gain(side) * 100.0)).small()),
                )
                .on_hover_text("Its level now");
                let shown = match pick {
                    None => "Pick a layer or group",
                    Some(id) => sources.iter().find(|s| s.0 == id).map_or("(deleted)", |s| s.1.as_str()),
                };
                egui::ComboBox::from_id_salt(label)
                    .width(ui.available_width())
                    .truncate()
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut pick, None, "Nothing");
                        for (id, n) in sources {
                            ui.selectable_value(&mut pick, Some(*id), n);
                        }
                    })
                    .response
                    .on_hover_text(shown);
            });
        });
        if pick != m.side(side) {
            m.set_side(side, pick);
        }
    }
    widgets::param_row(
        ui,
        "Fader",
        &mut m.fader,
        RowOpts {
            animate: true,
            hover: "0 % = A, 100 % = B",
            ..Default::default()
        },
    );
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let r = ui.button("Cut").on_hover_text("To the other side at once");
        super::signals_ui::button_target(ui, &r, command("cut"));
        if r.clicked() {
            m.cut_to(m.heading().other());
        }
        let r = ui
            .add(egui::Button::new("Fade").selected(m.fading_to().is_some()))
            .on_hover_text("To the other side over the Time below; again: back");
        super::signals_ui::button_target(ui, &r, command("fade"));
        if r.clicked() {
            m.fade_to(m.heading().other());
        }
        let r = ui.checkbox(&mut m.autofade.value, "Auto-fade").on_hover_text(
            "Launching a clip on A or B (grid, Media Bin, column, controller) fades to it. Autopilot and the \
             timeline don't, nor a column with clips on both.",
        );
        super::shortcuts::learn_target(ui, r.rect, LearnTarget::Param(m.autofade.id));
    });
    widgets::param_row(
        ui,
        "Time",
        &mut m.time,
        RowOpts {
            animate: true,
            wheel: Some(Wheel::Log { smallest: 0.05 }),
            hover: "Seconds from one end to the other (0 = cut)",
            ..Default::default()
        },
    );
    let help: Vec<String> = CURVES
        .iter()
        .zip(CURVE_HELP)
        .map(|(c, h)| format!("{c}: {h}"))
        .collect();
    let help = help.join("\n");
    widgets::choice_row_hover(ui, "Curve A", "curve-a", &mut m.curve_a, |_| true, &help);
    widgets::choice_row_hover(ui, "Curve B", "curve-b", &mut m.curve_b, |_| true, &help);
    (name, remove)
}
