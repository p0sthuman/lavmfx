//! Parameter Cues panel (docked): the composition's parameter cues ([`lavmfx_core::showcues`]).
//! GO recalls a cue with its fade; REC arms one, and from then on every
//! parameter edit (any source: mouse, MIDI, OSC…) is stored in it until it's
//! disarmed. "Base look" stores the whole look as a new cue.

use std::collections::HashMap;
use std::sync::mpsc;

use eframe::egui::{self, RichText};
use lavmfx_core::showcues::{self, CueValue, Curve, Fade};

use super::LavmfxApp;
use super::widgets::{self, Icon};

/// Parameter values by control address ([`showcues::edit_values`]).
pub type CueValues = HashMap<String, serde_json::Value>;

#[derive(Default)]
pub struct CueState {
    /// Cue (id) that takes edits.
    pub armed: Option<u64>,
    /// Values when armed / last looked, to find what changed.
    rec_base: Option<CueValues>,
    /// Those values being read on a worker (reading every value of a big
    /// composition takes a few hundred ms).
    rec_job: Option<mpsc::Receiver<CueValues>>,
    /// Base look: the addresses being collected on a worker.
    look_job: Option<mpsc::Receiver<Vec<String>>>,
    /// Running recall.
    pub fade: Option<Fade>,
    /// Last recalled cue (id).
    pub current: Option<u64>,
    last_tick: Option<std::time::Instant>,
    /// Cue whose values are listed in the panel.
    pub open: Option<u64>,
    /// Auto: recalls cues by itself every few bars.
    pub auto: bool,
    /// Beat position of Auto's next recall (on a downbeat).
    auto_at: Option<f64>,
    /// Recalls made by Auto (varies its random picks).
    auto_count: u64,
}

impl LavmfxApp {
    /// Once per frame: the running fade and the cue workers' answers. Edits
    /// reach an armed cue through the undo history's snapshots
    /// ([`cue_take_values`](Self::cue_take_values)): every kind of edit
    /// (mouse, MIDI, OSC, REST) makes one, so nothing is polled here.
    pub(super) fn tick_cues(&mut self) {
        let now = std::time::Instant::now();
        let dt = self
            .cue_state
            .last_tick
            .map_or(0.0, |t| (now - t).as_secs_f64().min(0.25));
        self.cue_state.last_tick = Some(now);
        if let Some(mut f) = self.cue_state.fade.take() {
            let sel = self.control_selection();
            if f.step(&mut self.comp, &sel, dt) {
                // The fade's own changes aren't edits: look again from here.
                self.cue_rebase();
            } else {
                self.cue_state.fade = Some(f);
            }
        }
        self.tick_cue_auto();
        if let Some(rx) = &self.cue_state.rec_job
            && let Ok(base) = rx.try_recv()
        {
            self.cue_state.rec_job = None;
            match self.cue_state.rec_base.take() {
                None => self.cue_state.rec_base = Some(base),
                // An edit's snapshot came in first: it's newer than this base.
                Some(newer) => {
                    self.cue_state.rec_base = Some(base);
                    self.cue_take_values(newer);
                }
            }
        }
        if let Some(rx) = &self.cue_state.look_job
            && let Ok(addresses) = rx.try_recv()
        {
            self.cue_state.look_job = None;
            let sel = self.control_selection();
            let look = showcues::capture(&mut self.comp, &sel, &addresses);
            let chains = showcues::base_look_chains(&self.comp, &sel);
            let i = self.comp.cuelist.add(look);
            self.comp.cuelist.cues[i].name = "Base look".into();
            self.comp.cuelist.cues[i].chains = chains;
            self.status = format!("Base look stored ({} values)", self.comp.cuelist.cues[i].values.len());
        }
    }

    /// Auto: on its beat, recall the next cue (in order, reverse or at random).
    fn tick_cue_auto(&mut self) {
        if !self.cue_state.auto {
            return;
        }
        let n = self.comp.cuelist.cues.len();
        if n == 0 {
            self.set_cue_auto(false);
            return;
        }
        let beats = self.clock.beats();
        let every = 4.0 * f64::from(self.comp.cuelist.auto.bars.max(1));
        let downbeat = |b: f64| (b / 4.0).ceil() * 4.0;
        let mut at = *self.cue_state.auto_at.get_or_insert_with(|| downbeat(beats));
        if at - beats > every {
            // The beat jumped back (resync, restart): count again from the
            // new bar 1, on the same grid of `every` bars.
            at = showcues::auto_realign(beats, every);
            self.cue_state.auto_at = Some(at);
        }
        if beats < at {
            return;
        }
        // Next time: a whole number of bars on; after a jump (resync, a long
        // stall) from the next downbeat instead of catching up.
        self.cue_state.auto_at = Some(if beats - at < every {
            at + every
        } else {
            downbeat(beats) + every
        });
        let cur = self.cue_state.current.and_then(|id| self.comp.cuelist.index_of(id));
        self.cue_state.auto_count += 1;
        let seed = self.cue_state.auto_count
            ^ std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u64);
        if let Some(i) = showcues::auto_next(n, cur, self.comp.cuelist.auto, seed) {
            self.recall_cue(i);
        }
    }

    /// Auto on (from the next downbeat) or off.
    pub(super) fn set_cue_auto(&mut self, on: bool) {
        self.cue_state.auto = on;
        self.cue_state.auto_at = None;
        self.status = if on {
            "Parameter cues: Auto on"
        } else {
            "Parameter cues: Auto off"
        }
        .into();
    }

    /// Bars until Auto's next recall (for the panel).
    fn cue_auto_bars_left(&self) -> Option<f64> {
        let at = self.cue_state.auto_at.filter(|_| self.cue_state.auto)?;
        Some(((at - self.clock.beats()) / 4.0).max(0.0))
    }

    /// Whether edits are being recorded (a cue armed, no fade running).
    pub(super) fn cue_recording(&self) -> bool {
        self.cue_state.armed.is_some() && self.cue_state.fade.is_none()
    }

    /// Values of a snapshot taken after an edit: what differs from the last
    /// ones goes into the armed cue (read from the composition now).
    pub(super) fn cue_take_values(&mut self, values: CueValues) {
        if !self.cue_recording() {
            return;
        }
        let Some(ci) = self.cue_state.armed.and_then(|id| self.comp.cuelist.index_of(id)) else {
            self.cue_state.armed = None;
            return;
        };
        if let Some(base) = &self.cue_state.rec_base {
            let addrs = showcues::changed(base, &values);
            if !addrs.is_empty() {
                let sel = self.control_selection();
                let got = showcues::capture(&mut self.comp, &sel, &addrs);
                // Effects touched (a value, or added / removed / moved): the
                // cue keeps that owner's whole chain as it is now.
                let owners = showcues::chain_owners(&addrs);
                let chains = showcues::capture_chains(&self.comp, &sel, &owners);
                let cue = &mut self.comp.cuelist.cues[ci];
                for e in got {
                    cue.set(&e.address, e.value);
                }
                for c in chains {
                    let owner = c.owner.clone();
                    cue.set_chain(c);
                    cue.prune_effect_values(&owner, |a| values.contains_key(a));
                }
            }
        }
        self.cue_state.rec_base = Some(values);
    }

    /// Read the values an armed cue compares edits with, on a worker.
    fn cue_rebase(&mut self) {
        self.cue_state.rec_base = None;
        self.cue_state.rec_job = None;
        if self.cue_state.armed.is_none() {
            return;
        }
        let snap = self.comp.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(showcues::edit_values(&snap));
        });
        self.cue_state.rec_job = Some(rx);
    }

    /// Base look: collect the addresses on a worker; the cue is added when
    /// they're in ([`tick_cues`](Self::tick_cues)).
    fn start_base_look(&mut self) {
        let snap = self.comp.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(showcues::base_look_addresses(&snap));
        });
        self.cue_state.look_job = Some(rx);
    }

    /// Recall cue `i` with its fade.
    pub(super) fn recall_cue(&mut self, i: usize) {
        self.recall_cue_cut(i, false);
    }

    /// Recall cue `i`, with its fade or (`cut`) at once.
    pub(super) fn recall_cue_cut(&mut self, i: usize, cut: bool) {
        let Some(mut cue) = self.comp.cuelist.cues.get(i).cloned() else {
            return;
        };
        if cut {
            cue.fade = 0.0;
        }
        let sel = self.control_selection();
        self.cue_state.fade = Some(Fade::start(&mut self.comp, &sel, &cue));
        self.cue_state.current = Some(cue.id);
        self.status = format!("Parameter cue: {}", cue.name);
    }

    /// Recall cue n, or the next / previous after the last one recalled
    /// (GO with none recalled yet: the first).
    pub(super) fn step_cue(&mut self, t: lavmfx_core::control::CueTarget) {
        use lavmfx_core::control::CueTarget;
        let n = self.comp.cuelist.cues.len();
        let cur = self.cue_state.current.and_then(|id| self.comp.cuelist.index_of(id));
        let i = match (t, cur) {
            (CueTarget::Index(i), _) => Some(i),
            (CueTarget::Next, None) => Some(0),
            (CueTarget::Next, Some(c)) => Some(c + 1),
            (CueTarget::Prev, Some(c)) => c.checked_sub(1),
            (CueTarget::Prev, None) => None,
        };
        match i.filter(|&i| i < n) {
            Some(i) => self.recall_cue(i),
            None if n == 0 => self.status = "No parameter cues yet".into(),
            None => self.status = "No cue there (end of the cue list)".into(),
        }
    }

    fn arm_cue(&mut self, id: Option<u64>) {
        self.cue_state.armed = id;
        self.cue_rebase();
    }

    pub(super) fn cues_panel(&mut self, ui: &mut egui::Ui) {
        let pal = super::theme::pal(ui);
        // Wraps in a narrow panel rather than running under its neighbours.
        ui.horizontal_wrapped(|ui| {
            use super::shortcuts::LearnTarget;
            let back = ui
                .button("Back")
                .on_hover_text("Recall the cue before the last one recalled");
            super::signals_ui::button_target(ui, &back, LearnTarget::Address("/composition/cuelist/back".into()));
            if back.clicked() {
                self.step_cue(lavmfx_core::control::CueTarget::Prev);
            }
            let go = ui
                .button("Next")
                .on_hover_text("Recall the next cue (the first when none was recalled yet)");
            super::signals_ui::button_target(ui, &go, LearnTarget::Address("/composition/cuelist/go".into()));
            if go.clicked() {
                self.step_cue(lavmfx_core::control::CueTarget::Next);
            }
            let mut auto = self.cue_state.auto;
            let r = widgets::toggle_box(
                ui,
                &mut auto,
                "AUTO",
                "Recall the cues by themselves, one every few bars (in order, reverse or at random)",
                egui::vec2(44.0, 20.0),
            );
            super::signals_ui::button_target(ui, &r, LearnTarget::Address("/composition/cuelist/auto".into()));
            if r.clicked() {
                self.set_cue_auto(auto);
            }
            let a = &mut self.comp.cuelist.auto;
            let cur = super::choices::auto_order(a);
            let shown = (super::choices::AUTO_ORDER.iter())
                .find(|(o, _)| *o == cur)
                .map_or("", |(_, n)| n);
            let r = egui::ComboBox::from_id_salt("cue-auto-order")
                .width(80.0)
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    for ((random, reverse), label) in super::choices::AUTO_ORDER {
                        if ui.selectable_label(cur == (random, reverse), label).clicked() {
                            (a.random, a.reverse) = (random, reverse);
                        }
                    }
                })
                .response
                .on_hover_text(
                    "Auto: the next cue (back to the first after the last), the one before (back to \
                     the last before the first), or any other",
                );
            let addr = "/composition/cuelist/autoorder".to_owned();
            super::signals_ui::button_target(ui, &r, LearnTarget::Address(addr));
            let a = &mut self.comp.cuelist.auto;
            let unit = if a.bars == 1 { " bar" } else { " bars" };
            ui.add(
                egui::DragValue::new(&mut a.bars)
                    .range(1..=64)
                    .speed(0.1)
                    .prefix("every ")
                    .suffix(unit),
            )
            .on_hover_text("Auto: bars between recalls (at the tempo, on a downbeat)");
            if let Some(left) = self.cue_auto_bars_left() {
                ui.label(RichText::new(format!("next in {left:.1}")).small().weak())
                    .on_hover_text("Bars until Auto recalls the next cue");
            }
            ui.separator();
            if ui
                .button("+ Cue")
                .on_hover_text("A new empty cue, armed: the edits you make now go into it")
                .clicked()
            {
                let i = self.comp.cuelist.add(Vec::new());
                let id = self.comp.cuelist.cues[i].id;
                self.arm_cue(Some(id));
                self.cue_state.open = Some(id);
            }
            let busy = self.cue_state.look_job.is_some();
            if ui
                .add_enabled(!busy, egui::Button::new(if busy { "Base look…" } else { "Base look" }))
                .on_hover_text(
                    "A new cue with the whole look as it is now: composition, groups, layers and \
                     their effects (not each clip's own settings)",
                )
                .clicked()
            {
                self.start_base_look();
            }
        });
        if let Some(f) = &self.cue_state.fade {
            let name = self
                .comp
                .cuelist
                .index_of(f.cue_id)
                .map_or("", |i| self.comp.cuelist.cues[i].name.as_str());
            ui.add(
                egui::ProgressBar::new(f.progress() as f32)
                    .desired_width(ui.available_width())
                    .text(format!("Fading to {name}")),
            );
        }
        if self.comp.cuelist.is_empty() {
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "A parameter cue stores a look: values of parameters, recalled with a fade. \
                         + Cue starts one and records your edits (REC); GO recalls it.",
                    )
                    .weak(),
                )
                .wrap(),
            );
            return;
        }
        let mut go = None;
        let mut remove = None;
        let mut swap = None;
        let mut arm: Option<Option<u64>> = None;
        let mut drop_value: Option<(usize, String)> = None;
        let n = self.comp.cuelist.cues.len();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for i in 0..n {
                let cue = &mut self.comp.cuelist.cues[i];
                let id = cue.id;
                let current = self.cue_state.current == Some(id);
                let armed = self.cue_state.armed == Some(id);
                ui.push_id(("cue", id), |ui| {
                    ui.horizontal(|ui| {
                        let go_b = egui::Button::new(RichText::new("GO").strong()).fill(if current {
                            pal.accent_dim
                        } else {
                            pal.button
                        });
                        let r = ui.add(go_b).on_hover_text("Recall this cue");
                        super::signals_ui::button_target(
                            ui,
                            &r,
                            super::shortcuts::LearnTarget::Address(format!("/composition/cuelist/{}/go", i + 1)),
                        );
                        if r.clicked() {
                            go = Some(i);
                        }
                        let mut on = armed;
                        if widgets::toggle_box(
                            ui,
                            &mut on,
                            "REC",
                            "Armed: parameter edits are stored in this cue",
                            egui::vec2(34.0, 18.0),
                        )
                        .clicked()
                        {
                            arm = Some(on.then_some(id));
                        }
                        ui.add(egui::TextEdit::singleline(&mut cue.name).desired_width(110.0))
                            .on_hover_text(cue.name.clone());
                        ui.add(
                            egui::DragValue::new(&mut cue.fade)
                                .range(0.0..=showcues::MAX_FADE_SECS)
                                .speed(0.05)
                                .max_decimals(2)
                                .suffix(" s"),
                        )
                        .on_hover_text("Fade time (0 = cut)");
                        let r = egui::ComboBox::from_id_salt("curve")
                            .width(80.0)
                            .selected_text(cue.curve.name())
                            .show_ui(ui, |ui| {
                                for (c, name) in Curve::ALL {
                                    ui.selectable_value(&mut cue.curve, c, name);
                                }
                            })
                            .response
                            .on_hover_text("The fade's curve");
                        let addr = format!("/composition/cuelist/{}/curve", i + 1);
                        super::signals_ui::button_target(ui, &r, super::shortcuts::LearnTarget::Address(addr));
                        let open = self.cue_state.open == Some(id);
                        let count = format!("{} values", cue.values.len());
                        if ui
                            .selectable_label(open, RichText::new(count).small())
                            .on_hover_text("Show / hide what this cue stores")
                            .clicked()
                        {
                            self.cue_state.open = if open { None } else { Some(id) };
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let s = egui::vec2(18.0, 18.0);
                            if widgets::icon_button(ui, Icon::Close, false, s, true)
                                .on_hover_text("Delete this cue")
                                .clicked()
                            {
                                remove = Some(i);
                            }
                            if widgets::icon_button(ui, Icon::Down, false, s, i + 1 < n)
                                .on_hover_text("Later in the list")
                                .clicked()
                            {
                                swap = Some((i, i + 1));
                            }
                            if widgets::icon_button(ui, Icon::Up, false, s, i > 0)
                                .on_hover_text("Earlier in the list")
                                .clicked()
                            {
                                swap = Some((i - 1, i));
                            }
                        });
                    });
                    if self.cue_state.open == Some(id) {
                        if cue.values.is_empty() {
                            ui.label(
                                RichText::new("Nothing yet: arm REC and change parameters.")
                                    .small()
                                    .weak(),
                            );
                        }
                        // Only the visible rows are laid out (a base look holds thousands).
                        let row_h = ui.text_style_height(&egui::TextStyle::Small).max(14.0) + 4.0;
                        egui::ScrollArea::vertical()
                            .id_salt(("cue-values", id))
                            .max_height(row_h * 12.0)
                            .auto_shrink([false, true])
                            .show_rows(ui, row_h, cue.values.len(), |ui, rows| {
                                for e in &cue.values[rows] {
                                    ui.horizontal(|ui| {
                                        ui.add_space(12.0);
                                        if widgets::icon_button(ui, Icon::Close, false, egui::vec2(14.0, 14.0), true)
                                            .on_hover_text("Leave this out of the cue")
                                            .clicked()
                                        {
                                            drop_value = Some((i, e.address.clone()));
                                        }
                                        let v = match &e.value {
                                            CueValue::Float(f) => format!("{:.0} %", f * 100.0),
                                            CueValue::Bool(b) => if *b { "on" } else { "off" }.to_owned(),
                                            CueValue::Int(n) => n.to_string(),
                                            CueValue::Text(t) => t.clone(),
                                        };
                                        let short = e.address.strip_prefix("/composition/").unwrap_or(&e.address);
                                        let text = format!("{short} = {v}");
                                        ui.add(egui::Label::new(RichText::new(&text).small().monospace()).truncate())
                                            .on_hover_text(format!("{} = {v}", e.address));
                                    });
                                }
                            });
                    }
                });
            }
        });
        if let Some(a) = arm {
            self.arm_cue(a);
        }
        if let Some((i, a)) = drop_value {
            self.comp.cuelist.cues[i].remove(&a);
        }
        if let Some((a, b)) = swap {
            self.comp.cuelist.cues.swap(a, b);
        }
        if let Some(i) = remove {
            let id = self.comp.cuelist.cues.remove(i).id;
            if self.cue_state.armed == Some(id) {
                self.arm_cue(None);
            }
        }
        if let Some(i) = go {
            self.recall_cue(i);
        }
    }
}
