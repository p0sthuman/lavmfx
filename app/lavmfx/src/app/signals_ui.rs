//! Signals panel (the signal bus: hand-set values and formulas with live
//! meters) and the parameter side of it: binding signals to a parameter
//! (drag a signal onto a parameter row, or the cogwheel menu's Inputs), and
//! the per-input rows under a bound parameter.
//!
//! Widgets are free functions without the composition, so the app publishes
//! the signal list (id, name, output) into egui's memory once a frame
//! ([`publish`]) for parameter rows to read.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use eframe::egui::{self, RichText, vec2};
use lavmfx_core::Id;
use lavmfx_core::fft::{self, TrackId};
use lavmfx_core::signal::inputs::{Combine, ParamInputs, Transform};
use lavmfx_core::signal::lfo::{self, Lfo, LoopMode, Unit, Wave};
use lavmfx_core::signal::links::{LinkMode, SignalLink};
use lavmfx_core::signal::looper::{self, Looper, Quantise, Source as LoopSource, State as LoopState};
use lavmfx_core::signal::math::{Math, Op, Operand, Step};
use lavmfx_core::signal::panel::{Control, Kind};
use lavmfx_core::signal::seq::{self, Advance, Sequencer, TrackKind};
use lavmfx_core::signal::{NodeKind, Signals};

use super::shortcuts::LearnTarget;
use super::widgets::End;
use super::{LavmfxApp, theme, widgets};

/// A signal being dragged from the Signals panel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SignalDrag(pub Id);

/// What parameter rows know about a signal.
#[derive(Debug, Clone)]
pub struct SignalInfo {
    pub id: Id,
    pub name: String,
    pub out: f64,
    /// Colour tracks: their colour (they can bind to colour parameters).
    pub colour: Option<[f32; 4]>,
    /// It runs on time (an LFO, a timed sequencer or its track): input rows
    /// offer /2 and ×2.
    pub speed: bool,
    /// The colour track a colour parameter takes from it (itself, or a
    /// sequencer's first colour track).
    pub colour_track: Option<Id>,
}

#[derive(Clone, Default)]
struct Registry(Arc<Vec<SignalInfo>>);

/// The composition's signal links, for widgets to show.
#[derive(Clone, Default)]
struct LinkRegistry(Arc<Links>);

/// The links, and the address of each linked parameter by its id.
#[derive(Default)]
struct Links {
    list: Vec<SignalLink>,
    params: HashMap<Id, String>,
    /// The selected layer (from 0) when they were looked up: links to
    /// `/composition/selectedlayer/…` show on its controls.
    layer: Option<usize>,
}

/// The ids of linked parameters. An address is looked up once and kept
/// until the composition's shape changes ([`lavmfx_core::control::shape_key`]:
/// a layer moved, an effect was added…); `selectedlayer` ones also when
/// another layer is selected. Lookups serialise part of the composition, so
/// they are never repeated on a timer.
#[derive(Default)]
pub struct LinkParams {
    links: Arc<Links>,
    cache: HashMap<String, Option<Id>>,
    shape: u64,
    checked: Option<Instant>,
}

fn any_layer_id() -> egui::Id {
    egui::Id::unique("lavmfx-link-any-layer")
}

/// The "Selected layer" switch (Signals menu, control panel edit mode,
/// learn window): new links and shortcuts to a layer's controls go to
/// whichever layer is selected.
pub(super) fn any_layer(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp(any_layer_id())).unwrap_or(false)
}

pub(super) fn set_any_layer(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(any_layer_id(), on));
}

/// The switch as a checkbox, with its explanation on hover.
pub(super) fn any_layer_checkbox(ui: &mut egui::Ui) {
    let mut on = any_layer(ui.ctx());
    let r = ui.checkbox(&mut on, "Link to the selected layer").on_hover_text(
        "Buttons, switches and lists of a layer (Autopilot, dashboard switches…) that you link a signal or a \
         control panel control to, or map a shortcut to, then act on whichever layer is selected, so one \
         control works for every layer. Sliders a signal is dropped on keep following on their own layer; \
         clip slots keep their own address.",
    );
    if r.changed() {
        set_any_layer(ui.ctx(), on);
    }
}

/// Link edits widgets ask for; the app makes them after the panels.
#[derive(Clone, Default)]
struct LinkEdits(Vec<LinkEdit>);

#[derive(Clone)]
enum LinkEdit {
    Link(Id, String, LinkMode),
    Unlink(String, Option<Id>),
    /// Scale signal `.0`'s speed by `.1`.
    Speed(Id, f64),
}

fn link_registry_id() -> egui::Id {
    egui::Id::unique("lavmfx-signal-links")
}

fn link_edits_id() -> egui::Id {
    egui::Id::unique("lavmfx-signal-link-edits")
}

fn registry_id() -> egui::Id {
    egui::Id::unique("lavmfx-signal-registry")
}

/// Once a frame, before the panels: the signals parameter rows can show,
/// and the links buttons and switches show.
fn publish(ctx: &egui::Context, s: &Signals, links: Arc<Links>) {
    ctx.data_mut(|d| d.insert_temp(link_registry_id(), LinkRegistry(links)));
    // Nodes and sequencer tracks: each track is a signal of its own.
    let list: Vec<SignalInfo> = s
        .outputs()
        .into_iter()
        .map(|o| SignalInfo {
            id: o.id,
            name: o.name,
            out: o.out,
            colour: o.colour,
            speed: s.has_speed(o.id),
            colour_track: s.colour_track(o.id),
        })
        .collect();
    ctx.data_mut(|d| d.insert_temp(registry_id(), Registry(Arc::new(list))));
}

fn registry(ctx: &egui::Context) -> Arc<Vec<SignalInfo>> {
    ctx.data(|d| d.get_temp::<Registry>(registry_id()).unwrap_or_default().0)
}

/// Is a signal being dragged?
pub(super) fn dragging(ctx: &egui::Context) -> bool {
    egui::DragAndDrop::has_payload_of_type::<SignalDrag>(ctx)
}

/// A parameter row as a drop target for a dragged signal: outlined while
/// one hovers it, bound on release.
pub fn row_drop(ui: &egui::Ui, rect: egui::Rect, p: &mut lavmfx_core::RangeParam) {
    let ctx = ui.ctx();
    if !egui::DragAndDrop::has_payload_of_type::<SignalDrag>(ctx) {
        return;
    }
    let over = ctx.pointer_hover_pos().is_some_and(|q| rect.contains(q)) && ui.clip_rect().intersects(rect);
    if !over {
        return;
    }
    let pal = theme::pal(ui);
    ui.painter().rect_stroke(
        rect.expand(1.0),
        2.0,
        egui::Stroke::new(1.5, pal.drop),
        egui::StrokeKind::Inside,
    );
    if ui.input(|i| i.pointer.any_released())
        && let Some(d) = super::effects_ui::take::<SignalDrag>(ctx)
    {
        p.follow_signal(d.0);
    }
}

/// A button, switch or list of options with a control address as a
/// signal drop target: a dragged signal links to `address` on release
/// (`Press`: pressed on each rise; `Follow`: its value sets it). A linked
/// widget gets an accent line under it, and its right-click menu unlinks.
pub fn address_link(ui: &egui::Ui, r: &egui::Response, address: &str, mode: LinkMode) {
    let ctx = ui.ctx();
    let pal = theme::pal(ui);
    let rect = r.rect;
    if egui::DragAndDrop::has_payload_of_type::<SignalDrag>(ctx)
        && ctx.pointer_hover_pos().is_some_and(|q| rect.contains(q))
        && ui.clip_rect().intersects(rect)
    {
        ui.painter().rect_stroke(
            rect.expand(1.0),
            2.0,
            egui::Stroke::new(1.5, pal.drop),
            egui::StrokeKind::Inside,
        );
        if ui.input(|i| i.pointer.any_released())
            && let Some(d) = super::effects_ui::take::<SignalDrag>(ctx)
        {
            push_link_edit(ctx, LinkEdit::Link(d.0, address.to_owned(), mode));
        }
    }
    link_menu(ui, r, &LearnTarget::Address(address.to_owned()));
}

fn links(ctx: &egui::Context) -> Arc<Links> {
    ctx.data(|d| d.get_temp::<LinkRegistry>(link_registry_id()).unwrap_or_default().0)
}

/// The links to control `t`: (signal, mode, the link's address). On the
/// selected layer's controls these include links to
/// `/composition/selectedlayer/…`.
fn links_to(ctx: &egui::Context, t: &LearnTarget) -> Vec<(Id, LinkMode, String)> {
    let links = links(ctx);
    if links.list.is_empty() {
        return Vec::new();
    }
    let address = match t {
        LearnTarget::Address(a) => a,
        LearnTarget::Param(id) => match links.params.get(id) {
            Some(a) => a,
            None => return Vec::new(),
        },
        // Not shown: a mark's address isn't looked up every frame.
        LearnTarget::Mark(..) | LearnTarget::Sub(..) => return Vec::new(),
    };
    let on_selected = links
        .layer
        .filter(|l| address.starts_with(&format!("/composition/layers/{}/", l + 1)))
        .and_then(|_| lavmfx_core::control::on_selected_layer(address));
    links
        .list
        .iter()
        .filter(|l| l.address == *address || on_selected.as_ref() == Some(&l.address))
        .map(|l| (l.signal, l.mode, l.address.clone()))
        .collect()
}

fn signal_name(ctx: &egui::Context, id: Id) -> String {
    registry(ctx)
        .iter()
        .find(|s| s.id == id)
        .map_or("(deleted)".to_owned(), |s| s.name.clone())
}

/// The accent line of a control a signal drives.
fn mark(ui: &egui::Ui, rect: egui::Rect) {
    let y = rect.bottom() - 1.0;
    ui.painter().line_segment(
        [egui::pos2(rect.left() + 2.0, y), egui::pos2(rect.right() - 2.0, y)],
        egui::Stroke::new(2.0, theme::pal(ui).accent),
    );
}

/// Mark control `t` when a signal is linked to it.
pub(super) fn link_mark(ui: &egui::Ui, rect: egui::Rect, t: &LearnTarget) {
    if ui.is_rect_visible(rect) && !links_to(ui.ctx(), t).is_empty() {
        mark(ui, rect);
    }
}

/// "Unlink …" menu entries for the signals linked to `t`.
pub(super) fn unlink_items(ui: &mut egui::Ui, t: &LearnTarget) {
    let mine = links_to(ui.ctx(), t);
    if mine.len() > 1 && ui.button("Remove all inputs").clicked() {
        for (id, _, address) in &mine {
            push_link_edit(ui.ctx(), LinkEdit::Unlink(address.clone(), Some(*id)));
        }
        ui.close();
    }
    for (id, _, address) in mine {
        let any = if address.starts_with("/composition/selectedlayer/") {
            " (any selected layer)"
        } else {
            ""
        };
        if ui
            .button(format!("Unlink {}{any}", signal_name(ui.ctx(), id)))
            .clicked()
        {
            push_link_edit(ui.ctx(), LinkEdit::Unlink(address, Some(id)));
            ui.close();
        }
    }
}

/// While signals are linked to `t`: `r` names them on hover and unlinks
/// them by right-click.
fn link_menu(ui: &egui::Ui, r: &egui::Response, t: &LearnTarget) {
    let mine = links_to(ui.ctx(), t);
    if mine.is_empty() {
        return;
    }
    let names: Vec<String> = mine
        .iter()
        .map(|&(id, mode, _)| {
            let what = match mode {
                LinkMode::Press => "presses it",
                LinkMode::Switch => "switches it on and off",
                LinkMode::Follow => "sets it",
            };
            format!("{} {what}", signal_name(ui.ctx(), id))
        })
        .collect();
    r.clone()
        .on_hover_text(format!("← {} (right-click: unlink)", names.join(", ")));
    right_click_menu(r, |ui| unlink_items(ui, t));
}

/// A button or switch without a right-click menu of its own as a mappable
/// control: learn mode, signal drops, and unlinking by right-click.
pub(super) fn button_target(ui: &egui::Ui, r: &egui::Response, t: LearnTarget) {
    link_menu(ui, r, &t);
    super::shortcuts::learn_target(ui, r.rect, t);
}

/// A fader or slider outside the parameter rows as a mappable control: a
/// signal dropped on it binds. Right-click resets it to `reset`, or lists
/// the signals it follows to unlink them.
pub(super) fn fader_target(ui: &egui::Ui, r: &egui::Response, p: &mut lavmfx_core::RangeParam, reset: Option<f64>) {
    super::shortcuts::learn_target(ui, r.rect, LearnTarget::Param(p.id));
    row_drop(ui, r.rect, p);
    let bound: Vec<Id> = p.inputs.iter().flat_map(|i| &i.bindings).map(|b| b.signal).collect();
    if let Some(t) = p.followed_track() {
        let name = signal_name(ui.ctx(), lavmfx_core::signal::fft_id(t));
        mark(ui, r.rect);
        r.clone()
            .on_hover_text(format!("← {name} (right-click: stop following it)"));
        r.context_menu(|ui| {
            if ui.button(format!("Stop following {name}")).clicked() {
                p.set_source(lavmfx_core::drive::Source::Basic);
                ui.close();
            }
            for &id in &bound {
                if ui.button(format!("Unlink {}", signal_name(ui.ctx(), id))).clicked() {
                    unbind(p, id);
                    ui.close();
                }
            }
        });
        return;
    }
    if bound.is_empty() {
        widgets::reset_on_right_click(r, p, reset);
        return;
    }
    mark(ui, r.rect);
    let names: Vec<String> = bound.iter().map(|&id| signal_name(ui.ctx(), id)).collect();
    r.clone()
        .on_hover_text(format!("← {} (right-click: unlink)", names.join(", ")));
    r.context_menu(|ui| {
        for (id, n) in bound.iter().zip(&names) {
            if ui.button(format!("Unlink {n}")).clicked() {
                unbind(p, *id);
                ui.close();
            }
        }
    });
}

/// A control panel's faders under one response: right-click resets the
/// parameter `at` (`None`: all), or, while anything moves one of them, opens a
/// menu to release them.
pub(super) fn release_menu(
    ui: &egui::Ui,
    r: &egui::Response,
    params: &mut [&mut lavmfx_core::RangeParam],
    at: Option<usize>,
) {
    let mut bound: Vec<Id> = Vec::new();
    for b in params.iter().flat_map(|p| &p.inputs).flat_map(|i| &i.bindings) {
        if !bound.contains(&b.signal) {
            bound.push(b.signal);
        }
    }
    if bound.is_empty() && !params.iter().any(|p| p.is_driven()) {
        for (k, p) in params.iter_mut().enumerate() {
            if at.is_none_or(|a| a == k) {
                widgets::reset_on_right_click(r, p, None);
            }
        }
        return;
    }
    mark(ui, r.rect);
    r.context_menu(|ui| {
        if ui
            .button("Remove all inputs")
            .on_hover_text("Release it: no signal or animation moves it any more, it's yours to drag")
            .clicked()
        {
            // Back to the value from before any input (or the last hand on it since).
            for p in params.iter_mut() {
                p.remove_inputs();
                if p.is_driven() {
                    p.set_source(lavmfx_core::drive::Source::Basic);
                }
            }
            ui.close();
        }
        if bound.len() > 1 {
            for &id in &bound {
                if ui.button(format!("Unlink {}", signal_name(ui.ctx(), id))).clicked() {
                    for p in params.iter_mut() {
                        unbind(p, id);
                    }
                    ui.close();
                }
            }
        }
    });
}

fn unbind(p: &mut lavmfx_core::RangeParam, signal: Id) {
    p.unbind_input(Some(signal));
}

/// /2 and ×2 for an input row whose signal runs on time (the app scales
/// the LFO's or sequencer's speed after the panels).
fn speed_buttons(ui: &mut egui::Ui, info: Option<&SignalInfo>) {
    let Some(s) = info.filter(|s| s.speed) else { return };
    for (text, factor, hover) in [
        ("/2", 0.5, "Half speed (doubles the length)"),
        ("×2", 2.0, "Double speed (halves the length)"),
    ] {
        let r = ui
            .add(egui::Button::new(RichText::new(text).small()).frame(false))
            .on_hover_text(format!("{}: {hover}", s.name));
        if r.clicked() {
            push_link_edit(ui.ctx(), LinkEdit::Speed(s.id, factor));
        }
    }
}

fn push_link_edit(ctx: &egui::Context, e: LinkEdit) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<LinkEdits>(link_edits_id()).0.push(e));
}

/// A colour parameter row as a drop target: a dragged colour track, or a
/// sequencer with one, binds on release. Other signals aren't colours: the
/// row says so instead of taking them.
pub fn color_drop(ui: &egui::Ui, rect: egui::Rect, p: &mut lavmfx_core::param::ColorParam) {
    let ctx = ui.ctx();
    let Some(d) = egui::DragAndDrop::payload::<SignalDrag>(ctx) else {
        return;
    };
    let over = ctx.pointer_hover_pos().is_some_and(|q| rect.contains(q)) && ui.clip_rect().intersects(rect);
    if !over {
        return;
    }
    let pal = theme::pal(ui);
    let track = registry(ctx).iter().find(|s| s.id == d.0).and_then(|s| s.colour_track);
    let Some(track) = track else {
        ui.painter().rect_stroke(
            rect.expand(1.0),
            2.0,
            egui::Stroke::new(1.0, pal.text_weak),
            egui::StrokeKind::Inside,
        );
        ui.painter().text(
            rect.right_top() + vec2(-4.0, 2.0),
            egui::Align2::RIGHT_TOP,
            "colours follow a sequencer's colour track",
            egui::FontId::proportional(10.0),
            pal.text_weak,
        );
        return;
    };
    ui.painter().rect_stroke(
        rect.expand(1.0),
        2.0,
        egui::Stroke::new(1.5, pal.drop),
        egui::StrokeKind::Inside,
    );
    if ui.input(|i| i.pointer.any_released()) && super::effects_ui::take::<SignalDrag>(ctx).is_some() {
        p.inputs.get_or_insert_with(Default::default).bind(track);
    }
}

/// The gear next to a colour swatch: the colour's signal inputs (lit while
/// a track drives it).
pub fn color_gear(ui: &mut egui::Ui, p: &mut lavmfx_core::param::ColorParam) {
    let pal = theme::pal(ui);
    let (rect, r) = ui.allocate_exact_size(vec2(14.0, ui.spacing().interact_size.y), egui::Sense::click());
    let col = if p.has_inputs() {
        pal.accent
    } else if r.hovered() {
        pal.text_strong
    } else {
        pal.text_weak.gamma_multiply(0.6)
    };
    widgets::paint_gear(ui.painter(), rect.center(), 5.5, col, pal.panel);
    let r = r.on_hover_text("Follow a sequencer's colour track (or drag the track's ≡ onto this row)");
    egui::Popup::menu(&r).show(|ui| color_menu(ui, p));
}

/// A new colour sequencer asked for from a colour parameter's menu.
#[derive(Clone, Copy, Default)]
struct ColourSeqRequest(Id);

/// The track made for it, bound when the parameter's row is drawn next.
#[derive(Clone, Copy, Default)]
struct PendingColourBind {
    param: Id,
    track: Id,
}

fn colour_seq_request_id() -> egui::Id {
    egui::Id::unique("lavmfx-colour-seq-request")
}

fn pending_colour_bind_id() -> egui::Id {
    egui::Id::unique("lavmfx-pending-colour-bind")
}

/// Right-click menu of a colour parameter: follow a colour track.
pub fn color_menu(ui: &mut egui::Ui, p: &mut lavmfx_core::param::ColorParam) {
    let list = registry(ui.ctx());
    ui.label(RichText::new("Follow a colour track").weak());
    let mut any = false;
    for s in list.iter().filter(|s| s.colour.is_some()) {
        any = true;
        let bound = p
            .inputs
            .as_ref()
            .is_some_and(|i| i.bindings.iter().any(|b| b.signal == s.id));
        let label = format!("{}  {}", if bound { "●" } else { " " }, s.name);
        if ui.button(label).clicked() {
            if bound {
                p.unbind_input(Some(s.id));
            } else {
                p.inputs.get_or_insert_with(Default::default).bind(s.id);
            }
            ui.close();
        }
    }
    if !any {
        ui.label(RichText::new("No colour tracks yet").small().weak());
    }
    if ui
        .button("New sequencer with a colour track")
        .on_hover_text("Adds a sequencer whose colour track (a rainbow to start with) drives this colour")
        .clicked()
    {
        let id = p.id;
        ui.ctx()
            .data_mut(|d| d.insert_temp(colour_seq_request_id(), ColourSeqRequest(id)));
        ui.close();
    }
}

/// One line per colour track a colour parameter follows: name (lit while
/// it sets the colour), swatch, on / off, unbind.
pub fn color_rows(ui: &mut egui::Ui, p: &mut lavmfx_core::param::ColorParam) {
    let pending = ui
        .ctx()
        .data(|d| d.get_temp::<PendingColourBind>(pending_colour_bind_id()));
    if let Some(b) = pending.filter(|b| b.param == p.id) {
        p.inputs.get_or_insert_with(Default::default).bind(b.track);
        ui.ctx()
            .data_mut(|d| d.remove_temp::<PendingColourBind>(pending_colour_bind_id()));
    }
    let Some(inp) = p.inputs.as_mut() else { return };
    let list = registry(ui.ctx());
    let pal = theme::pal(ui);
    let active = inp.active();
    let mut remove = None;
    for (k, b) in inp.bindings.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            ui.add_space(widgets::SUB_INDENT);
            let info = list.iter().find(|s| s.id == b.signal);
            let name = info.map_or("(deleted)".to_owned(), |s| s.name.clone());
            let leads = active == Some(k) && b.enabled;
            let col = if info.is_none() || !b.enabled {
                pal.text_weak
            } else if leads {
                pal.accent
            } else {
                pal.text
            };
            ui.label(RichText::new("←").small().color(col));
            ui.add_sized(
                [90.0, 16.0],
                egui::Label::new(RichText::new(&name).small().color(col)).truncate(),
            )
            .on_hover_text(if leads {
                format!("{name}: sets the colour now")
            } else {
                format!("{name}: picking a colour by hand wins until the track changes colour")
            });
            if let Some(c) = info.and_then(|s| s.colour) {
                swatch(ui, c, vec2(40.0, 10.0));
            }
            let mut on = b.enabled;
            if ui.checkbox(&mut on, "").on_hover_text("Input on / off").changed() {
                b.enabled = on;
            }
            speed_buttons(ui, info);
            if ui
                .add(egui::Button::new(RichText::new("×").small()).frame(false))
                .on_hover_text("Unbind")
                .clicked()
            {
                remove = Some(b.signal);
            }
        });
    }
    if let Some(id) = remove {
        p.unbind_input(Some(id));
    }
}

/// Asked from a parameter's cogwheel: make a gesture looper recording
/// parameter `.0` and bind the parameter to it (done by the app after the
/// panels, [`LavmfxApp::loop_parameter_request`]).
#[derive(Debug, Clone, Copy, Default)]
struct LoopRequest(Id);

/// Asked from a parameter's cogwheel: put a Math signal between bound input
/// `.1` and parameter `.0` (done by the app after the panels,
/// [`LavmfxApp::calc_request`]).
#[derive(Clone, Copy, Default)]
struct CalcRequest(Id, Id);

fn calc_request_id() -> egui::Id {
    egui::Id::unique("lavmfx-calc-input")
}

fn loop_request_id() -> egui::Id {
    egui::Id::unique("lavmfx-loop-parameter")
}

/// The cogwheel menu's Inputs part: bind / unbind signals, combine mode.
pub fn inputs_menu(ui: &mut egui::Ui, p: &mut lavmfx_core::RangeParam) {
    // FFT tracks aren't offered here: External FFT above is how a parameter
    // follows one.
    let list: Vec<SignalInfo> = registry(ui.ctx())
        .iter()
        .filter(|s| lavmfx_core::signal::fft_track(s.id).is_none())
        .cloned()
        .collect();
    ui.separator();
    ui.label(RichText::new("Inputs (signals)").weak());
    if ui
        .button("    Loop this parameter")
        .on_hover_text(
            "Add a gesture looper that records this parameter, and let the parameter play the loop back \
             (Signal Editor: Rec, Play, Overdub…)",
        )
        .clicked()
    {
        let id = p.id;
        ui.ctx().data_mut(|d| d.insert_temp(loop_request_id(), LoopRequest(id)));
        ui.close();
    }
    if ui
        .button("    Send out…")
        .on_hover_text("Send this parameter to another app, a controller or lights (OSC, MIDI, DMX)")
        .clicked()
    {
        super::senders::request(ui.ctx(), p.id);
        ui.close();
    }
    if list.is_empty() {
        ui.label(
            RichText::new("No signals yet: add some in View › Panels › Signals")
                .small()
                .weak(),
        );
        return;
    }
    ui.menu_button("Bind signal", |ui| {
        ui.set_min_width(140.0);
        for s in list.iter() {
            let bound = p
                .inputs
                .as_ref()
                .is_some_and(|i| i.bindings.iter().any(|b| b.signal == s.id));
            let mark = if bound { "●" } else { " " };
            let label = format!("{mark}  {}  ({:.2})", s.name, s.out);
            if ui.button(label).clicked() {
                if bound {
                    p.unbind_input(Some(s.id));
                } else {
                    p.follow_signal(s.id);
                }
                ui.close();
            }
        }
    });
    let pid = p.id;
    if let Some(inp) = p.inputs.as_mut().filter(|i| !i.bindings.is_empty()) {
        // A calculation on the input: a Math signal between it and the parameter.
        let bound: Vec<(Id, String)> = inp
            .bindings
            .iter()
            .map(|b| {
                (
                    b.signal,
                    list.iter()
                        .find(|s| s.id == b.signal)
                        .map_or("?".into(), |s| s.name.clone()),
                )
            })
            .collect();
        const CALC_HOVER: &str = "A Math signal that starts with the input (add, multiply, divide, smooth… step by step, \
             in the Signal Editor); the parameter follows it instead";
        let mut calc = None;
        if let [(id, _)] = bound.as_slice() {
            if ui.button("    Calculate…").on_hover_text(CALC_HOVER).clicked() {
                calc = Some(*id);
            }
        } else {
            ui.menu_button("    Calculate with", |ui| {
                for (id, name) in &bound {
                    if ui.button(name).on_hover_text(CALC_HOVER).clicked() {
                        calc = Some(*id);
                        ui.close();
                    }
                }
            })
            .response
            .on_hover_text(CALC_HOVER);
        }
        if let Some(from) = calc {
            ui.data_mut(|d| d.insert_temp(calc_request_id(), CalcRequest(pid, from)));
            ui.close();
        }
        ui.menu_button(format!("    Mix inputs: {}", inp.combine.name()), |ui| {
            for (c, name) in Combine::ALL {
                let label = if c == inp.combine {
                    format!("●  {name}")
                } else {
                    format!("    {name}")
                };
                if ui.button(label).on_hover_text(combine_hover(c)).clicked() {
                    inp.combine = c;
                    ui.close();
                }
            }
        });
        if ui
            .button("    Remove all inputs")
            .on_hover_text("Back to the value from before the inputs (or where you moved it since)")
            .clicked()
        {
            p.remove_inputs();
            ui.close();
        }
    }
}

fn combine_hover(c: Combine) -> &'static str {
    match c {
        Combine::LastChanged => {
            "How the inputs mix with your own value (to calculate with an input, use Calculate…). \
             Last Changed: whatever moved last sets the value: a signal, or your own move (slider, MIDI, OSC, cue)"
        }
        Combine::Add => "Your value plus each signal's share of the range",
        Combine::Multiply => "Your value scaled by each signal (0..1 of the range)",
        Combine::Max => "The largest of your value and the signals",
        Combine::Min => "The smallest of your value and the signals",
    }
}

/// Bound parameters show this in the cogwheel's hover.
pub fn inputs_hover(p: &lavmfx_core::RangeParam) -> Option<String> {
    let inp = p.inputs.as_ref().filter(|i| i.is_active())?;
    let n = inp.bindings.iter().filter(|b| b.enabled).count();
    Some(format!(
        "{n} signal input{} ({})",
        if n == 1 { "" } else { "s" },
        inp.combine.name()
    ))
}

/// Which input the slider's range handles belong to, per parameter (runtime).
fn range_of_id(p: Id) -> egui::Id {
    egui::Id::unique(("lavmfx-signal-range", p))
}

/// Binding index whose range the slider shows: the one picked by its name or
/// its Min / Max, else the first enabled one. Not the one that moved last:
/// the handles would jump between inputs under the pointer.
fn range_binding(ctx: &egui::Context, param: Id, inp: &ParamInputs) -> Option<usize> {
    let picked = ctx.data(|d| d.get_temp::<Id>(range_of_id(param)));
    let find = |id: Id| inp.bindings.iter().position(|b| b.enabled && b.signal == id);
    picked
        .and_then(find)
        .or_else(|| inp.bindings.iter().position(|b| b.enabled))
}

/// Min / Max handles on a parameter's slider for the signal that moves it
/// (`rect` = the slider, `span` = the values at its ends).
pub fn range_handles(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    span: (f64, f64),
    wheel: widgets::Wheel,
    p: &mut lavmfx_core::RangeParam,
) {
    let Some(k) = p.inputs.as_ref().and_then(|i| range_binding(ui.ctx(), p.id, i)) else {
        return;
    };
    let units = p.clone();
    let (min, max) = (p.min, p.max);
    let Some(b) = p.inputs.as_mut().and_then(|i| i.bindings.get_mut(k)) else {
        return;
    };
    let name = registry(ui.ctx())
        .iter()
        .find(|s| s.id == b.signal)
        .map_or("(deleted)".to_owned(), |s| s.name.clone());
    let rail = widgets::HandleRail {
        rect,
        span,
        wheel,
        top: true,
        units: &units,
    };
    for end in [End::Low, End::High] {
        let id = ui.make_persistent_id(("signal-range", p.id, end == End::Low));
        let (value, limits) = end_value(&b.transform, end, min, max);
        let (label, hover) = match end {
            End::Low => ("Min", format!("{name}: lowest value (drag, or click to type)")),
            End::High => ("Max", format!("{name}: highest value (drag, or click to type)")),
        };
        if let Some(v) = widgets::range_handle(ui, &rail, id, end, value, limits, (label, &hover)) {
            set_end(&mut b.transform, end, v, min, max);
        }
    }
}

/// One end of an input's range in the parameter's units, and the limits for
/// typing it: the parameter's own and the other end (none of those for a
/// range saved upside down).
fn end_value(t: &Transform, end: End, min: f64, max: f64) -> (f64, (f64, f64)) {
    let (lo, hi) = t.range_in(min, max);
    let ordered = t.lo <= t.hi;
    match end {
        End::Low if ordered => (lo, (min, hi.clamp(min, max))),
        End::High if ordered => (hi, (lo.clamp(min, max), max)),
        End::Low => (lo, (min, max)),
        End::High => (hi, (min, max)),
    }
}

fn set_end(t: &mut Transform, end: End, v: f64, min: f64, max: f64) {
    match end {
        End::Low => t.set_low(v, min, max),
        End::High => t.set_high(v, min, max),
    }
}

/// Width of a Min / Max box on an input's row.
const END_W: f32 = 46.0;

/// One line per bound signal under a parameter row: name, min / max in the
/// parameter's units, meter, on / off, transform settings, remove.
pub fn inputs_rows(ui: &mut egui::Ui, p: &mut lavmfx_core::RangeParam) {
    if p.inputs.as_ref().is_none_or(|i| i.bindings.is_empty()) {
        return;
    }
    let units = p.clone();
    let Some(inp) = p.inputs.as_mut() else { return };
    let list = registry(ui.ctx());
    let pal = theme::pal(ui);
    let (min, max) = (p.min, p.max);
    // Several inputs: the underlined name is the one with the slider's handles.
    let shown = range_binding(ui.ctx(), p.id, inp).filter(|_| inp.bindings.len() > 1);
    let mut pick = None;
    let pid = p.id;
    let active = inp.active();
    let combine = inp.combine;
    let mut remove = None;
    for (k, b) in inp.bindings.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            ui.add_space(widgets::SUB_INDENT);
            let info = list.iter().find(|s| s.id == b.signal);
            let name = info.map_or("(deleted)".to_owned(), |s| s.name.clone());
            let leads = combine == Combine::LastChanged && active == Some(k) && b.enabled;
            let col = if info.is_none() || !b.enabled {
                pal.text_weak
            } else if leads {
                pal.accent
            } else {
                pal.text
            };
            ui.label(RichText::new("←").small().color(col));
            // The name and the meter share what the rest of the row leaves.
            let speed = info.is_some_and(|s| s.speed);
            let rest = 2.0 * END_W + if speed { 112.0 } else { 72.0 };
            let free = (ui.available_width() - rest).max(0.0);
            let meter_w = (free - 60.0).clamp(0.0, 48.0);
            let name_w = (free - meter_w).clamp(36.0, 90.0);
            let mut text = RichText::new(&name).small().color(col);
            if shown == Some(k) {
                text = text.underline();
            }
            let mut hover = if leads {
                format!("{name}: sets the value now (it moved last)")
            } else {
                name.clone()
            };
            if shown.is_some() {
                hover += "\nClick: show its Min / Max handles on the slider";
            }
            let r = ui
                .add_sized(
                    [name_w, 16.0],
                    egui::Label::new(text).truncate().sense(egui::Sense::click()),
                )
                .on_hover_text(hover);
            if r.clicked() {
                pick = Some(b.signal);
            }
            for (end, hover) in [
                (End::Low, "Min: the lowest value this signal sets"),
                (End::High, "Max: the highest value this signal sets"),
            ] {
                let (value, limits) = end_value(&b.transform, end, min, max);
                // Clamped first: the box would count its own clamping as an edit.
                let mut v = value.clamp(limits.0, limits.1);
                // Typed values count when done, so the output doesn't jump
                // through half-typed numbers.
                let field = widgets::unit_value(&mut v, &units)
                    .range(limits.0..=limits.1)
                    .update_while_editing(false);
                let r = ui
                    .scope(|ui| {
                        ui.style_mut().drag_value_text_style = egui::TextStyle::Small;
                        ui.spacing_mut().button_padding = vec2(1.0, 0.0);
                        ui.spacing_mut().interact_size.y = 16.0;
                        ui.add_sized([END_W, 16.0], field)
                    })
                    .inner
                    .on_hover_text(hover);
                if r.changed() {
                    set_end(&mut b.transform, end, v, min, max);
                    pick = Some(b.signal);
                }
            }
            // Meter: this input's output within the parameter's range (left
            // out when the panel is narrow).
            let (rect, _) = ui.allocate_exact_size(vec2(meter_w, 6.0), egui::Sense::hover());
            ui.painter().rect_filled(rect, 2.0, pal.field);
            if let Some(v) = b.last_out() {
                let f = if max > min {
                    ((v - min) / (max - min)).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let mut fill = rect;
                fill.set_width(rect.width() * f as f32);
                ui.painter().rect_filled(fill, 2.0, col);
            }
            let mut on = b.enabled;
            if ui.checkbox(&mut on, "").on_hover_text("Input on / off").changed() {
                b.enabled = on;
            }
            // Accent: shaped by more than the Min / Max shown on the row.
            let mut plain = Transform::default();
            (plain.lo, plain.hi) = (b.transform.lo, b.transform.hi);
            let dots = if b.transform == plain { pal.text } else { pal.accent };
            let r = ui
                .add(egui::Button::new(RichText::new("…").small().color(dots)).frame(false))
                .on_hover_text("How the signal maps onto the parameter (invert, range, steps, smoothing, formula)");
            egui::Popup::menu(&r)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| transform_editor(ui, &mut b.transform, (pid, k)));
            speed_buttons(ui, info);
            if ui
                .add(egui::Button::new(RichText::new("×").small()).frame(false))
                .on_hover_text("Unbind")
                .clicked()
            {
                remove = Some(k);
            }
        });
    }
    if let Some(signal) = pick {
        ui.data_mut(|d| d.insert_temp(range_of_id(pid), signal));
    }
    if let Some(k) = remove {
        p.remove_input_at(k);
    }
}

fn transform_editor(ui: &mut egui::Ui, t: &mut Transform, salt: (Id, usize)) {
    ui.set_min_width(220.0);
    ui.checkbox(&mut t.invert, "Invert").on_hover_text("1 − the signal");
    ui.horizontal(|ui| {
        ui.label("Range");
        ui.add(
            egui::DragValue::new(&mut t.lo)
                .range(-1.0..=2.0)
                .speed(0.005)
                .max_decimals(3),
        )
        .on_hover_text("Where the signal's 0 lands (0..1 of the parameter's range)");
        ui.label("…");
        ui.add(
            egui::DragValue::new(&mut t.hi)
                .range(-1.0..=2.0)
                .speed(0.005)
                .max_decimals(3),
        )
        .on_hover_text("Where the signal's 1 lands");
    });
    ui.horizontal(|ui| {
        ui.label("Steps");
        ui.add(egui::DragValue::new(&mut t.steps).range(0..=128))
            .on_hover_text("Snap to this many levels (0 = smooth)");
    });
    ui.horizontal(|ui| {
        ui.label("Smooth");
        ui.add(
            egui::DragValue::new(&mut t.smooth)
                .range(0.0..=10.0)
                .speed(0.005)
                .suffix(" s"),
        )
        .on_hover_text("Glide towards the signal over this time (0 = off)");
    });
    ui.horizontal(|ui| {
        ui.label("Dead band");
        ui.add(
            egui::DragValue::new(&mut t.deadband)
                .range(0.0..=0.5)
                .speed(0.001)
                .max_decimals(3),
        )
        .on_hover_text("Ignore signal changes smaller than this (0..1): stops jitter from taking over");
    });
    let mut on = t.curve.is_some();
    if ui
        .checkbox(&mut on, "Curve")
        .on_hover_text("Shape the signal with a curve")
        .changed()
    {
        t.curve = on.then(Default::default);
    }
    // Formula: edited as text, used once it compiles.
    let key = egui::Id::unique(("input-formula", salt));
    let mut text = if ui.memory(|m| m.has_focus(key)) {
        ui.data(|d| d.get_temp::<String>(key))
            .unwrap_or_else(|| t.formula.clone().unwrap_or_default())
    } else {
        t.formula.clone().unwrap_or_default()
    };
    ui.label("Formula (optional)");
    let r = ui.add(
        egui::TextEdit::singleline(&mut text)
            .id(key)
            .hint_text("e.g. $MAX - $VAL")
            .desired_width(210.0),
    );
    let r = r.on_hover_text("$VAL = the value so far (parameter units), $MIN / $MAX = the parameter's range");
    let check = if text.trim().is_empty() {
        Ok(())
    } else {
        Transform::check_formula(&text)
    };
    match &check {
        Ok(()) => {
            if r.changed() {
                t.formula = (!text.trim().is_empty()).then(|| text.trim().to_owned());
            }
        }
        Err(e) => {
            ui.label(RichText::new(e).small().color(theme::pal(ui).danger));
        }
    }
    ui.data_mut(|d| d.insert_temp(key, text));
    if ui.button("Reset").clicked() {
        *t = Transform::default();
        ui.data_mut(|d| d.remove::<String>(key));
    }
}

/// Short kind tag shown in the list.
fn kind_tag(k: &NodeKind) -> &'static str {
    match k {
        NodeKind::Value { .. } => "VAL",
        NodeKind::Expr { .. } => "f(x)",
        NodeKind::Math(_) => "MATH",
        NodeKind::Lfo(_) => "LFO",
        NodeKind::Sequencer(_) => "SEQ",
        NodeKind::Looper(_) => "LOOP",
        NodeKind::Panel(_) => "PANEL",
    }
}

/// Short tag of a track kind.
fn track_tag(k: TrackKind) -> &'static str {
    match k {
        TrackKind::Number => "num",
        TrackKind::Bool => "bool",
        TrackKind::Index => "idx",
        TrackKind::Colour => "col",
    }
}

/// What a kind is, for hovers.
fn kind_hover(k: &NodeKind) -> &'static str {
    match k {
        NodeKind::Value { .. } => "Value: set here or over OSC / MIDI",
        NodeKind::Expr { .. } => "Formula over other signals",
        NodeKind::Math(_) => "Math: steps (add, multiply, smooth…) on another signal",
        NodeKind::Lfo(_) => "LFO: a repeating wave",
        NodeKind::Sequencer(_) => "Step sequencer: each of its tracks is a signal",
        NodeKind::Looper(_) => "Gesture looper: records a fader, a signal or a parameter and loops it",
        NodeKind::Panel(_) => "Control panel: each of its controls is a signal",
    }
}

/// The control address of a node that has one (values, LFOs).
fn node_address(n: &lavmfx_core::signal::SignalNode) -> Option<String> {
    match n.kind {
        NodeKind::Expr { .. } | NodeKind::Math(_) => None,
        _ => Some(format!("/composition/signals/{}", lavmfx_core::control::norm(&n.name))),
    }
}

/// A live meter of `out` (0..1; formulas may leave it).
/// Rows a signal has under it in the list.
fn children(k: &NodeKind) -> usize {
    match k {
        NodeKind::Sequencer(q) => q.tracks.len(),
        NodeKind::Panel(p) => p.controls.len(),
        _ => 0,
    }
}

/// Whether signal `id`'s rows show in the list (saved with the composition).
fn node_open(ctx: &egui::Context, id: Id) -> bool {
    widgets::fold_key(ctx, &("signal", id)).is_some_and(|k| widgets::remembered_fold(ctx, &k, false))
}

fn set_node_open(ctx: &egui::Context, id: Id, open: bool) {
    if let Some(k) = widgets::fold_key(ctx, &("signal", id)) {
        widgets::remember_fold(ctx, &k, open, false);
    }
}

/// The arrow that folds signal `id`'s rows.
fn fold_button(ui: &mut egui::Ui, id: Id, open: bool) {
    let hover = if open { "Fold" } else { "Show the signals in it" };
    if fold_arrow_button(ui, open, hover) {
        set_node_open(ui.ctx(), id, !open);
    }
}

/// A fold arrow in a list; true when clicked.
fn fold_arrow_button(ui: &mut egui::Ui, open: bool, hover: &str) -> bool {
    let pal = theme::pal(ui);
    let (rect, r) = ui.allocate_exact_size(vec2(10.0, 16.0), egui::Sense::click());
    let col = if r.hovered() { pal.text_strong } else { pal.text_weak };
    widgets::fold_arrow(ui.painter(), rect.center(), open, col);
    r.on_hover_text(hover).clicked()
}

pub(super) fn meter(ui: &mut egui::Ui, out: f64, error: bool, width: f32) {
    let pal = theme::pal(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 8.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, pal.field);
    let mut fill = rect;
    fill.set_width(rect.width() * out.clamp(0.0, 1.0) as f32);
    ui.painter()
        .rect_filled(fill, 2.0, if error { pal.danger } else { pal.accent });
}

impl LavmfxApp {
    /// The Signals panel: a compact list, one row per signal (drag handle,
    /// kind, name, value slider or meter, output). Click a row to edit it in
    /// the Signal Editor; drag ≡ onto a parameter to bind it.
    pub(super) fn signals_panel(&mut self, ui: &mut egui::Ui) {
        let pal = theme::pal(ui);
        // 0 value, 1 math, 2 formula, 3 LFO, 4 sequencer, 5 looper, 6 control panel.
        let mut add_kind = None;
        ui.horizontal_wrapped(|ui| {
            ui.menu_button("+ Add ▾", |ui| {
                let items: [(&str, &str); 7] = [
                    ("Value", "A value you set here or over OSC / MIDI"),
                    (
                        "Math",
                        "Change a signal step by step: add, multiply, divide, average with another one, smooth… \
                         Starts with the signal selected in the list",
                    ),
                    (
                        "Formula",
                        "The same as text, for more than Math can do, e.g. avg(value_1, value_2)",
                    ),
                    (
                        "LFO",
                        "A repeating wave over beats or seconds: sine, triangle, saw, square, random or a drawn curve",
                    ),
                    (
                        "Sequencer",
                        "Steps played by beat, time, a position or by hand; tracks of numbers, on / off, choices or \
                         colours, each its own signal",
                    ),
                    (
                        "Gesture Looper",
                        "Records a fader, a signal or a parameter on the beat grid and loops it; overdub, replace, \
                         play once. To loop a parameter: its cogwheel › Loop this parameter",
                    ),
                    (
                        "Control Panel",
                        "Your own sliders, buttons, XY pads and colours on a grid; each one is a signal",
                    ),
                ];
                for (k, (label, hover)) in items.into_iter().enumerate() {
                    if ui.button(label).on_hover_text(hover).clicked() {
                        add_kind = Some(k);
                        ui.close();
                    }
                }
            });
            if ui
                .button("Editor")
                .on_hover_text("Open the Signal Editor (all settings of the selected signal)")
                .clicked()
            {
                self.edit_dock(super::dock::open_signal_editor);
            }
            any_layer_checkbox(ui);
        });
        if add_kind == Some(1) {
            let on = self
                .selected_signal
                .filter(|id| self.comp.signals.output(*id).is_some());
            self.add_math(on.unwrap_or(lavmfx_core::signal::fft_id(TrackId::Low)));
            add_kind = None;
        }
        let added = add_kind.map(|k| {
            let ids = &mut self.comp.ids;
            let kind = match k {
                0 => NodeKind::value(ids, 0.0),
                2 => NodeKind::Expr { formula: "0".into() },
                3 => NodeKind::Lfo(Box::new(Lfo::new(ids))),
                5 => NodeKind::Looper(Box::new(Looper::new(ids))),
                6 => NodeKind::Panel(Box::default()),
                _ => return self.comp.signals.add_sequencer(ids),
            };
            self.comp.signals.add(ids, kind)
        });
        if let Some(id) = added {
            self.selected_signal = Some(id);
            // Values are complete in the list, panels are set up on the panel
            // itself; the rest in the editor.
            if self.comp.signals.panel(id).is_some() {
                self.show_surface(id, true);
            } else if !matches!(
                self.comp.signals.node(id).map(|n| &n.kind),
                Some(NodeKind::Value { .. })
            ) {
                self.edit_dock(super::dock::open_signal_editor);
            }
        }
        self.fft_signal_rows(ui);
        if self.comp.signals.is_empty() {
            ui.label(
                RichText::new(
                    "Signals are values parameters can follow. Add one, then drag its handle (≡) onto \
                     any parameter row, or bind it from the parameter's cogwheel menu.",
                )
                .weak(),
            );
            return;
        }
        ui.label(
            RichText::new("Click a name to edit · drag ≡ onto a parameter · double-click a name to rename")
                .small()
                .weak(),
        );
        ui.separator();
        let ids: Vec<Id> = self.comp.signals.nodes.iter().map(|n| n.id).collect();
        // Signals with rows of their own under them: folded until opened, so
        // a big control panel is one line. Kept with the composition.
        let mut folds: Vec<(Id, bool)> = (self.comp.signals.nodes.iter())
            .filter(|n| children(&n.kind) > 0)
            .map(|n| (n.id, node_open(ui.ctx(), n.id)))
            .collect();
        if folds.len() > 1 {
            let any = folds.iter().any(|f| f.1);
            let (text, hover) = if any {
                ("Fold all", "Show one line per control panel and sequencer")
            } else {
                ("Unfold all", "Show every control and track")
            };
            if ui
                .add(egui::Button::new(RichText::new(text).small()))
                .on_hover_text(hover)
                .clicked()
            {
                for (id, open) in &mut folds {
                    *open = !any;
                    set_node_open(ui.ctx(), *id, *open);
                }
            }
        }
        let mut remove = None;
        let mut picked = None;
        for id in ids {
            let snapshot = self.comp.signals.clone();
            let selected = self.selected_signal == Some(id);
            let Some(node) = self.comp.signals.node_mut(id) else {
                continue;
            };
            let fold = folds.iter().find(|f| f.0 == id);
            let open = fold.is_some_and(|f| f.1);
            // Highlight behind the selected row (painted once its size is known).
            let bg = ui.painter().add(egui::Shape::Noop);
            let row = ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                // The fold arrow's column, empty for plain signals.
                if fold.is_some() {
                    fold_button(ui, id, open);
                } else {
                    ui.allocate_exact_size(vec2(10.0, 16.0), egui::Sense::hover());
                }
                if matches!(node.kind, NodeKind::Panel(_)) {
                    // Not a signal itself: nothing to drag.
                    ui.add_sized([10.0, 16.0], egui::Label::new(""));
                } else {
                    drag_handle(ui, id, &node.name, "Drag onto any slider, button, clip or parameter");
                }
                let tag = ui
                    .add_sized(
                        [30.0, 16.0],
                        egui::Label::new(RichText::new(kind_tag(&node.kind)).small().color(pal.text_weak))
                            .sense(egui::Sense::click()),
                    )
                    .on_hover_text(format!("{} · click to edit", kind_hover(&node.kind)));
                if tag.clicked() {
                    picked = Some(id);
                }
                if name_field(ui, &snapshot, id, &mut node.name, "list", 96.0) {
                    picked = Some(id);
                }
                // Values: their slider right here; others: a meter.
                let room = (ui.available_width() - 68.0).max(40.0);
                match &mut node.kind {
                    NodeKind::Value { value } => {
                        let mut v = value.normalized();
                        let r = widgets::area_slider(ui, &mut v, false, vec2(room, 18.0)).on_hover_text(format!(
                            "{} .. {}\nOSC / REST: /composition/signals/{}",
                            value.min,
                            value.max,
                            lavmfx_core::control::norm(&node.name)
                        ));
                        if r.changed() {
                            value.set(value.min + v * (value.max - value.min));
                        }
                        // Keys, MIDI, DMX and pads can be learned onto it.
                        super::shortcuts::learn_target(ui, r.rect, super::shortcuts::LearnTarget::Param(value.id));
                    }
                    // Loopers: red while recording.
                    NodeKind::Looper(l) => meter(ui, node.out, l.state == LoopState::Recording, room),
                    // Its controls have the values.
                    NodeKind::Panel(p) => {
                        let n = p.controls.len();
                        ui.add_sized(
                            [room + 44.0, 16.0],
                            egui::Label::new(
                                RichText::new(format!("{n} control{}", if n == 1 { "" } else { "s" }))
                                    .small()
                                    .weak(),
                            ),
                        );
                    }
                    _ => meter(ui, node.out, node.error().is_some(), room),
                }
                if !matches!(node.kind, NodeKind::Panel(_)) {
                    ui.add_sized(
                        [40.0, 16.0],
                        egui::Label::new(RichText::new(format!("{:.3}", node.out)).small().monospace()),
                    );
                }
                if ui
                    .add(egui::Button::new(RichText::new("×").small()).frame(false))
                    .on_hover_text("Remove this signal (parameters bound to it go back to their own value)")
                    .clicked()
                {
                    remove = Some(id);
                }
            });
            if selected {
                ui.painter().set(
                    bg,
                    egui::Shape::rect_filled(row.response.rect.expand(1.0), 3.0, pal.accent_dim),
                );
            }
            // Formulas are short: editable in the list too.
            if let NodeKind::Expr { formula } = &mut node.kind {
                formula_field(ui, &snapshot, id, formula, "list");
            }
            // What a math signal does, in a line.
            if let NodeKind::Math(m) = &node.kind {
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    let text = m.summary(|id| name_on(&snapshot, id));
                    let line = egui::Label::new(RichText::new(&text).small().weak())
                        .truncate()
                        .sense(egui::Sense::click());
                    if ui.add(line).on_hover_text(format!("{text}\nClick to edit")).clicked() {
                        picked = Some(id);
                    }
                });
            }
            // A sequencer's tracks, each a signal of its own.
            if let NodeKind::Sequencer(q) = &mut node.kind
                && open
            {
                for t in &mut q.tracks {
                    if track_row(ui, &snapshot, t) {
                        remove = Some(t.id);
                    }
                }
            }
            // A panel's controls: a row per signal.
            if let NodeKind::Panel(p) = &mut node.kind
                && open
            {
                for c in &mut p.controls {
                    if control_rows(ui, &snapshot, c) {
                        remove = Some(c.id);
                    }
                }
            }
            if let Some(e) = node.error() {
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    ui.add(egui::Label::new(RichText::new(e).small().color(pal.danger)).truncate())
                        .on_hover_text(e);
                });
            }
        }
        if let Some(id) = picked {
            self.selected_signal = Some(id);
            let simple = matches!(
                self.comp.signals.node(id).map(|n| &n.kind),
                Some(NodeKind::Value { .. })
            );
            if self.comp.signals.panel(id).is_some() {
                self.show_surface(id, false);
            } else if !simple || super::dock::is_open(&self.dock, super::dock::Tab::SignalEditor) {
                self.edit_dock(super::dock::open_signal_editor);
            }
        }
        if let Some(id) = remove {
            self.comp.signals.remove(id);
            if self.selected_signal == Some(id) {
                self.selected_signal = None;
            }
        }
    }

    /// The FFT tracks at the top of the Signals list: always there, tuned in
    /// the External FFT panel.
    fn fft_signal_rows(&mut self, ui: &mut egui::Ui) {
        let pal = theme::pal(ui);
        // Open until folded; kept with the composition, like the other folds.
        let key = widgets::fold_key(ui.ctx(), &"fft-tracks");
        let open = key.as_ref().is_none_or(|k| widgets::remembered_fold(ui.ctx(), k, true));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let hover = "The tracks of the External FFT panel · click to fold or unfold";
            let mut hit = fold_arrow_button(ui, open, hover);
            let title = egui::Label::new(RichText::new("Audio input").small().strong())
                .selectable(false)
                .sense(egui::Sense::click());
            hit |= ui.add(title).on_hover_text(hover).clicked();
            if let Some(k) = key.as_ref().filter(|_| hit) {
                widgets::remember_fold(ui.ctx(), k, !open, true);
            }
            if self.audio_input_off() {
                ui.label(RichText::new("no FFT input").small().weak())
                    .on_hover_text("Choose one in View › Panels › External FFT");
            }
        });
        if !open {
            ui.separator();
            return;
        }
        let tracks = self.comp.fft_tracks.clone().unwrap_or_default();
        let mut picked = None;
        for (p, short, track) in tracks.list() {
            let id = lavmfx_core::signal::fft_id(p);
            let name = self.comp.signals.name_of(id).unwrap_or_default();
            let out = self.comp.signals.output(id).unwrap_or(0.0);
            let bg = ui.painter().add(egui::Shape::Noop);
            let row = ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.allocate_exact_size(vec2(10.0, 16.0), egui::Sense::hover());
                drag_handle(ui, id, &name, "Drag onto any slider, button, clip or parameter");
                let about = format!(
                    "{}\n{} following it · in formulas: {} · click to tune · right-click: calculate with it",
                    super::fft_ui::describe(short, track),
                    match self.fft_users(p) {
                        1 => "1 control".to_owned(),
                        n => format!("{n} controls"),
                    },
                    name.to_lowercase().replace(' ', "_"),
                );
                for (text, w) in [
                    (RichText::new("FFT").small().color(pal.text_weak), 30.0),
                    (RichText::new(&name), 96.0),
                ] {
                    let l = egui::Label::new(text)
                        .truncate()
                        .selectable(false)
                        .sense(egui::Sense::click());
                    let r = left_cell(ui, w, l).on_hover_text(&about);
                    math_menu(&r, id);
                    if r.clicked() {
                        picked = Some(id);
                    }
                }
                let room = (ui.available_width() - 68.0).max(40.0);
                meter(ui, out, false, room);
                ui.add_sized(
                    [40.0, 16.0],
                    egui::Label::new(RichText::new(format!("{out:.3}")).small().monospace()),
                );
            });
            if self.selected_signal == Some(id) {
                ui.painter().set(
                    bg,
                    egui::Shape::rect_filled(row.response.rect.expand(1.0), 3.0, pal.accent_dim),
                );
            }
        }
        if let Some(id) = picked {
            self.selected_signal = Some(id);
            if !self.fft_panel_shown {
                self.edit_dock(super::dock::open_signal_editor);
            }
        }
        ui.separator();
    }

    /// Add a math signal that starts with signal `from`, and show it.
    pub(super) fn add_math(&mut self, from: Id) {
        let kind = NodeKind::Math(Box::new(Math::of(Operand::Signal(from))));
        self.selected_signal = Some(self.comp.signals.add(&mut self.comp.ids, kind));
        self.edit_dock(super::dock::open_signal_editor);
    }

    /// Before the panels: a signal's Calculate with this was picked.
    pub(super) fn math_request(&mut self, ctx: &egui::Context) {
        if let Some(from) = ctx.data_mut(|d| d.remove_temp::<Id>(math_request_id())) {
            self.add_math(from);
        }
    }

    /// The Signal Editor: everything about the signal selected in the list.
    pub(super) fn signal_editor_panel(&mut self, ui: &mut egui::Ui) {
        let pal = theme::pal(ui);
        let beats = self.clock.beats();
        let snapshot = self.comp.signals.clone();
        if self.selected_signal.and_then(lavmfx_core::signal::fft_track).is_some() {
            if self.fft_panel_shown {
                ui.add(
                    egui::Label::new(RichText::new("FFT tracks are tuned in the External FFT panel.").weak()).wrap(),
                );
            } else {
                self.external_fft_panel(ui);
            }
            return;
        }
        let Some(id) = self.selected_signal.filter(|&id| snapshot.node(id).is_some()) else {
            ui.add(
                egui::Label::new(
                    RichText::new("Click a signal in the Signals list (View › Panels › Signals) to edit it here.")
                        .weak(),
                )
                .wrap(),
            );
            return;
        };
        let mut track_edit = None;
        let mut open_panel = false;
        let mut send_out = false;
        let sends = snapshot.output(id).is_some();
        let choices = match snapshot.node(id).map(|n| &n.kind) {
            Some(NodeKind::Math(_)) => snapshot.math_choices(id),
            _ => Vec::new(),
        };
        let Some(node) = self.comp.signals.node_mut(id) else {
            return;
        };
        let address = node_address(node);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            // The control address: in the hovers and the right-click menus
            // (Control Monitor › Addresses lists them all).
            let mut with_address = |r: egui::Response, what: String| {
                let Some(a) = &address else {
                    return r.on_hover_text(what);
                };
                let r = r.on_hover_text(format!("{what}\nOSC / REST: {a} (right-click: copy)"));
                r.context_menu(|ui| {
                    if sends
                        && ui
                            .button("Send out…")
                            .on_hover_text("As OSC, MIDI or DMX (Senders)")
                            .clicked()
                    {
                        send_out = true;
                        ui.close();
                    }
                    if ui.button("Copy OSC address").on_hover_text(a).clicked() {
                        ui.ctx().copy_text(a.clone());
                        ui.close();
                    }
                });
                r
            };
            let tag = ui.label(RichText::new(kind_tag(&node.kind)).small().color(pal.text_weak));
            with_address(tag, kind_hover(&node.kind).to_owned());
            name_field(ui, &snapshot, id, &mut node.name, "editor", 140.0);
            let level = match &node.kind {
                NodeKind::Value { value } => value.normalized(),
                _ => node.out,
            };
            meter(
                ui,
                level,
                node.error().is_some(),
                (ui.available_width() - 50.0).max(40.0),
            );
            let out = ui.label(RichText::new(format!("{:.3}", node.out)).small().monospace());
            with_address(out, "Its output now".to_owned());
        });
        ui.separator();
        let results = node.math_results().to_vec();
        match &mut node.kind {
            NodeKind::Math(m) => math_body(ui, &snapshot, id, m, &results, &choices),
            NodeKind::Value { value } => {
                widgets::param_row(
                    ui,
                    "Value",
                    value,
                    widgets::RowOpts {
                        animate: true,
                        hover: "The signal's value, between Min and Max",
                        ..Default::default()
                    },
                );
                value_limits(ui, value);
            }
            NodeKind::Expr { formula } => {
                formula_field(ui, &snapshot, id, formula, "editor");
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Other signals by name (spaces as _), $BEATS, $TEMPO, $DT · + − × ÷ % ^ · \
                             comparisons, and / or / not, a ? b : c · min max avg clamp mix step pow abs \
                             sqrt sin cos tan exp log floor ceil round fract sign · pi",
                        )
                        .small()
                        .weak(),
                    )
                    .wrap(),
                );
            }
            NodeKind::Lfo(l) => {
                lfo_body(ui, &snapshot, id, l, address.as_deref().unwrap_or_default());
            }
            NodeKind::Sequencer(q) => {
                track_edit = seq_body(ui, &snapshot, id, q, address.as_deref().unwrap_or_default());
            }
            NodeKind::Looper(l) => {
                looper_body(ui, &snapshot, id, l, address.as_deref().unwrap_or_default(), beats);
            }
            NodeKind::Panel(_) => {
                if ui
                    .button("Open the control panel")
                    .on_hover_text("Play it, or press Edit there to add and set up controls")
                    .clicked()
                {
                    open_panel = true;
                }
            }
        }
        if let Some(e) = node.error() {
            ui.add(egui::Label::new(RichText::new(e).small().color(pal.danger)).wrap());
        }
        if send_out {
            self.add_sender(lavmfx_core::signal::send::From::Signal { id });
        }
        if open_panel {
            self.show_surface(id, false);
        }
        match track_edit {
            Some(TrackEdit::Add(kind)) => {
                self.comp.signals.add_track(&mut self.comp.ids, id, kind);
            }
            Some(TrackEdit::Remove(t)) => {
                self.comp.signals.remove(t);
            }
            None => {}
        }
    }
}

impl LavmfxApp {
    /// Before the panels: the signals and links widgets show.
    pub(super) fn publish_signals(&mut self, ctx: &egui::Context) {
        let sel = self.control_selection();
        let c = &mut self.link_params;
        let mut dirty = c.links.list != self.comp.signal_links;
        if !self.comp.signal_links.is_empty() && c.checked.is_none_or(|t| t.elapsed().as_secs_f32() > 0.25) {
            c.checked = Some(Instant::now());
            let shape = lavmfx_core::control::shape_key(&self.comp);
            if shape != c.shape {
                c.shape = shape;
                c.cache.clear();
                dirty = true;
            }
        }
        if c.links.layer != sel.layer {
            c.cache.retain(|a, _| !a.starts_with("/composition/selectedlayer/"));
            dirty = true;
        }
        if dirty {
            let list = self.comp.signal_links.clone();
            let mut params = HashMap::new();
            for l in &list {
                let id = *c
                    .cache
                    .entry(l.address.clone())
                    .or_insert_with(|| lavmfx_core::control::param_id(&mut self.comp, &sel, &l.address));
                if let Some(id) = id {
                    params.insert(id, l.address.clone());
                }
            }
            c.links = Arc::new(Links {
                list,
                params,
                layer: sel.layer,
            });
        }
        publish(ctx, &self.comp.signals, c.links.clone());
        super::fft_ui::publish(ctx, self.comp.fft_tracks.clone().unwrap_or_default());
    }

    /// After the panels: a dragged signal over any mappable control (a
    /// button, a clip, a fader). All of them are outlined; released on one,
    /// the signal drives it. Rows and buttons that take the drop themselves
    /// have done so by now.
    pub(super) fn signal_drop(&mut self, ctx: &egui::Context) {
        let Some(d) = egui::DragAndDrop::payload::<SignalDrag>(ctx) else {
            return;
        };
        let targets: Vec<_> = super::shortcuts::frame_targets(ctx)
            .into_iter()
            .filter(|t| {
                t.viewport == ctx.viewport_id()
                    && t.rect.is_positive()
                    && ctx.layer_id_at(t.rect.center()) == Some(t.layer)
            })
            .collect();
        // The smallest under the pointer (a slot inside the clip wall…).
        let hit = ctx.pointer_hover_pos().and_then(|p| {
            targets
                .iter()
                .filter(|t| t.rect.contains(p) && ctx.layer_id_at(p) == Some(t.layer))
                .min_by(|a, b| a.rect.area().total_cmp(&b.rect.area()))
        });
        let pal = theme::cur();
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("signal-drop"),
        ));
        let outline = |r: egui::Rect, w: f32, c| {
            painter.rect_stroke(r, 2.0, egui::Stroke::new(w, c), egui::StrokeKind::Inside);
        };
        for t in &targets {
            outline(t.rect, 1.0, pal.drop.gamma_multiply(0.35));
        }
        let Some(hit) = hit else { return };
        outline(hit.rect, 2.0, pal.drop);
        if !ctx.input(|i| i.pointer.any_released()) || super::effects_ui::take::<SignalDrag>(ctx).is_none() {
            return;
        }
        if hit.to == LearnTarget::Param(d.0) {
            self.status = "A control can't follow itself".into();
            return;
        }
        let address = match &hit.to {
            LearnTarget::Address(a) => Some(a.clone()),
            t => t.address(&lavmfx_core::control::param_addresses(&self.comp)),
        };
        let Some(address) = address else {
            self.status = "This control has no address, so a signal can't drive it".into();
            return;
        };
        let address = self.link_address(ctx, address);
        let sel = self.control_selection();
        let name = self.comp.signals.name_of(d.0).unwrap_or_else(|| "signal".into());
        self.status = match lavmfx_core::signal::api::connect(&mut self.comp, &sel, &address, d.0) {
            Ok(()) => format!("{name} → {address}"),
            Err(e) => e,
        };
    }

    /// After the panels: a colour parameter's "New sequencer with a colour
    /// track" adds one, shows it in the Signal Editor, and has the
    /// parameter bind it when its row is drawn next.
    pub(super) fn colour_seq_request(&mut self, ctx: &egui::Context) {
        let Some(ColourSeqRequest(param)) =
            ctx.data_mut(|d| d.remove_temp::<ColourSeqRequest>(colour_seq_request_id()))
        else {
            return;
        };
        let track = self.comp.signals.add_colour_sequencer(&mut self.comp.ids);
        ctx.data_mut(|d| d.insert_temp(pending_colour_bind_id(), PendingColourBind { param, track }));
        self.selected_signal = self.comp.signals.track(track).map(|(q, _)| q);
        self.edit_dock(super::dock::open_signal_editor);
        let name = self.comp.signals.name_of(track).unwrap_or_else(|| "Track".into());
        self.status = format!("{name} drives the colour: edit its steps in the Signal Editor");
    }

    /// Where a new link to `address` goes: with "Link to the selected layer"
    /// on, a layer's button, switch or list becomes its
    /// `/composition/selectedlayer/…` form. A slider stays: a signal it
    /// follows is bound inside that layer's parameter.
    fn link_address(&mut self, ctx: &egui::Context, address: String) -> String {
        if !any_layer(ctx) {
            return address;
        }
        let Some(any) = lavmfx_core::control::on_selected_layer(&address) else {
            return address;
        };
        let sel = self.control_selection();
        let slider = lavmfx_core::control::with_range(&mut self.comp, &sel, &any, |_| ((), false)).is_some();
        if slider { address } else { any }
    }

    /// After the panels: the link edits widgets asked for.
    pub(super) fn signal_link_edits(&mut self, ctx: &egui::Context) {
        let Some(LinkEdits(edits)) = ctx.data_mut(|d| d.remove_temp::<LinkEdits>(link_edits_id())) else {
            return;
        };
        use lavmfx_core::signal::links;
        for e in edits {
            match e {
                LinkEdit::Link(signal, address, mode) => {
                    let address = self.link_address(ctx, address);
                    let mode = links::suited_mode(&self.comp.signals, signal, mode);
                    if links::link(&mut self.comp.signal_links, signal, &address, mode) {
                        let name = self.comp.signals.name_of(signal).unwrap_or_else(|| "signal".into());
                        self.status = format!("{name} → {address}");
                    }
                }
                LinkEdit::Unlink(address, signal) => {
                    links::unlink(&mut self.comp.signal_links, &address, signal);
                }
                LinkEdit::Speed(signal, factor) => {
                    self.comp.signals.scale_speed(signal, factor);
                }
            }
        }
    }

    /// Once a frame, after the signals: what the links send (a press or a
    /// value), through the OSC / MIDI path. Not undo steps by themselves,
    /// like a parameter a signal moves.
    pub(super) fn tick_signal_links(&mut self) {
        if self.comp.signal_links.is_empty() {
            return;
        }
        let frame = &self.signal_frame;
        let sends = self.link_run.step(&self.comp.signal_links, |id| frame.get(id));
        for (address, v) in sends {
            self.control_quiet(&address, v);
        }
    }

    /// After the panels: a parameter's "Loop this parameter" makes a
    /// looper recording it, binds the parameter to the looper and shows it
    /// in the Signal Editor.
    /// A cogwheel's Calculate…: a Math signal starting with the bound input
    /// takes its place on the parameter (same range, curve, smoothing), and
    /// the Signal Editor shows it.
    pub(super) fn calc_request(&mut self, ctx: &egui::Context) {
        let Some(CalcRequest(pid, from)) = ctx.data_mut(|d| d.remove_temp::<CalcRequest>(calc_request_id())) else {
            return;
        };
        let Some(address) = lavmfx_core::control::param_addresses(&self.comp).remove(&pid) else {
            self.status = "This parameter has no control address, so it can't get a calculation".into();
            return;
        };
        let kind = NodeKind::Math(Box::new(Math::of(Operand::Signal(from))));
        let math = self.comp.signals.add(&mut self.comp.ids, kind);
        let sel = self.control_selection();
        let moved = lavmfx_core::control::with_range(&mut self.comp, &sel, &address, |p| {
            let ok = p.replace_input(from, math);
            (ok, ok)
        });
        if moved != Some(true) {
            self.status = format!("Can't put a calculation on {address}");
        }
        self.selected_signal = Some(math);
        self.edit_dock(super::dock::open_signal_editor);
    }

    pub(super) fn loop_parameter_request(&mut self, ctx: &egui::Context) {
        let Some(LoopRequest(pid)) = ctx.data_mut(|d| d.remove_temp::<LoopRequest>(loop_request_id())) else {
            return;
        };
        let Some(address) = lavmfx_core::control::param_addresses(&self.comp).remove(&pid) else {
            self.status = "This parameter has no control address, so it can't be looped".into();
            return;
        };
        let mut l = Looper::new(&mut self.comp.ids);
        l.source = LoopSource::Param {
            id: pid,
            label: address.clone(),
        };
        let id = self.comp.signals.add(&mut self.comp.ids, NodeKind::Looper(Box::new(l)));
        let sel = self.control_selection();
        let bound = lavmfx_core::control::with_range(&mut self.comp, &sel, &address, |p| (p.follow_signal(id), true));
        if bound.is_none() {
            self.status = format!("Can't bind {address} to the looper");
        }
        self.selected_signal = Some(id);
        self.edit_dock(super::dock::open_signal_editor);
    }
}

/// Take lengths offered (bars; 0 = until the next press).
pub(super) const BAR_CHOICES: [u32; 8] = [0, 1, 2, 4, 8, 16, 32, 64];

pub(super) fn bars_text(n: u32) -> String {
    match n {
        0 => "Free".into(),
        1 => "1 bar".into(),
        n => format!("{n} bars"),
    }
}

/// The last two segments of an address ("…/layers/1/master" → "1 / master").
fn short_address(a: &str) -> String {
    let segs: Vec<&str> = a.split('/').filter(|s| !s.is_empty()).collect();
    match segs.len() {
        0 => a.to_owned(),
        1 => segs[0].to_owned(),
        n => format!("{} / {}", segs[n - 2], segs[n - 1]),
    }
}

/// A gesture looper's settings: what it records, Bars, Quantise, the
/// transport (each button a learn target), state and the take.
fn looper_body(ui: &mut egui::Ui, bus: &Signals, id: Id, l: &mut Looper, address: &str, beats: f64) {
    let pal = theme::pal(ui);
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(RichText::new("Records").small());
        let shown = match &l.source {
            LoopSource::Input => "Its Input fader".to_owned(),
            LoopSource::Signal(s) => bus.name_of(*s).unwrap_or_else(|| "(deleted signal)".into()),
            LoopSource::Param { label, .. } => short_address(label),
        };
        let hover = match &l.source {
            LoopSource::Param { label, .. } => format!("Parameter {label}"),
            _ => "What the looper records".to_owned(),
        };
        let r = egui::ComboBox::from_id_salt(("loop-src", id))
            .width((ui.available_width() - 8.0).clamp(80.0, 220.0))
            .truncate()
            .selected_text(shown)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(l.source == LoopSource::Input, "Its Input fader")
                    .on_hover_text("The fader below: move it, or learn a MIDI / OSC control onto it")
                    .clicked()
                {
                    l.source = LoopSource::Input;
                }
                if let LoopSource::Param { label, .. } = &l.source {
                    let _ = ui
                        .selectable_label(true, short_address(label))
                        .on_hover_text(label.as_str());
                }
                for o in bus.outputs().into_iter().filter(|o| o.id != id) {
                    let src = LoopSource::Signal(o.id);
                    if ui.selectable_label(l.source == src, &o.name).clicked() {
                        l.source = src;
                    }
                }
                ui.label(
                    RichText::new("A parameter: its cogwheel › Loop this parameter")
                        .small()
                        .weak(),
                );
            })
            .response
            .on_hover_text(hover);
        list_target(ui, &r, format!("{address}/source"));
    });
    if l.source == LoopSource::Input {
        widgets::param_row(
            ui,
            "Input",
            &mut l.input,
            widgets::RowOpts {
                animate: true,
                hover: "Move this (or the MIDI / OSC control learned onto it) while recording or overdubbing",
                ..Default::default()
            },
        );
    }
    ui.horizontal_wrapped(|ui| {
        ui.add_space(14.0);
        ui.spacing_mut().item_spacing.x = 3.0;
        let r = egui::ComboBox::from_id_salt(("loop-bars", id))
            .width(64.0)
            .selected_text(bars_text(l.bars))
            .show_ui(ui, |ui| {
                for n in BAR_CHOICES {
                    ui.selectable_value(&mut l.bars, n, bars_text(n));
                }
            })
            .response
            .on_hover_text(
                "Take length: recording ends by itself after this · Free: when you press Rec, Play or Stop again",
            );
        list_target(ui, &r, format!("{address}/bars"));
        let r = enum_combo(
            ui,
            ("loop-quantise", id),
            "Where starts and ends land: the next bar, the next beat, or at once (Off: free lengths). A press \
             just after a line counts as on it",
            &mut l.quantise,
            &Quantise::ALL,
            52.0,
        );
        list_target(ui, &r, format!("{address}/quantise"));
    });
    let has_take = !l.data.is_empty();
    let waiting = l.pending.map(|(a, _)| a);
    ui.horizontal_wrapped(|ui| {
        ui.add_space(14.0);
        ui.spacing_mut().item_spacing.x = 3.0;
        let buttons = [
            (
                looper::Action::Record,
                "Rec",
                "Record from the next line · press again (or Play) to end it there and play",
                l.state == LoopState::Recording,
                true,
            ),
            (
                looper::Action::Play,
                "Play",
                "Loop the take from the next line",
                l.state == LoopState::Playing && !l.once,
                has_take,
            ),
            (
                looper::Action::Once,
                "Once",
                "Play the take through once, then stop",
                l.state == LoopState::Playing && l.once,
                has_take,
            ),
            (
                looper::Action::Overdub,
                "Overdub",
                "While playing: write where the input moves, keep the rest · press again to keep it",
                l.state == LoopState::Overdub,
                has_take,
            ),
            (
                looper::Action::Replace,
                "Replace",
                "While playing: write everything · press again to keep it",
                l.state == LoopState::Replace,
                has_take,
            ),
            (
                looper::Action::Stop,
                "Stop",
                "Stop (a recording ends at the next line); the input passes through",
                false,
                true,
            ),
        ];
        for (a, label, hover, on, enabled) in buttons {
            let Some(ev) = l.events().iter().find(|(x, _)| *x == a).map(|(_, e)| e.id) else {
                continue;
            };
            let mut text = RichText::new(label);
            if waiting == Some(a) {
                text = text.color(pal.pending);
            } else if on && a == looper::Action::Record {
                text = text.color(pal.danger);
            }
            let what = lavmfx_core::control::norm(a.name());
            let what = if what == "once" { "playonce".to_owned() } else { what };
            let r = ui
                .add_enabled(enabled, egui::Button::new(text).selected(on))
                .on_hover_text(format!("{hover} · OSC / MIDI: {address}/{what}"));
            if r.clicked() {
                lavmfx_core::trigger::fire(ev);
            }
            super::shortcuts::learn_target(ui, r.rect, super::shortcuts::LearnTarget::Param(ev));
        }
        if ui
            .add_enabled(has_take, egui::Button::new("Clear"))
            .on_hover_text("Throw the take away")
            .clicked()
        {
            l.clear();
        }
    });
    // State, what waits, the length.
    let mut status = l.state.name().to_owned();
    if let Some((a, at)) = l.pending {
        status = format!("{status} · {} at beat {}", a.name(), at.round() as i64 + 1);
    }
    match l.state {
        LoopState::Recording => {
            let got = l.recorded_beats();
            status.push_str(&format!(" · {got:.1} beats"));
            if let Some(end) = l.record_end() {
                status.push_str(&format!(" of {end:.0}"));
            }
        }
        _ if has_take => {
            let len = l.len_beats();
            let bars = len / looper::BAR;
            if (bars - bars.round()).abs() < 1e-6 {
                status.push_str(&format!(" · take {}", bars_text(bars.round() as u32)));
            } else {
                status.push_str(&format!(" · take {len:.2} beats"));
            }
        }
        _ => status.push_str(" · nothing recorded yet"),
    }
    let colour = match l.state {
        LoopState::Recording => pal.danger,
        LoopState::Overdub | LoopState::Replace => pal.pending,
        _ => pal.text_weak,
    };
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        ui.add(egui::Label::new(RichText::new(status).small().color(colour)).truncate());
    });
    take_view(ui, l, beats);
}

/// The take as a line, with the play head while it plays.
fn take_view(ui: &mut egui::Ui, l: &Looper, beats: f64) {
    let t = theme::cur();
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        let w = (ui.available_width() - 4.0).max(60.0);
        let (rect, _) = ui.allocate_exact_size(vec2(w, 40.0), egui::Sense::hover());
        let p = ui.painter_at(rect.expand(3.0));
        p.rect_filled(rect, 2.0, t.field);
        let s = l.samples();
        if s.is_empty() {
            return;
        }
        // Bar lines.
        let beats_len = s.len() as f64 / looper::RES;
        let bars = (beats_len / looper::BAR).ceil() as usize;
        if bars > 1 && bars <= 64 {
            for b in 1..bars {
                let x = rect.left() + (b as f64 * looper::BAR / beats_len) as f32 * rect.width();
                p.line_segment(
                    [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                    (1.0, t.border),
                );
            }
        }
        let n = s.len();
        let cols = (rect.width() as usize).clamp(2, 1024);
        let line: Vec<egui::Pos2> = (0..cols)
            .map(|c| {
                let k = (c * n / cols).min(n - 1);
                egui::pos2(
                    rect.left() + c as f32 * rect.width() / (cols - 1) as f32,
                    rect.bottom() - s[k].clamp(0.0, 1.0) * rect.height(),
                )
            })
            .collect();
        p.add(egui::Shape::line(line, (1.5, t.accent)));
        if matches!(l.state, LoopState::Playing | LoopState::Overdub | LoopState::Replace) {
            let x = rect.left() + l.position(beats) as f32 * rect.width();
            p.line_segment(
                [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                (1.0, t.text_strong),
            );
        }
    });
}

/// A track added or removed in the sequencer editor (done outside the
/// node's borrow, since new tracks need a free name from the whole bus).
#[derive(Debug, Clone, Copy, PartialEq)]
enum TrackEdit {
    Add(TrackKind),
    Remove(Id),
}

/// The ≡ that drags signal `id` onto a parameter.
pub(super) fn drag_handle(ui: &mut egui::Ui, id: Id, name: &str, hover: &str) {
    let pal = theme::pal(ui);
    let handle = ui
        .dnd_drag_source(egui::Id::unique(("signal-drag", id)), SignalDrag(id), |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(22.0, ui.spacing().interact_size.y), egui::Sense::hover());
            grip(ui.painter(), rect.center(), pal.accent);
        })
        .response
        .on_hover_text(hover);
    math_menu(&handle.interact(egui::Sense::click()), id);
    if handle.dragged() {
        super::effects_ui::drag_label(ui.ctx(), name);
    }
}

/// The ≡ of a handle, drawn (the font's is tiny).
pub(super) fn grip(p: &egui::Painter, c: egui::Pos2, color: egui::Color32) {
    for dy in [-4.0, 0.0, 4.0] {
        p.line_segment([c + vec2(-6.0, dy), c + vec2(6.0, dy)], egui::Stroke::new(2.0, color));
    }
}

const CHIP_H: f32 = 26.0;
/// Around a chip's name: the ≡ and the margins.
const CHIP_PAD: f32 = 34.0;

/// How wide [`drag_chip`] gets with this name.
pub(super) fn chip_width(ui: &egui::Ui, name: &str) -> f32 {
    let col = egui::Color32::WHITE;
    super::bin_ui::fit(ui.painter(), name, 13.0, 160.0, col).size().x + CHIP_PAD
}

/// A signal's ≡ and name as one piece to drag onto any control.
pub(super) fn drag_chip(ui: &mut egui::Ui, id: Id, name: &str) {
    let pal = theme::pal(ui);
    let w = chip_width(ui, name).min(ui.available_width().max(60.0));
    let r = ui
        .dnd_drag_source(egui::Id::unique(("signal-chip", id)), SignalDrag(id), |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(w, CHIP_H), egui::Sense::hover());
            let p = ui.painter();
            p.rect_filled(rect, 4.0, pal.button);
            p.rect_stroke(
                rect,
                4.0,
                egui::Stroke::new(1.0, pal.accent_dim),
                egui::StrokeKind::Inside,
            );
            grip(p, rect.left_center() + vec2(14.0, 0.0), pal.accent);
            let g = super::bin_ui::fit(p, name, 13.0, w - CHIP_PAD, pal.text_strong);
            p.galley(rect.left_center() + vec2(26.0, -g.size().y * 0.5), g, pal.text_strong);
        })
        .response
        .on_hover_text(format!("{name}: drag it onto any slider, button, clip or parameter"));
    if r.dragged() {
        super::effects_ui::drag_label(ui.ctx(), name);
    }
}

/// Min and Max of a value signal.
fn value_limits(ui: &mut egui::Ui, p: &mut lavmfx_core::RangeParam) {
    /// Closest the two can get.
    const GAP: f64 = 0.001;
    const FAR: f64 = 1e6;
    let (mut min, mut max) = (p.min, p.max);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let speed = ((max - min) / 200.0).max(GAP);
        let mut field = |label: &str, v: &mut f64, range: std::ops::RangeInclusive<f64>, hover: &str| {
            ui.label(label);
            let drag = egui::DragValue::new(v).range(range).speed(speed).max_decimals(3);
            ui.add(drag)
                .on_hover_text(format!(
                    "{hover}\nParameters read a signal as 0..1 of their range, so 0.2 to 0.8 keeps them in the \
                     middle; formulas take any number"
                ))
                .changed()
        };
        let changed = field("Min", &mut min, -FAR..=max - GAP, "What the slider's left end gives")
            | field("Max", &mut max, min + GAP..=FAR, "What the slider's right end gives");
        if changed {
            p.set_limits(min, max);
        }
        if (p.min, p.max) != (0.0, 1.0) && ui.small_button("0 .. 1").on_hover_text("Back to 0 to 1").clicked() {
            p.set_limits(0.0, 1.0);
        }
    });
}

/// A control under its panel in the list, one row per signal (an XY pad
/// has two; a multi-slider or a group of toggles one line that unfolds). True when
/// × was clicked.
fn control_rows(ui: &mut egui::Ui, bus: &Signals, c: &mut Control) -> bool {
    let pal = theme::pal(ui);
    let mut gone = false;
    let signals: Vec<(Id, String)> = c.signals().collect();
    let many = matches!(c.body.kind(), Kind::Multi | Kind::Toggles | Kind::Select);
    if many {
        let open = node_open(ui.ctx(), c.id);
        let what = if c.body.kind() == Kind::Multi {
            "sliders"
        } else {
            "toggles"
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.add_space(26.0);
            fold_button(ui, c.id, open);
            ui.add_sized(
                [30.0, 16.0],
                egui::Label::new(RichText::new(control_tag(c.body.kind())).small().color(pal.text_weak)),
            );
            name_field(ui, bus, c.id, &mut c.name, "list", 84.0);
            let room = (ui.available_width() - 20.0).max(40.0);
            ui.add_sized(
                [room, 16.0],
                egui::Label::new(RichText::new(format!("{} {what}", signals.len())).small().weak()),
            );
            gone = remove_control(ui);
        });
        if !open {
            return gone;
        }
    }
    for (k, (id, name)) in signals.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.add_space(26.0);
            let hover = if c.rgba().is_some() {
                "Drag onto a parameter, or onto a colour, to bind it"
            } else {
                "Drag onto any slider, button, clip or parameter"
            };
            drag_handle(ui, *id, name, hover);
            let tag = if k == 0 && !many {
                control_tag(c.body.kind())
            } else {
                ""
            };
            ui.add_sized(
                [30.0, 16.0],
                egui::Label::new(RichText::new(tag).small().color(pal.text_weak)),
            )
            .on_hover_text(format!("{} on the control panel above", c.body.kind().name()));
            if signals.len() == 1 {
                name_field(ui, bus, c.id, &mut c.name, "list", 84.0);
            } else {
                ui.add_sized([84.0, 16.0], egui::Label::new(RichText::new(name).strong()).truncate())
                    .on_hover_text(format!("{name} · formulas: {}", name.replace(' ', "_")));
            }
            let room = (ui.available_width() - 68.0).max(40.0);
            match c.rgba() {
                Some(rgba) => {
                    swatch(ui, rgba, vec2(room, 10.0));
                }
                None => meter(ui, c.out(k), c.error().is_some(), room),
            }
            ui.add_sized(
                [40.0, 16.0],
                egui::Label::new(RichText::new(format!("{:.3}", c.out(k))).small().monospace()),
            );
            if k == 0 && !many {
                gone = remove_control(ui);
            }
        });
    }
    gone
}

fn remove_control(ui: &mut egui::Ui) -> bool {
    ui.add(egui::Button::new(RichText::new("×").small()).frame(false))
        .on_hover_text("Remove this control (parameters bound to it go back to their own value)")
        .clicked()
}

/// Short tag of a control's kind.
fn control_tag(k: Kind) -> &'static str {
    match k {
        Kind::Slider => "slid",
        Kind::Button => "btn",
        Kind::Toggle => "tog",
        Kind::Pad => "xy",
        Kind::Colour => "col",
        Kind::Multi => "mult",
        Kind::Toggles => "togs",
        Kind::Select => "sel",
    }
}

/// One track under its sequencer in the list: ≡ handle, kind, name, meter
/// (a swatch for colours), output, ×. True when × was clicked.
fn track_row(ui: &mut egui::Ui, bus: &Signals, t: &mut seq::Track) -> bool {
    let pal = theme::pal(ui);
    let mut gone = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.add_space(26.0);
        let id = t.id;
        let hover = if t.kind == TrackKind::Colour {
            "Drag onto a parameter, or onto a colour, to bind it"
        } else {
            "Drag onto any slider, button, clip or parameter"
        };
        drag_handle(ui, id, &t.name, hover);
        ui.add_sized(
            [30.0, 16.0],
            egui::Label::new(RichText::new(track_tag(t.kind)).small().color(pal.text_weak)),
        )
        .on_hover_text(format!("{} track of the sequencer above", t.kind.name()));
        name_field(ui, bus, id, &mut t.name, "list", 84.0);
        let room = (ui.available_width() - 68.0).max(40.0);
        if t.kind == TrackKind::Colour {
            swatch(ui, t.rgba, vec2(room, 10.0));
        } else {
            meter(ui, t.out, false, room);
        }
        ui.add_sized(
            [40.0, 16.0],
            egui::Label::new(RichText::new(format!("{:.3}", t.out)).small().monospace()),
        );
        gone = ui
            .add(egui::Button::new(RichText::new("×").small()).frame(false))
            .on_hover_text("Remove this track (parameters bound to it go back to their own value)")
            .clicked();
    });
    gone
}

/// A colour patch.
fn swatch(ui: &mut egui::Ui, c: [f32; 4], size: egui::Vec2) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, rgba(c));
    ui.painter().rect_stroke(
        rect,
        2.0,
        egui::Stroke::new(1.0, theme::pal(ui).field),
        egui::StrokeKind::Inside,
    );
    r
}

fn rgba(c: [f32; 4]) -> egui::Color32 {
    let [r, g, b, a] = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    egui::Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// A combo over a fixed list of `(value, name)`.
fn enum_combo<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    hover: &str,
    v: &mut T,
    all: &[(T, &str)],
    width: f32,
) -> egui::Response {
    let shown = all.iter().find(|(t, _)| t == v).map_or("?", |(_, n)| n);
    egui::ComboBox::from_id_salt(salt)
        .width(width)
        .truncate()
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for (t, n) in all {
                ui.selectable_value(v, *t, *n);
            }
        })
        .response
        .on_hover_text(hover)
}

/// A signal's list at `address` as a mappable control (see `choices`).
fn list_target(ui: &egui::Ui, r: &egui::Response, address: String) {
    button_target(ui, r, LearnTarget::Address(address));
}

/// An LFO's settings: wave, unit, mode, restart, recording, its parameters
/// and the wave (the curve editor for Curve).
fn lfo_body(ui: &mut egui::Ui, bus: &Signals, id: Id, l: &mut Lfo, address: &str) {
    let pal = theme::pal(ui);
    ui.horizontal_wrapped(|ui| {
        ui.add_space(14.0);
        ui.spacing_mut().item_spacing.x = 3.0;
        let r = enum_combo(ui, ("lfo-wave", id), "Wave shape", &mut l.wave, &Wave::ALL, 96.0);
        list_target(ui, &r, format!("{address}/wave"));
        let r = enum_combo(
            ui,
            ("lfo-unit", id),
            "Length in beats (on the clock's beat grid) or in seconds",
            &mut l.unit,
            &Unit::ALL,
            62.0,
        );
        list_target(ui, &r, format!("{address}/unit"));
        let mode_before = l.mode;
        let r = enum_combo(
            ui,
            ("lfo-mode", id),
            "Loop · Bounce: there and back · Once: plays after Restart, then holds",
            &mut l.mode,
            &LoopMode::ALL,
            58.0,
        );
        list_target(ui, &r, format!("{address}/mode"));
        let restart = ui.button("Restart").on_hover_text(format!(
            "Back to the start of the cycle, now (RESYNC restarts every LFO and sequencer on bar 1) \
             · OSC / MIDI: {address}/restart"
        ));
        if restart.clicked() || (l.mode == LoopMode::Once && mode_before != LoopMode::Once) {
            lavmfx_core::trigger::fire(l.restart.id);
        }
        super::shortcuts::learn_target(ui, restart.rect, super::shortcuts::LearnTarget::Param(l.restart.id));
        if ui
            .button("/2")
            .on_hover_text("Half speed (doubles the length)")
            .clicked()
        {
            l.scale_speed(0.5);
        }
        if ui
            .button("×2")
            .on_hover_text("Double speed (halves the length)")
            .clicked()
        {
            l.scale_speed(2.0);
        }
    });
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        ui.spacing_mut().item_spacing.x = 4.0;
        match &l.rec {
            Some(r) => {
                let name = bus.node(r.source).map_or("?", |n| n.name.as_str());
                ui.add(
                    egui::ProgressBar::new(r.done.clamp(0.0, 1.0) as f32)
                        .desired_width(90.0)
                        .text(RichText::new("rec").small()),
                );
                ui.add(
                    egui::Label::new(RichText::new(format!("Recording {name}")).small().color(pal.danger)).truncate(),
                );
                if ui
                    .small_button("Stop")
                    .on_hover_text("Stop without changing the curve")
                    .clicked()
                {
                    l.rec = None;
                }
            }
            None => {
                ui.menu_button(RichText::new("Record ▾").small(), |ui| {
                    ui.label(RichText::new("One cycle of a signal becomes the curve").small().weak());
                    let mut any = false;
                    for n in bus.nodes.iter().filter(|n| n.id != id) {
                        any = true;
                        if ui.button(&n.name).clicked() {
                            l.record(n.id);
                            ui.close();
                        }
                    }
                    if !any {
                        ui.label(RichText::new("Add another signal first").small().weak());
                    }
                })
                .response
                .on_hover_text("Sample another signal over one cycle of this LFO into its curve");
            }
        }
    });
    let unit = match l.unit {
        Unit::Beats => "One cycle in beats",
        Unit::Seconds => "One cycle in seconds",
    };
    let row = |ui: &mut egui::Ui, label: &str, p: &mut lavmfx_core::RangeParam, hover: &str| {
        // Lengths span 0.01 to 64: a log slider gives every octave room.
        let wheel = (label == "Length").then_some(widgets::Wheel::Log { smallest: 0.01 });
        widgets::param_row(
            ui,
            label,
            p,
            widgets::RowOpts {
                animate: true,
                wheel,
                hover,
                ..Default::default()
            },
        );
    };
    row(ui, "Length", &mut l.length, unit);
    row(ui, "Phase", &mut l.phase, "Where in the cycle it starts (0..1)");
    if l.wave.has_width() {
        let hover = if l.wave == Wave::Square {
            "Part of the cycle it's on"
        } else {
            "Where the peak is"
        };
        row(ui, "Width", &mut l.width, hover);
    }
    let phase = l.phase_now();
    if l.wave == Wave::Curve {
        widgets::envelope_editor(ui, &mut l.curve, phase, l.restart.id, 14.0);
    } else {
        wave_preview(ui, l, lfo::seed(id), phase);
    }
}

/// A sequencer's settings, its step grid with the play head, and + Track.
fn seq_body(ui: &mut egui::Ui, bus: &Signals, id: Id, q: &mut Sequencer, address: &str) -> Option<TrackEdit> {
    let mut edit = None;
    ui.horizontal_wrapped(|ui| {
        ui.add_space(14.0);
        ui.spacing_mut().item_spacing.x = 3.0;
        let r = enum_combo(
            ui,
            ("seq-advance", id),
            "What moves the steps: Beats (on the clock's beat grid), Seconds, Position (0..1 across the steps: \
             bind a signal to it) or Manual (Prev / Next)",
            &mut q.advance,
            &Advance::ALL,
            72.0,
        );
        list_target(ui, &r, format!("{address}/advance"));
        if q.advance != Advance::Position {
            let r = enum_combo(
                ui,
                ("seq-direction", id),
                "Order of the steps",
                &mut q.direction,
                &lavmfx_core::chase::Direction::ALL,
                80.0,
            );
            list_target(ui, &r, format!("{address}/direction"));
        }
        let mut n = q.steps;
        if ui
            .add(egui::DragValue::new(&mut n).range(1..=seq::MAX_STEPS).suffix(" steps"))
            .on_hover_text("Number of steps (values past the end are kept for later)")
            .changed()
        {
            q.set_steps(n);
        }
        let restart = ui.button("Restart").on_hover_text(format!(
            "Back to the first step, now: this sequencer only (RESYNC restarts every LFO and sequencer \
                 on bar 1) · OSC / MIDI: {address}/restart"
        ));
        if restart.clicked() {
            lavmfx_core::trigger::fire(q.restart.id);
        }
        super::shortcuts::learn_target(ui, restart.rect, super::shortcuts::LearnTarget::Param(q.restart.id));
        if q.advance.timed() {
            if ui
                .button("/2")
                .on_hover_text("Half speed (doubles the step length)")
                .clicked()
            {
                q.scale_speed(0.5);
            }
            if ui
                .button("×2")
                .on_hover_text("Double speed (halves the step length)")
                .clicked()
            {
                q.scale_speed(2.0);
            }
        }
        if q.advance == Advance::Manual {
            for (label, ev, what) in [("◀ Prev", q.prev.id, "prev"), ("Next ▶", q.next.id, "next")] {
                let r = ui.button(label).on_hover_text(format!(
                    "One step {} · OSC / MIDI: {address}/{what}",
                    if what == "next" { "on" } else { "back" }
                ));
                if r.clicked() {
                    lavmfx_core::trigger::fire(ev);
                }
                super::shortcuts::learn_target(ui, r.rect, super::shortcuts::LearnTarget::Param(ev));
            }
        }
    });
    let row = |ui: &mut egui::Ui, label: &str, p: &mut lavmfx_core::RangeParam, hover: &str, log: bool| {
        widgets::param_row(
            ui,
            label,
            p,
            widgets::RowOpts {
                animate: true,
                wheel: log.then_some(widgets::Wheel::Log { smallest: 0.01 }),
                hover,
                ..Default::default()
            },
        );
    };
    match q.advance {
        Advance::Beats => row(
            ui,
            "Length",
            &mut q.length,
            "One step in beats (0.25 = a sixteenth)",
            true,
        ),
        Advance::Seconds => row(ui, "Length", &mut q.length, "One step in seconds", true),
        Advance::Position => row(
            ui,
            "Position",
            &mut q.position,
            "Where across the steps (0..1, skipped steps left out): bind a signal or animate it",
            false,
        ),
        Advance::Manual => {}
    }
    ui.add_space(2.0);
    if let Some(e) = step_grid(ui, bus, id, q) {
        edit = Some(e);
    }
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        ui.menu_button("+ Track ▾", |ui| {
            for (k, name) in TrackKind::ALL {
                if ui.button(name).on_hover_text(track_hover(k)).clicked() {
                    edit = Some(TrackEdit::Add(k));
                    ui.close();
                }
            }
        })
        .response
        .on_hover_text("Add a track: each track is a signal of its own");
    });
    edit
}

fn track_hover(k: TrackKind) -> &'static str {
    match k {
        TrackKind::Number => "A number 0..1 per step (drag the bars); can glide to the next step",
        TrackKind::Bool => "On or off per step (click or paint); outputs 1 while a lit step's gate is open",
        TrackKind::Index => "One of a few choices per step (click: up, right-click: down); outputs index / (count − 1)",
        TrackKind::Colour => "A colour per step; colour parameters can follow it (its number is the hue)",
    }
}

/// Width of the track names in the grid.
const GRID_NAME_W: f32 = 96.0;

/// Steps across, tracks down: the step numbers (click: skip), then a row per
/// track with its cells; the playing step is outlined.
fn step_grid(ui: &mut egui::Ui, bus: &Signals, id: Id, q: &mut Sequencer) -> Option<TrackEdit> {
    let pal = theme::pal(ui);
    let n = q.len();
    let steps = q.steps;
    let room = ui.available_width() - 14.0 - GRID_NAME_W - 6.0;
    let cell = (room / n as f32).clamp(12.0, 30.0);
    let width = cell * n as f32;
    let (cur, phase) = (q.cur, q.phase as f32);
    let mut edit = None;
    // Step `i`'s column inside a row's rect.
    let col = move |r: egui::Rect, i: usize| {
        egui::Rect::from_min_size(egui::pos2(r.left() + i as f32 * cell, r.top()), vec2(cell, r.height()))
    };
    let at = move |r: egui::Rect, x: f32| (((x - r.left()) / cell).floor().max(0.0) as usize).min(n - 1);
    let skip: Vec<bool> = (0..n).map(|i| q.skipped(i)).collect();
    // Cell backgrounds and the play head, under a row's contents.
    let back = move |ui: &egui::Ui, r: egui::Rect| {
        for (i, &sk) in skip.iter().enumerate() {
            let c = col(r, i).shrink2(vec2(1.0, 0.0));
            let fill = if sk {
                pal.panel
            } else if (i / 4) % 2 == 0 {
                pal.field
            } else {
                pal.field.gamma_multiply(0.8)
            };
            ui.painter().rect_filled(c, 2.0, fill);
        }
    };
    let head = move |ui: &egui::Ui, r: egui::Rect| {
        ui.painter().rect_stroke(
            col(r, cur).shrink2(vec2(0.5, 0.0)),
            2.0,
            egui::Stroke::new(1.5, pal.accent),
            egui::StrokeKind::Inside,
        );
    };
    egui::ScrollArea::horizontal()
        .id_salt(("seq-grid", id))
        .auto_shrink([false, true])
        .show(ui, |ui| {
            // Step numbers: click to skip.
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(14.0 + GRID_NAME_W);
                let (r, resp) = ui.allocate_exact_size(vec2(width, 16.0), egui::Sense::click());
                let hover_at = resp.hover_pos().map(|p| at(r, p.x));
                for i in 0..n {
                    let c = col(r, i);
                    let skipped = q.skipped(i);
                    if skipped {
                        ui.painter().rect_stroke(
                            c.shrink2(vec2(1.0, 0.5)),
                            2.0,
                            egui::Stroke::new(1.0, pal.danger.gamma_multiply(0.7)),
                            egui::StrokeKind::Inside,
                        );
                    } else if hover_at == Some(i) {
                        ui.painter().rect_filled(c.shrink2(vec2(1.0, 0.0)), 2.0, pal.field);
                    }
                    if i == cur && !skipped {
                        ui.painter().rect_filled(c.shrink2(vec2(1.0, 0.0)), 2.0, pal.accent_dim);
                        // How far through the step.
                        let x = c.left() + 1.0 + (c.width() - 2.0) * phase;
                        ui.painter().line_segment(
                            [egui::pos2(x, c.bottom() - 2.0), egui::pos2(x, c.bottom())],
                            (2.0, pal.accent),
                        );
                    }
                    let every = if cell >= 18.0 { 1 } else { 4 };
                    if skipped {
                        ui.painter().text(
                            c.center(),
                            egui::Align2::CENTER_CENTER,
                            "×",
                            egui::FontId::proportional(14.0),
                            pal.danger,
                        );
                    } else if i % every == 0 || hover_at == Some(i) {
                        ui.painter().text(
                            c.center(),
                            egui::Align2::CENTER_CENTER,
                            (i + 1).to_string(),
                            egui::FontId::proportional(10.0),
                            pal.text,
                        );
                    }
                }
                let resp =
                    resp.on_hover_text("Click a step number to skip it (red ×: the play head passes over it); click the × to play it again");
                if resp.clicked()
                    && let Some(p) = resp.interact_pointer_pos()
                {
                    let i = at(r, p.x);
                    let on = !q.skipped(i);
                    q.set_skip(i, on);
                }
            });
            for t in &mut q.tracks {
                let h = match t.kind {
                    TrackKind::Number => 30.0,
                    _ => 18.0,
                };
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(14.0);
                    ui.allocate_ui_with_layout(
                        vec2(GRID_NAME_W, h),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_width(GRID_NAME_W);
                            ui.spacing_mut().item_spacing.x = 2.0;
                            let (rect, r) = ui.allocate_exact_size(vec2(14.0, 16.0), egui::Sense::click());
                            let col = if r.hovered() { pal.text_strong } else { pal.text_weak };
                            widgets::paint_gear(ui.painter(), rect.center(), 5.5, col, pal.panel);
                            let r = r.on_hover_text("Track settings: kind, glide, choices, gate, fill, remove");
                            egui::Popup::menu(&r)
                                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                                .show(|ui| {
                                    if track_settings(ui, t, steps) {
                                        edit = Some(TrackEdit::Remove(t.id));
                                    }
                                });
                            name_field(ui, bus, t.id, &mut t.name, "grid", GRID_NAME_W - 22.0);
                        },
                    );
                    match t.kind {
                        TrackKind::Colour => {
                            let (r, _) = ui.allocate_exact_size(vec2(width, h), egui::Sense::hover());
                            back(ui, r);
                            for i in 0..n {
                                let c = col(r, i).shrink(1.5);
                                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(c));
                                child.spacing_mut().interact_size = c.size();
                                let mut v = rgba(t.colour(i));
                                if egui::color_picker::color_edit_button_srgba(
                                    &mut child,
                                    &mut v,
                                    egui::color_picker::Alpha::OnlyBlend,
                                )
                                .on_hover_text(format!("Step {}", i + 1))
                                .changed()
                                {
                                    let [r, g, b, a] = v.to_srgba_unmultiplied();
                                    t.set_colour(i, [r, g, b, a].map(|x| x as f32 / 255.0));
                                }
                            }
                            head(ui, r);
                        }
                        _ => {
                            let (r, resp) = ui.allocate_exact_size(vec2(width, h), egui::Sense::click_and_drag());
                            back(ui, r);
                            cells(ui, r, t, n, cell, &resp);
                            paint_cells(ui, r, t, &resp, at);
                            head(ui, r);
                        }
                    }
                });
            }
        });
    edit
}

/// Draw the cells of a number, bool or index track.
fn cells(ui: &egui::Ui, r: egui::Rect, t: &seq::Track, n: usize, cell: f32, resp: &egui::Response) {
    let pal = theme::pal(ui);
    for i in 0..n {
        let c = egui::Rect::from_min_size(egui::pos2(r.left() + i as f32 * cell, r.top()), vec2(cell, r.height()))
            .shrink2(vec2(2.0, 2.0));
        let v = t.value(i);
        match t.kind {
            TrackKind::Number => {
                let mut bar = c;
                bar.set_top(c.bottom() - c.height() * v as f32);
                ui.painter().rect_filled(bar, 1.0, pal.accent);
            }
            TrackKind::Bool => {
                if v >= 0.5 {
                    let mut lit = c;
                    if t.gate < 1.0 {
                        lit.set_width((c.width() * t.gate.max(0.15) as f32).max(3.0));
                    }
                    ui.painter().rect_filled(lit, 2.0, pal.accent);
                }
            }
            TrackKind::Index => {
                ui.painter().text(
                    c.center(),
                    egui::Align2::CENTER_CENTER,
                    format!("{}", v.round() as i64),
                    egui::FontId::monospace(10.0),
                    pal.text,
                );
            }
            TrackKind::Colour => {}
        }
    }
    let _ = resp.clone().on_hover_text(match t.kind {
        TrackKind::Number => "Drag up and down across the steps to draw · right-click a step: 0",
        TrackKind::Bool => "Click or drag across the steps to switch them on / off",
        _ => "Click: next choice · right-click: previous",
    });
}

/// Mouse edits of a number, bool or index row: numbers and bools paint
/// across the steps while the button is held (bools take the state the
/// first step got); index cells step through their choices.
fn paint_cells(
    ui: &egui::Ui,
    r: egui::Rect,
    t: &mut seq::Track,
    resp: &egui::Response,
    at: impl Fn(egui::Rect, f32) -> usize,
) {
    let Some(p) = ui.ctx().pointer_interact_pos() else {
        return;
    };
    let key = egui::Id::unique(("seq-paint", t.id));
    let (pressed, down, secondary) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.pointer.secondary_clicked(),
        )
    });
    let i = at(r, p.x);
    match t.kind {
        TrackKind::Number => {
            if resp.is_pointer_button_down_on() && down {
                let v = 1.0 - ((p.y - r.top()) / r.height()).clamp(0.0, 1.0);
                t.set(i, f64::from(v));
            } else if resp.secondary_clicked() {
                t.set(i, 0.0);
            }
        }
        TrackKind::Bool => {
            if pressed && resp.hovered() {
                let to = if t.value(i) >= 0.5 { 0.0 } else { 1.0 };
                ui.data_mut(|d| d.insert_temp(key, to));
            }
            if resp.is_pointer_button_down_on()
                && down
                && let Some(to) = ui.data(|d| d.get_temp::<f64>(key))
            {
                t.set(i, to);
            }
        }
        TrackKind::Index => {
            let top = f64::from(t.choices() - 1);
            if resp.clicked() {
                let v = t.value(i) + 1.0;
                t.set(i, if v > top { 0.0 } else { v });
            } else if secondary && resp.hovered() {
                let v = t.value(i) - 1.0;
                t.set(i, if v < 0.0 { top } else { v });
            }
        }
        TrackKind::Colour => {}
    }
}

/// A track's settings popup; true when Remove was clicked.
fn track_settings(ui: &mut egui::Ui, t: &mut seq::Track, steps: u32) -> bool {
    ui.set_min_width(200.0);
    let mut kind = t.kind;
    ui.horizontal(|ui| {
        ui.label("Kind");
        enum_combo(
            ui,
            ("track-kind", t.id),
            "What the track holds per step",
            &mut kind,
            &TrackKind::ALL,
            90.0,
        );
    });
    if kind != t.kind {
        t.set_kind(kind, steps);
    }
    if t.kind.glides() {
        ui.horizontal(|ui| {
            ui.label("Glide");
            let r = enum_combo(
                ui,
                ("track-glide", t.id),
                "From each step towards the next one (Hold: no glide)",
                &mut t.glide,
                &lavmfx_core::drive::Curve::ALL,
                90.0,
            );
            list_target(
                ui,
                &r,
                format!("/composition/signals/{}/glide", lavmfx_core::control::norm(&t.name)),
            );
        });
    }
    match t.kind {
        TrackKind::Index => {
            ui.horizontal(|ui| {
                ui.label("Choices");
                let mut c = t.choices();
                if ui
                    .add(egui::DragValue::new(&mut c).range(2..=seq::MAX_COUNT))
                    .on_hover_text("How many choices: outputs index / (choices − 1), so a parameter ranging 0..choices − 1 gets the index")
                    .changed()
                {
                    t.count = c;
                    t.set_kind(TrackKind::Index, steps);
                }
            });
        }
        TrackKind::Bool => {
            ui.horizontal(|ui| {
                ui.label("Gate");
                let mut g = t.gate;
                if ui
                    .add(egui::Slider::new(&mut g, 0.0..=1.0).max_decimals(2))
                    .on_hover_text(
                        "Part of a lit step that outputs 1: shorter gates make lit steps in a row separate pulses",
                    )
                    .changed()
                {
                    t.gate = g;
                }
            });
        }
        _ => {}
    }
    ui.separator();
    ui.horizontal(|ui| {
        ui.label("Fill");
        if ui.button("Clear").clicked() {
            t.fill(seq::Fill::Clear, steps, 0);
        }
        if ui
            .button("Ramp")
            .on_hover_text("Up across the steps (colours: a rainbow)")
            .clicked()
        {
            t.fill(seq::Fill::Ramp, steps, 0);
        }
        if ui.button("Random").clicked() {
            let seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(1, |d| d.as_nanos() as u64);
            t.fill(seq::Fill::Random, steps, seed);
        }
    });
    ui.separator();
    ui.button("Remove track")
        .on_hover_text("Parameters bound to it go back to their own value")
        .clicked()
}

/// The wave over one cycle with the live phase.
fn wave_preview(ui: &mut egui::Ui, l: &Lfo, seed: u64, phase: f64) {
    let t = theme::cur();
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        let w = (ui.available_width() - 4.0).max(60.0);
        let (rect, _) = ui.allocate_exact_size(vec2(w, 34.0), egui::Sense::hover());
        let p = ui.painter_at(rect.expand(3.0));
        p.rect_filled(rect, 2.0, t.field);
        let cycle = l.cycle();
        let at = |x: f64| {
            egui::pos2(
                rect.left() + x as f32 * rect.width(),
                rect.bottom() - l.wave_at(x, cycle, seed) as f32 * rect.height(),
            )
        };
        let line: Vec<egui::Pos2> = (0..=96).map(|k| at(k as f64 / 96.0)).collect();
        p.add(egui::Shape::line(line, (1.5, t.accent)));
        let x = rect.left() + phase as f32 * rect.width();
        p.line_segment(
            [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
            (1.0, t.text_weak),
        );
        p.circle_filled(at(phase), 3.0, t.text_strong);
    });
}

/// `label` on the left of a cell `width` wide, so names in a list line up.
pub(super) fn left_cell(ui: &mut egui::Ui, width: f32, label: egui::Label) -> egui::Response {
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(vec2(width, 16.0), layout, |ui| {
        ui.set_min_width(width);
        ui.add(label)
    })
    .inner
}

fn math_request_id() -> egui::Id {
    egui::Id::unique("lavmfx-math-request")
}

/// Right-click on a signal: make a math signal of it.
fn math_menu(r: &egui::Response, id: Id) {
    r.context_menu(|ui| {
        if ui
            .button("Calculate with this")
            .on_hover_text("A new Math signal that starts with it: add, multiply, divide, smooth… step by step")
            .clicked()
        {
            ui.data_mut(|d| d.insert_temp(math_request_id(), id));
            ui.close();
        }
    });
}

fn name_on(bus: &Signals, id: Id) -> String {
    bus.name_of(id).unwrap_or_else(|| "(deleted signal)".into())
}

/// How an operation is called in the editor, and what it does.
fn op_text(op: Op) -> (&'static str, &'static str) {
    match op {
        Op::Add => ("+ Add", "Adds a number or another signal"),
        Op::Subtract => ("− Subtract", "Takes a number or another signal away"),
        Op::Multiply => (
            "× Multiply",
            "Times a number or another signal: 2 doubles it, 0.5 halves it",
        ),
        Op::Divide => ("÷ Divide", "Divided by a number or another signal (by 0: 0)"),
        Op::Average => ("Average", "Halfway between it and a number or another signal"),
        Op::Highest => ("Highest", "The higher of it and a number or another signal"),
        Op::Lowest => ("Lowest", "The lower of it and a number or another signal"),
        Op::Power => (
            "^ Power",
            "To the power of: 2 keeps peaks and pushes the rest down, 0.5 lifts it",
        ),
        Op::Invert => ("Invert", "Upside down: 0 becomes 1, 1 becomes 0"),
        Op::Absolute => ("Absolute", "Without its minus sign"),
        Op::Wrap => ("Wrap", "Starts at 0 again after 1: 1.25 becomes 0.25"),
        Op::Limit => ("Limit 0..1", "Never below 0 or above 1"),
        Op::Steps => ("Steps", "Snaps to this many levels between 0 and 1"),
        Op::Above => ("Above", "On (1) from this level up, off (0) below it"),
        Op::Smooth => ("Smooth", "Evens it out over this many seconds, up and down alike"),
        Op::Fall => (
            "Fall",
            "Jumps up at once, sinks back slowly: this many seconds from 1 to 0",
        ),
    }
}

/// The operations of a menu; the one clicked.
fn op_menu(ui: &mut egui::Ui, now: Option<Op>) -> Option<Op> {
    let mut picked = None;
    for (op, _) in Op::ALL {
        // Arithmetic, comparing two, changing one.
        if matches!(op, Op::Average | Op::Invert | Op::Steps) {
            ui.separator();
        }
        let (name, hover) = op_text(op);
        if ui
            .selectable_label(now == Some(op), name)
            .on_hover_text(hover)
            .clicked()
        {
            picked = Some(op);
            ui.close();
        }
    }
    picked
}

/// Widths of the math editor's columns.
const MATH_TICK_W: f32 = 22.0;
const MATH_OP_W: f32 = 96.0;
const MATH_BY_W: f32 = 132.0;
const MATH_OUT_W: f32 = 48.0;
/// Up, down, ×.
const MATH_BUTTONS_W: f32 = 3.0 * 18.0 + 2.0 * 2.0;

/// A number or a signal: the number's box and a ▾ to pick a signal instead,
/// or the signal's name (click: another one, or a number). Signals can also
/// be dropped on it. `op` sets what the number is like.
fn operand_field(ui: &mut egui::Ui, bus: &Signals, choices: &[Id], o: &mut Operand, op: Option<Op>) {
    let pal = theme::pal(ui);
    let h = ui.spacing().interact_size.y;
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    let cell = ui.allocate_ui_with_layout(vec2(MATH_BY_W, h), layout, |ui| {
        ui.set_min_width(MATH_BY_W);
        ui.spacing_mut().item_spacing.x = 2.0;
        let mut picked = None;
        let mut list = |ui: &mut egui::Ui, now: Operand| {
            ui.set_min_width(150.0);
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                if now.signal().is_some() && ui.button("A number").clicked() {
                    picked = Some(Operand::Number(op.map_or(0.0, Op::start)));
                    ui.close();
                }
                // The audio first: what math is used on most.
                let (audio, others): (Vec<Id>, Vec<Id>) = choices
                    .iter()
                    .partition(|id| lavmfx_core::signal::fft_track(**id).is_some());
                for id in audio.into_iter().chain(others) {
                    let on = now == Operand::Signal(id);
                    if ui.selectable_label(on, name_on(bus, id)).clicked() {
                        picked = Some(Operand::Signal(id));
                        ui.close();
                    }
                }
            });
        };
        match o {
            Operand::Number(n) => {
                ui.spacing_mut().interact_size.x = MATH_BY_W - 24.0;
                let field = egui::DragValue::new(n).max_decimals(3);
                let field = match op {
                    Some(Op::Smooth) => field.range(0.0..=10.0).speed(0.005).suffix(" s"),
                    Some(Op::Fall) => field.range(0.0..=fft::FALL_MAX_S).speed(0.01).suffix(" s"),
                    Some(Op::Steps) => field.range(2.0..=64.0).speed(0.1).max_decimals(0),
                    _ => field.range(-1000.0..=1000.0).speed(0.01),
                };
                ui.add(field)
                    .on_hover_text("Drag, or click to type · drop a signal here to use it instead");
                ui.menu_button("▾", |ui| list(ui, *o))
                    .response
                    .on_hover_text("Use a signal instead of a number");
            }
            Operand::Signal(id) => {
                let name = name_on(bus, *id);
                let button = egui::Button::new(name.as_str())
                    .right_text("▾")
                    .truncate()
                    .min_size(vec2(MATH_BY_W, h));
                egui::containers::menu::MenuButton::from_button(button)
                    .ui(ui, |ui| list(ui, *o))
                    .0
                    .on_hover_text(format!(
                        "{name}\nClick: another signal or a number · or drop a signal here"
                    ));
            }
        }
        if let Some(p) = picked {
            *o = p;
        }
    });
    let ctx = ui.ctx();
    let Some(d) = egui::DragAndDrop::payload::<SignalDrag>(ctx) else {
        return;
    };
    let rect = cell.response.rect;
    let ok = choices.contains(&d.0);
    let over = ctx.pointer_hover_pos().is_some_and(|q| rect.contains(q)) && ui.clip_rect().intersects(rect);
    let (w, col) = match (ok, over) {
        (true, true) => (2.0, pal.drop),
        (true, false) => (1.0, pal.drop.gamma_multiply(0.35)),
        _ => return,
    };
    ui.painter()
        .rect_stroke(rect, 2.0, egui::Stroke::new(w, col), egui::StrokeKind::Inside);
    if over
        && ui.input(|i| i.pointer.any_released())
        && let Some(d) = super::effects_ui::take::<SignalDrag>(ctx)
    {
        *o = Operand::Signal(d.0);
    }
}

/// The value so far: a meter in what's left of the row, and the number.
fn math_result(ui: &mut egui::Ui, v: Option<f64>, error: bool, on: bool) {
    let room = ui.available_width() - MATH_OUT_W - MATH_BUTTONS_W - 3.0 * ui.spacing().item_spacing.x;
    if room >= 24.0 {
        meter(ui, if on { v.unwrap_or(0.0) } else { 0.0 }, error, room);
    }
    let text = match v {
        Some(v) if on => format!("{v:.3}"),
        _ => String::new(),
    };
    ui.add_sized(
        [MATH_OUT_W, 16.0],
        egui::Label::new(RichText::new(text).small().monospace()).selectable(false),
    )
    .on_hover_text("The result up to here");
}

/// A math signal's settings: what it starts with, then a row per step, each
/// working on the result of the one above.
fn math_body(ui: &mut egui::Ui, bus: &Signals, id: Id, m: &mut Math, results: &[f64], choices: &[Id]) {
    enum Edit {
        Up(usize),
        Down(usize),
        Remove(usize),
    }
    let error = results.is_empty();
    let mut edit = None;
    ui.push_id(("math", id), |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.horizontal(|ui| {
            ui.allocate_exact_size(vec2(MATH_TICK_W, 16.0), egui::Sense::hover());
            let start = egui::Label::new(RichText::new("Start with").strong()).selectable(false);
            left_cell(ui, MATH_OP_W, start);
            operand_field(ui, bus, choices, &mut m.from, None);
            math_result(ui, results.first().copied(), error, true);
        });
        let n = m.steps.len();
        for (k, s) in m.steps.iter_mut().enumerate() {
            ui.push_id(k, |ui| {
                ui.horizontal(|ui| {
                    let tick = vec2(MATH_TICK_W, 16.0);
                    ui.allocate_ui_with_layout(tick, egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_min_width(tick.x);
                        ui.checkbox(&mut s.on, "")
                            .on_hover_text("Off: this step is passed over");
                    });
                    let (name, hover) = op_text(s.op);
                    let r = ui.allocate_ui(vec2(MATH_OP_W, ui.spacing().interact_size.y), |ui| {
                        ui.set_min_width(MATH_OP_W);
                        egui::ComboBox::from_id_salt("op")
                            .width(MATH_OP_W - 8.0)
                            .height(420.0)
                            .selected_text(name)
                            .show_ui(ui, |ui| op_menu(ui, Some(s.op)))
                    });
                    r.inner.response.on_hover_text(hover);
                    if let Some(op) = r.inner.inner.flatten() {
                        s.set_op(op);
                    }
                    if s.op.takes_operand() {
                        operand_field(ui, bus, choices, &mut s.by, Some(s.op));
                    } else {
                        ui.allocate_exact_size(vec2(MATH_BY_W, 16.0), egui::Sense::hover());
                    }
                    math_result(ui, results.get(k + 1).copied(), error, s.on);
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let small = vec2(18.0, 18.0);
                    use widgets::{Icon, icon_button};
                    if icon_button(ui, Icon::Up, false, small, k > 0)
                        .on_hover_text("Do it earlier")
                        .clicked()
                    {
                        edit = Some(Edit::Up(k));
                    }
                    if icon_button(ui, Icon::Down, false, small, k + 1 < n)
                        .on_hover_text("Do it later")
                        .clicked()
                    {
                        edit = Some(Edit::Down(k));
                    }
                    if icon_button(ui, Icon::Close, false, small, true)
                        .on_hover_text("Remove this step")
                        .clicked()
                    {
                        edit = Some(Edit::Remove(k));
                    }
                });
            });
        }
        match edit {
            Some(Edit::Up(k)) => m.steps.swap(k - 1, k),
            Some(Edit::Down(k)) => m.steps.swap(k, k + 1),
            Some(Edit::Remove(k)) => {
                m.steps.remove(k);
            }
            None => {}
        }
        ui.add_enabled_ui(m.steps.len() < lavmfx_core::signal::math::MAX_STEPS, |ui| {
            let add = ui.menu_button("+ Step ▾", |ui| op_menu(ui, None));
            add.response
                .on_hover_text("Do something more with the result: add, multiply, smooth…");
            if let Some(op) = add.inner.flatten() {
                m.steps.push(Step::new(op));
            }
        });
    });
}

/// The name, double-click to rename (refused names show why). `salt` keeps
/// the list's and the editor's fields apart. True when clicked.
pub(super) fn name_field(ui: &mut egui::Ui, bus: &Signals, id: Id, name: &mut String, salt: &str, width: f32) -> bool {
    let key = egui::Id::unique(("signal-rename", id, salt));
    let editing: Option<String> = ui.data(|d| d.get_temp(key));
    let Some(mut text) = editing else {
        let label = egui::Label::new(RichText::new(name.as_str()).strong())
            .truncate()
            .sense(egui::Sense::click());
        let r = left_cell(ui, width, label).on_hover_text(format!(
            "{name} · double-click to rename · formulas: {}",
            name.replace(' ', "_")
        ));
        if bus.output(id).is_some() {
            math_menu(&r, id);
        }
        if r.double_clicked() {
            ui.data_mut(|d| d.insert_temp(key, name.clone()));
        }
        return r.clicked();
    };
    let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(width));
    widgets::focus_first_frame(ui, &r);
    let mut test = bus.clone();
    let check = test.rename(id, &text);
    let done = r.lost_focus();
    if let Err(e) = &check {
        r.on_hover_text(e.to_string());
    }
    if done {
        if check.is_ok() {
            *name = text.trim().to_owned();
        }
        ui.data_mut(|d| d.remove::<String>(key));
    } else {
        ui.data_mut(|d| d.insert_temp(key, text));
    }
    false
}

/// A name in a field that's always open. While the text can't be a name it's
/// red with the reason beside it. The new name once typed (Enter or a click
/// elsewhere); Esc and a refused one put the old name back.
pub(super) fn name_edit(
    ui: &mut egui::Ui,
    bus: &Signals,
    id: Id,
    name: &str,
    salt: &str,
    width: f32,
) -> Option<String> {
    let key = egui::Id::unique(("signal-name-edit", id, salt));
    let typed: Option<String> = ui.data(|d| d.get_temp(key));
    let mut text = typed.unwrap_or_else(|| name.to_owned());
    let check = if text == name {
        Ok(())
    } else {
        bus.clone().rename(id, &text)
    };
    let mut field = egui::TextEdit::singleline(&mut text).desired_width(width);
    if check.is_err() {
        field = field.text_color(theme::pal(ui).danger);
    }
    let r = ui.add(field).on_hover_text("Its name: letters, digits, spaces and _");
    if let Err(e) = &check {
        ui.label(RichText::new(e.to_string()).small().color(theme::pal(ui).danger));
    }
    if r.changed() {
        ui.data_mut(|d| d.insert_temp(key, text));
        return None;
    }
    if !r.lost_focus() {
        return None;
    }
    ui.data_mut(|d| d.remove::<String>(key));
    let cancelled = ui.input(|i| i.key_pressed(egui::Key::Escape));
    (!cancelled && check.is_ok() && text != name).then(|| text.trim().to_owned())
}

/// Whether `text` can be the formula of signal `id`, or of a panel control
/// (which may have none).
fn check_text(bus: &Signals, id: Id, text: &str) -> Result<(), String> {
    match bus.control(id) {
        Some(_) if text.trim().is_empty() => Ok(()),
        Some(_) => bus.check_control_formula(id, text),
        None => bus.check_formula(id, text),
    }
}

/// A formula's text: applied when it checks out (syntax, names, no cycle).
pub(super) fn formula_field(ui: &mut egui::Ui, bus: &Signals, id: Id, formula: &mut String, salt: &str) {
    let key = egui::Id::unique(("signal-formula", id, salt));
    // While the field isn't being edited it shows the formula that runs
    // (also after an undo or a load).
    let editing = ui.memory(|m| m.has_focus(key));
    let mut text: String = if editing {
        ui.data(|d| d.get_temp(key)).unwrap_or_else(|| formula.clone())
    } else {
        formula.clone()
    };
    let mut err = None;
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        let r = ui.add(
            egui::TextEdit::singleline(&mut text)
                .id(key)
                .code_editor()
                .desired_width(ui.available_width() - 4.0),
        );
        let r = r.on_hover_text(
            "Other signals by name (spaces as _), $BEATS, $TEMPO, + − × ÷ ^, comparisons, and / or / not, \
             a ? b : c, min max avg clamp mix step pow abs sqrt sin cos floor round fract…",
        );
        if r.changed() {
            match check_text(bus, id, &text) {
                Ok(()) => *formula = text.clone(),
                Err(e) => err = Some(e),
            }
        } else if text != *formula {
            err = check_text(bus, id, &text).err();
        }
        if r.lost_focus() && err.is_some() {
            // Leaving a broken edit: show the formula that runs.
            text = formula.clone();
            err = None;
        }
    });
    if let Some(e) = err {
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            ui.add(
                egui::Label::new(
                    RichText::new(format!("not applied: {e}"))
                        .small()
                        .color(theme::pal(ui).danger),
                )
                .wrap(),
            );
        });
    }
    ui.data_mut(|d| d.insert_temp(key, text));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Drags on a 200 px slider (x 50..250, y 40..60) of a bound 0..1000 parameter.
    struct Slider {
        ctx: egui::Context,
        p: lavmfx_core::RangeParam,
        wheel: widgets::Wheel,
        frames: u32,
    }

    impl Slider {
        fn new(signals: &[Id]) -> Self {
            let mut p = lavmfx_core::RangeParam::new(1, 0.0, 1000.0, 100.0);
            for s in signals {
                p.inputs.get_or_insert_with(Default::default).bind(*s);
            }
            Self {
                ctx: egui::Context::default(),
                p,
                wheel: widgets::Wheel::Linear,
                frames: 0,
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.frames += 1;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 200.0))),
                time: Some(f64::from(self.frames) / 60.0),
                events,
                ..Default::default()
            };
            let (p, wheel) = (&mut self.p, self.wheel);
            let mut out = self.ctx.run_ui(input, |ui| {
                let rect = egui::Rect::from_min_size(egui::pos2(50.0, 40.0), vec2(200.0, 20.0));
                range_handles(ui, rect, (0.0, 1000.0), wheel, p);
            });
            out.textures_delta.clear();
        }

        fn drag(&mut self, from: f32, to: f32) {
            let at = |x: f32| egui::pos2(x, 42.0);
            let button = |x: f32, pressed| egui::Event::PointerButton {
                pos: at(x),
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            self.frame(vec![egui::Event::PointerMoved(at(from))]);
            self.frame(vec![button(from, true)]);
            for k in 1..=10 {
                let x = from + (to - from) * k as f32 / 10.0;
                self.frame(vec![egui::Event::PointerMoved(at(x))]);
            }
            self.frame(vec![button(to, false)]);
            self.frame(vec![]);
        }

        fn range(&self, k: usize) -> (f64, f64) {
            let t = &self.p.inputs.as_ref().unwrap().bindings[k].transform;
            let (lo, hi) = t.range_in(0.0, 1000.0);
            (lo.round(), hi.round())
        }
    }

    #[test]
    fn handles_drag_the_signals_range() {
        let mut s = Slider::new(&[5]);
        s.drag(250.0, 90.0);
        assert_eq!(s.range(0), (0.0, 200.0), "Max from the right end");
        s.drag(50.0, 60.0);
        assert_eq!(s.range(0), (50.0, 200.0), "Min from the left end");
        assert_eq!(s.p.value, 100.0, "the value itself is left alone");
        // Both on one spot: the one on top still moves, taking the other along.
        s.drag(60.0, 90.0);
        assert_eq!(s.range(0), (200.0, 200.0));
        s.drag(90.0, 70.0);
        assert_eq!(s.range(0), (100.0, 100.0));
        // A log slider: half way isn't half the value.
        let mut s = Slider::new(&[5]);
        s.wheel = widgets::Wheel::Log { smallest: 0.1 };
        s.drag(250.0, 150.0);
        assert_eq!(s.range(0), (0.0, 10.0));
    }

    #[test]
    fn handles_belong_to_one_input() {
        let mut s = Slider::new(&[5, 6]);
        s.drag(250.0, 150.0);
        assert_eq!((s.range(0), s.range(1)), ((0.0, 500.0), (0.0, 1000.0)));
        s.ctx.data_mut(|d| d.insert_temp::<Id>(range_of_id(1), 6));
        s.drag(250.0, 200.0);
        assert_eq!((s.range(0), s.range(1)), ((0.0, 500.0), (0.0, 750.0)), "the picked one");
        s.p.inputs.as_mut().unwrap().bindings[1].enabled = false;
        s.drag(150.0, 100.0);
        assert_eq!(s.range(0), (0.0, 250.0), "a switched-off pick falls back");
        // Nothing bound: nothing to drag.
        let mut none = Slider::new(&[]);
        none.drag(250.0, 90.0);
        assert!(none.p.inputs.is_none());
    }

    /// A signal dropped on a math operand takes the number's place; one that
    /// would make a circle doesn't.
    #[test]
    fn a_signal_drops_on_an_operand() {
        let mut ids = lavmfx_core::IdGen::new();
        let mut bus = Signals::default();
        let v = bus.add_value(&mut ids, 0.5);
        let m = bus.add(&mut ids, NodeKind::Math(Box::default()));
        let choices = bus.math_choices(m);
        let drop = |signal: Id| {
            let ctx = egui::Context::default();
            let mut o = Operand::Number(2.0);
            for press in [None, Some(true), Some(false)] {
                let at = egui::pos2(30.0, 15.0);
                let mut events = vec![egui::Event::PointerMoved(at)];
                events.extend(press.map(|pressed| egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                }));
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 100.0))),
                    events,
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    if press.is_some() {
                        egui::DragAndDrop::set_payload(ui.ctx(), SignalDrag(signal));
                    }
                    operand_field(ui, &bus, &choices, &mut o, Some(Op::Multiply));
                });
                out.textures_delta.clear();
            }
            o
        };
        assert_eq!(drop(v), Operand::Signal(v));
        assert_eq!(drop(m), Operand::Number(2.0), "itself");
    }

    #[test]
    fn folds_are_kept_with_the_composition() {
        let ctx = egui::Context::default();
        widgets::set_fold_scope(&ctx, Some("Signals"));
        assert!(!node_open(&ctx, 7), "folded at first");
        set_node_open(&ctx, 7, true);
        assert!(node_open(&ctx, 7) && !node_open(&ctx, 8));
        let saved = widgets::saved_folds(&ctx);
        assert_eq!(saved.len(), 1, "{saved:?}");
        let other = egui::Context::default();
        widgets::set_fold_scope(&other, Some("Signals"));
        widgets::load_folds(&other, &saved);
        assert!(node_open(&other, 7));
        set_node_open(&other, 7, false);
        assert!(widgets::saved_folds(&other).is_empty(), "the default isn't stored");
    }

    /// Right-click › Remove all inputs lets go of a control panel's slider;
    /// one nothing moves is just reset.
    #[test]
    fn right_click_releases_a_slider() {
        let ctx = egui::Context::default();
        let mut p = lavmfx_core::RangeParam::new(1, 0.0, 1.0, 0.0);
        p.set(0.7);
        for signal in [5, 6] {
            p.follow_signal(signal);
        }
        let mut entry = None;
        let mut frame =
            |k: u32, at: egui::Pos2, button: Option<egui::PointerButton>, p: &mut lavmfx_core::RangeParam| {
                let mut events = vec![egui::Event::PointerMoved(at)];
                for pressed in [true, false] {
                    events.extend(button.map(|button| egui::Event::PointerButton {
                        pos: at,
                        button,
                        pressed,
                        modifiers: Default::default(),
                    }));
                }
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 300.0))),
                    time: Some(f64::from(k) * 0.5),
                    events,
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    let (_, r) = ui.allocate_exact_size(vec2(100.0, 40.0), egui::Sense::click_and_drag());
                    release_menu(ui, &r, &mut [p], None);
                });
                out.textures_delta.clear();
                for s in &out.shapes {
                    if let egui::Shape::Text(t) = &s.shape
                        && t.galley.text() == "Remove all inputs"
                    {
                        entry = Some(t.visual_bounding_rect().center());
                    }
                }
                entry
            };
        use egui::PointerButton::{Primary, Secondary};
        let at = egui::pos2(50.0, 20.0);
        frame(0, at, None, &mut p);
        frame(1, at, Some(Secondary), &mut p);
        frame(2, at, None, &mut p);
        let entry = frame(3, at, None, &mut p).expect("the menu is open");
        assert_eq!(p.value, 0.7, "not reset");
        frame(4, entry, None, &mut p);
        frame(5, entry, Some(Primary), &mut p);
        assert!(p.inputs.is_none(), "released");
        assert_eq!(p.value, 0.7, "stays where it is");
        frame(6, at, None, &mut p);
        frame(7, at, None, &mut p);
        frame(8, at, Some(Secondary), &mut p);
        assert_eq!(p.value, 0.0, "nothing moves it: reset");
    }

    #[test]
    fn hover_counts_enabled_inputs() {
        let mut p = lavmfx_core::RangeParam::new(1, 0.0, 1.0, 0.0);
        assert_eq!(inputs_hover(&p), None);
        let inp: &mut ParamInputs = p.inputs.get_or_insert_with(Default::default);
        inp.bind(5);
        inp.bind(6);
        assert_eq!(inputs_hover(&p).as_deref(), Some("2 signal inputs (Last Changed)"));
        p.inputs.as_mut().unwrap().bindings[0].enabled = false;
        assert_eq!(inputs_hover(&p).as_deref(), Some("1 signal input (Last Changed)"));
    }
}

/// A right-click menu on `r` that works on lists too: a combo box or menu
/// button keeps its own popup under the id `Response::context_menu` would
/// use, so that menu opened but its items never took a click.
fn right_click_menu(r: &egui::Response, add: impl FnOnce(&mut egui::Ui)) {
    egui::Popup::context_menu(r)
        .id(r.id.with("lavmfx-right-click"))
        .show(add);
}

#[cfg(test)]
mod unlink_menu_tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn selected_layer_links_show_on_the_selected_layer() {
        let ctx = egui::Context::default();
        let links = Links {
            list: vec![SignalLink {
                signal: 7,
                address: "/composition/selectedlayer/autopilot/next".into(),
                mode: LinkMode::Press,
            }],
            params: HashMap::new(),
            layer: Some(1),
        };
        ctx.data_mut(|d| d.insert_temp(link_registry_id(), LinkRegistry(Arc::new(links))));
        let on = |a: &str| links_to(&ctx, &LearnTarget::Address(a.into()));
        let mine = on("/composition/layers/2/autopilot/next");
        assert_eq!(mine.len(), 1, "layer 2 is selected");
        assert_eq!(
            mine[0].2, "/composition/selectedlayer/autopilot/next",
            "unlinks that address"
        );
        assert!(on("/composition/layers/1/autopilot/next").is_empty());
        assert!(on("/composition/layers/2/autopilot/random").is_empty());
    }

    /// Draw a list (combo box) or a button linked to "/x", with its unlink
    /// menu; where its "Unlink …" item is, and the edits asked for.
    fn frame(ctx: &egui::Context, list: bool, events: Vec<egui::Event>, at: &Cell<egui::Rect>) -> Vec<LinkEdit> {
        let links = Links {
            list: vec![SignalLink {
                signal: 7,
                address: "/x".into(),
                mode: LinkMode::Follow,
            }],
            params: HashMap::new(),
            layer: None,
        };
        ctx.data_mut(|d| d.insert_temp(link_registry_id(), LinkRegistry(Arc::new(links))));
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(600.0, 400.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let r = if list {
                egui::ComboBox::from_id_salt("list")
                    .selected_text("Layer 3")
                    .show_ui(ui, |ui| {
                        let _ = ui.selectable_label(false, "Mask");
                    })
                    .response
            } else {
                ui.button("Press")
            };
            at.set(r.rect);
            link_menu(ui, &r, &LearnTarget::Address("/x".into()));
        });
        out.textures_delta.clear();
        ctx.data_mut(|d| d.remove_temp::<LinkEdits>(link_edits_id()))
            .map(|e| e.0)
            .unwrap_or_default()
    }

    fn click(at: egui::Pos2, button: egui::PointerButton) -> [Vec<egui::Event>; 3] {
        let ev = |pressed| egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: Default::default(),
        };
        [vec![egui::Event::PointerMoved(at)], vec![ev(true)], vec![ev(false)]]
    }

    /// Right-click the control, then click the menu's item.
    fn unlink(list: bool) -> bool {
        let ctx = egui::Context::default();
        let at = Cell::new(egui::Rect::NOTHING);
        frame(&ctx, list, vec![], &at);
        for e in click(at.get().center(), egui::PointerButton::Secondary) {
            frame(&ctx, list, e, &at);
        }
        // The menu opens at the pointer; its only item is just below it.
        let item = at.get().center() + vec2(20.0, 12.0);
        let mut edits = Vec::new();
        for e in click(item, egui::PointerButton::Primary) {
            edits.extend(frame(&ctx, list, e, &at));
        }
        edits
            .iter()
            .any(|e| matches!(e, LinkEdit::Unlink(a, Some(7)) if a == "/x"))
    }

    #[test]
    fn linked_lists_and_buttons_unlink_by_right_click() {
        assert!(unlink(false), "a button");
        assert!(unlink(true), "a list");
    }
}
