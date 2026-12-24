//! Preview monitors. The clip preview: a clip played on its own, outside
//! the composition (thumbnail click), so it can be checked before
//! triggering it live; it uses its own small compositor and texture and
//! follows the clip's transport params like a live clip. A monitor can show
//! the whole composition instead (its picker), or a layer or a group: the
//! main compositor's copy of that layer / group after its effects (a route,
//! as Video Router reads). On a layer or group, the blend mode button in the
//! top right corner sets how that layer / group mixes into the composition.

use eframe::egui::{self, Color32, RichText, pos2, vec2};
use lavmfx_render::{FrameInput, LayerDraw};

use super::dock::{self, PreviewSource, Tab};
use super::shortcuts::LearnTarget;
use super::{LavmfxApp, file_name};
use crate::playback::{Opening, Playback, Slot, Tick};
use lavmfx_core::Id;
use lavmfx_core::transport::TransportSettings;

/// Preview render size (16:9; the monitor panel is small).
pub(super) const PREVIEW_SIZE: (u32, u32) = (960, 540);

impl LavmfxApp {
    /// Start previewing the clip in slot (layer, column) of the active deck.
    pub(super) fn preview_clip(&mut self, li: usize, ci: usize) {
        let deck = self.comp.active_deck();
        let Some(clip) = self.comp.clip(deck, li, ci) else {
            return;
        };
        let slot = Slot {
            deck,
            layer: li,
            col: ci,
            clip: clip.id,
        };
        self.preview_slot(slot);
    }

    /// Start previewing clip `clip` of Media Bin `bin_id`: a copy of it is
    /// staged (as for a launch) and shown with the effects of the layer the
    /// bin would play it on.
    pub(crate) fn preview_bin_clip(&mut self, bin_id: Id, clip: Id) {
        let Some(b) = self.comp.bin(bin_id) else { return };
        if b.find(clip)
            .and_then(|s| b.clip(s))
            .is_none_or(lavmfx_core::Clip::is_empty)
        {
            return;
        }
        let ids: Vec<Id> = self.comp.layers.iter().map(|l| l.id).collect();
        let fixed = (b.voice != lavmfx_core::bin::Voice::Selected)
            .then(|| b.targets.iter().find_map(|t| ids.iter().position(|i| i == t)))
            .flatten();
        let layer = fixed.or(self.launch_layer()).unwrap_or(0);
        let Some(col) = lavmfx_core::bin::stage(&mut self.comp, clip) else {
            return;
        };
        self.preview_slot(Slot {
            deck: lavmfx_core::timeline::STAGE_DECK,
            layer,
            col,
            clip,
        });
    }

    /// Start previewing the clip at `slot` (a grid slot, or a staged one).
    fn preview_slot(&mut self, slot: Slot) {
        let Some(clip) = self.comp.clip(slot.deck, slot.layer, slot.col) else {
            return;
        };
        if self.preview.as_ref().is_some_and(|p| p.slot.clip == slot.clip) {
            return; // already previewing it
        }
        if clip.source().is_some() {
            // Source / effect clip: nothing to open.
            self.preview_opening = None;
            self.preview_comp.clear_video();
            let mut pb = Playback::without_file(slot, lavmfx_core::sources::VIRTUAL_SECONDS, 0.0);
            pb.live_src = super::clip_live_source(&self.comp, slot);
            if let Some(e) = pb.connect_live() {
                self.status = format!("Preview: {e}");
            }
            self.preview = Some(pb);
            return;
        }
        let Some(path) = clip.video_path() else { return };
        if clip.is_missing() {
            self.status = format!("Missing file: {path}");
            return;
        }
        self.preview_opening = Some(Opening::spawn(path.into(), slot, 0.0, self.native_bc));
    }

    pub(super) fn stop_preview(&mut self) {
        self.preview = None;
        self.preview_opening = None;
        self.preview_comp.clear_video();
    }

    /// Open / advance the preview clip and render the preview texture.
    pub(super) fn tick_preview(&mut self, dt: f64) {
        if let Some(r) = self.preview_opening.as_ref().and_then(Opening::poll) {
            let op = self.preview_opening.take().unwrap();
            match r {
                Ok(player) => {
                    self.preview_comp.clear_video();
                    self.preview = Some(Playback::new(player, op.slot, op.start));
                }
                Err(e) => self.status = format!("Can't preview {}: {e}", file_name(&op.path)),
            }
        }
        let bpm = self.clock.bpm;
        let Some(pb) = &mut self.preview else { return };
        pb.connect_live();
        let s = pb.slot;
        // A bin clip taken out of its bin stops like an ejected grid clip.
        let gone = s.deck == lavmfx_core::timeline::STAGE_DECK && self.comp.find_bin_clip(s.clip).is_none();
        let ended = match self.comp.clip(s.deck, s.layer, s.col) {
            Some(c) if c.id == s.clip && !gone => {
                pb.settings = TransportSettings::for_clip(c, bpm);
                pb.settings.speed *= self.comp.layer_speed(s.layer);
                pb.smpte_time = super::smpte::clip_time(&self.smpte.now, &pb.settings);
                match pb.tick(dt) {
                    Tick::Frame(f) => {
                        self.preview_comp
                            .set_layer_frame(&self.gpu.device, &self.gpu.queue, 0, &f);
                        false
                    }
                    Tick::Nothing => false,
                    Tick::Ended => true,
                }
            }
            _ => true, // ejected or moved away
        };
        if ended {
            self.stop_preview();
            return;
        }
        // Preview shows the clip as it would look on its layer: clip → layer
        // chain on the clip, then the layer's group chain and the composition
        // chain (on the preview's own composition).
        use super::effects_ui::draws;
        use lavmfx_core::effects::FxTarget;
        let comp = &self.comp;
        let clip_fx = super::effects_ui::clip_draws(comp.clip(s.deck, s.layer, s.col));
        let layer_fx = draws(comp.effects(FxTarget::Layer(s.layer)));
        let group_fx = comp
            .group_of(s.layer)
            .map_or_else(Vec::new, |g| draws(comp.effects(FxTarget::Group(g))));
        let mut comp_fx = draws(comp.effects(FxTarget::Composition));
        // An effect being tried from the Effects browser goes on top.
        if self.preview_fx_on
            && let Some((_, fx)) = &self.preview_fx
        {
            comp_fx.extend(draws(Some(&vec![fx.clone()])));
        }
        let mut f = lavmfx_render::FxFrame {
            layer: vec![[clip_fx, layer_fx].concat()],
            composition: [group_fx, comp_fx].concat(),
            ..Default::default()
        };
        f.images = super::text::images(&f);
        f.fft = self.isf_fft();
        self.isf.prepare(&self.gpu.device, &self.gpu.queue, &f);
        self.preview_comp.set_effects(f);
        let input = self.clip_input(Some(s));
        if input != lavmfx_render::LayerInput::Frame {
            self.preview_comp.ensure_layer(&self.gpu.device, 0);
        }
        // Video Router / Feedback read the main composition's layers.
        if let lavmfx_render::LayerInput::Route(r) = input {
            self.preview_comp
                .feed_route(&self.gpu.device, &self.gpu.queue, r, &self.compositor);
        }
        self.preview_comp.render(
            &self.gpu.device,
            &self.gpu.queue,
            FrameInput {
                time: self.clock.seconds() as f32,
                beat: self.clock.beats() as f32,
                master: 1.0,
            },
            &[LayerDraw {
                fit: self.clip_fit(Some(s)),
                input,
                ..LayerDraw::alpha(1.0)
            }],
        );
    }

    /// Routes the open preview monitors show (layers, groups), for the
    /// main compositor to keep copies of.
    pub(super) fn preview_routes(&self) -> Vec<lavmfx_render::Route> {
        use lavmfx_render::Route;
        let mut out = Vec::new();
        for (m, src) in self.view.preview_sources.iter().enumerate() {
            let tab = dock::preview_tab(u8::try_from(m).unwrap_or(u8::MAX));
            if !dock::is_open(&self.dock, tab) {
                continue;
            }
            let r = match self.resolve_source(*src) {
                PreviewSource::Layer(l) if l < self.comp.layers.len() => Route::Layer(l as u32),
                PreviewSource::Group(g) if g < self.comp.layergroups.len() => Route::Group(g as u32),
                _ => continue,
            };
            if !out.contains(&r) {
                out.push(r);
            }
        }
        out
    }

    /// What `src` shows now: Selected layer is the layer selected at the
    /// moment (stays Selected layer while none is).
    fn resolve_source(&self, src: PreviewSource) -> PreviewSource {
        match src {
            PreviewSource::SelectedLayer => self
                .launch_layer()
                .filter(|l| *l < self.comp.layers.len())
                .map_or(src, PreviewSource::Layer),
            s => s,
        }
    }

    pub(super) fn preview_source_name(&self, src: PreviewSource) -> String {
        match src {
            PreviewSource::Clip => "Clip preview".into(),
            PreviewSource::Composition => "Composition".into(),
            PreviewSource::SelectedLayer => match self.resolve_source(src) {
                PreviewSource::Layer(l) => format!("Selected: {}", self.preview_source_name(PreviewSource::Layer(l))),
                _ => "Selected layer".into(),
            },
            PreviewSource::Layer(l) => numbered("Layer", l, self.comp.layers.get(l).map(|x| &x.name.value)),
            PreviewSource::Group(g) => numbered("Group", g, self.comp.layergroups.get(g).map(|x| &x.name.value)),
        }
    }

    /// Preview monitor `m` (0: the Preview Monitor): its picker and, on a
    /// layer or group, its blend mode in the top right corner; then what it
    /// shows.
    pub(super) fn preview_monitor(&mut self, ui: &mut egui::Ui, m: usize) {
        let src = self.view.preview_sources.get(m).copied().unwrap_or_default();
        let mut pick = src;
        // What it shows now (Selected layer: that layer).
        let shows = self.resolve_source(src);
        // Room for the blend mode on the right.
        let blend_w = if blend_target(shows).is_some() { 130.0 } else { 0.0 };
        ui.horizontal(|ui| {
            let gap = if blend_w > 0.0 {
                blend_w + ui.spacing().item_spacing.x
            } else {
                0.0
            };
            let r = egui::ComboBox::from_id_salt(("preview-source", m))
                .width((ui.available_width() - gap).clamp(60.0, 220.0))
                .truncate()
                .selected_text(self.preview_source_name(src))
                .show_ui(ui, |ui| {
                    // The same list a mapped fader sweeps, in this order.
                    // A line before the layers and before the groups.
                    let mut prev = None;
                    for o in self.preview_options() {
                        use PreviewSource::{Group, Layer, SelectedLayer};
                        let layers =
                            matches!(o, SelectedLayer | Layer(_)) && !matches!(prev, Some(SelectedLayer | Layer(_)));
                        let groups = matches!(o, Group(_)) && !matches!(prev, Some(Group(_)));
                        if prev.is_some() && (layers || groups) {
                            ui.separator();
                        }
                        prev = Some(o);
                        let hover = match o {
                            PreviewSource::Clip => "The clip whose thumbnail you click, played on its own",
                            PreviewSource::Composition => "The whole composition, as the outputs get it",
                            PreviewSource::SelectedLayer => {
                                "Whichever layer is selected, as it plays: it changes when you select another \
                                 one (in the grid, a control panel, MIDI…), e.g. the layer a Media Bin plays on"
                            }
                            _ => "",
                        };
                        let r = ui.selectable_value(&mut pick, o, self.preview_source_name(o));
                        if !hover.is_empty() {
                            r.on_hover_text(hover);
                        }
                    }
                })
                .response
                .on_hover_text(
                    "What this monitor shows: the clip preview, the composition, the selected layer, or a \
                     layer / group as it plays (after its effects, before its opacity), e.g. the layer a \
                     Media Bin plays on. Map it: a fader sweeps the list, a button steps",
                );
            super::signals_ui::button_target(ui, &r, LearnTarget::Address(super::choices::preview_address(m)));
            if blend_w > 0.0 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().combo_width = blend_w.min(ui.available_width()).max(40.0);
                    self.preview_blend(ui, m, shows);
                });
            }
        });
        if pick != src
            && let Some(s) = self.view.preview_sources.get_mut(m)
        {
            *s = pick;
        }
        let pick = self.resolve_source(pick);
        match pick {
            PreviewSource::Clip => self.preview_clip_view(ui),
            PreviewSource::Composition => self.composition_view(ui),
            PreviewSource::Layer(l) => self.preview_route_view(ui, m, pick, l < self.comp.layers.len()),
            PreviewSource::Group(g) => self.preview_route_view(ui, m, pick, g < self.comp.layergroups.len()),
            // No layer selected.
            PreviewSource::SelectedLayer => empty_monitor(ui, "Select a layer"),
        }
    }

    /// The blend mode of the layer / group monitor `m` shows, as a combo
    /// (top right of the monitor). It edits the same parameter as the Layer /
    /// Group panel and the layer header, so they all agree. Shown from the
    /// saved value without adding one: an imported composition (`.avc`) whose
    /// layer has no blend mode isn't changed by being looked at; the param is
    /// only created when a mode is picked. Modes this build can't draw yet
    /// stay as they are, marked "*".
    fn preview_blend(&mut self, ui: &mut egui::Ui, m: usize, src: PreviewSource) {
        use lavmfx_core::mix::shader_blend;
        let ids = &mut self.comp.ids;
        let (shown, hover) = match src {
            PreviewSource::Layer(l) => match self.comp.layers.get(l) {
                Some(layer) if layer.video.is_some() => (
                    layer
                        .blend_param()
                        .cloned()
                        .unwrap_or_else(|| lavmfx_core::mix::blend_mode_param(&mut lavmfx_core::id::IdGen::default())),
                    "How this layer mixes into the composition (its blend mode)",
                ),
                _ => return,
            },
            PreviewSource::Group(g) => match self.comp.layergroups.get(g) {
                Some(group) if group.video.is_some() => (
                    group.blend_param().cloned().unwrap_or_else(|| {
                        lavmfx_core::defaults::choice(
                            &mut lavmfx_core::id::IdGen::default(),
                            lavmfx_core::defaults::LAYER_BLEND_MODES,
                            "Alpha",
                        )
                    }),
                    "How this group mixes into the composition (its blend mode)",
                ),
                _ => return,
            },
            PreviewSource::Clip | PreviewSource::Composition | PreviewSource::SelectedLayer => return,
        };
        let mut pick = shown.clone();
        let r = ui.scope(|ui| {
            super::widgets::choice_combo_with(ui, ("preview-blend", m), hover, &mut pick, |n| {
                shader_blend(n).is_some()
            });
        });
        // Learn (MIDI / OSC / key) on the real param, once there is one.
        let saved_id = match src {
            PreviewSource::Layer(l) => self.comp.layers.get(l).and_then(|x| x.blend_param()).map(|b| b.id),
            PreviewSource::Group(g) => self.comp.layergroups.get(g).and_then(|x| x.blend_param()).map(|b| b.id),
            _ => None,
        };
        if let Some(id) = saved_id {
            super::shortcuts::learn_target(ui, r.response.rect, super::shortcuts::LearnTarget::Param(id));
        }
        if pick.value == shown.value {
            return;
        }
        let to = match src {
            PreviewSource::Layer(l) => self.comp.layers.get_mut(l).and_then(|x| x.blend_mode_mut(ids)),
            PreviewSource::Group(g) => self.comp.layergroups.get_mut(g).and_then(|x| x.blend_mode_mut(ids)),
            _ => None,
        };
        if let Some(to) = to {
            to.select_value(&pick.value);
        }
    }

    /// A monitor showing a layer or group: the main compositor's copy of it.
    fn preview_route_view(&mut self, ui: &mut egui::Ui, m: usize, src: PreviewSource, exists: bool) {
        use lavmfx_render::Route;
        let r = match src {
            PreviewSource::Layer(l) => Route::Layer(l as u32),
            PreviewSource::Group(g) => Route::Group(g as u32),
            PreviewSource::Clip | PreviewSource::Composition | PreviewSource::SelectedLayer => return,
        };
        let view = exists.then(|| self.compositor.route_view(r)).flatten();
        let Some(view) = view else {
            empty_monitor(ui, if exists { "…" } else { "Pick a layer or group above" });
            return;
        };
        if self.preview_route_tex.len() <= m {
            self.preview_route_tex.resize(m + 1, None);
        }
        let filter = eframe::wgpu::FilterMode::Linear;
        let tex = {
            let mut renderer = self.gpu.renderer.write();
            match self.preview_route_tex[m] {
                Some(t) => {
                    renderer.update_egui_texture_from_wgpu_texture(&self.gpu.device, &view, filter, t);
                    t
                }
                None => {
                    let t = renderer.register_native_texture(&self.gpu.device, &view, filter);
                    self.preview_route_tex[m] = Some(t);
                    t
                }
            }
        };
        let (w, h) = self.compositor.size();
        let aspect = w as f32 / h.max(1) as f32;
        let avail = ui.available_size();
        let ih = (avail.x / aspect).min(avail.y).max(1.0);
        let (rect, pic) = ui.allocate_exact_size(vec2(ih * aspect, ih), egui::Sense::click());
        ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
        ui.painter().image(
            tex,
            rect,
            egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        let what = match src {
            PreviewSource::Group(_) => "group",
            _ => "layer",
        };
        if pic
            .on_hover_text(format!("Click: show this {what}'s settings"))
            .clicked()
        {
            match src {
                PreviewSource::Layer(l) => {
                    self.pick_layer(l);
                    self.focus_tab = Some(Tab::Layer);
                }
                PreviewSource::Group(g) => {
                    self.selected_group = Some(g);
                    self.focus_tab = Some(Tab::Group);
                }
                PreviewSource::Clip | PreviewSource::Composition | PreviewSource::SelectedLayer => {}
            }
        }
    }

    /// The clip preview (a clicked thumbnail's clip).
    fn preview_clip_view(&mut self, ui: &mut egui::Ui) {
        let Some(pb) = &self.preview else {
            let text = if self.preview_opening.is_some() {
                "Opening…"
            } else {
                "Click a clip's thumbnail (or Alt-click a Media Bin clip) to preview it here"
            };
            empty_monitor(ui, text);
            return;
        };
        let name = self
            .comp
            .clip(pb.slot.deck, pb.slot.layer, pb.slot.col)
            .map(|c| c.name.value.clone())
            .unwrap_or_default();
        let from_bin = pb.slot.deck == lavmfx_core::timeline::STAGE_DECK;
        let label = if from_bin {
            let bin = self
                .comp
                .find_bin_clip(pb.slot.clip)
                .map(|(b, _)| self.comp.bins[b].name.clone())
                .unwrap_or_default();
            format!("{name} · {bin}")
        } else {
            format!("{name} · Layer {} · Clip {}", pb.slot.layer + 1, pb.slot.col + 1)
        };
        let (w, h) = self.preview_comp.size();
        let aspect = w as f32 / h as f32;
        let avail = ui.available_size();
        let ih = (avail.x / aspect).min(avail.y);
        let (rect, pic) = ui.allocate_exact_size(vec2(ih * aspect, ih), egui::Sense::click());
        // Click the picture = select the previewed clip (Clip panel); the
        // group / layer panels keep what they show.
        let slot = pb.slot;
        let in_deck = slot.deck == self.comp.active_deck() || from_bin;
        let pic = pic.on_hover_text(if in_deck {
            "Click: show this clip in the Clip panel"
        } else {
            "This clip is on another deck"
        });
        if pic.clicked() && from_bin {
            self.selected_bin_clip = Some(slot.clip);
            self.selected_clip = None;
            self.selection.clear();
            self.focus_tab = Some(super::dock::Tab::Clip);
        } else if pic.clicked() && in_deck {
            self.selected_clip = Some((slot.layer, slot.col));
            self.selection = std::collections::BTreeSet::from([(slot.layer, slot.col)]);
            self.focus_tab = Some(super::dock::Tab::Clip);
        }
        ui.painter().image(
            self.preview_tex,
            rect,
            egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        // Name + close over the picture's top edge.
        let bar = egui::Rect::from_min_size(rect.min, vec2(rect.width(), 20.0));
        ui.painter().rect_filled(bar, 0.0, super::theme::cur().overlay);
        let mut stop = false;
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bar.shrink2(vec2(4.0, 1.0)))
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        if child.small_button("×").on_hover_text("Stop preview").clicked() {
            stop = true;
        }
        child.label(RichText::new(label).small().color(super::theme::cur().overlay_text));
        if stop {
            self.stop_preview();
        }
        // Floating FX toggle (bottom-left) for the effect tried from the browser.
        if let Some((_, fx)) = &self.preview_fx {
            let pal = super::theme::cur();
            let on = self.preview_fx_on;
            let text = format!("FX  {}", fx.display_name);
            let font = egui::FontId::proportional(11.0);
            let w = ui.fonts_mut(|f| f.layout_no_wrap(text.clone(), font.clone(), Color32::WHITE).size().x) + 16.0;
            let b = egui::Rect::from_min_size(
                pos2(rect.left() + 6.0, rect.bottom() - 26.0),
                vec2(w.min(rect.width() - 12.0), 20.0),
            );
            let r = ui
                .interact(b, ui.scope_id().with("preview-fx-toggle"), egui::Sense::click())
                .on_hover_text(if on {
                    "Effect tried from the Effects browser: click to switch it off"
                } else {
                    "Click to show the effect again (double-click another effect in the browser to try that one)"
                });
            let fill = if on { pal.accent } else { pal.overlay };
            ui.painter().rect_filled(b, 4.0, fill);
            if r.hovered() {
                ui.painter()
                    .rect_stroke(b, 4.0, (1.0, pal.text_strong), egui::StrokeKind::Inside);
            }
            ui.painter().with_clip_rect(b).text(
                b.left_center() + vec2(8.0, 0.0),
                egui::Align2::LEFT_CENTER,
                text,
                font,
                if on { pal.on_accent } else { pal.overlay_text },
            );
            if r.clicked() {
                self.preview_fx_on = !on;
            }
            if r.clicked() || r.double_clicked() {
                self.preview_fx_keep = true;
            }
        }
    }
}

/// The layer or group whose blend mode a monitor showing `src` sets.
fn blend_target(src: PreviewSource) -> Option<PreviewSource> {
    matches!(src, PreviewSource::Layer(_) | PreviewSource::Group(_)).then_some(src)
}

/// An empty monitor with a hint in the middle.
fn empty_monitor(ui: &mut egui::Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, super::theme::cur().video_empty);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(13.0),
        super::theme::cur().text_weak,
    );
}

/// "Layer 2", with its name when it has its own ("Layer 2 · Drums").
pub(super) fn numbered(kind: &str, i: usize, name: Option<&String>) -> String {
    let n = format!("{kind} {}", i + 1);
    match name {
        None => format!("{n} (gone)"),
        Some(x) if x.trim().is_empty() || *x == n => n,
        Some(x) => format!("{n} · {x}"),
    }
}
