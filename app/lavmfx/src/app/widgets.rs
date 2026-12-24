//! Reusable widgets: wheel-aware sliders, the parameter row, choice combos.

use eframe::egui::{self, Color32, RichText, vec2};

/// Combo for a choice param. Options for which `ready` is false (not
/// implemented yet) are shown dimmed with a note. Returns true on change.
pub fn choice_combo_with(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    hover: &str,
    p: &mut lavmfx_core::ChoiceParam,
    ready: impl Fn(&str) -> bool,
) -> bool {
    let shown = if ready(&p.value) {
        RichText::new(&p.value)
    } else {
        RichText::new(format!("{} *", p.value)).weak()
    };
    combo_box(ui, id, hover, shown.into(), p, ready)
}

/// A list `w` wide with its name dim in front of the value, inside the box
/// (empty: only the value). It takes shortcuts and signals.
pub fn named_combo(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    name: &str,
    hover: &str,
    p: &mut lavmfx_core::ChoiceParam,
    ready: impl Fn(&str) -> bool,
    w: f32,
) -> bool {
    let pal = super::theme::pal(ui);
    let font = egui::TextStyle::Button.resolve(ui.style());
    let mut text = egui::text::LayoutJob::default();
    let mut add = |t: &str, color| text.append(t, 0.0, egui::TextFormat::simple(font.clone(), color));
    if !name.is_empty() {
        add(&format!("{name} "), pal.text_weak);
    }
    if ready(&p.value) {
        add(&p.value, pal.text);
    } else {
        add(&format!("{} *", p.value), pal.text_weak);
    }
    let hover = format!("{hover}: {}", p.value);
    let r = ui.scope(|ui| {
        ui.spacing_mut().combo_width = w.max(30.0);
        ui.spacing_mut().button_padding.x = 6.0;
        combo_box(ui, id, &hover, text.into(), p, ready)
    });
    super::shortcuts::learn_target(ui, r.response.rect, super::shortcuts::LearnTarget::Param(p.id));
    r.inner
}

fn combo_box(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    hover: &str,
    shown: egui::WidgetText,
    p: &mut lavmfx_core::ChoiceParam,
    ready: impl Fn(&str) -> bool,
) -> bool {
    let mut sel = None;
    // Fixed width (`spacing.combo_width`); long values end in "…" (full text on
    // hover). In a box of that width: a combo's own width is only its minimum,
    // it cuts its text at the room it has.
    let size = vec2(ui.spacing().combo_width, ui.spacing().interact_size.y);
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        egui::ComboBox::from_id_salt(id)
            .selected_text(shown)
            .width(size.x)
            .truncate()
            .height(400.0)
            .show_ui(ui, |ui| {
                for (i, o) in p.options.iter().enumerate() {
                    let ok = ready(o);
                    let text = if ok { RichText::new(o) } else { RichText::new(o).weak() };
                    let mut r = ui.selectable_label(p.index == i as i32, text);
                    if !ok {
                        r = r.on_hover_text("Not implemented yet: renders as Alpha");
                    }
                    if r.clicked() {
                        sel = Some(i);
                    }
                }
            })
            .response
            .on_hover_text(hover);
    });
    sel.is_some_and(|i| p.select(i))
}

/// Small on/off button (B, S, …). On = accent; "B" (bypass) on = danger.
pub fn toggle(ui: &mut egui::Ui, value: &mut bool, label: &str, hover: &str) {
    toggle_box(ui, value, label, hover, vec2(0.0, 0.0));
}

/// Layer Autopilot buttons: Previous · Off · Next · Random (one lit), and On
/// beat, for layer `li` (from 0). Each can be linked to a signal or learnt
/// (`/composition/layers/{l}/autopilot/next` …).
/// Returns true on change.
pub fn autopilot_buttons(
    ui: &mut egui::Ui,
    li: usize,
    layer: &mut lavmfx_core::Layer,
    ids: &mut lavmfx_core::IdGen,
) -> bool {
    use lavmfx_core::autopilot::Step;
    let cur = layer.autopilot_step();
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
        let target = |cmd: &str| {
            super::shortcuts::LearnTarget::Address(format!("/composition/layers/{}/autopilot/{cmd}", li + 1))
        };
        for (label, step, cmd, hover) in [
            (
                "◀ Prev",
                Some(Step::Previous),
                "previous",
                "Play the layer's clips in reverse order",
            ),
            ("Off", None, "off", "Autopilot off: you're in command"),
            ("Next ▶", Some(Step::Next), "next", "Play the layer's clips in order"),
            (
                "Random",
                Some(Step::Random),
                "random",
                "Play the layer's clips in random order",
            ),
        ] {
            let mut on = cur == step;
            let r = toggle_box(ui, &mut on, label, hover, vec2(52.0, 20.0));
            super::signals_ui::button_target(ui, &r, target(cmd));
            if r.clicked() && cur != step {
                layer.set_autopilot(ids, step);
                changed = true;
            }
        }
        ui.add_space(8.0);
        let mut on_beat = layer.autopilot_on_beat();
        let hover = "Change on the next beat detected on the External FFT input instead of the next bar \
                     (without a beat within a bar it changes anyway)";
        let r = toggle_box(ui, &mut on_beat, "On beat", hover, vec2(52.0, 20.0));
        super::signals_ui::button_target(ui, &r, target("onbeat"));
        if r.clicked() {
            layer.set_autopilot_on_beat(ids, on_beat);
            changed = true;
        }
    });
    changed
}

fn dashboards_id() -> egui::Id {
    egui::Id::unique("dashboards-shown")
}

/// View › Dashboards, for the panels and menus drawn this frame.
pub fn show_dashboards(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(dashboards_id(), on));
}

pub fn dashboards_shown(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp(dashboards_id())).unwrap_or(true)
}

/// A menu of the menu bar. Taller than the window has room for, its items
/// scroll.
pub fn bar_menu<R>(ui: &mut egui::Ui, title: &str, content: impl FnOnce(&mut egui::Ui) -> R) {
    // From under the bar to the window's bottom, less the menu's frame.
    let under = ui.next_widget_position().y + ui.spacing().interact_size.y / 2.0;
    let room = (ui.ctx().content_rect().bottom() - under - 24.0).max(80.0);
    let r = ui.menu_button(title, |ui| {
        // The items' size without a scroll bar, from the frame before.
        let id = ui.scope_id().with("menu-size");
        let size: egui::Vec2 = ui.data(|d| d.get_temp(id)).unwrap_or_default();
        let now = if size.y > room {
            ui.set_min_width(size.x + ui.spacing().scroll.allocated_width());
            let out = egui::ScrollArea::vertical().max_height(room).show(ui, content);
            vec2(size.x, out.content_size.y)
        } else {
            content(ui);
            ui.min_size()
        };
        if now != size {
            ui.data_mut(|d| d.insert_temp(id, now));
            ui.ctx().request_repaint();
        }
    });
    // Debug: `LAVMFX_SCREENSHOT_MENU=View` opens that menu.
    if ui.input(|i| i.time) < 3.0 && std::env::var("LAVMFX_SCREENSHOT_MENU").is_ok_and(|m| m == title) {
        egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&r.response));
    }
}

/// [`toggle`] with a minimum size (the grid's big B / S squares).
pub fn toggle_box(ui: &mut egui::Ui, value: &mut bool, label: &str, hover: &str, size: egui::Vec2) -> egui::Response {
    let pal = super::theme::pal(ui);
    let (fill, text) = match (*value, label) {
        (false, _) => (pal.button, pal.text),
        (true, "B" | "Bypass" | "BLACKOUT") => (pal.danger, pal.overlay_text),
        (true, _) => (pal.accent, pal.on_accent),
    };
    let text = if size.y > 20.0 {
        RichText::new(label).color(text)
    } else {
        RichText::new(label).small().color(text)
    };
    let b = egui::Button::new(text).fill(fill).min_size(size);
    let r = ui.add(b).on_hover_text(hover);
    if r.clicked() {
        *value = !*value;
    }
    r
}

/// A [`section`] with a blend mode and on / off switches in its band, there
/// when it's folded too. Switches: value, letter, hover text (its full name).
pub fn section_with_states(
    ui: &mut egui::Ui,
    title: &str,
    blend: Option<RowCombo>,
    states: &mut [(&mut bool, &str, &str)],
    body: impl FnOnce(&mut egui::Ui),
) {
    const SWITCH_W: f32 = 24.0;
    let s = section_header(ui, title, title, true, false);
    {
        // Right of the part of the band that folds.
        let room = s.header.width() - LABEL_W - 24.0;
        let ui = &mut band_right(ui, s.header, room.max(0.0));
        ui.spacing_mut().item_spacing.x = 2.0;
        for (value, letter, hover) in states.iter_mut().rev() {
            toggle_box(ui, value, letter, hover, vec2(SWITCH_W, 18.0));
        }
        if let Some(c) = blend {
            ui.add_space(6.0);
            let w = ui.available_width().min(ui.spacing().combo_width);
            c.show(ui, w.max(30.0));
        }
    }
    if s.open {
        ui.add_space(2.0);
        body(ui);
        ui.add_space(2.0);
    }
}

/// Icons drawn as shapes (the default fonts lack ◀ ⏸ ▶ ✕).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Back,
    Pause,
    Forward,
    /// Previous / next clip (bar + triangle).
    PrevClip,
    NextClip,
    Close,
    Undo,
    Redo,
    /// One frame back / on (small triangle).
    StepBack,
    StepForward,
    Stop,
    /// In / out point at the playhead (an arrow against a bar).
    TrimIn,
    TrimOut,
    /// Pan tool.
    Hand,
    /// Snapping.
    Magnet,
    Grid,
    /// Mask / polygon shapes (the Add menu and Input Mask buttons).
    ShapeRect,
    ShapeEllipse,
    ShapeTriangle,
    ShapeHexagon,
    /// Free-hand points.
    Pen,
    /// Triangles pointing up / down (move up, move down, unfolded).
    Up,
    Down,
}

/// `r` was pressed just now: acts as the mouse goes down, not when it's let
/// go, for buttons that have to be in time. The keyboard's click counts too.
pub fn pressed(ui: &egui::Ui, r: &egui::Response) -> bool {
    let (down, up) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.any_released()));
    if down {
        // A quick tap can be down and up within one frame.
        r.is_pointer_button_down_on() || r.clicked()
    } else {
        r.clicked() && !up
    }
}

/// Flat icon button; `on` = accent fill.
pub fn icon_button(ui: &mut egui::Ui, icon: Icon, on: bool, size: egui::Vec2, enabled: bool) -> egui::Response {
    let pal = super::theme::pal(ui);
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, r) = ui.allocate_exact_size(size, sense);
    let bg = if on {
        pal.accent
    } else if enabled && r.hovered() {
        pal.button_hover
    } else {
        pal.button
    };
    let fg = if on {
        pal.on_accent
    } else if enabled {
        pal.text
    } else {
        pal.text_weak
    };
    let p = ui.painter();
    p.rect_filled(rect, super::theme::RADIUS as f32, bg);
    let c = rect.center();
    let k = (size.x.min(size.y) / 24.0).clamp(0.45, 1.2);
    match icon {
        Icon::Back | Icon::Forward => {
            let d = if icon == Icon::Forward { 1.0 } else { -1.0 };
            p.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(c.x - 4.0 * k * d, c.y - 6.0 * k),
                    egui::pos2(c.x + 5.0 * k * d, c.y),
                    egui::pos2(c.x - 4.0 * k * d, c.y + 6.0 * k),
                ],
                fg,
                egui::Stroke::NONE,
            ));
        }
        Icon::PrevClip | Icon::NextClip => {
            let d = if icon == Icon::NextClip { 1.0 } else { -1.0 };
            p.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(c.x - 3.5 * k * d, c.y - 5.5 * k),
                    egui::pos2(c.x + 3.0 * k * d, c.y),
                    egui::pos2(c.x - 3.5 * k * d, c.y + 5.5 * k),
                ],
                fg,
                egui::Stroke::NONE,
            ));
            let x = c.x + 3.5 * k * d;
            p.rect_filled(
                egui::Rect::from_center_size(egui::pos2(x + 0.75 * k * d, c.y), vec2(2.0 * k, 11.0 * k)),
                0.0,
                fg,
            );
        }
        Icon::StepBack | Icon::StepForward => {
            let d = if icon == Icon::StepForward { 1.0 } else { -1.0 };
            p.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(c.x - 2.0 * k * d, c.y - 3.5 * k),
                    egui::pos2(c.x + 3.0 * k * d, c.y),
                    egui::pos2(c.x - 2.0 * k * d, c.y + 3.5 * k),
                ],
                fg,
                egui::Stroke::NONE,
            ));
        }
        Icon::Stop => {
            p.rect_filled(egui::Rect::from_center_size(c, vec2(9.0 * k, 9.0 * k)), 0.0, fg);
        }
        Icon::TrimIn | Icon::TrimOut => {
            let d = if icon == Icon::TrimOut { 1.0 } else { -1.0 };
            let st = egui::Stroke::new(1.6, fg);
            let bar = c.x + 6.0 * k * d;
            p.vline(bar, c.y - 6.0 * k..=c.y + 6.0 * k, st);
            p.line_segment([egui::pos2(c.x - 6.0 * k * d, c.y), egui::pos2(c.x, c.y)], st);
            p.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(c.x - 1.0 * k * d, c.y - 4.0 * k),
                    egui::pos2(c.x + 4.0 * k * d, c.y),
                    egui::pos2(c.x - 1.0 * k * d, c.y + 4.0 * k),
                ],
                fg,
                egui::Stroke::NONE,
            ));
        }
        Icon::Pause => {
            for dx in [-3.5, 1.5] {
                p.rect_filled(
                    egui::Rect::from_min_size(egui::pos2(c.x + dx * k, c.y - 6.0 * k), vec2(2.5 * k, 12.0 * k)),
                    0.0,
                    fg,
                );
            }
        }
        Icon::Undo | Icon::Redo => {
            // Arc with an arrowhead at its left (undo) / right (redo) end.
            let d = if icon == Icon::Redo { -1.0 } else { 1.0 };
            let st = egui::Stroke::new(1.8, fg);
            let r = 5.5 * k;
            let centre = egui::pos2(c.x, c.y + 2.0 * k);
            let pts: Vec<_> = (0..=12)
                .map(|i| {
                    let a = std::f32::consts::PI * (i as f32 / 12.0);
                    egui::pos2(centre.x - d * r * a.cos(), centre.y - r * a.sin())
                })
                .collect();
            let tip = pts[0];
            p.add(egui::Shape::line(pts, st));
            p.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(tip.x - 3.5 * k, tip.y - 1.0 * k),
                    egui::pos2(tip.x + 3.5 * k, tip.y - 1.0 * k),
                    egui::pos2(tip.x, tip.y + 4.0 * k),
                ],
                fg,
                egui::Stroke::NONE,
            ));
        }
        Icon::Hand => {
            let st = egui::Stroke::new(1.6 * k.max(0.8), fg);
            for (i, h) in [5.0, 7.0, 7.0, 5.5].iter().enumerate() {
                let x = c.x - 4.5 * k + i as f32 * 3.0 * k;
                p.line_segment([egui::pos2(x, c.y), egui::pos2(x, c.y - h * k)], st);
            }
            p.line_segment(
                [
                    egui::pos2(c.x - 6.0 * k, c.y - 1.0 * k),
                    egui::pos2(c.x - 4.5 * k, c.y + 2.0 * k),
                ],
                st,
            );
            p.rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(c.x - 5.5 * k, c.y - 1.0 * k),
                    egui::pos2(c.x + 5.5 * k, c.y + 6.0 * k),
                ),
                2.5 * k,
                fg,
            );
        }
        Icon::Magnet => {
            // Horseshoe: two legs and a half ring at the bottom, tips marked.
            let w = 3.0 * k;
            let r = 5.0 * k;
            let st = egui::Stroke::new(w, fg);
            let base = egui::pos2(c.x, c.y + 0.5 * k);
            let arc: Vec<_> = (0..=12)
                .map(|i| {
                    let a = std::f32::consts::PI * (i as f32 / 12.0);
                    egui::pos2(base.x - r * a.cos(), base.y + r * a.sin())
                })
                .collect();
            p.add(egui::Shape::line(arc, st));
            for x in [base.x - r, base.x + r] {
                p.line_segment([egui::pos2(x, base.y), egui::pos2(x, c.y - 4.0 * k)], st);
                p.rect_filled(
                    egui::Rect::from_center_size(egui::pos2(x, c.y - 5.5 * k), vec2(w, 2.0 * k)),
                    0.0,
                    if on { pal.text_strong } else { pal.accent },
                );
            }
        }
        Icon::ShapeRect | Icon::ShapeEllipse | Icon::ShapeTriangle | Icon::ShapeHexagon => {
            let st = egui::Stroke::new(1.5, fg);
            let r = 6.0 * k;
            match icon {
                Icon::ShapeRect => {
                    p.rect_stroke(
                        egui::Rect::from_center_size(c, vec2(2.0 * r, 2.0 * r)),
                        0.0,
                        st,
                        egui::StrokeKind::Middle,
                    );
                }
                Icon::ShapeEllipse => {
                    p.circle_stroke(c, r, st);
                }
                _ => {
                    let n = if icon == Icon::ShapeTriangle { 3 } else { 6 };
                    let pts = (0..n)
                        .map(|i| {
                            let a = (i as f32 * 360.0 / n as f32 - 90.0).to_radians();
                            egui::pos2(
                                c.x + r * a.cos(),
                                c.y + r * 1.05 * a.sin() + if n == 3 { 1.5 * k } else { 0.0 },
                            )
                        })
                        .collect();
                    p.add(egui::Shape::closed_line(pts, st));
                }
            }
        }
        Icon::Pen => {
            // A pencil: shaft from top-right to the tip at bottom-left.
            let st = egui::Stroke::new(2.2 * k.max(0.8), fg);
            let (a, b) = (
                egui::pos2(c.x + 5.0 * k, c.y - 5.0 * k),
                egui::pos2(c.x - 3.0 * k, c.y + 3.0 * k),
            );
            p.line_segment([a, b], st);
            p.add(egui::Shape::convex_polygon(
                vec![
                    b + vec2(-1.5 * k, -1.5 * k),
                    b + vec2(1.5 * k, 1.5 * k),
                    egui::pos2(c.x - 6.0 * k, c.y + 6.0 * k),
                ],
                fg,
                egui::Stroke::NONE,
            ));
        }
        Icon::Grid => {
            let st = egui::Stroke::new(1.2, fg);
            let s = 6.0 * k;
            for i in 0..4 {
                let t = -s + i as f32 * (2.0 * s / 3.0);
                p.line_segment([egui::pos2(c.x + t, c.y - s), egui::pos2(c.x + t, c.y + s)], st);
                p.line_segment([egui::pos2(c.x - s, c.y + t), egui::pos2(c.x + s, c.y + t)], st);
            }
        }
        Icon::Up | Icon::Down => {
            let d = if icon == Icon::Down { 1.0 } else { -1.0 };
            p.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(c.x - 6.0 * k, c.y - 4.0 * k * d),
                    egui::pos2(c.x + 6.0 * k, c.y - 4.0 * k * d),
                    egui::pos2(c.x, c.y + 5.0 * k * d),
                ],
                fg,
                egui::Stroke::NONE,
            ));
        }
        Icon::Close => {
            let s = 4.0 * k;
            let st = egui::Stroke::new(1.6, fg);
            p.line_segment([egui::pos2(c.x - s, c.y - s), egui::pos2(c.x + s, c.y + s)], st);
            p.line_segment([egui::pos2(c.x - s, c.y + s), egui::pos2(c.x + s, c.y - s)], st);
        }
    }
    r
}

/// How the mouse wheel steps a slider.
#[derive(Clone, Copy)]
pub enum Wheel {
    /// 4 % of the range per notch.
    Linear,
    /// 4 % of the log scale per notch (matches `Slider::logarithmic`);
    /// below `smallest` the value snaps to the range minimum.
    Log { smallest: f64 },
}

impl Wheel {
    /// Where `v` sits along a `min..max` slider, 0..1 (log like the wheel steps).
    fn to_t(self, v: f64, min: f64, max: f64) -> f64 {
        match self {
            Wheel::Linear => ((v - min) / (max - min).max(1e-12)).clamp(0.0, 1.0),
            Wheel::Log { smallest } => {
                let lo = min.max(smallest);
                if v < lo {
                    0.0
                } else {
                    ((v / lo).ln() / (max / lo).ln()).clamp(0.0, 1.0)
                }
            }
        }
    }

    /// The value at `t` (0..1) along a `min..max` slider.
    fn value_at(self, t: f64, min: f64, max: f64) -> f64 {
        match self {
            Wheel::Linear => min + t * (max - min),
            Wheel::Log { smallest } => {
                let lo = min.max(smallest);
                if t <= 0.0 {
                    min
                } else {
                    lo * (t * (max / lo).ln()).exp()
                }
            }
        }
    }
}

/// Fraction of the range one wheel notch moves; Shift = fine.
const WHEEL_STEP: f64 = 0.04;
const WHEEL_FINE: f64 = 0.004;
/// Trackpads report points; this many points count as one notch.
const WHEEL_POINTS_PER_NOTCH: f32 = 30.0;

/// `value` moved by `step` (fraction of the slider's travel), clamped to min..=max.
pub fn wheel_step(value: f64, min: f64, max: f64, wheel: Wheel, step: f64) -> f64 {
    match wheel {
        Wheel::Linear => value + step * (max - min),
        Wheel::Log { smallest } => {
            let lo = min.max(smallest);
            let span = (max / lo).ln();
            if value < lo {
                if step > 0.0 { lo } else { min }
            } else {
                let t = (value / lo).ln() / span + step;
                if t < 0.0 { min } else { lo * (t.min(1.0) * span).exp() }
            }
        }
    }
    .clamp(min, max)
}

/// A slider's filled part, up to the value: `color` toned down towards the
/// rail, so the value line and text on the slider stay readable.
fn fill_color(rail: Color32, color: Color32) -> Color32 {
    rail.lerp_to_gamma(color, 0.45)
}

/// Flat slider (dark rail filled up to the value, accent line at it) that
/// also follows the mouse wheel while hovered: up/right = more. Click or drag
/// sets the value; the wheel is consumed, so panels behind it don't scroll.
/// `changed()` covers wheel changes too. Size: `spacing.slider_width` along
/// the slider, a row high across it.
pub fn wheel_slider(
    ui: &mut egui::Ui,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    wheel: Wheel,
    vertical: bool,
) -> egui::Response {
    let len = ui.spacing().slider_width.max(8.0);
    let size = if vertical {
        vec2(14.0, len)
    } else {
        vec2(len, super::theme::ROW_H)
    };
    slider_impl(ui, value, range, wheel, vertical, size, None, None, true, true)
}

/// The value written on a slider, over its fill. Left of the middle: the
/// value line of a parameter at rest (0, half or full) isn't there.
fn slider_text(ui: &egui::Ui, rect: egui::Rect, text: &str) {
    if ui.is_rect_visible(rect) {
        let color = super::theme::pal(ui).text_strong;
        let painter = ui.painter_at(rect);
        let g = painter.layout_no_wrap(text.to_owned(), egui::FontId::proportional(12.0), color);
        // Not over the line of a Speed at 1 (a tenth of the way) either.
        let left = (rect.width() * 0.3 - g.size().x / 2.0).max(rect.width() * 0.12 + 2.0);
        let at = egui::pos2(rect.left() + left, rect.center().y - g.size().y / 2.0);
        painter.galley(at, g, color);
    }
}

/// The name at the left of a slider and the value at its right, `note` dim
/// before the value while there's room; a name that's too long is cut.
fn slider_name(ui: &egui::Ui, rect: egui::Rect, name: &str, note: &str, value: &str) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let pal = super::theme::pal(ui);
    let painter = ui.painter_at(rect);
    let font = egui::FontId::proportional(12.0);
    let mid = |g: &egui::Galley| rect.center().y - g.size().y / 2.0;
    let v = painter.layout_no_wrap(value.to_owned(), font.clone(), pal.text_strong);
    let mut right = rect.right() - 5.0 - v.size().x;
    painter.galley(egui::pos2(right, mid(&v)), v, pal.text_strong);
    // Right of the line of a Speed at 1, a tenth of the way.
    let left = rect.left() + (rect.width() * 0.1 + 4.0).clamp(5.0, 40.0);
    let g = painter.layout_no_wrap(name.to_owned(), font, pal.text);
    if !note.is_empty() {
        let n = painter.layout_no_wrap(note.to_owned(), egui::FontId::proportional(11.0), pal.text);
        let at = right - 6.0 - n.size().x;
        if at > left + g.size().x + 6.0 {
            painter.galley(egui::pos2(at, mid(&n)), n, pal.text);
            right = at;
        }
    }
    let room = egui::Rect::from_min_max(egui::pos2(left, rect.top()), egui::pos2(right - 4.0, rect.bottom()));
    painter
        .with_clip_rect(room.intersect(ui.clip_rect()))
        .galley(egui::pos2(left, mid(&g)), g, pal.text);
}

/// Where a volume (dB) sits on its fader, 0..1: √(amplitude / max), 0 dB a
/// bit below the middle.
pub fn volume_to_t(p: &lavmfx_core::RangeParam, db: f64) -> f64 {
    if db <= p.min {
        0.0
    } else {
        10f64.powf((db - p.max) / 40.0)
    }
}

/// The volume (dB) at `t` on its fader.
pub fn t_to_volume(p: &lavmfx_core::RangeParam, t: f64) -> f64 {
    if t <= 1e-4 {
        p.min
    } else {
        (p.max + 40.0 * t.log10()).clamp(p.min, p.max)
    }
}

/// How a [`rail_fader`] looks and moves.
pub struct Rail {
    color: Color32,
    /// Volume in dB, on the mixer faders' curve.
    volume: bool,
}

impl Rail {
    pub fn opacity() -> Self {
        Self {
            color: super::theme::cur().accent,
            volume: false,
        }
    }

    pub fn volume() -> Self {
        Self {
            color: super::theme::cur().audio,
            volume: true,
        }
    }
}

/// An upright fader filling `rect`: name and value written up the rail, the
/// animation cogwheel at its foot. Click to type, double-click or right-click
/// for the default. What moves it is drawn by the caller.
pub fn rail_fader(ui: &mut egui::Ui, rect: egui::Rect, name: &str, p: &mut lavmfx_core::RangeParam, look: Rail) {
    let layout = egui::Layout::top_down(egui::Align::Center);
    let mut ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(layout)
            .id_salt(("rail", p.id)),
    );
    ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
    let ui = &mut ui;
    let to_t = |p: &lavmfx_core::RangeParam, v: f64| {
        if look.volume {
            volume_to_t(p, v)
        } else {
            (v - p.min) / (p.max - p.min).max(1e-12)
        }
    };
    let mut t = to_t(p, p.value);
    let size = vec2(rect.width(), (rect.height() - ROW_H).max(20.0));
    let cap = Some(("", look.color));
    let r = slider_impl(ui, &mut t, 0.0..=1.0, Wheel::Linear, true, size, cap, None, true, false);
    let driven = p.is_driven();
    if r.changed() && !driven {
        p.set(if look.volume {
            t_to_volume(p, t)
        } else {
            p.min + t * (p.max - p.min)
        });
    }
    let text = format!("{name} {}", fmt_value(p));
    if ui.is_rect_visible(r.rect) {
        let color = super::theme::pal(ui).text_strong;
        let painter = ui.painter_at(r.rect);
        let g = painter.layout_no_wrap(text.clone(), egui::FontId::proportional(11.0), color);
        let at = egui::pos2(r.rect.center().x - g.size().y / 2.0, r.rect.bottom() - 4.0);
        painter.add(egui::epaint::TextShape::new(at, g, color).with_angle(-std::f32::consts::FRAC_PI_2));
    }
    let r = r.on_hover_text(format!("{text} · click: type a value · right-click: reset"));
    if !driven {
        let mut v = p.value;
        let (shown, typed) = (p.clone(), p.clone());
        let field = egui::DragValue::new(&mut v)
            .range(p.min..=p.max)
            .speed((p.max - p.min) / 300.0)
            .custom_formatter(move |x, _| {
                let mut q = shown.clone();
                q.value = x;
                fmt_value(&q)
            })
            .custom_parser(move |t| parse_value(&typed, t));
        if value_popup(&r, field) {
            p.set(v);
        }
        if r.double_clicked()
            && let Some(d) = p.default
        {
            p.set(d);
        }
    }
    let default = p.default;
    super::signals_ui::fader_target(ui, &r, p, default);
    super::takeover::mark(ui, r.rect, p.id, true, |t| to_t(p, p.min + t * (p.max - p.min)));
    drive_menu(ui, p);
}

/// [`wheel_slider`] with its own value-line colour and no value box on a
/// click (the caller opens its own).
fn wheel_slider_line(
    ui: &mut egui::Ui,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    wheel: Wheel,
    vertical: bool,
    line_color: Option<Color32>,
) -> egui::Response {
    let len = ui.spacing().slider_width.max(8.0);
    let size = if vertical {
        vec2(14.0, len)
    } else {
        vec2(len, super::theme::ROW_H)
    };
    slider_impl(ui, value, range, wheel, vertical, size, None, line_color, true, false)
}

/// A slider between two sides (A / B), as wide as [`wheel_slider`]: neither
/// side is "more", so it isn't filled.
pub fn balance_slider(ui: &mut egui::Ui, value: &mut f64, range: std::ops::RangeInclusive<f64>) -> egui::Response {
    let size = vec2(ui.spacing().slider_width.max(8.0), super::theme::ROW_H);
    slider_impl(ui, value, range, Wheel::Linear, false, size, None, None, false, true)
}

/// [`wheel_slider`] over 0..1 filling `size` (a control panel's sliders).
pub fn area_slider(ui: &mut egui::Ui, value: &mut f64, vertical: bool, size: egui::Vec2) -> egui::Response {
    slider_impl(
        ui,
        value,
        0.0..=1.0,
        Wheel::Linear,
        vertical,
        size,
        None,
        None,
        true,
        true,
    )
}

/// One cell of a [`slot_strip`].
pub struct SlotCell<'a> {
    pub name: &'a str,
    /// Nothing in it: dim, not clickable.
    pub empty: bool,
    /// Plays now.
    pub on: bool,
}

/// `name · strip` row: a row of slots drawn as cells as wide as the panel
/// (thin ones when there are many), each with its name when it fits; a
/// click picks one. The strip is a control of its own (`target`, learned
/// from its name at the left): a fader or signal sweeps over the slots.
/// Each cell is one too (`cell(i)`, learned from the cell): a pad mapped
/// there picks that slot.
pub fn slot_strip(
    ui: &mut egui::Ui,
    label: &str,
    cells: &[SlotCell],
    hover: &str,
    target: super::shortcuts::LearnTarget,
    cell: impl Fn(usize) -> Option<super::shortcuts::LearnTarget>,
) -> Option<usize> {
    let mut picked = None;
    label_row(ui, label, |ui| {
        let size = vec2(ui.available_width(), ROW_H - 4.0);
        let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click());
        let pal = super::theme::pal(ui);
        let w = rect.width() / cells.len().max(1) as f32;
        let gap = if w > 6.0 { 1.0 } else { 0.0 };
        let at = |p: egui::Pos2| (((p.x - rect.left()) / w).max(0.0) as usize).min(cells.len().saturating_sub(1));
        let over = r.hover_pos().map(at).filter(|&i| i < cells.len());
        let font = egui::FontId::proportional(11.0);
        for (i, c) in cells.iter().enumerate() {
            let x = rect.left() + w * i as f32;
            let place = egui::Rect::from_min_max(egui::pos2(x, rect.top()), egui::pos2(x + w - gap, rect.bottom()));
            let fill = match (c.on, c.empty) {
                (true, _) => pal.accent,
                (_, true) => pal.button.gamma_multiply(0.35),
                _ if over == Some(i) => pal.button.gamma_multiply(1.5),
                _ => pal.button,
            };
            ui.painter().rect_filled(place, 2.0, fill);
            // The name when the cell has room for a few letters.
            if !c.empty && place.width() > 28.0 && !c.name.trim().is_empty() {
                let color = if c.on { pal.text_strong } else { pal.text };
                let mut job = egui::text::LayoutJob::simple_singleline(c.name.trim().into(), font.clone(), color);
                job.wrap = egui::text::TextWrapping::truncate_at_width(place.width() - 6.0);
                let galley = ui.painter().layout_job(job);
                let pos = place.center() - galley.size() / 2.0;
                ui.painter().with_clip_rect(place).galley(pos, galley, color);
            }
            if !c.empty
                && let Some(t) = cell(i)
            {
                super::shortcuts::learn_target(ui, place, t);
            }
        }
        let r = match over.map(|i| (i, &cells[i])) {
            Some((i, c)) if !c.empty => r.on_hover_text(format!("{}: {}\n{hover}", i + 1, c.name)),
            Some((i, _)) => r.on_hover_text(format!("{}: empty\n{hover}", i + 1)),
            None => r,
        };
        if r.clicked() {
            picked = over.filter(|&i| !cells[i].empty);
        }
        // The whole row (its name too) is the strip's own control; the
        // cells, smaller, win where they are.
        super::signals_ui::button_target(ui, &r, target.clone());
        super::shortcuts::learn_area(ui, ui.min_rect(), target);
    });
    picked
}

/// Vertical mixer fader of `size`: the flat slider's rail with the value
/// line in `color` (`pal.button` = switched off: grey) and `label` (may be
/// empty) at its foot. Drag / wheel move it like
/// [`wheel_slider`]; a plain click is left to the caller (no value box jump).
pub fn cap_fader(
    ui: &mut egui::Ui,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    size: egui::Vec2,
    label: &str,
    color: Color32,
) -> egui::Response {
    slider_impl(
        ui,
        value,
        range,
        Wheel::Linear,
        true,
        size,
        Some((label, color)),
        None,
        true,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
fn slider_impl(
    ui: &mut egui::Ui,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    wheel: Wheel,
    vertical: bool,
    size: egui::Vec2,
    cap: Option<(&str, Color32)>,
    line_color: Option<Color32>,
    filled: bool,
    value_box: bool,
) -> egui::Response {
    let (min, max) = (*range.start(), *range.end());
    let (rect, mut r) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    let to_t = |v: f64| wheel.to_t(v, min, max);
    let from_t = |t: f64| wheel.value_at(t, min, max);
    wheel_zone(ui, rect);
    // Drag = relative (no jump to the pointer; Shift = fine), like the drive's
    // range handles. Sub-pixel progress is kept in temp memory.
    if r.enabled() && r.dragged() {
        let d = r.drag_delta();
        let len = if vertical { rect.height() } else { rect.width() }.max(1.0);
        let mut dt = (if vertical { -d.y } else { d.x } / len) as f64;
        if ui.input(|i| i.modifiers.shift) {
            dt *= 0.1;
        }
        let key = r.id.with("drag-t");
        let t0: f64 = if r.drag_started() {
            to_t(*value)
        } else {
            ui.data(|m| m.get_temp(key)).unwrap_or_else(|| to_t(*value))
        };
        let t = (t0 + dt).clamp(0.0, 1.0);
        ui.data_mut(|m| m.insert_temp(key, t));
        let nv = from_t(t).clamp(min, max);
        if nv != *value {
            *value = nv;
            r.mark_changed();
        }
    }
    // Click (no drag): the pointer jumps to the playhead and a value box opens.
    if r.enabled() && r.clicked() && cap.is_none() {
        let t = to_t(*value) as f32;
        let at = if vertical {
            egui::pos2(rect.center().x, rect.bottom() - t * rect.height())
        } else {
            egui::pos2(rect.left() + t * rect.width(), rect.center().y)
        };
        warp_pointer(ui.ctx(), at);
    }
    if value_box && slider_value_popup(&r, value, min, max) {
        r.mark_changed();
    }
    if let Some((label, color)) = cap.filter(|_| ui.is_rect_visible(rect)) {
        // The flat slider's look (dark rail, a line at the value) in the
        // fader's colour, its letter at the foot of the rail.
        let pal = super::theme::pal(ui);
        let rail = rect.shrink2(vec2(1.0, 0.0));
        let fill = if r.hovered() || r.dragged() {
            pal.button
        } else {
            pal.field
        };
        ui.painter().rect_filled(rail, super::theme::RADIUS as f32, fill);
        let off = color == pal.button;
        let col = if off { pal.text_weak } else { color };
        let t = to_t(*value) as f32;
        let y = rail.bottom() - t * rail.height();
        let below = egui::Rect::from_min_max(egui::pos2(rail.left(), y), rail.max);
        let tone = fill_color(fill, col);
        ui.painter().rect_filled(below, super::theme::RADIUS as f32, tone);
        let line = egui::Rect::from_min_max(egui::pos2(rail.left(), y - 1.5), egui::pos2(rail.right(), y + 1.5));
        ui.painter().rect_filled(line.intersect(rail), 0.0, col);
        if !label.is_empty() {
            ui.painter().text(
                egui::pos2(rail.center().x, rail.bottom() - 2.0),
                egui::Align2::CENTER_BOTTOM,
                label,
                egui::FontId::proportional(10.0),
                if off { pal.text_weak } else { pal.text_strong },
            );
        }
    } else if ui.is_rect_visible(rect) {
        let pal = super::theme::pal(ui);
        let rail = if vertical {
            rect.shrink2(vec2(2.0, 0.0))
        } else {
            rect.shrink2(vec2(0.0, 3.0))
        };
        let fill = if r.hovered() || r.dragged() {
            pal.button
        } else {
            pal.field
        };
        ui.painter().rect_filled(rail, super::theme::RADIUS as f32, fill);
        let t = to_t(*value) as f32;
        let col = if r.enabled() {
            line_color.unwrap_or(pal.accent)
        } else {
            pal.text_weak
        };
        let (line, below) = if vertical {
            let y = rail.bottom() - t * rail.height();
            (
                egui::Rect::from_min_max(egui::pos2(rail.left(), y - 1.5), egui::pos2(rail.right(), y + 1.5)),
                egui::Rect::from_min_max(egui::pos2(rail.left(), y), rail.max),
            )
        } else {
            let x = rail.left() + t * rail.width();
            (
                egui::Rect::from_min_max(egui::pos2(x - 1.5, rail.top()), egui::pos2(x + 1.5, rail.bottom())),
                egui::Rect::from_min_max(rail.min, egui::pos2(x, rail.bottom())),
            )
        };
        if filled {
            ui.painter()
                .rect_filled(below, super::theme::RADIUS as f32, fill_color(fill, col));
        }
        ui.painter().rect_filled(line.intersect(rail.expand(1.5)), 0.0, col);
    }
    if !r.contains_pointer() || !r.enabled() || wheel_latched(ui.ctx()) {
        return r;
    }
    let (notches, fine) = take_wheel(ui);
    if notches == 0.0 {
        return r;
    }
    let step = notches * if fine { WHEEL_FINE } else { WHEEL_STEP };
    let new = wheel_step(*value, min, max, wheel, step);
    if new != *value {
        *value = new;
        r.mark_changed();
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn volume_fader_goes_there_and_back() {
        let mut ids = lavmfx_core::IdGen::default();
        let p = lavmfx_core::RangeParam::new(ids.alloc(), -192.0, 12.0, 0.0);
        assert_eq!((volume_to_t(&p, -192.0), volume_to_t(&p, 12.0)), (0.0, 1.0));
        assert_eq!((t_to_volume(&p, 0.0), t_to_volume(&p, 1.0)), (-192.0, 12.0));
        for db in [-60.0, -6.0, 0.0, 6.0] {
            assert!((t_to_volume(&p, volume_to_t(&p, db)) - db).abs() < 1e-9, "{db}");
        }
        let unity = volume_to_t(&p, 0.0);
        assert!((0.45..0.55).contains(&unity), "0 dB near the middle: {unity}");
    }

    #[test]
    fn section_order_keeps_new_and_drops_gone_titles() {
        let seen = v(&["Dashboard", "Layer", "Video", "Audio", "Effects"]);
        assert_eq!(effective_order(&[], &seen), seen, "nothing saved: code order");
        // Saved before Audio existed, and with a title that's gone now.
        let saved = v(&["Video", "Gone", "Dashboard", "Layer", "Effects"]);
        assert_eq!(
            effective_order(&saved, &seen),
            v(&["Video", "Audio", "Dashboard", "Layer", "Effects"]),
            "Audio after its code predecessor (Video)"
        );
        let first_new = v(&["New", "Video"]);
        assert_eq!(effective_order(&v(&["Video"]), &first_new), v(&["New", "Video"]));
    }

    /// Clicking a slider and typing replaces its value, every time the box
    /// opens (not only the first), whatever closed it before.
    #[test]
    fn a_clicked_slider_is_ready_to_type_over() {
        let ctx = egui::Context::default();
        let mut v = 7.0;
        let mut time = 0.0;
        let mut frame = |events: Vec<egui::Event>, v: &mut f64| {
            time += 0.5; // clicks this far apart aren't double clicks
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 300.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut rect = egui::Rect::NOTHING;
            let mut out = ctx.run_ui(input, |ui| {
                rect = wheel_slider(ui, v, 0.0..=60.0, Wheel::Linear, false).rect;
            });
            out.textures_delta.clear();
            rect
        };
        let rect = frame(vec![], &mut v);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        let at = rect.center();
        let outside = egui::pos2(390.0, 290.0);
        for (typed, value) in [("9", 9.0), ("12", 12.0), ("3.5", 3.5), ("40", 40.0)] {
            frame(vec![egui::Event::PointerMoved(at)], &mut v);
            frame(vec![button(at, true)], &mut v);
            frame(vec![button(at, false)], &mut v);
            frame(vec![], &mut v);
            frame(vec![egui::Event::Text(typed.into())], &mut v);
            if value == 12.0 {
                frame(vec![egui::Event::PointerMoved(outside)], &mut v);
                frame(vec![button(outside, true)], &mut v);
                frame(vec![button(outside, false)], &mut v);
            } else {
                frame(vec![key(egui::Key::Enter)], &mut v);
            }
            frame(vec![], &mut v);
            assert_eq!(v, value, "typed {typed}");
        }
    }

    #[test]
    fn section_moves() {
        let o = v(&["A", "B", "C"]);
        assert_eq!(moved(&o, "B", SortMove::Up), Some(v(&["B", "A", "C"])));
        assert_eq!(moved(&o, "A", SortMove::Up), Some(o.clone()), "already on top");
        assert_eq!(moved(&o, "A", SortMove::Down), Some(v(&["B", "A", "C"])));
        assert_eq!(moved(&o, "C", SortMove::Down), Some(o.clone()));
        assert_eq!(moved(&o, "C", SortMove::Top), Some(v(&["C", "A", "B"])));
        assert_eq!(moved(&o, "A", SortMove::Bottom), Some(v(&["B", "C", "A"])));
        assert_eq!(moved(&o, "A", SortMove::Reset), None);
    }

    #[test]
    fn section_drops() {
        let o = v(&["A", "B", "C"]);
        assert_eq!(placed(&o, "A", 0), o);
        assert_eq!(placed(&o, "A", 1), o, "before its own successor: stays");
        assert_eq!(placed(&o, "A", 2), v(&["B", "A", "C"]));
        assert_eq!(placed(&o, "A", 3), v(&["B", "C", "A"]));
        assert_eq!(placed(&o, "C", 0), v(&["C", "A", "B"]));
        let h = [20.0, 100.0, 20.0];
        assert_eq!(drop_slot(10.0, &h, 0.0), (0, 10.0));
        assert_eq!(drop_slot(10.0, &h, 25.0), (1, 30.0), "lower half of A");
        assert_eq!(drop_slot(10.0, &h, 90.0), (2, 130.0), "lower half of B");
        assert_eq!(drop_slot(10.0, &h, 500.0), (3, 150.0));
    }

    /// Moving a section keeps the places of sections not shown now.
    #[test]
    fn hidden_sections_keep_their_place() {
        let old = v(&["A", "Source", "B", "C"]);
        assert_eq!(
            effective_order_all(&v(&["C", "A", "B"]), &old),
            v(&["C", "A", "Source", "B"])
        );
        assert_eq!(effective_order_all(&v(&["B", "A"]), &[]), v(&["B", "A"]));
    }

    /// Dragging a band down past the next sections reorders the panel; a
    /// plain click still folds.
    #[test]
    fn dragging_a_band_moves_its_section() {
        let ctx = egui::Context::default();
        let t = std::cell::Cell::new(0.0);
        let open = std::cell::Cell::new(true);
        let run = |pos: egui::Pos2, pressed: Option<bool>| {
            t.set(t.get() + 1.0 / 60.0);
            let mut events = vec![egui::Event::PointerMoved(pos)];
            events.extend(pressed.map(|pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            }));
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 600.0))),
                time: Some(t.get()),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let mut srt = Sorted::begin(ui, "P");
                for (name, band) in [("A", "A"), ("Source", "Plasma"), ("C", "C")] {
                    srt.item_as(ui, name, band, |ui| {
                        let s = section_header(ui, name, band, true, false);
                        if name == "A" {
                            open.set(s.open);
                        }
                    });
                }
                srt.end(ui);
            });
            out.textures_delta.clear();
        };
        let drag = |from: f32, to: f32| {
            let (a, b) = (egui::pos2(40.0, from), egui::pos2(60.0, to));
            run(a, None);
            run(a, Some(true));
            for k in 1..=5 {
                run(a.lerp(b, k as f32 / 5.0), None);
            }
            run(b, Some(false));
            run(b, None);
        };
        let row = |i: f32| ROW_H * (i + 0.5);
        run(egui::pos2(0.0, 0.0), None);
        run(egui::pos2(0.0, 0.0), None);
        drag(row(0.0), row(1.3));
        assert_eq!(saved_orders(&ctx)["P"], v(&["Source", "A", "C"]));
        assert!(open.get(), "a drag doesn't fold");
        drag(row(0.0), row(2.4));
        assert_eq!(saved_orders(&ctx)["P"], v(&["A", "C", "Source"]), "by its own name");
        run(egui::pos2(40.0, row(0.0)), Some(true));
        run(egui::pos2(40.0, row(0.0)), Some(false));
        run(egui::pos2(40.0, row(0.0)), None);
        assert!(!open.get(), "a click folds");
    }

    use lavmfx_core::{DisplayUnits, ParameterView, RangeParam};

    #[test]
    fn values_format_and_parse() {
        let p = RangeParam::new(0, 0.0, 1.0, 0.5).with_view(ParameterView::units(DisplayUnits::Percent));
        assert_eq!(fmt_value(&p), "50 %");
        assert_eq!(parse_value(&p, "25 %"), Some(0.25));
        let s = RangeParam::new(0, 0.0, 10.0, 1.2).with_view(ParameterView::units(DisplayUnits::Seconds));
        assert_eq!(fmt_value(&s), "1.20 s");
        assert_eq!(parse_value(&s, "2,5"), Some(2.5));
        assert!((button_step(&p, false) - 0.01).abs() < 1e-12);
    }

    /// Headless frames over a scroll area holding one slider at x 100..300.
    struct Harness {
        ctx: egui::Context,
        t: f64,
        value: f64,
        offset: f32,
        cmds: Vec<egui::ViewportCommand>,
    }

    impl Harness {
        fn new() -> Self {
            Self {
                ctx: egui::Context::default(),
                t: 0.0,
                value: 0.5,
                offset: 0.0,
                cmds: Vec::new(),
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.t += 1.0 / 60.0;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 300.0))),
                time: Some(self.t),
                events,
                ..Default::default()
            };
            let value = &mut self.value;
            let mut offset = 0.0;
            let mut out = self.ctx.run_ui(input, |ui| {
                guard_wheel(ui.ctx());
                let o = egui::ScrollArea::vertical().id_salt("panel").show(ui, |ui| {
                    ui.add_space(20.0);
                    ui.horizontal(|ui| {
                        ui.add_space(100.0 - ui.cursor().left());
                        ui.spacing_mut().slider_width = 200.0;
                        wheel_slider(ui, value, 0.0..=1.0, Wheel::Linear, false);
                    });
                    ui.add_space(2000.0); // tall panel: scrollable
                });
                offset = o.state.clamped_offset().y;
            });
            out.textures_delta.clear();
            self.offset = offset;
            self.cmds
                .extend(out.viewport_output.values().flat_map(|v| v.commands.clone()));
        }

        fn pointer(&mut self, x: f32, pressed: Option<bool>) {
            let pos = egui::pos2(x, 31.0);
            let mut ev = vec![egui::Event::PointerMoved(pos)];
            if let Some(p) = pressed {
                ev.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: p,
                    modifiers: Default::default(),
                });
            }
            self.frame(ev);
        }
    }

    /// A right-click on a param's widget resets it at once; a left click
    /// doesn't, and an animated param keeps its value.
    #[test]
    fn right_click_resets_to_default() {
        fn run(driven: bool, button: egui::PointerButton) -> (f64, f64) {
            let ctx = egui::Context::default();
            let mut p = lavmfx_core::RangeParam::new(0, 0.0, 1.0, 0.25);
            p.value = 0.8;
            if driven {
                p.set_source(lavmfx_core::drive::Source::Timeline);
            }
            let before = p.value;
            let at = egui::pos2(50.0, 20.0);
            let press = |pressed| egui::Event::PointerButton {
                pos: at,
                button,
                pressed,
                modifiers: Default::default(),
            };
            let steps = [
                vec![egui::Event::PointerMoved(at)],
                vec![press(true)],
                vec![press(false)],
                vec![],
            ];
            for (f, events) in steps.into_iter().enumerate() {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 300.0))),
                    time: Some(f as f64 / 60.0),
                    events,
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    let (_, r) = ui.allocate_exact_size(vec2(100.0, 40.0), egui::Sense::click_and_drag());
                    reset_on_right_click(&r, &mut p, None);
                });
                out.textures_delta.clear();
            }
            (before, p.value)
        }
        use egui::PointerButton::{Primary, Secondary};
        assert_eq!(run(false, Secondary), (0.8, 0.25), "right-click resets");
        assert_eq!(run(false, Primary), (0.8, 0.8), "left click leaves it");
        let (before, after) = run(true, Secondary);
        assert_eq!(after, before, "animated: left alone");
    }

    #[test]
    fn slider_click_opens_box_without_jumping() {
        let mut h = Harness::new();
        h.frame(vec![]);
        h.pointer(260.0, None);
        h.pointer(260.0, Some(true));
        h.pointer(260.0, Some(false));
        h.frame(vec![]);
        assert_eq!(h.value, 0.5, "a click doesn't jump to the pointer");
        assert!(
            h.cmds
                .iter()
                .any(|c| matches!(c, egui::ViewportCommand::CursorPosition(p) if (p.x - 200.0).abs() < 3.0)),
            "pointer sent to the playhead (x 200): {:?}",
            h.cmds
        );
    }

    /// A long blend mode doesn't widen its combo: the sliders beside them line up.
    #[test]
    fn combos_keep_their_width() {
        let ctx = egui::Context::default();
        let mut left = Vec::new();
        for name in ["Add", "A blend mode with a very long name"] {
            let mut p = lavmfx_core::ChoiceParam::new(1, &[name], 0);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 100.0))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().combo_width = 70.0;
                    choice_combo_with(ui, "c", "", &mut p, |_| true);
                    left.push(ui.available_width());
                });
            });
            out.textures_delta.clear();
        }
        assert_eq!(left[0], left[1]);
        assert!(left[0] > 200.0, "{left:?}");
    }

    #[test]
    fn drags_stop_at_marks() {
        let mut p = lavmfx_core::RangeParam::new(1, 0.0, 1.0, 0.0);
        p.add_mark(0.5);
        p.add_mark(0.52);
        let s = |v| snapped(&p, v, (0.0, 1.0), Wheel::Linear, 200.0);
        assert_eq!(s(0.48), 0.5, "4 points away");
        assert_eq!(s(0.515), 0.52, "the nearest one");
        assert_eq!(s(0.47), 0.47, "6 points away");
        assert_eq!(s(0.6), 0.6);
    }

    #[test]
    fn slider_drag_is_relative() {
        let mut h = Harness::new();
        h.frame(vec![]);
        // Press far left of the playhead, drag 40 px right: +0.2, no jump to 0.1.
        h.pointer(120.0, None);
        h.pointer(120.0, Some(true));
        for x in [130.0, 140.0, 150.0, 160.0] {
            h.pointer(x, None);
        }
        h.pointer(160.0, Some(false));
        assert!((h.value - 0.7).abs() < 0.03, "relative drag: {}", h.value);
    }

    /// Knobs take the wheel too (they read the raw events: the guard zeroes the
    /// smoothed delta over them, which knobs used to read, so they never turned).
    /// The ✕ next to a search box clears it; a folded category hides its items
    /// but opens while searching.
    #[test]
    fn search_clear_button_and_categories() {
        let ctx = egui::Context::default();
        let mut text = String::from("glow");
        let mut clear_at = None;
        let mut shown = Vec::new();
        let frame = |events: Vec<egui::Event>,
                     f: u32,
                     text: &mut String,
                     clear_at: &mut Option<egui::Pos2>,
                     shown: &mut Vec<bool>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 200.0))),
                time: Some(f64::from(f) / 60.0),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let r = search_field(ui, text, "Search");
                // The clear button sits right of the box.
                *clear_at = Some(egui::pos2(
                    r.rect.right() + ROW_H * 0.5 + ui.spacing().item_spacing.x,
                    r.rect.center().y,
                ));
                let searching = !text.is_empty();
                shown.push(category(ui, "t", "CAT", searching, |_| ()).is_some());
            });
            out.textures_delta.clear();
        };
        frame(vec![], 0, &mut text, &mut clear_at, &mut shown);
        let at = clear_at.unwrap();
        let click = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(
            vec![egui::Event::PointerMoved(at)],
            1,
            &mut text,
            &mut clear_at,
            &mut shown,
        );
        frame(vec![click(true)], 2, &mut text, &mut clear_at, &mut shown);
        frame(vec![click(false)], 3, &mut text, &mut clear_at, &mut shown);
        assert!(text.is_empty(), "cleared: {text:?}");
        assert!(shown.iter().all(|s| *s), "category open by default");
    }

    #[test]
    fn wheel_turns_a_knob() {
        let ctx = egui::Context::default();
        let mut p = lavmfx_core::RangeParam::new(1, 0.0, 1.0, 0.5);
        let mut offset = 0.0;
        for f in 0..40 {
            let mut events = vec![egui::Event::PointerMoved(egui::pos2(30.0, 40.0))];
            if (5..8).contains(&f) {
                events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: vec2(0.0, 1.0),
                    modifiers: Default::default(),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                });
            }
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 300.0))),
                time: Some(f as f64 / 60.0),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                guard_wheel(ui.ctx());
                let o = egui::ScrollArea::vertical().id_salt("panel").show(ui, |ui| {
                    ui.add_space(20.0);
                    knob(ui, "K", &mut p);
                    ui.add_space(2000.0);
                });
                offset = o.state.clamped_offset().y;
            });
            out.textures_delta.clear();
        }
        assert!(p.value > 0.5 + 2.0 * WHEEL_STEP, "knob turned: {}", p.value);
        assert_eq!(offset, 0.0, "panel kept still");
    }

    #[test]
    fn wheel_over_slider_does_not_scroll_the_panel() {
        let mut h = Harness::new();
        h.frame(vec![]);
        h.pointer(200.0, None);
        let wheel = |d: f32| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, d),
            modifiers: Default::default(),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        };
        for _ in 0..3 {
            h.frame(vec![egui::Event::PointerMoved(egui::pos2(200.0, 31.0)), wheel(-1.0)]);
        }
        for _ in 0..30 {
            h.frame(vec![egui::Event::PointerMoved(egui::pos2(200.0, 31.0))]);
        }
        assert_eq!(h.offset, 0.0, "panel kept still");
        assert!(h.value < 0.5, "the slider took the wheel: {}", h.value);
        // Off the slider the panel scrolls as usual.
        for _ in 0..3 {
            h.frame(vec![egui::Event::PointerMoved(egui::pos2(200.0, 150.0)), wheel(-1.0)]);
        }
        for _ in 0..30 {
            h.frame(vec![egui::Event::PointerMoved(egui::pos2(200.0, 150.0))]);
        }
        assert!(h.offset > 0.0, "panel scrolls elsewhere");
    }

    /// A panel that is scrolling keeps the wheel when a slider passes under the
    /// pointer; after a pause the wheel goes to the slider again.
    #[test]
    fn panel_scroll_latches_over_sliders() {
        let mut h = Harness::new();
        let wheel = |d: f32| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, d),
            modifiers: Default::default(),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        };
        let at = |y: f32| egui::Event::PointerMoved(egui::pos2(200.0, y));
        // Scroll down off the slider, then pause.
        for _ in 0..6 {
            h.frame(vec![at(31.0 + 120.0), wheel(-1.0)]);
        }
        for _ in 0..60 {
            h.frame(vec![at(150.0)]);
        }
        let down = h.offset;
        assert!(down > 40.0, "scrolled down: {down}");
        // Scroll back up with the pointer where the slider lands: the panel keeps going.
        for _ in 0..30 {
            h.frame(vec![at(31.0), wheel(1.0)]);
        }
        for _ in 0..60 {
            h.frame(vec![at(31.0)]);
        }
        assert_eq!(h.offset, 0.0, "panel scrolled back to the top");
        assert_eq!(h.value, 0.5, "the slider was passed over, not changed");
        // A new wheel turn after the pause goes to the slider.
        h.frame(vec![at(31.0), wheel(-1.0)]);
        assert!(h.value < 0.5, "slider takes the wheel after a pause: {}", h.value);
        assert_eq!(h.offset, 0.0);
    }

    #[test]
    fn horizontal_bars_are_recognised() {
        use egui::{Rect, Sense, pos2};
        let bar = Rect::from_min_size(pos2(0.0, 300.0), egui::vec2(400.0, 10.0));
        assert!(is_horizontal_bar(bar, Sense::click_and_drag(), 10.0));
        assert!(!is_horizontal_bar(bar, Sense::hover(), 10.0), "not draggable");
        let vertical = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(10.0, 400.0));
        assert!(!is_horizontal_bar(vertical, Sense::click_and_drag(), 10.0));
        let button = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(60.0, 20.0));
        assert!(!is_horizontal_bar(button, Sense::click_and_drag(), 10.0));
    }

    #[test]
    fn slider_spans() {
        assert_eq!(
            slider_span((-32768.0, 32768.0), Some((-1920.0, 1920.0))),
            (-1920.0, 1920.0)
        );
        assert_eq!(slider_span((0.1, 4.0), Some((10.0, 3840.0))), (0.1, 4.0));
        // No built-in source has a parameter whose slider can't be drawn.
        let mut ids = lavmfx_core::IdGen::default();
        for source in lavmfx_core::sources::catalog() {
            for (k, p) in &source.instantiate(&mut ids) {
                if let lavmfx_core::Param::Range(p) = p {
                    let (lo, hi) = slider_span((p.min, p.max), crate::app::effects_ui::soft_range(k, (1920, 1080)));
                    assert!(lo < hi, "{} › {k}: {lo}..{hi}", source.name);
                }
            }
        }
    }

    #[test]
    fn wheel_steps() {
        assert!((wheel_step(0.5, 0.0, 1.0, Wheel::Linear, 0.02) - 0.52).abs() < 1e-9);
        assert_eq!(wheel_step(0.99, 0.0, 1.0, Wheel::Linear, 0.02), 1.0);
        assert_eq!(wheel_step(-1.0, -1.0, 1.0, Wheel::Linear, -0.02), -1.0);
        let log = Wheel::Log { smallest: 0.05 };
        // From "cut" the first notch up lands on the smallest value, down goes back to 0.
        assert_eq!(wheel_step(0.0, 0.0, 10.0, log, 0.02), 0.05);
        assert_eq!(wheel_step(0.05, 0.0, 10.0, log, -0.02), 0.0);
        // 50 notches cover the whole log range.
        let mut v = 0.05;
        for _ in 0..50 {
            v = wheel_step(v, 0.0, 10.0, log, 0.02);
        }
        assert!((v - 10.0).abs() < 1e-6, "{v}");
        let up = wheel_step(1.0, 0.0, 10.0, log, 0.02);
        assert!((wheel_step(up, 0.0, 10.0, log, -0.02) - 1.0).abs() < 1e-9);
    }
}

// ------------------------------------------------------------ param rows

/// Width of the name column of parameter rows.
pub const LABEL_W: f32 = 78.0;

/// Left margin of what belongs to the row above (a drive's settings, signal
/// inputs, button rows): just enough to read as part of it.
pub const SUB_INDENT: f32 = 4.0;

/// The name column of a row, [`LABEL_W`] wide, names at its left edge.
pub fn label_cell<R>(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    ui.allocate_ui_with_layout(
        vec2(LABEL_W, ROW_H),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_width(LABEL_W);
            body(ui)
        },
    )
}

/// A row's name in its LABEL_W box: cut with "…" when too long (full name on hover), so it
/// never widens the panel.
/// `name · anything` row aligned with [`param_row`]s; returns what `body` returns.
pub fn label_row<R>(ui: &mut egui::Ui, label: &str, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let r = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            label_cell(ui, |ui| {
                row_label(ui, label);
            });
            body(ui)
        })
        .inner;
    row_separator(ui);
    r
}

pub fn row_label(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.set_max_width(LABEL_W);
    ui.add(egui::Label::new(label).truncate().selectable(false))
}

/// A row's name only as wide as it is (at most LABEL_W): rows with one small
/// widget keep it next to the name.
pub fn tight_label(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.scope(|ui| row_label(ui, label)).inner
}

const VALUE_W: f32 = 56.0;
const BUTTON_W: f32 = 18.0;
/// Width of the /2 and *2 buttons.
const HALF_W: f32 = 26.0;
/// An inline [`param_row`] at least this wide has − and +.
const INLINE_STEP_W: f32 = 170.0;
use super::theme::ROW_H;

/// Extras of a [`param_row`].
#[derive(Default)]
pub struct RowOpts<'a> {
    /// Show a B (bypass) toggle bound to this flag.
    pub bypass: Option<&'a mut bool>,
    /// Show an X (remove) button.
    pub remove: bool,
    /// Show the P (parameter animation) button.
    pub animate: bool,
    /// Wheel/slider scale (default linear).
    pub wheel: Option<Wheel>,
    /// Colour of the slider's value line (default: accent).
    pub line: Option<Color32>,
    /// Practical slider/drag range for params with a huge one (e.g. pixel
    /// anchors ±32768): the slider spans this, typed values may go further.
    pub soft: Option<(f64, f64)>,
    pub hover: &'a str,
    /// /2 and *2 buttons right of the slider.
    pub halves: bool,
    /// Said after the value on the slider.
    pub note: &'a str,
    /// A list at the right end of the row.
    pub combo: Option<RowCombo<'a>>,
    /// The name on the slider instead of in front of it, to fit a row of
    /// cells. − and + only show when there's room, and what goes under the
    /// row is left to the caller ([`param_inputs`]).
    pub inline: bool,
}

/// A list without a name in front; its name is in the hover text.
pub struct RowCombo<'a> {
    pub name: &'a str,
    pub id: egui::Id,
    pub param: &'a mut lavmfx_core::ChoiceParam,
    /// Whether an option works yet (see [`choice_combo_with`]).
    pub ready: fn(&str) -> bool,
}

impl RowCombo<'_> {
    fn show(self, ui: &mut egui::Ui, width: f32) {
        let hover = format!("{}: {}", self.name, self.param.value);
        let r = ui.scope(|ui| {
            ui.spacing_mut().combo_width = width;
            choice_combo_with(ui, self.id, &hover, self.param, self.ready);
        });
        super::shortcuts::learn_target(ui, r.response.rect, super::shortcuts::LearnTarget::Param(self.param.id));
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct RowResult {
    pub changed: bool,
    pub remove: bool,
}

/// Value as shown, per the param's display units.
pub fn fmt_value(p: &lavmfx_core::RangeParam) -> String {
    use lavmfx_core::DisplayUnits as U;
    let v = p.value;
    match p.view.as_ref().and_then(|w| w.display_units) {
        Some(U::Percent) => format!("{:.0} %", v * percent_multiplier(p)),
        Some(U::Degrees) => format!("{v:.0} °"),
        Some(U::Decibels) => format!("{v:.1} dB"),
        Some(U::Seconds) => format!("{v:.2} s"),
        Some(U::Milliseconds) => format!("{v:.0} ms"),
        Some(U::FramesPerSecond) => format!("{v:.2} fps"),
        Some(U::Integer) => format!("{v:.0}"),
        _ if (p.max - p.min).abs() >= 100.0 => format!("{v:.0}"),
        _ => format!("{v:.2}"),
    }
}

/// Parse typed text back to a value (percent params take "50" as 50 %).
fn parse_value(p: &lavmfx_core::RangeParam, text: &str) -> Option<f64> {
    let num: String = text
        .chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | ','))
        .collect();
    let v: f64 = num.replace(',', ".").parse().ok()?;
    let percent = matches!(
        p.view.as_ref().and_then(|w| w.display_units),
        Some(lavmfx_core::DisplayUnits::Percent)
    );
    Some(if percent { v / percent_multiplier(p) } else { v })
}

/// Shown % per stored unit: the view's multiplier (100 for 0..1
/// opacities, 1 for Transform's Scale stored as 100), else 100.
fn percent_multiplier(p: &lavmfx_core::RangeParam) -> f64 {
    p.view
        .as_ref()
        .and_then(|w| w.multiplier)
        .filter(|m| *m > 0.0)
        .unwrap_or(100.0)
}

/// The − / + step: the view's step, else 1 % of the range (Shift: 0.1 %).
fn button_step(p: &lavmfx_core::RangeParam, fine: bool) -> f64 {
    let base = p
        .view
        .as_ref()
        .and_then(|w| w.step)
        .filter(|s| *s > 0.0)
        .unwrap_or_else(|| ((p.max - p.min) / 100.0).clamp(1e-3, 1.0));
    if fine { base / 10.0 } else { base }
}

/// Move the mouse pointer (X11 / Windows / macOS directly; Wayland only lets
/// a locked pointer move, so lock → position hint → unlock).
fn warp_pointer(ctx: &egui::Context, at: egui::Pos2) {
    use egui::{CursorGrab, ViewportCommand};
    ctx.send_viewport_cmd(ViewportCommand::CursorGrab(CursorGrab::Locked));
    ctx.send_viewport_cmd(ViewportCommand::CursorPosition(at));
    ctx.send_viewport_cmd(ViewportCommand::CursorGrab(CursorGrab::None));
}

/// Value box under a slider, opened by clicking it (like the range handles'):
/// typed straight away; Enter, Esc or a click outside closes it.
fn slider_value_popup(r: &egui::Response, v: &mut f64, min: f64, max: f64) -> bool {
    let span = (max - min).abs();
    let field = egui::DragValue::new(v)
        .range(min..=max)
        .speed((span / 300.0).clamp(1e-4, 10.0))
        .max_decimals(if span > 100.0 { 1 } else { 3 });
    value_popup(r, field)
}

/// [`slider_value_popup`] with its own value box.
fn value_popup(r: &egui::Response, field: egui::DragValue) -> bool {
    let first = r.clicked();
    let open_cmd = first.then_some(egui::SetOpenCommand::Bool(true));
    let mut changed = false;
    egui::Popup::from_response(r)
        .id(r.id.with("value"))
        .open_memory(open_cmd)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            changed = popup_field(ui, first, field).changed();
            if ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Escape)) {
                ui.close();
            }
        });
    changed
}

/// The value box of a popup, ready to type over: whenever the popup opens
/// (`first`) the box has the focus and its whole value is selected.
fn popup_field(ui: &mut egui::Ui, first: bool, field: egui::DragValue) -> egui::Response {
    // The box selects its text only when it has just got the focus as it's
    // drawn. Its id is known after drawing it, so the focus comes a frame later.
    let key = ui.scope_id().with("focus-field");
    if let Some(id) = ui.data(|d| d.get_temp::<egui::Id>(key)) {
        ui.data_mut(|d| d.remove::<egui::Id>(key));
        ui.memory_mut(|m| m.request_focus(id));
    }
    let r = ui.add_sized([80.0, 18.0], field);
    if first {
        ui.data_mut(|d| d.insert_temp(key, r.id));
        ui.ctx().request_repaint();
    }
    r
}

/// The mouse wheel over `rect`, for controls drawn by hand (a control
/// panel's multi-slider, XY pad): `rect` takes the wheel like a slider does,
/// and this frame's turn is answered as (notches, Shift held); up is
/// positive. (0, _) when the pointer isn't there or a panel is scrolling.
pub fn wheel_turn(ui: &egui::Ui, rect: egui::Rect) -> (f64, bool) {
    wheel_zone(ui, rect);
    if !ui.rect_contains_pointer(rect) || wheel_latched(ui.ctx()) {
        return (0.0, false);
    }
    take_wheel(ui)
}

/// How far a notch moves a 0..1 value (Shift: finely).
pub fn wheel_amount(notches: f64, fine: bool) -> f64 {
    notches * if fine { WHEEL_FINE } else { WHEEL_STEP }
}

/// Take this frame's mouse-wheel events (they don't reach the panels then):
/// (notches, Shift held). Reads the raw events: [`guard_wheel`] has already
/// zeroed the smoothed delta while the pointer is over a slider / knob.
fn take_wheel(ui: &egui::Ui) -> (f64, bool) {
    ui.input_mut(|i| {
        let mut n = 0.0;
        let mut fine = i.modifiers.shift;
        i.events.retain(|e| match e {
            egui::Event::MouseWheel {
                unit, delta, modifiers, ..
            } => {
                // Shift+wheel often arrives as horizontal scroll: take both axes.
                let d = delta.y + delta.x;
                n += match unit {
                    egui::MouseWheelUnit::Point => d / WHEEL_POINTS_PER_NOTCH,
                    egui::MouseWheelUnit::Line => d,
                    egui::MouseWheelUnit::Page => d * 10.0,
                };
                fine |= modifiers.shift;
                false
            }
            _ => true,
        });
        if n != 0.0 {
            i.smooth_scroll_delta = egui::Vec2::ZERO;
        }
        (n as f64, fine)
    })
}

/// Sliders and knobs take the mouse wheel: they register their rect each
/// frame, and [`guard_wheel`] (start of the next frame) keeps panels from
/// scrolling while the pointer is over one.
#[derive(Clone, Default)]
struct WheelZones {
    last: Vec<egui::Rect>,
    cur: Vec<egui::Rect>,
    /// Scroll latch: a panel that is scrolling keeps the wheel until this time,
    /// even when a slider / knob passes under the pointer (like a browser).
    latch_until: f64,
    latched: bool,
}

/// A wheel pause longer than this ends a panel scroll; the next wheel turn
/// over a slider / knob goes to it.
const WHEEL_LATCH_S: f64 = 0.4;

fn zones_id(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique(("wheel-zones", ctx.viewport_id()))
}

pub fn wheel_zone(ui: &egui::Ui, rect: egui::Rect) {
    let rect = rect.intersect(ui.clip_rect());
    if rect.is_positive() {
        let id = zones_id(ui.ctx());
        ui.ctx()
            .data_mut(|d| d.get_temp_mut_or_default::<WheelZones>(id).cur.push(rect));
    }
}

/// Call at the start of each viewport's frame, before any panel: if the
/// pointer is over a slider / knob (as laid out last frame), panels get no
/// scroll this frame; the widget reads the wheel itself. While a panel is
/// scrolling (wheel turned within [`WHEEL_LATCH_S`]), it keeps the wheel.
pub fn guard_wheel(ctx: &egui::Context) {
    let id = zones_id(ctx);
    let (now, wheel, p) = ctx.input(|i| {
        let wheel = i.events.iter().any(|e| matches!(e, egui::Event::MouseWheel { .. }));
        (i.time, wheel, i.pointer.hover_pos())
    });
    let over = ctx.data_mut(|d| {
        let z = d.get_temp_mut_or_default::<WheelZones>(id);
        z.last = std::mem::take(&mut z.cur);
        let over = p.is_some_and(|p| z.last.iter().any(|r| r.contains(p)));
        let latched = now < z.latch_until;
        if wheel && (!over || latched) {
            z.latch_until = now + WHEEL_LATCH_S;
        }
        z.latched = now < z.latch_until && (!over || latched);
        over && !z.latched
    });
    if over {
        ctx.input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
    }
    wheel_on_horizontal_bar(ctx);
}

/// How much further the wheel scrolls on a horizontal bar than egui scrolls
/// a page vertically (user: rows are short, columns are long).
const BAR_WHEEL_SPEED: f32 = 2.0;

/// With the pointer on a horizontal scroll bar (the clip grid's, a panel's),
/// the wheel scrolls sideways: its up / down turns into left / right before
/// any scroll area reads it. egui would scroll vertically there.
fn wheel_on_horizontal_bar(ctx: &egui::Context) {
    if ctx.input(|i| i.smooth_scroll_delta.y == 0.0) {
        return;
    }
    let bar_w = ctx.global_style().spacing.scroll.bar_width;
    let hovered: Vec<egui::Id> = ctx.interaction_snapshot(|s| s.hovered.iter().copied().collect());
    let on_bar = hovered
        .iter()
        .filter_map(|id| ctx.read_response(*id))
        .any(|r| is_horizontal_bar(r.interact_rect, r.sense, bar_w));
    if on_bar {
        ctx.input_mut(|i| {
            let d = i.smooth_scroll_delta;
            i.smooth_scroll_delta = egui::vec2(d.x + d.y * BAR_WHEEL_SPEED, 0.0);
        });
    }
}

/// Whether a widget laid out at `rect` with `sense` looks like a horizontal
/// scroll bar: a draggable strip one bar wide, much wider than tall. (egui
/// doesn't say which widgets are scroll bars.)
fn is_horizontal_bar(rect: egui::Rect, sense: egui::Sense, bar_w: f32) -> bool {
    sense.senses_drag() && (rect.height() - bar_w).abs() < 0.5 && rect.width() > 4.0 * rect.height()
}

/// True while a panel scroll holds the wheel: sliders / knobs must not take it.
pub fn wheel_latched(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<WheelZones>(zones_id(ctx)).is_some_and(|z| z.latched))
}

/// − / + / P as plain glyphs (no box around them).
fn small_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add_sized([BUTTON_W, ROW_H], egui::Button::new(RichText::new(text)).frame(false))
}

/// Thin line under a param row.
fn row_separator(ui: &egui::Ui) {
    let y = ui.cursor().top() - 1.5;
    ui.painter().hline(
        ui.max_rect().x_range(),
        y,
        egui::Stroke::new(1.0, super::theme::pal(ui).ground),
    );
}

/// What a row's slider spans: the practical range, where it lies inside the
/// parameter's own. It is chosen by name, so a parameter that only shares the
/// name (a "Line Width" of 0.1..4, not pixels) keeps its own range.
fn slider_span((min, max): (f64, f64), soft: Option<(f64, f64)>) -> (f64, f64) {
    soft.map(|(lo, hi)| (lo.max(min), hi.min(max)))
        .filter(|(lo, hi)| lo < hi)
        .unwrap_or((min, max))
}

/// Parameter row: `name · − + · slider with the value on it · P B X`.
///
/// Drag the slider (or click it to type), − / + step (Shift: fine), slider
/// with mouse wheel; double-click the name or the slider resets to the
/// param's default, and so does the right-click menu on the name, the
/// value or the slider.
pub fn param_row(ui: &mut egui::Ui, label: &str, p: &mut lavmfx_core::RangeParam, opts: RowOpts) -> RowResult {
    let mut res = RowResult::default();
    let before = p.value;
    let row = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        if opts.inline && opts.animate {
            drive_menu(ui, p);
        }
        let name = (!opts.inline).then(|| {
            label_cell(ui, |ui| {
                // The cogwheel left of the name opens the animation menu.
                if opts.animate {
                    drive_menu(ui, p);
                }
                // The name gets what the cogwheel (14 px + spacing) leaves, so a long
                // name is cut ("Modulatio…", full name on hover) instead of pushing the
                // row out of the panel.
                ui.add(
                    egui::Label::new(label)
                        .truncate()
                        .selectable(false)
                        .sense(egui::Sense::click()),
                )
            })
            .inner
        });
        let mut reset = false;
        if let Some(name) = name {
            let name = if opts.hover.is_empty() {
                name
            } else {
                name.on_hover_text(opts.hover)
            };
            reset = name.double_clicked();
            reset_on_right_click(&name, p, None);
        }

        let mut v = p.value;
        // Driven params show the animated value; edits go to the drive's handles.
        let driven = p.is_driven();
        // Spinners (pixel positions, counts) move in whole steps.
        let steps = p
            .view
            .as_ref()
            .filter(|w| w.control_type == Some(lavmfx_core::ControlType::Spinner))
            .map(|w| w.step.filter(|s| *s > 0.0).unwrap_or(1.0));
        let (lo, hi) = slider_span((p.min, p.max), opts.soft);
        let speed = steps.unwrap_or_else(|| (hi - lo).max(1e-9) / 300.0);
        let shown = p.clone();
        let drag = egui::DragValue::new(&mut v)
            .range(p.min..=p.max)
            .speed(speed)
            .custom_formatter(move |x, _| {
                let mut q = shown.clone();
                q.value = x;
                fmt_value(&q)
            })
            .custom_parser({
                let q = p.clone();
                move |t| parse_value(&q, t)
            });
        let fine = ui.input(|i| i.modifiers.shift);
        // − and +: in front of the slider, after it when the name is on it.
        let step = |ui: &mut egui::Ui, p: &mut lavmfx_core::RangeParam| {
            let mut by = 0.0;
            if small_button(ui, "−").on_hover_text("Decrease (Shift: fine)").clicked() {
                by = -1.0;
            }
            if small_button(ui, "+").on_hover_text("Increase (Shift: fine)").clicked() {
                by = 1.0;
            }
            if by != 0.0 && !driven {
                p.set(p.value + by * button_step(p, fine));
            }
        };
        let step_after = opts.inline && ui.available_width() >= INLINE_STEP_W;
        if !opts.inline {
            step(ui, p);
        }

        let buttons = [opts.bypass.is_some(), opts.remove].iter().filter(|b| **b).count() as f32;
        let halves = if opts.halves { 2.0 * (HALF_W + 3.0) } else { 0.0 };
        // A narrow panel cuts the list's text first.
        let combo_w = (ui.available_width() * 0.35).clamp(50.0, ui.spacing().combo_width);
        let combo = if opts.combo.is_some() { combo_w + 3.0 } else { 0.0 };
        let steps_w = if step_after { 2.0 * (BUTTON_W + 3.0) } else { 0.0 };
        let end = if opts.inline { 0.0 } else { 4.0 };
        let w = (ui.available_width() - buttons * (BUTTON_W + 3.0) - halves - combo - steps_w - end).max(30.0);
        ui.spacing_mut().slider_width = w;
        let mut x = p.value.clamp(lo, hi);
        let wheel = opts.wheel.unwrap_or(Wheel::Linear);
        let r = wheel_slider_line(ui, &mut x, lo..=hi, wheel, false, opts.line);
        if r.changed() && !driven {
            // Dragged close to a mark it stops there (Shift: fine, no stops).
            let snap = r.dragged() && !fine;
            let x = steps.map_or(x, |s| (x / s).round() * s);
            p.set(if snap { snapped(p, x, (lo, hi), wheel, w) } else { x });
        }
        draw_marks(ui, r.rect, p, (lo, hi), wheel);
        let text = fmt_value(p);
        let r = if opts.inline {
            slider_name(ui, r.rect, label, opts.note, &text);
            if opts.hover.is_empty() {
                r
            } else {
                r.on_hover_text(opts.hover)
            }
        } else {
            let text = if opts.note.is_empty() {
                text
            } else {
                format!("{text} · {}", opts.note)
            };
            slider_text(ui, r.rect, &text);
            r
        };
        reset |= r.double_clicked();
        reset_on_right_click(&r, p, None);
        if driven {
            let units = p.clone();
            if let Some(d) = p.drive.as_mut() {
                range_handles(ui, r.rect, (lo, hi), wheel, d, &units);
            }
        }
        super::signals_ui::range_handles(ui, r.rect, (lo, hi), wheel, p);
        super::takeover::mark(ui, r.rect, p.id, false, |t| {
            wheel.to_t(p.min + t * (p.max - p.min), lo, hi)
        });
        let drag = (!driven).then_some(drag);
        let typed = drag.is_some_and(|f| value_popup(&r, f));
        if typed {
            p.set(v);
        }
        if step_after {
            step(ui, p);
        }
        if opts.halves {
            for (text, by, hover) in [("/2", 0.5, "Half of it"), ("*2", 2.0, "Twice as much")] {
                let b = egui::Button::new(RichText::new(text).small()).min_size(vec2(HALF_W, 18.0));
                ui.spacing_mut().button_padding = vec2(2.0, 0.0);
                if ui.add_enabled(!driven, b).on_hover_text(hover).clicked() {
                    p.set(p.value * by);
                }
            }
        }
        if reset
            && !driven
            && let Some(d) = p.default
        {
            p.set(d);
        }

        if let Some(b) = opts.bypass {
            let r = ui.add_sized(
                [BUTTON_W, ROW_H],
                egui::Button::new(RichText::new("B").small()).selected(*b),
            );
            if r.on_hover_text("Bypass").clicked() {
                *b = !*b;
                res.changed = true;
            }
        }
        if opts.remove && small_button(ui, "X").on_hover_text("Remove").clicked() {
            res.remove = true;
        }
        // The list is a parameter of its own: the row's shortcut and drop
        // area ends where it starts.
        opts.combo.map(|c| {
            let left = ui.cursor().left();
            c.show(ui, combo_w);
            left
        })
    });
    let mut rect = row.response.rect;
    if let Some(left) = row.inner {
        rect.set_right(left);
    }
    super::shortcuts::learn_target(ui, rect, super::shortcuts::LearnTarget::Param(p.id));
    super::signals_ui::row_drop(ui, rect, p);
    if !opts.inline {
        param_inputs(ui, p);
        row_separator(ui);
    }
    res.changed |= p.value != before;
    res
}

/// `label value − +` inside a row, for a count without a slider: whole steps
/// (Shift: tenths), right-click resets. Signals can drive it; its
/// [`param_inputs`] go under the row.
pub fn count_field(ui: &mut egui::Ui, label: &str, p: &mut lavmfx_core::RangeParam, hover: &str) {
    let r = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        let name = ui.add(egui::Label::new(label).selectable(false).sense(egui::Sense::click()));
        let name = name.on_hover_text(hover);
        reset_on_right_click(&name, p, None);
        let driven = p.is_driven();
        let mut v = p.value;
        let field = egui::DragValue::new(&mut v)
            .range(p.min..=p.max)
            .speed(0.1)
            .max_decimals(2);
        let r = ui.add_sized([44.0, ROW_H], field).on_hover_text(hover);
        reset_on_right_click(&r, p, None);
        let step = if ui.input(|i| i.modifiers.shift) { 0.1 } else { 1.0 };
        let mut by = 0.0;
        if small_button(ui, "−").on_hover_text("Decrease (Shift: fine)").clicked() {
            by = -1.0;
        }
        if small_button(ui, "+").on_hover_text("Increase (Shift: fine)").clicked() {
            by = 1.0;
        }
        if driven {
            return;
        }
        if by != 0.0 {
            p.set((p.value / step + by).round() * step);
        } else if r.changed() {
            p.set(v);
        }
    });
    super::shortcuts::learn_target(ui, r.response.rect, super::shortcuts::LearnTarget::Param(p.id));
    super::signals_ui::row_drop(ui, r.response.rect, p);
}

/// What moves a parameter (animation, signal inputs), under its row.
pub fn param_inputs(ui: &mut egui::Ui, p: &mut lavmfx_core::RangeParam) {
    if p.is_driven() {
        drive_controls(ui, p);
    }
    super::signals_ui::inputs_rows(ui, p);
}

/// A slider dragged this close to a snap mark (points) stops on it.
const SNAP: f32 = 5.0;

/// `v`, or the snap mark of `p` next to it on a slider `width` wide.
fn snapped(p: &lavmfx_core::RangeParam, v: f64, span: (f64, f64), wheel: Wheel, width: f32) -> f64 {
    let x = |v: f64| wheel.to_t(v, span.0, span.1) as f32 * width;
    let near = p.marks.iter().map(|m| (*m, (x(*m) - x(v)).abs()));
    near.filter(|(_, d)| *d <= SNAP)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(v, |(m, _)| m)
}

/// The snap marks of `p` on its slider; learn mode maps shortcuts to them.
fn draw_marks(ui: &egui::Ui, rect: egui::Rect, p: &lavmfx_core::RangeParam, span: (f64, f64), wheel: Wheel) {
    let pal = super::theme::pal(ui);
    for (i, m) in p
        .marks
        .iter()
        .enumerate()
        .filter(|(_, m)| (span.0..=span.1).contains(*m))
    {
        let x = rect.left() + wheel.to_t(*m, span.0, span.1) as f32 * rect.width();
        let line = [egui::pos2(x, rect.top() + 3.0), egui::pos2(x, rect.bottom() - 3.0)];
        // None on the value line, which is thicker and would hide it anyway.
        if p.mark_at(p.value) != Some(i) {
            ui.painter().line_segment(line, (1.0, pal.text_weak));
        }
        let hit = egui::Rect::from_center_size(egui::pos2(x, rect.center().y), vec2(9.0, rect.height()));
        super::shortcuts::learn_target(ui, hit, super::shortcuts::LearnTarget::Mark(p.id, i));
    }
}

/// The cogwheel menu's snap marks: add, jump to, remove.
fn marks_menu(ui: &mut egui::Ui, p: &mut lavmfx_core::RangeParam) {
    let text = |p: &lavmfx_core::RangeParam, v: f64| {
        let mut q = p.clone();
        q.value = v;
        fmt_value(&q)
    };
    let title = if p.marks.is_empty() { "    Marks" } else { "●  Marks" };
    ui.menu_button(title, |ui| {
        ui.set_min_width(150.0);
        let here = p.mark_at(p.value);
        match here {
            Some(i) => {
                if ui.button(format!("Remove the mark at {}", text(p, p.value))).clicked() {
                    p.marks.remove(i);
                    ui.close();
                }
            }
            None => {
                let r = ui.button(format!("Add a mark at {}", text(p, p.value)));
                if r.on_hover_text("The slider stops at marks when you drag it (Shift: it doesn't)")
                    .clicked()
                {
                    p.add_mark(p.value);
                    ui.close();
                }
            }
        }
        if p.marks.is_empty() {
            return;
        }
        ui.separator();
        let driven = p.is_driven();
        for (i, m) in p.marks.clone().into_iter().enumerate() {
            let dot = if here == Some(i) { "●" } else { "   " };
            let r = ui.add_enabled(!driven, egui::Button::new(format!("{dot}  {}", text(p, m))));
            if r.on_hover_text(format!("Jump to it. Address: …/marks/{}", i + 1))
                .clicked()
            {
                p.set(m);
                ui.close();
            }
        }
        ui.separator();
        if ui.button("Remove all marks").clicked() {
            p.marks.clear();
            ui.close();
        }
    });
}

/// Right-click on a parameter's widget resets it to its default at once.
/// `to` stands in for the param's own default (mixer faders reset to
/// full, like their double-click). Nothing happens while the param is
/// animated, or when it has no default. Returns true when it reset.
pub fn reset_on_right_click(r: &egui::Response, p: &mut lavmfx_core::RangeParam, to: Option<f64>) -> bool {
    match to.or(p.default) {
        Some(d) if r.secondary_clicked() && !p.is_driven() => {
            p.set(d);
            true
        }
        _ => false,
    }
}

// ------------------------------------------------------------ param drive

/// The P button and its source menu (FFT sources not yet).
/// Cogwheel drawn as a shape (body, 8 teeth, hole).
pub fn paint_gear(p: &egui::Painter, c: egui::Pos2, r: f32, col: Color32, hole: Color32) {
    for k in 0..8 {
        let a = k as f32 * std::f32::consts::TAU / 8.0;
        let d = vec2(a.cos(), a.sin());
        p.line_segment([c + d * (r * 0.55), c + d * r], egui::Stroke::new(r * 0.42, col));
    }
    p.circle_filled(c, r * 0.68, col);
    p.circle_filled(c, r * 0.28, hole);
}

/// The cogwheel and its animation-source menu.
fn drive_menu(ui: &mut egui::Ui, p: &mut lavmfx_core::RangeParam) {
    use lavmfx_core::drive::Source;
    let pal = super::theme::pal(ui);
    let driven = p.is_driven();
    let (rect, r) = ui.allocate_exact_size(vec2(14.0, ROW_H), egui::Sense::click());
    let col = if driven || p.has_inputs() {
        pal.accent
    } else if r.hovered() {
        pal.text_strong
    } else {
        pal.text_weak.gamma_multiply(0.6)
    };
    paint_gear(ui.painter(), rect.center(), 5.5, col, pal.panel);
    let inputs = super::signals_ui::inputs_hover(p);
    let r = match (&p.drive, inputs) {
        (Some(d), Some(i)) if driven => r.on_hover_text(format!("Animated: {} · {i} (click: change)", d.source.name())),
        (Some(d), None) if driven => r.on_hover_text(format!("Animated: {} (click: change)", d.source.name())),
        (_, Some(i)) => r.on_hover_text(format!("{i} (click: change)")),
        _ => r.on_hover_text("Parameter animation and signal inputs"),
    };
    super::signals_ui::button_target(ui, &r, super::shortcuts::LearnTarget::Sub(p.id, "drive/source"));
    let current = p.drive.as_ref().map_or(Source::Basic, |d| d.source);
    // Basic = nothing moves the parameter: no animation and no signal input.
    let plain = current == Source::Basic && !p.has_inputs();
    egui::Popup::menu(&r).show(|ui| {
        ui.set_min_width(150.0);
        for (src, name) in Source::ALL {
            if src == Source::Dashboard && current != src && !dashboards_shown(ui.ctx()) {
                continue;
            }
            let on = if src == Source::Basic { plain } else { src == current };
            let label = if on {
                format!("●  {name}")
            } else {
                format!("    {name}")
            };
            let mut b = ui.button(label);
            if src == Source::Basic {
                b = b.on_hover_text("Plain value: stops the animation and removes the signal inputs");
            }
            if b.clicked() {
                if src == Source::Basic {
                    // Inputs first: the animation's start value is older.
                    p.remove_inputs();
                }
                p.set_source(src);
                ui.close();
            }
        }
        ui.separator();
        let on = p.drive.as_ref().is_some_and(|d| d.envelope.is_some());
        let label = if on { "●  Envelope" } else { "    Envelope" };
        let r = ui.add_enabled(driven, egui::Button::new(label));
        if r.on_disabled_hover_text("Choose a source first")
            .on_hover_text("Shape the animation with a curve")
            .clicked()
            && let Some(d) = p.drive.as_mut()
        {
            d.envelope = if on { None } else { Some(Default::default()) };
            ui.close();
        }
        marks_menu(ui, p);
        super::signals_ui::inputs_menu(ui, p);
    });
}

/// Which end of a range a [`range_handle`] moves.
#[derive(Clone, Copy, PartialEq)]
pub enum End {
    Low,
    High,
}

/// The slider a [`range_handle`] sits on.
pub struct HandleRail<'a> {
    pub rect: egui::Rect,
    /// Values at the slider's ends.
    pub span: (f64, f64),
    pub wheel: Wheel,
    /// Above the value line (signal inputs) or below it (animation), so a
    /// parameter with both can show both pairs.
    pub top: bool,
    /// The parameter, for its units.
    pub units: &'a lavmfx_core::RangeParam,
}

impl HandleRail<'_> {
    fn x_of(&self, v: f64) -> f32 {
        let t = self.wheel.to_t(v, self.span.0, self.span.1) as f32;
        self.rect.left() + t * self.rect.width()
    }
}

/// A small triangle on a slider's edge for one end of a range: drag it, or
/// click it to type a value within `limits`. Returns the new value when it
/// moved. `label` is the popup's label and the hover text.
pub fn range_handle(
    ui: &mut egui::Ui,
    rail: &HandleRail,
    id: egui::Id,
    end: End,
    value: f64,
    limits: (f64, f64),
    label: (&str, &str),
) -> Option<f64> {
    let (rect, (lo, hi)) = (rail.rect, rail.span);
    let x = rail.x_of(value);
    // `dir` points from the slider's edge to its middle.
    let (y, dir) = if rail.top {
        (rect.top(), 1.0)
    } else {
        (rect.bottom(), -1.0)
    };
    let hit = egui::Rect::from_center_size(egui::pos2(x, y + 3.0 * dir), vec2(10.0, 9.0));
    let r = ui.interact(hit, id, egui::Sense::click_and_drag());
    let mut v = value;
    // A drag is only recognised after a few pixels: count those too, so the
    // handle stays under the pointer.
    let dx = if r.drag_started() {
        r.total_drag_delta().unwrap_or_default().x
    } else {
        r.drag_delta().x
    };
    if r.dragged() && dx != 0.0 {
        let t = rail.wheel.to_t(v, lo, hi) + (dx / rect.width().max(1.0)) as f64;
        v = rail.wheel.value_at(t.clamp(0.0, 1.0), lo, hi).clamp(lo, hi);
    }
    // The caller may store the value rounded differently (a fraction of the
    // range): the box keeps the typed number, or it would drop the text.
    let typed = id.with("typed");
    let eps = (rail.units.max - rail.units.min).abs() * 1e-9;
    let mut shown = ui
        .data(|d| d.get_temp::<f64>(typed))
        .filter(|t| (t - v).abs() <= eps)
        .unwrap_or(v);
    if handle_value_popup(&r, id, label.0, &mut shown, limits, rail.units) {
        ui.data_mut(|d| d.insert_temp(typed, shown));
        v = shown;
    }
    let col = if r.hovered() || r.dragged() {
        super::theme::cur().text_strong
    } else {
        super::theme::cur().accent
    };
    // Low points down, high points up, so the two can be told apart.
    let s = 4.0;
    let inner = y + 6.0 * dir;
    let (upper, lower) = (y.min(inner), y.max(inner));
    let (base, tip) = match end {
        End::Low => (upper, lower),
        End::High => (lower, upper),
    };
    let pts = vec![egui::pos2(x - s, base), egui::pos2(x + s, base), egui::pos2(x, tip)];
    ui.painter()
        .add(egui::Shape::convex_polygon(pts, col, egui::Stroke::NONE));
    r.on_hover_text(label.1);
    (v != value).then_some(v)
}

/// Draggable from/to triangles under a driven param's slider.
fn range_handles(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    span: (f64, f64),
    wheel: Wheel,
    d: &mut lavmfx_core::drive::Drive,
    units: &lavmfx_core::RangeParam,
) {
    let rail = HandleRail {
        rect,
        span,
        wheel,
        top: false,
        units,
    };
    let limits = (units.min, units.max);
    for (which, end, label) in [
        (0, End::Low, ("From", "Range start (phase 0)")),
        (1, End::High, ("To", "Range end (phase 1)")),
    ] {
        let id = ui.make_persistent_id(("drive-handle", units.id, which));
        let target = if end == End::Low { &mut d.from } else { &mut d.to };
        if let Some(v) = range_handle(ui, &rail, id, end, *target, limits, label) {
            *target = v;
        }
    }
    // Phase marker.
    let x = rail.x_of(d.value());
    ui.painter().line_segment(
        [egui::pos2(x, rect.top() + 2.0), egui::pos2(x, rect.bottom() - 2.0)],
        (1.5, super::theme::cur().accent),
    );
}

/// A number box showing and reading `v` in `p`'s units ("50 %", "-90 °").
pub fn unit_value<'a>(v: &'a mut f64, p: &lavmfx_core::RangeParam) -> egui::DragValue<'a> {
    let (shown, parse) = (p.clone(), p.clone());
    egui::DragValue::new(v)
        .range(p.min..=p.max)
        .speed(((p.max - p.min) / 300.0).clamp(1e-4, 1.0))
        .custom_formatter(move |x, _| {
            let mut q = shown.clone();
            q.value = x;
            fmt_value(&q)
        })
        .custom_parser(move |t| parse_value(&parse, t))
}

/// Popup with a value field for a range handle, opened by clicking it.
/// Enter, Esc or a click outside closes it. True when the value changed.
fn handle_value_popup(
    r: &egui::Response,
    id: egui::Id,
    label: &str,
    v: &mut f64,
    limits: (f64, f64),
    units: &lavmfx_core::RangeParam,
) -> bool {
    let mut changed = false;
    let first = r.clicked();
    let open_cmd = first.then_some(egui::SetOpenCommand::Bool(true));
    egui::Popup::from_response(r)
        .id(id.with("value"))
        .open_memory(open_cmd)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.horizontal(|ui| {
                ui.label(label);
                let field = unit_value(v, units).range(limits.0..=limits.1);
                changed = popup_field(ui, first, field).changed();
                if ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Escape)) {
                    ui.close();
                }
            });
        });
    changed
}

/// Settings of the active source, under the param row.
fn drive_controls(ui: &mut egui::Ui, p: &mut lavmfx_core::RangeParam) {
    use lavmfx_core::drive::{Direction, LINKS, PlayMode, Source};
    let (min, max) = (p.min, p.max);
    let id = p.id;
    let units = p.clone();
    let Some(d) = p.drive.as_mut() else { return };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.add_space(SUB_INDENT);
        match d.source {
            Source::Timeline | Source::BpmSync => {
                for (dir, icon, hover, sub) in [
                    (Direction::Backward, Icon::Back, "Backward", "drive/backward"),
                    (Direction::Pause, Icon::Pause, "Pause", "drive/pause"),
                    (Direction::Forward, Icon::Forward, "Forward", "drive/forward"),
                ] {
                    let r = icon_button(ui, icon, d.direction == dir, vec2(22.0, 18.0), true);
                    learn_sub(ui, &r, id, sub);
                    if r.on_hover_text(hover).clicked() {
                        d.direction = dir;
                    }
                }
                let (val, suffix, range) = if d.source == Source::Timeline {
                    (&mut d.seconds, " s", 0.01..=3600.0)
                } else {
                    (&mut d.beats, " beats", 0.0625..=1024.0)
                };
                ui.add_sized(
                    [64.0, 18.0],
                    egui::DragValue::new(val).range(range).speed(0.05).suffix(suffix),
                )
                .on_hover_text("Length of one pass");
                if ui
                    .add(egui::Button::new(RichText::new("/2")).min_size(vec2(26.0, 18.0)))
                    .clicked()
                {
                    *val /= 2.0;
                }
                if ui
                    .add(egui::Button::new(RichText::new("*2")).min_size(vec2(26.0, 18.0)))
                    .clicked()
                {
                    *val *= 2.0;
                }
                let mode = PlayMode::ALL.iter().find(|(m, _)| *m == d.mode).map_or("", |(_, n)| n);
                let r = egui::ComboBox::from_id_salt(("drive-mode", id))
                    .width(64.0)
                    .selected_text(mode)
                    .show_ui(ui, |ui| {
                        for (m, n) in PlayMode::ALL {
                            if ui.selectable_label(d.mode == m, n).clicked() {
                                d.mode = m;
                                d.restart();
                            }
                        }
                    });
                learn_sub(ui, &r.response, id, "drive/mode");
                if d.mode == PlayMode::Once && ui.small_button("Restart").clicked() {
                    d.restart();
                }
            }
            Source::Dashboard => {
                ui.label(RichText::new("Link").weak());
                let r = egui::ComboBox::from_id_salt(("drive-link", id))
                    .width(64.0)
                    .selected_text(lavmfx_core::drive::link_key(d.link))
                    .show_ui(ui, |ui| {
                        for i in 0..LINKS {
                            if ui
                                .selectable_label(d.link == i, lavmfx_core::drive::link_key(i))
                                .clicked()
                            {
                                d.link = i;
                            }
                        }
                    });
                learn_sub(ui, &r.response, id, "drive/link");
            }
            Source::TransitionPhase => {
                ui.label(RichText::new("follows the layer's transition").weak().small());
            }
            Source::CrossFaderPhase => {
                ui.label(RichText::new("follows the crossfader (A → B)").weak().small());
            }
            Source::BpmRate => {
                // The tempo range mapped onto the param's from … to.
                for (label, v, hover) in [
                    ("min", &mut d.min_bpm, "Tempo that gives the From value"),
                    ("max", &mut d.max_bpm, "Tempo that gives the To value"),
                ] {
                    ui.label(RichText::new(label).weak().small());
                    ui.add_sized(
                        [64.0, 18.0],
                        egui::DragValue::new(v).range(1.0..=999.0).speed(0.5).suffix(" BPM"),
                    )
                    .on_hover_text(hover);
                }
            }
            Source::ExternalFft | Source::CompositionFft | Source::LayerFft => fft_controls(ui, d, id),
            Source::Beat => {
                value_knob(ui, "Fall", &mut d.fft.fall, (0.0, 1.0), 0.3).on_hover_text(format!(
                    "Fall: {:.2} s from To back to From after each beat",
                    d.fft.fall_time()
                ));
                ui.add(
                    egui::Label::new(
                        RichText::new("jumps to To on each beat detected on the External FFT input")
                            .weak()
                            .small(),
                    )
                    .truncate(),
                );
                ui.ctx().request_repaint();
            }
            Source::Basic => {}
        }
    });
    // Range as numbers (also for params without a slider).
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.add_space(SUB_INDENT);
        let speed = ((max - min) / 300.0).clamp(1e-4, 1.0);
        for (label, v) in [("from", &mut d.from), ("to", &mut d.to)] {
            ui.label(RichText::new(label).weak().small());
            let shown = units.clone();
            ui.add_sized(
                [VALUE_W, ROW_H],
                egui::DragValue::new(v)
                    .range(min..=max)
                    .speed(speed)
                    .custom_formatter(move |x, _| {
                        let mut q = shown.clone();
                        q.value = x;
                        fmt_value(&q)
                    })
                    .custom_parser({
                        let q = units.clone();
                        move |t| parse_value(&q, t)
                    }),
            );
        }
        if ui
            .add(egui::Button::new(RichText::new("swap").small()))
            .on_hover_text("Swap from/to")
            .clicked()
        {
            std::mem::swap(&mut d.from, &mut d.to);
        }
    });
    let phase = d.phase;
    if let Some(env) = d.envelope.as_mut() {
        envelope_editor(ui, env, phase, id, SUB_INDENT);
    }
}

/// Knob on a plain number (wraps `knob`); double-click resets to `default`.
pub fn value_knob(ui: &mut egui::Ui, label: &str, v: &mut f64, range: (f64, f64), default: f64) -> egui::Response {
    let mut p = lavmfx_core::RangeParam::new(0, range.0, range.1, default);
    p.value = v.clamp(range.0, range.1);
    let r = knob(ui, label, &mut p);
    *v = p.value;
    r
}

/// FFT drive (External / Composition / Layer FFT): what it listens to (a
/// track, or a band of its own), the spectrum it sees with its output level,
/// and how it reacts (Gain, Smooth, Fall). The spectrum is only a display
/// while it follows a track, which is tuned in the External FFT panel; its
/// own band is dragged there (edges, or inside to move and widen it) and has
/// a threshold of its own.
fn fft_controls(ui: &mut egui::Ui, d: &mut lavmfx_core::drive::Drive, pid: lavmfx_core::Id) {
    use lavmfx_core::fft::{self, GAIN_MAX};
    let tracks = super::fft_ui::tracks(ui.ctx());
    let pal = super::theme::cur();
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        // A track that was removed: its own band.
        let followed = tracks.list().into_iter().find(|t| Some(t.0) == d.fft.track);
        let current = followed.map(|t| t.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let choice = |ui: &mut egui::Ui, name: &str, on: bool, hover: String| {
                let text = RichText::new(name)
                    .small()
                    .color(if on { pal.text_strong } else { pal.text });
                let b = egui::Button::new(text)
                    .fill(if on { pal.accent_dim } else { pal.button })
                    .min_size(vec2(30.0, 16.0));
                ui.add(b).on_hover_text(hover).clicked()
            };
            for (p, name, t) in tracks.list() {
                let hover = format!(
                    "Follow the track {}\nTune the tracks in View › Panels › External FFT",
                    super::fft_ui::describe(name, t)
                );
                if choice(ui, name, current == Some(p), hover) {
                    d.fft.set_track(p);
                }
            }
            let hover = "A band of this parameter's own: drag it on the spectrum. The tracks don't move it";
            if choice(ui, "Own", current.is_none(), hover.into()) && current.is_some() {
                let (lo, hi) = d.fft.range(&tracks);
                d.fft.set_band(lo, hi);
            }
            if d.source == lavmfx_core::drive::Source::ExternalFft {
                fft_channel_combo(ui, &mut d.fft.channel, pid);
            }
        });
        // Spectrum strip.
        let w = (ui.available_width() - 4.0).clamp(80.0, 200.0);
        let (rect, strip) = ui.allocate_exact_size(vec2(w, 34.0), egui::Sense::hover());
        let painter = ui.painter_at(rect.expand(1.0));
        painter.rect_filled(rect, 2.0, pal.field);
        super::fft_ui::columns(&painter, rect);
        let x_of = |t: f64| rect.left() + t.clamp(0.0, 1.0) as f32 * rect.width();
        let (lo, hi) = d.fft.range(&tracks);
        let band = egui::Rect::from_x_y_ranges(x_of(lo)..=x_of(hi).max(x_of(lo) + 2.0), rect.y_range());
        let tone = pal.accent.gamma_multiply(0.18);
        match followed {
            Some((_, _, t)) => super::fft_ui::hump(&painter, rect, t, tone, pal.accent),
            None => {
                painter.rect_filled(band, 0.0, tone);
            }
        }
        let bw = rect.width() / fft::BANDS as f32;
        let hgt = rect.height() - 2.0;
        let thr = d.fft.threshold.clamp(0.0, 0.99) as f32;
        let y_thr = rect.bottom() - 1.0 - thr * hgt;
        for (i, v) in d.seen.iter().enumerate() {
            let v = v.clamp(0.0, 1.0);
            let x = rect.left() + i as f32 * bw;
            let bar = |lo: f32, hi: f32, col| {
                painter.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(x + 0.5, rect.bottom() - 1.0 - hi * hgt),
                        egui::pos2(x + bw - 0.5, rect.bottom() - 1.0 - lo * hgt),
                    ),
                    0.0,
                    col,
                )
            };
            // Below the threshold = cut (dim); above it = what drives the param.
            let (on, cut) = if d.fft.weight(i, &tracks) > 0.0 {
                (pal.accent, pal.accent.gamma_multiply(0.3))
            } else {
                (pal.text_weak.gamma_multiply(0.6), pal.text_weak.gamma_multiply(0.25))
            };
            bar(0.0, v.min(thr), cut);
            if v > thr {
                bar(thr, v, on);
            }
        }
        if thr > 0.0 {
            // Dashed threshold line.
            let mut x = rect.left();
            while x < rect.right() {
                let x2 = (x + 4.0).min(rect.right());
                painter.line_segment(
                    [egui::pos2(x, y_thr), egui::pos2(x2, y_thr)],
                    (1.0, pal.text_strong.gamma_multiply(0.8)),
                );
                x += 7.0;
            }
        }
        // Output level (after gain, smooth and fall) as a line across the band.
        let y = rect.bottom() - 1.0 - d.phase.clamp(0.0, 1.0) as f32 * (rect.height() - 2.0);
        painter.line_segment(
            [egui::pos2(band.left(), y), egui::pos2(band.right(), y)],
            (1.5, pal.text_strong),
        );
        if let Some((_, name, t)) = followed {
            strip.on_hover_text(format!(
                "Follows {}\nTune it in View › Panels › External FFT, or press Own for a band of this parameter's own",
                super::fft_ui::describe(name, t)
            ));
        }
        // Edges and body drag, for its own band.
        let span = rect.width() as f64;
        for which in 0..if followed.is_none() { 3 } else { 0 } {
            let hit = match which {
                0 => egui::Rect::from_center_size(egui::pos2(band.left(), rect.center().y), vec2(8.0, rect.height())),
                1 => egui::Rect::from_center_size(egui::pos2(band.right(), rect.center().y), vec2(8.0, rect.height())),
                _ => band.shrink2(vec2(4.0, 0.0)),
            };
            if hit.width() <= 0.0 {
                continue;
            }
            let r = ui.interact(
                hit,
                ui.make_persistent_id(("fft-band", pid, which)),
                egui::Sense::drag(),
            );
            let dx = r.drag_delta().x as f64 / span;
            // Up = wider, as for the tracks.
            let grow = -f64::from(r.drag_delta().y / rect.height()) * 0.25;
            if r.dragged() && r.drag_delta() != egui::Vec2::ZERO {
                match which {
                    0 => d.fft.set_band((lo + dx).clamp(0.0, hi), hi),
                    1 => d.fft.set_band(lo, (hi + dx).clamp(lo, 1.0)),
                    _ => {
                        let dx = dx.clamp(-lo, 1.0 - hi);
                        let grow = grow.max(-(hi - lo) / 2.0 + 0.01);
                        d.fft.set_band(lo + dx - grow, hi + dx + grow);
                    }
                }
            }
            if r.hovered() || r.dragged() {
                ui.ctx().set_cursor_icon(if which == 2 {
                    egui::CursorIcon::Grab
                } else {
                    egui::CursorIcon::ResizeHorizontal
                });
            }
            if which < 2 {
                let x = if which == 0 { band.left() } else { band.right() };
                let col = if r.hovered() || r.dragged() {
                    pal.text_strong
                } else {
                    pal.accent
                };
                painter.line_segment([egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())], (1.5, col));
            }
            r.on_hover_text(format!(
                "Band {:.0} Hz – {:.0} Hz (drag the edges, or the band: left / right moves it, up / down widens it)",
                fft::freq_at(lo),
                fft::freq_at(hi)
            ));
        }
        ui.ctx().request_repaint();
    });
    value_knob(ui, "Gain", &mut d.fft.gain, (0.0, GAIN_MAX), 1.0).on_hover_text(format!("Gain {:.2}×", d.fft.gain));
    value_knob(ui, "Smooth", &mut d.fft.smooth, (0.0, fft::SMOOTH_UI_MAX), 0.0).on_hover_text(format!(
        "Smooth: {:.3} s, evens out the level up and down alike (soft, no jumps), on top of its track's; 0 = off",
        fft::smooth_time(d.fft.smooth)
    ));
    value_knob(ui, "Fall", &mut d.fft.fall, (0.0, 1.0), 0.3).on_hover_text(format!(
        "Fall: {:.2} s over the full range (jumps up at once; right = slower way down, longer tail)",
        d.fft.fall_time()
    ));
    // On a track the global threshold does the job; one set here earlier
    // stays in reach (and doesn't vanish under the pointer at 0).
    let key = egui::Id::unique(("fft-own-thresh", pid));
    let held = ui.data(|m| m.get_temp(key).unwrap_or(false)) && ui.input(|i| i.pointer.any_down());
    let show = d.fft.followed(&tracks).is_none() || d.fft.threshold > 0.0 || held;
    ui.data_mut(|m| m.insert_temp(key, show));
    if !show {
        return;
    }
    value_knob(ui, "Thresh", &mut d.fft.threshold, (0.0, 0.95), 0.0).on_hover_text(format!(
        "Threshold {:.0} dB: quieter sound (ambient noise) is ignored (dashed line on the meter), on top of THRESH in the toolbar",
        lavmfx_core::fft::DB_FLOOR * (1.0 - d.fft.threshold)
    ));
}

/// Input channels with their own spectrum (set by the app each frame), for
/// the External FFT drive's Channel menu.
static FFT_CHANNELS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn set_fft_channels(n: usize) {
    FFT_CHANNELS.store(
        n.min(lavmfx_core::fft::MAX_CHANNELS),
        std::sync::atomic::Ordering::Relaxed,
    );
}

fn channel_name(c: u8) -> String {
    if c == 0 { "All".into() } else { format!("Ch {c}") }
}

/// External FFT drive: which input channel it reads (All = the mix).
fn fft_channel_combo(ui: &mut egui::Ui, c: &mut u8, pid: lavmfx_core::Id) {
    let n = fft_channels().max(*c as usize);
    let r = egui::ComboBox::from_id_salt(("fft-channel", pid))
        .width(48.0)
        .selected_text(RichText::new(channel_name(*c)).small())
        .show_ui(ui, |ui| {
            for i in 0..=n as u8 {
                ui.selectable_value(c, i, channel_name(i));
            }
        })
        .response
        .on_hover_text("Input channel this parameter follows (All: every channel mixed)");
    learn_sub(ui, &r, pid, "drive/fftchannel");
}

/// The input channels External FFT can follow (besides All).
pub(super) fn fft_channels() -> usize {
    FFT_CHANNELS.load(std::sync::atomic::Ordering::Relaxed)
}

/// One of parameter `pid`'s own lists (`drive/mode`) as a mappable control.
fn learn_sub(ui: &egui::Ui, r: &egui::Response, pid: lavmfx_core::Id, sub: &'static str) {
    super::signals_ui::button_target(ui, r, super::shortcuts::LearnTarget::Sub(pid, sub));
}

/// The global FFT threshold: the same Thresh knob as the FFT controls.
pub fn thresh_knob(ui: &mut egui::Ui, t: &mut f64, label: &str) -> egui::Response {
    let db = lavmfx_core::fft::DB_FLOOR * (1.0 - *t);
    value_knob(ui, label, t, (0.0, 0.95), 0.0).on_hover_text(format!(
        "Global FFT threshold {db:.0} dB: quieter sound (ambient noise) is ignored by every FFT-driven parameter (each parameter's own Thresh comes on top). Double-click: off"
    ))
}

/// Envelope: curve from phase (x) to output (y, 0 = from, 1 = to).
/// Drag points; double-click empty space adds one, double-click or
/// right-click a point removes it (the ends stay); click selects for the
/// readout row (Phase · Value · Curve of the segment after it).
/// `phase` marks the live position; `indent` is the space left of it.
pub fn envelope_editor(
    ui: &mut egui::Ui,
    env: &mut lavmfx_core::drive::Envelope,
    phase: f64,
    pid: lavmfx_core::Id,
    indent: f32,
) {
    use lavmfx_core::drive::{Curve, EnvPoint, Envelope};
    let phase = phase.clamp(0.0, 1.0);
    let sel_id = ui.make_persistent_id(("env-sel", pid));
    let drag_id = ui.make_persistent_id(("env-drag", pid));
    let mut sel: Option<usize> = ui.data(|m| m.get_temp(sel_id)).flatten();
    let mut dragging: Option<usize> = ui.data(|m| m.get_temp(drag_id)).flatten();

    ui.horizontal(|ui| {
        ui.add_space(indent);
        ui.vertical(|ui| {
            let w = (ui.available_width() - 4.0).max(120.0);
            let h = (w * 0.4).clamp(70.0, 150.0);
            let (rect, resp) = ui.allocate_exact_size(vec2(w, h), egui::Sense::click_and_drag());
            let to_screen = |x: f64, y: f64| {
                egui::pos2(
                    rect.left() + x as f32 * rect.width(),
                    rect.bottom() - y as f32 * rect.height(),
                )
            };
            let from_screen = |p: egui::Pos2| {
                (
                    ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64,
                    ((rect.bottom() - p.y) / rect.height()).clamp(0.0, 1.0) as f64,
                )
            };
            let near = |env: &Envelope, p: egui::Pos2| {
                env.points
                    .iter()
                    .enumerate()
                    .map(|(i, q)| (i, to_screen(q.x, q.y).distance(p)))
                    .filter(|(_, d)| *d < 9.0)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(i, _)| i)
            };

            // Interaction.
            if let Some(pos) = resp.interact_pointer_pos() {
                if resp.drag_started() || resp.clicked() {
                    sel = near(env, pos);
                    dragging = if resp.drag_started() { sel } else { None };
                }
                if resp.dragged()
                    && let Some(i) = dragging
                {
                    let (x, y) = from_screen(pos);
                    env.move_point(i, x, y);
                }
                if resp.double_clicked() {
                    match near(env, pos) {
                        Some(i) => {
                            env.remove(i);
                            sel = None;
                        }
                        None => {
                            let (x, y) = from_screen(pos);
                            sel = Some(env.insert(x, y));
                        }
                    }
                }
                if resp.secondary_clicked()
                    && let Some(i) = near(env, pos)
                    && env.remove(i)
                {
                    sel = None;
                }
            }
            if resp.drag_stopped() {
                dragging = None;
            }
            let hover = resp.hover_pos().and_then(|p| near(env, p));
            resp.on_hover_text("Drag points · double-click: add / remove · right-click: remove");

            // Drawing.
            let painter = ui.painter_at(rect.expand(5.0));
            painter.rect_filled(rect, 2.0, super::theme::cur().field);
            let grid = super::theme::cur().border;
            for k in 1..4 {
                let f = k as f32 / 4.0;
                let x = rect.left() + f * rect.width();
                let y = rect.top() + f * rect.height();
                painter.line_segment([egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())], (1.0, grid));
                painter.line_segment([egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)], (1.0, grid));
            }
            let line: Vec<egui::Pos2> = (0..=128)
                .map(|k| {
                    let x = k as f64 / 128.0;
                    to_screen(x, env.eval(x))
                })
                .collect();
            painter.add(egui::Shape::line(line, (2.0, super::theme::cur().accent)));
            // Live phase.
            let px = to_screen(phase, 0.0).x;
            painter.line_segment(
                [egui::pos2(px, rect.top()), egui::pos2(px, rect.bottom())],
                (1.0, super::theme::cur().text_weak),
            );
            painter.circle_filled(to_screen(phase, env.eval(phase)), 3.0, super::theme::cur().text_strong);
            for (i, q) in env.points.iter().enumerate() {
                let c = to_screen(q.x, q.y);
                let active = sel == Some(i) || hover == Some(i);
                painter.circle_filled(
                    c,
                    if active { 5.0 } else { 4.0 },
                    if sel == Some(i) {
                        super::theme::cur().text_strong
                    } else {
                        super::theme::cur().accent
                    },
                );
                painter.circle_stroke(c, 5.0, (1.0, super::theme::cur().ground));
            }

            // Readout of the selected point (else the first).
            let i = sel.filter(|&i| i < env.points.len()).unwrap_or(0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                let n = env.points.len();
                let EnvPoint {
                    mut x,
                    mut y,
                    mut curve,
                } = env.points[i];
                ui.label(RichText::new("Phase").weak().small());
                let r = ui.add_enabled(
                    i > 0 && i + 1 < n,
                    egui::DragValue::new(&mut x)
                        .range(0.0..=1.0)
                        .speed(0.005)
                        .custom_formatter(|v, _| format!("{:.0} %", v * 100.0))
                        .custom_parser(|t| {
                            t.trim_end_matches(['%', ' '])
                                .trim()
                                .parse::<f64>()
                                .ok()
                                .map(|v| v / 100.0)
                        }),
                );
                ui.label(RichText::new("Value").weak().small());
                let r2 = ui.add(
                    egui::DragValue::new(&mut y)
                        .range(0.0..=1.0)
                        .speed(0.005)
                        .custom_formatter(|v, _| format!("{:.0} %", v * 100.0))
                        .custom_parser(|t| {
                            t.trim_end_matches(['%', ' '])
                                .trim()
                                .parse::<f64>()
                                .ok()
                                .map(|v| v / 100.0)
                        }),
                );
                if r.changed() || r2.changed() {
                    env.move_point(i, x, y);
                }
                if i + 1 < n {
                    egui::ComboBox::from_id_salt(("env-curve", pid))
                        .width(72.0)
                        .selected_text(curve.name())
                        .show_ui(ui, |ui| {
                            for (c, name) in Curve::ALL {
                                ui.selectable_value(&mut curve, c, name);
                            }
                        })
                        .response
                        .on_hover_text("Shape of the segment after this point");
                    env.points[i].curve = curve;
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                let small = |t: &str| egui::Button::new(RichText::new(t).small());
                if ui.add(small("Reset")).on_hover_text("Straight line 0 → 1").clicked() {
                    *env = Envelope::default();
                    sel = None;
                }
                if ui.add(small("Invert")).on_hover_text("Flip upside down").clicked() {
                    for q in &mut env.points {
                        q.y = 1.0 - q.y;
                    }
                }
                if ui.add(small("Triangle")).on_hover_text("0 → 1 → 0").clicked() {
                    *env = Envelope::default();
                    env.move_point(1, 1.0, 0.0);
                    env.insert(0.5, 1.0);
                    sel = None;
                }
                if ui.add(small("Smooth")).on_hover_text("Every segment smooth").clicked() {
                    for q in &mut env.points {
                        q.curve = Curve::Smooth;
                    }
                }
            });
        });
    });
    ui.data_mut(|m| {
        m.insert_temp(sel_id, sel);
        m.insert_temp(drag_id, dragging);
    });
}

/// `name · combo` row aligned with [`param_row`]s. Returns true on change.
pub fn choice_row(
    ui: &mut egui::Ui,
    label: &str,
    id: impl std::hash::Hash + std::fmt::Debug,
    p: &mut lavmfx_core::ChoiceParam,
    ready: impl Fn(&str) -> bool,
) -> bool {
    choice_row_hover(ui, label, id, p, ready, "")
}

/// [`choice_row`] with a hover text on the whole row (empty: none).
pub fn choice_row_hover(
    ui: &mut egui::Ui,
    label: &str,
    id: impl std::hash::Hash + std::fmt::Debug,
    p: &mut lavmfx_core::ChoiceParam,
    ready: impl Fn(&str) -> bool,
    hover: &str,
) -> bool {
    let r = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        label_cell(ui, |ui| {
            row_label(ui, label);
        });
        choice_combo_with(ui, id, label, p, ready)
    });
    if !hover.is_empty() {
        r.response.clone().on_hover_text(hover);
    }
    super::shortcuts::learn_target(ui, r.response.rect, super::shortcuts::LearnTarget::Param(p.id));
    row_separator(ui);
    r.inner
}

/// [`bool_row`] of a switch parameter: shortcuts and signals can drive it.
pub fn bool_param_row(ui: &mut egui::Ui, label: &str, p: &mut lavmfx_core::BoolParam, hover: &str) -> bool {
    let top = ui.cursor().min;
    let width = ui.available_width();
    let changed = bool_row(ui, label, &mut p.value, hover);
    let rect = egui::Rect::from_min_size(top, vec2(width, ROW_H));
    super::shortcuts::learn_target(ui, rect, super::shortcuts::LearnTarget::Param(p.id));
    changed
}

/// `name · checkbox` row, the box right after the name.
pub fn bool_row(ui: &mut egui::Ui, label: &str, value: &mut bool, hover: &str) -> bool {
    let r = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            tight_label(ui, label);
            ui.checkbox(value, "").on_hover_text(hover).changed()
        })
        .inner;
    row_separator(ui);
    r
}

/// A mouse button went down this frame inside `rect` of this `ui`'s layer
/// (not on a popup or window over it). For "click anywhere here selects"
/// areas that are full of other widgets.
pub fn pressed_in(ui: &egui::Ui, rect: egui::Rect) -> bool {
    // A quick tap is let go within the frame: no press origin any more.
    let at = |i: &egui::InputState| i.pointer.press_origin().or(i.pointer.interact_pos());
    let Some(p) = ui.input(|i| at(i).filter(|_| i.pointer.any_pressed())) else {
        return false;
    };
    rect.contains(p) && ui.is_rect_visible(rect) && ui.ctx().layer_id_at(p) == Some(ui.layer_id())
}

/// Middle-button drag that began inside `rect`: how far the pointer moved this
/// frame (zero when none). Panels use it to pan their view.
pub fn middle_pan(ui: &egui::Ui, salt: &str, rect: egui::Rect) -> egui::Vec2 {
    let id = ui.scope_id().with(("middle-pan", salt));
    let (pressed, down, pos, delta) = ui.input(|i| {
        (
            i.pointer.button_pressed(egui::PointerButton::Middle),
            i.pointer.button_down(egui::PointerButton::Middle),
            i.pointer.interact_pos(),
            i.pointer.delta(),
        )
    });
    let mut active = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    if pressed {
        active = pos.is_some_and(|p| rect.contains(p)) && ui.is_rect_visible(rect);
    }
    if !down {
        active = false;
    }
    ui.data_mut(|d| d.insert_temp(id, active));
    if active {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        delta
    } else {
        egui::Vec2::ZERO
    }
}

/// Header of a collapsible section, drawn as a full-width band.
pub struct Section {
    pub open: bool,
    /// The band (put controls at its right with [`band_right`]).
    pub header: egui::Rect,
}

/// Section band: grey full-width strip, drawn fold arrow, title;
/// click toggles. `accent` = mint band (Transform header).
pub fn section_header(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    title: &str,
    default_open: bool,
    accent: bool,
) -> Section {
    section_header_dim(ui, id_salt, title, default_open, accent, false)
}

/// [`section_header`] with an optionally dimmed title (bypassed effects).
pub fn section_header_dim(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    title: &str,
    default_open: bool,
    accent: bool,
    dim: bool,
) -> Section {
    let key = fold_key(ui.ctx(), &id_salt);
    let id = ui.make_persistent_id(("section", id_salt));
    let mut st = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, default_open);
    if let Some(open) = key.as_deref().map(|k| remembered_fold(ui.ctx(), k, default_open)) {
        st.set_open(open);
    }
    let mut open = st.is_open();
    let s = section_band(ui, id, title, &mut open, accent, dim);
    st.set_open(open);
    st.store(ui.ctx());
    if let Some(k) = key {
        remember_fold(ui.ctx(), &k, open, default_open);
    }
    s
}

// ------------------------------------------------------------ saved folds

/// Folded / open sections of the open composition, saved with it
/// (`Composition::view_state`). Panels set a scope while they draw; sections
/// drawn in a scope are remembered here under "scope/key", everything else
/// only in egui's memory.
#[derive(Clone, Default)]
struct Folds {
    scope: Option<&'static str>,
    folds: std::collections::BTreeMap<String, bool>,
}

fn folds_id() -> egui::Id {
    egui::Id::unique("lavmfx-saved-folds")
}

/// Sections drawn from now on belong to panel `scope` (`None`: not saved).
pub fn set_fold_scope(ctx: &egui::Context, scope: Option<&'static str>) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Folds>(folds_id()).scope = scope);
}

/// Take the folds of a composition just opened.
pub fn load_folds(ctx: &egui::Context, folds: &std::collections::BTreeMap<String, bool>) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Folds>(folds_id()).folds = folds.clone());
}

/// The folds to save with the composition.
pub fn saved_folds(ctx: &egui::Context) -> std::collections::BTreeMap<String, bool> {
    ctx.data(|d| d.get_temp::<Folds>(folds_id()).map(|f| f.folds).unwrap_or_default())
}

/// The saved key of a section in the current scope.
pub fn fold_key(ctx: &egui::Context, salt: &impl std::fmt::Debug) -> Option<String> {
    let scope = ctx.data(|d| d.get_temp::<Folds>(folds_id()).and_then(|f| f.scope))?;
    Some(format!("{scope}/{salt:?}"))
}

/// A saved section's state (`default_open` when not stored).
pub fn remembered_fold(ctx: &egui::Context, key: &str, default_open: bool) -> bool {
    ctx.data(|d| d.get_temp::<Folds>(folds_id()).and_then(|f| f.folds.get(key).copied()))
        .unwrap_or(default_open)
}

/// Remember a saved section's state; only states other than the default are kept.
pub fn remember_fold(ctx: &egui::Context, key: &str, open: bool, default_open: bool) {
    if remembered_fold(ctx, key, default_open) == open {
        return;
    }
    ctx.data_mut(|d| {
        let f = &mut d.get_temp_mut_or_default::<Folds>(folds_id()).folds;
        if open == default_open {
            f.remove(key);
        } else {
            f.insert(key.to_owned(), open);
        }
    });
}

/// An animated egui fold ([`egui::collapsing_header::CollapsingState`])
/// whose state is saved with the composition when drawn in a scope: call
/// before showing it, and [`store_fold`] after.
pub fn load_fold(
    ui: &egui::Ui,
    salt: &impl std::fmt::Debug,
    st: &mut egui::collapsing_header::CollapsingState,
    default_open: bool,
) {
    if let Some(k) = fold_key(ui.ctx(), salt) {
        let open = remembered_fold(ui.ctx(), &k, default_open);
        if st.is_open() != open {
            st.set_open(open);
        }
    }
}

/// See [`load_fold`].
pub fn store_fold(ui: &egui::Ui, salt: &impl std::fmt::Debug, open: bool, default_open: bool) {
    if let Some(k) = fold_key(ui.ctx(), salt) {
        remember_fold(ui.ctx(), &k, open, default_open);
    }
}

/// Fold triangle: pointing down when open, right when folded.
pub fn fold_arrow(painter: &egui::Painter, c: egui::Pos2, open: bool, color: Color32) {
    let s = 3.5;
    let pts = if open {
        vec![
            egui::pos2(c.x - s, c.y - s * 0.6),
            egui::pos2(c.x + s, c.y - s * 0.6),
            egui::pos2(c.x, c.y + s * 0.8),
        ]
    } else {
        vec![
            egui::pos2(c.x - s * 0.6, c.y - s),
            egui::pos2(c.x + s * 0.8, c.y),
            egui::pos2(c.x - s * 0.6, c.y + s),
        ]
    };
    painter.add(egui::Shape::convex_polygon(pts, color, egui::Stroke::NONE));
}

/// Drag handle: two columns of three dots.
pub fn drag_grip(painter: &egui::Painter, c: egui::Pos2, color: Color32) {
    for x in [-2.0, 2.0] {
        for y in [-4.0, 0.0, 4.0] {
            painter.circle_filled(c + vec2(x, y), 1.2, color);
        }
    }
}

/// The section band itself; a click on its title part toggles `open`.
fn section_band(ui: &mut egui::Ui, id: egui::Id, title: &str, open: &mut bool, accent: bool, dim: bool) -> Section {
    let pal = super::theme::pal(ui);
    let x = ui.max_rect().x_range();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), egui::Sense::hover());
    let band = egui::Rect::from_x_y_ranges(x, rect.y_range());
    // Only the left part toggles, so controls in the band stay clickable.
    let hit = egui::Rect::from_min_max(
        band.min,
        egui::pos2(band.left() + (LABEL_W + 24.0).min(band.width()), band.bottom()),
    );
    let r = ui.interact(hit, id.with("toggle"), egui::Sense::click_and_drag());
    if r.clicked() {
        *open = !*open;
    }
    let fill = match (accent, r.hovered()) {
        (true, _) => pal.accent_dim,
        (false, true) => pal.button,
        (false, false) => pal.band,
    };
    let painter = ui.painter();
    painter.rect_filled(band, 0.0, fill);
    fold_arrow(
        painter,
        egui::pos2(band.left() + 9.0, band.center().y),
        *open,
        pal.text_weak,
    );
    painter.text(
        egui::pos2(band.left() + 19.0, band.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(13.0),
        if dim { pal.text_weak } else { pal.text_strong },
    );
    sort_menu(&r, title);
    Section {
        open: *open,
        header: band,
    }
}

// ------------------------------------------------------------ sorted sections

/// Section orders of the open composition, saved with it
/// (`ViewState::orders`): panel → section titles, top first.
type Orders = std::collections::BTreeMap<String, Vec<String>>;

fn orders_id() -> egui::Id {
    egui::Id::unique("lavmfx-section-orders")
}

/// Take the section orders of a composition just opened.
pub fn load_orders(ctx: &egui::Context, orders: &Orders) {
    ctx.data_mut(|d| d.insert_temp(orders_id(), orders.clone()));
}

/// The section orders to save with the composition.
pub fn saved_orders(ctx: &egui::Context) -> Orders {
    ctx.data(|d| d.get_temp::<Orders>(orders_id())).unwrap_or_default()
}

/// The item a [`Sorted`] is drawing: its first section band gets the
/// move menu.
#[derive(Clone)]
struct SortItem {
    panel: String,
    /// Its name in the saved order.
    title: String,
    /// Title on its band (differs from `title` when that depends on the
    /// clip, e.g. a generator's name).
    band: String,
    /// Order shown this frame, to move from.
    order: Vec<String>,
    menu_done: bool,
}

fn sort_item_id() -> egui::Id {
    egui::Id::unique("lavmfx-sort-item")
}

/// What a sorted section's right-click menu asked for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SortMove {
    Up,
    Down,
    Top,
    Bottom,
    Reset,
}

/// `order` with `title` moved; `None` for Reset (back to the code order).
pub fn moved(order: &[String], title: &str, m: SortMove) -> Option<Vec<String>> {
    let mut o = order.to_vec();
    let Some(i) = o.iter().position(|t| t == title) else {
        return Some(o);
    };
    let t = o.remove(i);
    let to = match m {
        SortMove::Up => i.saturating_sub(1),
        SortMove::Down => (i + 1).min(o.len()),
        SortMove::Top => 0,
        SortMove::Bottom => o.len(),
        SortMove::Reset => return None,
    };
    o.insert(to, t);
    Some(o)
}

/// The order to show: the saved one (titles still there), with titles it
/// doesn't know placed after their predecessor in code order.
pub fn effective_order(saved: &[String], seen: &[String]) -> Vec<String> {
    let mut out: Vec<String> = saved.iter().filter(|t| seen.contains(t)).cloned().collect();
    for (i, t) in seen.iter().enumerate() {
        if out.contains(t) {
            continue;
        }
        let at = i
            .checked_sub(1)
            .and_then(|p| out.iter().position(|x| *x == seen[p]))
            .map_or(0, |p| p + 1);
        out.insert(at, t.clone());
    }
    out
}

/// `order` with `title` put before the item now at `at` (`order.len()`: last).
pub fn placed(order: &[String], title: &str, at: usize) -> Vec<String> {
    let mut o = order.to_vec();
    let Some(i) = o.iter().position(|t| t == title) else {
        return o;
    };
    let t = o.remove(i);
    let at = if at > i { at - 1 } else { at };
    o.insert(at.min(o.len()), t);
    o
}

/// Where something dropped at `y` goes among items of these heights stacked
/// from `top`: the index to insert before, and the line's y.
fn drop_slot(top: f32, heights: &[f32], y: f32) -> (usize, f32) {
    let mut t = top;
    for (i, h) in heights.iter().enumerate() {
        if y < t + h * 0.5 {
            return (i, t);
        }
        t += h;
    }
    (heights.len(), t)
}

/// A section being dragged by its band.
#[derive(Debug, Clone, PartialEq)]
struct SectionDrag {
    panel: String,
    title: String,
}

/// The band of a sorted item: drag it, or right-click, to move the section.
fn sort_menu(r: &egui::Response, title: &str) {
    let ctx = r.ctx.clone();
    let Some(mut item) = ctx.data(|d| d.get_temp::<SortItem>(sort_item_id())) else {
        return;
    };
    if item.menu_done || item.band != title {
        return;
    }
    item.menu_done = true;
    ctx.data_mut(|d| d.insert_temp(sort_item_id(), item.clone()));
    let title = item.title.as_str();
    r.dnd_set_drag_payload(SectionDrag {
        panel: item.panel.clone(),
        title: title.to_owned(),
    });
    if r.dragged() {
        super::effects_ui::drag_label(&ctx, &format!("Move {}", item.band));
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    }
    let n = item.order.len();
    let i = item.order.iter().position(|t| t == title).unwrap_or(0);
    let mut pick = None;
    r.context_menu(|ui| {
        for (m, text, ok) in [
            (SortMove::Up, "Move up", i > 0),
            (SortMove::Down, "Move down", i + 1 < n),
            (SortMove::Top, "Move to top", i > 0),
            (SortMove::Bottom, "Move to bottom", i + 1 < n),
        ] {
            if ui.add_enabled(ok, egui::Button::new(text)).clicked() {
                pick = Some(m);
                ui.close();
            }
        }
        ui.separator();
        if ui
            .button("Reset order")
            .on_hover_text("This panel's sections back to their usual order")
            .clicked()
        {
            pick = Some(SortMove::Reset);
            ui.close();
        }
    });
    let Some(m) = pick else { return };
    store_order(&ctx, &item.panel, moved(&item.order, title, m));
}

/// Keep a panel's new section order (`None`: back to the usual one).
/// Sections the panel doesn't show now (another clip's Source, Audio
/// while audio controls are hidden) keep their places.
fn store_order(ctx: &egui::Context, panel: &str, order: Option<Vec<String>>) {
    ctx.data_mut(|d| {
        let orders = d.get_temp_mut_or_default::<Orders>(orders_id());
        match order {
            Some(o) => {
                let old = orders.get(panel).cloned().unwrap_or_default();
                orders.insert(panel.to_owned(), effective_order_all(&o, &old));
            }
            None => {
                orders.remove(panel);
            }
        }
    });
    ctx.request_repaint();
}

/// `order` plus the titles only `old` has, each after its neighbour there.
fn effective_order_all(order: &[String], old: &[String]) -> Vec<String> {
    let mut out = order.to_vec();
    for (i, t) in old.iter().enumerate() {
        if out.contains(t) {
            continue;
        }
        let at = old[..i]
            .last()
            .and_then(|p| out.iter().position(|x| x == p))
            .map_or(0, |p| p + 1);
        out.insert(at, t.clone());
    }
    out
}

/// A run of panel sections the user can put in another order (drag a
/// section's band, or right-click it). Sections are drawn in code order, each placed where
/// the saved order puts it, using the heights they had last frame.
pub struct Sorted {
    panel: String,
    left: f32,
    top: f32,
    width: f32,
    gap: f32,
    order: Vec<String>,
    heights: std::collections::HashMap<String, f32>,
    seen: Vec<String>,
    prev_seen: Vec<String>,
    new_heights: std::collections::HashMap<String, f32>,
    bottom: f32,
}

#[derive(Clone, Default)]
struct SortedMemo {
    seen: Vec<String>,
    heights: std::collections::HashMap<String, f32>,
}

impl Sorted {
    /// Start the run of `panel` (panels of one kind share an order).
    pub fn begin(ui: &egui::Ui, panel: &str) -> Self {
        let memo: SortedMemo = ui
            .data(|d| d.get_temp(ui.scope_id().with(("sorted", panel))))
            .unwrap_or_default();
        let saved = ui.data(|d| d.get_temp::<Orders>(orders_id()).and_then(|o| o.get(panel).cloned()));
        let order = effective_order(saved.as_deref().unwrap_or(&[]), &memo.seen);
        let r = ui.available_rect_before_wrap();
        Self {
            panel: panel.to_owned(),
            left: r.left(),
            top: r.top(),
            width: r.width(),
            gap: ui.spacing().item_spacing.y,
            order,
            heights: memo.heights,
            prev_seen: memo.seen,
            seen: Vec::new(),
            new_heights: Default::default(),
            bottom: r.top(),
        }
    }

    /// One sortable item (a section, maybe with what follows it) under
    /// `title`, the title of its first section band.
    pub fn item<R>(&mut self, ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
        self.item_as(ui, title, title, body)
    }

    /// [`Sorted::item`] whose band says `band` while the order knows it as `title`.
    pub fn item_as<R>(
        &mut self,
        ui: &mut egui::Ui,
        title: &str,
        band: &str,
        body: impl FnOnce(&mut egui::Ui) -> R,
    ) -> R {
        self.seen.push(title.to_owned());
        let y = match self.order.iter().position(|t| t == title) {
            Some(i) => {
                self.top
                    + self.order[..i]
                        .iter()
                        .map(|t| self.heights.get(t).copied().unwrap_or(0.0))
                        .sum::<f32>()
            }
            // New this frame: below everything so far.
            None => self.bottom,
        };
        let rect = egui::Rect::from_min_size(egui::pos2(self.left, y), vec2(self.width, f32::INFINITY));
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("sorted-item", title))
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        ui.data_mut(|d| {
            d.insert_temp(
                sort_item_id(),
                SortItem {
                    panel: self.panel.clone(),
                    title: title.to_owned(),
                    band: band.to_owned(),
                    order: self.order.clone(),
                    menu_done: false,
                },
            )
        });
        let out = body(&mut child);
        ui.data_mut(|d| d.remove::<SortItem>(sort_item_id()));
        let h = child.min_rect().height() + self.gap;
        self.new_heights.insert(title.to_owned(), h);
        self.bottom = self.bottom.max(y + h);
        out
    }

    /// A section of this panel dragged over the run: a line where it would
    /// land; dropped, it goes there. Near the panel's top / bottom edge the
    /// panel scrolls.
    fn drop_target(&self, ui: &mut egui::Ui, bottom: f32) {
        let ctx = ui.ctx().clone();
        let Some(drag) = egui::DragAndDrop::payload::<SectionDrag>(&ctx).filter(|d| d.panel == self.panel) else {
            return;
        };
        let view = ui.clip_rect();
        let area = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), view.y_range());
        let Some(pos) = ctx.pointer_latest_pos().filter(|p| area.contains(*p)) else {
            return;
        };
        let released = ctx.input(|i| i.pointer.any_released());
        if !released {
            const EDGE: f32 = 24.0;
            let push = (view.top() + EDGE - pos.y).max(0.0) - (pos.y - (view.bottom() - EDGE)).max(0.0);
            if push != 0.0 {
                ui.scroll_with_delta_animation(vec2(0.0, push * 0.5), egui::style::ScrollAnimation::none());
                ctx.request_repaint();
            }
        }
        let order = effective_order(&self.order, &self.seen);
        let heights: Vec<f32> = order
            .iter()
            .map(|t| self.new_heights.get(t).copied().unwrap_or(0.0))
            .collect();
        let (at, y) = drop_slot(self.top, &heights, pos.y.min(bottom));
        let new = placed(&order, &drag.title, at);
        // Dropped next to itself it stays: no line.
        if new == order {
            return;
        }
        if released {
            store_order(&ctx, &self.panel, Some(new));
            return;
        }
        let y = y - self.gap * 0.5;
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("section-drop-line"),
        ))
        .with_clip_rect(view)
        .hline(area.x_range(), y, egui::Stroke::new(3.0, super::theme::cur().drop));
    }

    /// End the run: take its room in `ui`.
    pub fn end(self, ui: &mut egui::Ui) {
        let total: f32 = self.new_heights.values().sum();
        let changed = self.seen != self.prev_seen
            || self
                .new_heights
                .iter()
                .any(|(t, h)| (self.heights.get(t).copied().unwrap_or(-1.0) - h).abs() > 0.5);
        let bottom = self.bottom.max(self.top + total);
        self.drop_target(ui, bottom);
        ui.advance_cursor_after_rect(egui::Rect::from_min_max(
            egui::pos2(self.left, self.top),
            egui::pos2(self.left + self.width, bottom - self.gap),
        ));
        let key = ui.scope_id().with(("sorted", &self.panel));
        ui.data_mut(|d| {
            d.insert_temp(
                key,
                SortedMemo {
                    seen: self.seen,
                    heights: self.new_heights,
                },
            )
        });
        if changed {
            ui.ctx().request_repaint();
        }
    }
}

/// A right-to-left child UI inside a section band (`width` from the right).
pub fn band_right(ui: &mut egui::Ui, header: egui::Rect, width: f32) -> egui::Ui {
    ui.new_child(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_max(
                egui::pos2(header.right() - width, header.top()),
                egui::pos2(header.right() - 3.0, header.bottom()),
            ))
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    )
}

/// Collapsible section like the panel groups ("Composition", "Video", …).
pub fn section<R>(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui) -> R) -> Option<R> {
    let s = section_header(ui, title, title, true, false);
    s.open.then(|| {
        ui.add_space(2.0);
        let r = body(ui);
        ui.add_space(2.0);
        r
    })
}

// ------------------------------------------------------------ dashboard

/// Rotary knob (dashboard links): drag up/down or wheel, double-click = default.
/// Where a [`knob`]'s name starts, from its top.
pub const KNOB_NAME_Y: f32 = 31.0;

pub fn knob(ui: &mut egui::Ui, label: &str, p: &mut lavmfx_core::RangeParam) -> egui::Response {
    let size = vec2(44.0, 46.0);
    let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    super::shortcuts::learn_target(ui, rect, super::shortcuts::LearnTarget::Param(p.id));
    wheel_zone(ui, rect);
    let span = (p.max - p.min).max(1e-9);
    if r.dragged() && !p.is_driven() {
        let fine = ui.input(|i| i.modifiers.shift);
        let k = if fine { 1500.0 } else { 150.0 };
        p.set(p.value - r.drag_delta().y as f64 / k * span);
    }
    // Wheel: one notch = WHEEL_STEP of the range (Shift = fine), like sliders.
    if r.contains_pointer() && !p.is_driven() && !wheel_latched(ui.ctx()) {
        let (notches, fine) = take_wheel(ui);
        if notches != 0.0 {
            p.set(p.value + notches * if fine { WHEEL_FINE } else { WHEEL_STEP } * span);
        }
    }
    // Double-click the knob: reset (the name below it is the caller's).
    if r.double_clicked()
        && !r.interact_pointer_pos().is_some_and(|q| q.y > rect.top() + KNOB_NAME_Y)
        && let Some(d) = p.default
    {
        p.set(d);
    }
    reset_on_right_click(&r, p, None);
    // Knob: dark ring, thick accent arc for the value, short pointer.
    let pal = super::theme::cur();
    let c = egui::pos2(rect.center().x, rect.top() + 16.0);
    let rad = 12.0;
    let painter = ui.painter_at(rect);
    let arc = |from: f32, to: f32| -> Vec<egui::Pos2> {
        (0..=32)
            .map(|k| {
                let a = from + (to - from) * k as f32 / 32.0;
                egui::pos2(c.x + rad * a.cos(), c.y + rad * a.sin())
            })
            .collect()
    };
    // 270° sweep from bottom-left to bottom-right.
    let (a0, a1) = (std::f32::consts::PI * 0.75, std::f32::consts::PI * 2.25);
    let t = p.normalized() as f32;
    painter.circle_filled(c, rad + 2.5, pal.field);
    // Track: darker than the knob face, independent of the (customisable) background.
    painter.add(egui::Shape::line(
        arc(a0, a1),
        (4.0, pal.field.lerp_to_gamma(Color32::BLACK, 0.55)),
    ));
    let col = if r.hovered() || r.dragged() {
        pal.accent
    } else {
        pal.accent.gamma_multiply(0.85)
    };
    if t > 0.0 {
        painter.add(egui::Shape::line(arc(a0, a0 + (a1 - a0) * t), (4.0, col)));
    }
    let a = a0 + (a1 - a0) * t;
    painter.line_segment(
        [
            egui::pos2(c.x + (rad - 7.0) * a.cos(), c.y + (rad - 7.0) * a.sin()),
            egui::pos2(c.x + (rad - 1.0) * a.cos(), c.y + (rad - 1.0) * a.sin()),
        ],
        (2.0, col),
    );
    // Name under the knob, cut with "…" to the knob's width (imported knob
    // names such as "Brightness" are wider; full name on hover).
    let mut job =
        egui::text::LayoutJob::simple_singleline(label.to_owned(), egui::FontId::proportional(11.0), pal.text);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 2.0);
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    painter.galley(
        egui::pos2(
            rect.center().x - galley.size().x / 2.0,
            rect.bottom() - 6.0 - galley.size().y / 2.0,
        ),
        galley,
        pal.text,
    );
    r.on_hover_text(format!(
        "{label}: {:.0} % (drag / wheel; double-click: reset)",
        t * 100.0
    ))
}

/// Volume (dB) and Pan rows of an audio track (clip, layer, group, composition).
pub fn audio_rows(ui: &mut egui::Ui, t: &mut lavmfx_core::AudioTrack, with_pan: bool) {
    param_row(
        ui,
        "Volume",
        &mut t.volume,
        RowOpts {
            animate: true,
            soft: Some((-60.0, 12.0)),
            hover: "Volume in dB (type −192 for silence)",
            ..Default::default()
        },
    );
    if with_pan {
        pan_row(ui, t);
    }
}

pub fn pan_row(ui: &mut egui::Ui, t: &mut lavmfx_core::AudioTrack) {
    param_row(
        ui,
        "Pan",
        &mut t.pan,
        RowOpts {
            animate: true,
            hover: "Balance: −1 left … 1 right",
            ..Default::default()
        },
    );
}

/// Dashboard: 8 link knobs any param of this owner can follow (P › Dashboard).
pub fn dashboard_section(
    ui: &mut egui::Ui,
    dash: &mut lavmfx_core::ParameterCollection,
    ids: &mut lavmfx_core::IdGen,
    salt: impl std::hash::Hash + std::fmt::Debug,
    open: bool,
) {
    use lavmfx_core::drive::{LINKS, ensure_links, link_key, link_label};
    // `&salt` hashes as `salt`: the section keeps its id (and saved folding).
    if section_header(ui, ("dashboard", &salt), "Dashboard", open, false).open {
        ensure_links(dash, ids);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for i in 0..LINKS {
                let label = link_label(dash, i);
                if let Some(lavmfx_core::Param::Range(p)) = dash.get_mut(&link_key(i)) {
                    let id = egui::Id::unique(("dashboard-rename", &salt, i));
                    let r = knob(ui, &label, p);
                    let name = egui::Rect::from_min_max(r.rect.min + vec2(0.0, KNOB_NAME_Y), r.rect.max);
                    // Double-click the name: rename it (Enter or a click away
                    // keeps it, Esc cancels, empty = back to "Link n").
                    if r.double_clicked() && r.interact_pointer_pos().is_some_and(|q| name.contains(q)) {
                        ui.data_mut(|d| d.insert_temp(id, label.clone()));
                    }
                    let Some(mut text) = ui.data(|d| d.get_temp::<String>(id)) else {
                        r.on_hover_text(format!("{label} (double-click the name: rename)"));
                        continue;
                    };
                    let edit = ui.put(
                        name.expand2(vec2(4.0, 1.0)),
                        egui::TextEdit::singleline(&mut text).font(egui::TextStyle::Small),
                    );
                    edit.request_focus();
                    let (enter, esc) =
                        ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
                    if esc {
                        ui.data_mut(|d| d.remove_temp::<String>(id));
                    } else if enter || edit.lost_focus() {
                        ui.data_mut(|d| d.remove_temp::<String>(id));
                        let t = text.trim();
                        p.view.get_or_insert_with(Default::default).alternative_name =
                            (!t.is_empty()).then(|| t.to_owned());
                    } else {
                        ui.data_mut(|d| d.insert_temp(id, text));
                    }
                }
            }
        });
    }
}

/// Plain-number row (Advanced Output properties): `name · − + · slider` with
/// the value on it, aligned with [`param_row`]. `slider: false` = a value box
/// instead (pixel positions). Double-click the name = `default`. Returns true on change.
pub fn value_row(
    ui: &mut egui::Ui,
    label: &str,
    v: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    default: f32,
    slider: bool,
) -> bool {
    let (lo, hi) = (*range.start(), *range.end());
    let before = *v;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        let name = label_cell(ui, |ui| row_label(ui, label)).inner;
        if name.double_clicked() {
            *v = default;
        }
        let decimals = if step >= 1.0 { 0 } else { 2 };
        if !slider {
            ui.add_sized(
                [VALUE_W, ROW_H],
                egui::DragValue::new(v)
                    .range(lo..=hi)
                    .speed(step)
                    .max_decimals(decimals),
            );
        }
        let fine = ui.input(|i| i.modifiers.shift);
        let s = if fine { step / 10.0 } else { step };
        if small_button(ui, "−").on_hover_text("Decrease (Shift: fine)").clicked() {
            *v = (*v - s).clamp(lo, hi);
        }
        if small_button(ui, "+").on_hover_text("Increase (Shift: fine)").clicked() {
            *v = (*v + s).clamp(lo, hi);
        }
        if slider {
            ui.spacing_mut().slider_width = (ui.available_width() - 4.0).max(30.0);
            let mut x = *v as f64;
            let r = wheel_slider(ui, &mut x, lo as f64..=hi as f64, Wheel::Linear, false);
            if r.changed() {
                *v = x as f32;
            }
            slider_text(ui, r.rect, &format!("{:.decimals$}", *v));
        }
    });
    row_separator(ui);
    *v != before
}

/// Search box with a clear button (✕, shown while there is text; Esc in the
/// box clears too). Returns the text box's response.
pub fn search_field(ui: &mut egui::Ui, text: &mut String, hint: &str) -> egui::Response {
    ui.horizontal(|ui| {
        let clear_w = if text.is_empty() {
            0.0
        } else {
            ROW_H + ui.spacing().item_spacing.x
        };
        let r = ui.add(
            egui::TextEdit::singleline(text)
                .hint_text(hint)
                .desired_width((ui.available_width() - clear_w).max(40.0)),
        );
        if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            text.clear();
        }
        if !text.is_empty()
            && icon_button(ui, Icon::Close, false, vec2(ROW_H, ROW_H), true)
                .on_hover_text("Clear the search")
                .clicked()
        {
            text.clear();
            r.request_focus();
        }
        r
    })
    .inner
}

/// Collapsible browser category: green caps title with a triangle; click the
/// row to fold. Always open while `searching`. `add` runs when open.
pub fn category<R>(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    title: &str,
    searching: bool,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let pal = super::theme::pal(ui);
    let id = ui.make_persistent_id(("browser-category", id_salt));
    let mut st = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true);
    ui.add_space(4.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() && !searching {
        st.toggle(ui);
    }
    let open = st.is_open() || searching;
    let openness = if searching { 1.0 } else { st.openness(ui.ctx()) };
    let icon = egui::Rect::from_center_size(rect.left_center() + vec2(6.0, 0.0), vec2(10.0, 10.0));
    egui::collapsing_header::paint_default_icon(ui, openness, &resp.clone().with_new_rect(icon));
    let color = if resp.hovered() { pal.text_strong } else { pal.accent };
    ui.painter().text(
        rect.left_center() + vec2(16.0, 0.0),
        egui::Align2::LEFT_CENTER,
        title,
        egui::TextStyle::Small.resolve(ui.style()),
        color,
    );
    st.store(ui.ctx());
    open.then(|| add(ui))
}

/// Status bar meters (drawn icons: the fonts have no such symbols).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeterIcon {
    Cpu,
    Gpu,
    Ram,
}

/// Icon + percentage for the status bar; turns amber from 75 %, red from
/// 90 %. `hover` gives the details.
pub fn status_meter(ui: &mut egui::Ui, icon: MeterIcon, percent: f32, hover: &str) -> egui::Response {
    let pal = super::theme::pal(ui);
    let color = if percent >= 90.0 {
        pal.danger
    } else if percent >= 75.0 {
        pal.pending
    } else {
        pal.text
    };
    let r = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let h = ui.text_style_height(&egui::TextStyle::Body);
            let (rect, _) = ui.allocate_exact_size(vec2(h * 1.15, h), egui::Sense::hover());
            paint_meter_icon(ui.painter(), rect, icon, color);
            // Fixed width so the bar doesn't shift as the numbers change.
            let (t, _) = ui.allocate_exact_size(vec2(h * 1.9, h), egui::Sense::hover());
            ui.painter().text(
                t.left_center(),
                egui::Align2::LEFT_CENTER,
                format!("{percent:.0}%"),
                egui::TextStyle::Body.resolve(ui.style()),
                color,
            );
        })
        .response;
    r.on_hover_text(hover)
}

fn paint_meter_icon(p: &egui::Painter, rect: egui::Rect, icon: MeterIcon, fg: Color32) {
    let c = rect.center();
    let k = rect.height() / 16.0;
    let st = egui::Stroke::new(1.3 * k.max(0.8), fg);
    let r = |cx: f32, cy: f32, w: f32, h: f32| egui::Rect::from_center_size(egui::pos2(cx, cy), vec2(w * k, h * k));
    match icon {
        MeterIcon::Cpu => {
            // Chip: body with a die in the middle and three pins per side.
            p.rect_stroke(r(c.x, c.y, 9.0, 9.0), 1.0, st, egui::StrokeKind::Middle);
            p.rect_filled(r(c.x, c.y, 4.0, 4.0), 0.0, fg);
            for i in [-3.0, 0.0, 3.0] {
                let o = i * k;
                p.line_segment(
                    [egui::pos2(c.x + o, c.y - 4.5 * k), egui::pos2(c.x + o, c.y - 7.0 * k)],
                    st,
                );
                p.line_segment(
                    [egui::pos2(c.x + o, c.y + 4.5 * k), egui::pos2(c.x + o, c.y + 7.0 * k)],
                    st,
                );
                p.line_segment(
                    [egui::pos2(c.x - 4.5 * k, c.y + o), egui::pos2(c.x - 7.0 * k, c.y + o)],
                    st,
                );
                p.line_segment(
                    [egui::pos2(c.x + 4.5 * k, c.y + o), egui::pos2(c.x + 7.0 * k, c.y + o)],
                    st,
                );
            }
        }
        MeterIcon::Gpu => {
            // Graphics card: board with a fan, bracket on the left, contacts below.
            let board = r(c.x + 1.0 * k, c.y - 1.0 * k, 14.0, 9.0);
            p.rect_stroke(board, 1.5, st, egui::StrokeKind::Middle);
            p.circle_stroke(egui::pos2(board.center().x + 1.5 * k, board.center().y), 2.6 * k, st);
            p.line_segment(
                [
                    egui::pos2(board.left() - 1.5 * k, board.top()),
                    egui::pos2(board.left() - 1.5 * k, c.y + 6.5 * k),
                ],
                st,
            );
            p.rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(board.left() + 2.0 * k, board.bottom()),
                    egui::pos2(board.right() - 4.0 * k, board.bottom() + 2.5 * k),
                ),
                0.0,
                fg,
            );
        }
        MeterIcon::Ram => {
            // Memory stick: board with three chips and a row of contacts.
            let board = r(c.x, c.y - 0.5 * k, 16.0, 8.0);
            p.rect_stroke(board, 1.0, st, egui::StrokeKind::Middle);
            for i in [-4.5, 0.0, 4.5] {
                p.rect_filled(r(c.x + i * k, c.y - 1.0 * k, 3.0, 4.0), 0.0, fg);
            }
            for i in 0..6 {
                let x = board.left() + (2.0 + i as f32 * 2.4) * k;
                p.line_segment(
                    [egui::pos2(x, board.bottom()), egui::pos2(x, board.bottom() + 2.5 * k)],
                    st,
                );
            }
        }
    }
}

/// Focus an inline text field (a rename) on the first frame it shows, not
/// every frame: one that takes focus each frame never loses it on Enter or
/// a click elsewhere, and keeps typing away from every other field.
pub fn focus_first_frame(ui: &egui::Ui, r: &egui::Response) {
    let key = r.id.with("focus-first-frame");
    let frame = ui.ctx().cumulative_frame_nr();
    let last: Option<u64> = ui.data(|d| d.get_temp(key));
    if last.is_none_or(|f| f + 1 < frame) {
        r.request_focus();
    }
    ui.data_mut(|d| d.insert_temp(key, frame));
}
