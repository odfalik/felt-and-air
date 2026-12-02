//! Merlin-inspired grouped dark-matte control cards and tactile rotary knobs with
//! hoverable, clickable, magnetically-snapped musical/acoustic detents.
//! Every parameter change uses proper `ParamSetter` begin/set/end host gestures.

use super::*;
use nih_plug::prelude::Param as NihParam;
use piano_engine::params::Param as EngineParam;

const CARD_BG: Color32 = Color32::from_rgb(22, 26, 30);
const CARD_BORDER: Color32 = Color32::from_rgb(44, 51, 56);
const DIAL_BG: Color32 = Color32::from_rgb(29, 34, 39);
const DIAL_HOVER: Color32 = Color32::from_rgb(38, 45, 51);
const TRACK_BG: Color32 = Color32::from_rgb(52, 60, 66);

/// A named physical/musical detent along a rotary knob's range.
struct Detent {
    value: f32,
    title: &'static str,
    note: &'static str,
}

fn detents_for(p: &EngineParam) -> &'static [Detent] {
    match p.name {
        "Lid angle" => &[
            Detent { value: 0.0, title: "Closed (0°)", note: "Lid down: intimate, warm sound; wood shadows upper treble." },
            Detent { value: 18.0, title: "Short stick (18°)", note: "Half-stick prop: balanced chamber-music warmth and clarity." },
            Detent { value: 38.0, title: "Full stick (38°)", note: "Standard concert prop: full open treble projection." },
            Detent { value: 55.0, title: "Wide open (55°)", note: "Maximum open aperture and direct overhead brightness." },
        ],
        "Pitch of A4" => &[
            Detent { value: 415.0, title: "Baroque (415 Hz)", note: "Historical baroque pitch, ~1 semitone below modern concert." },
            Detent { value: 432.0, title: "Verdi (432 Hz)", note: "Slightly warmer historical tuning reference." },
            Detent { value: 440.0, title: "Concert (440 Hz)", note: "Modern international standard tuning reference." },
            Detent { value: 442.0, title: "Orchestral (442 Hz)", note: "Bright European symphony orchestra standard." },
        ],
        "Wall absorption" => &[
            Detent { value: 0.06, title: "Stone / chapel (6%)", note: "Hard reflective stone walls with a long reverberant tail." },
            Detent { value: 0.18, title: "Recital room (18%)", note: "Warm wood-paneled recital room balance." },
            Detent { value: 0.42, title: "Studio (42%)", note: "Dry acoustic-treated room with crisp close imaging." },
        ],
        "Ceiling slope" => &[
            Detent { value: 0.0, title: "Flat ceiling (0°)", note: "Horizontal level ceiling." },
        ],
        "Wall splay" => &[
            Detent { value: 0.0, title: "Parallel walls (0%)", note: "No front-to-back wall taper." },
        ],
        "Wall skew" => &[
            Detent { value: 0.0, title: "Square walls (0%)", note: "Un-skewed orthogonal walls." },
        ],
        "Thickness" => &[
            Detent { value: 6.0, title: "Thin · 6 mm", note: "A lighter board that bends more easily." },
            Detent { value: 8.0, title: "Reference · 8 mm", note: "The thickness of the reference spruce board." },
            Detent { value: 10.0, title: "Thick · 10 mm", note: "Adds mass and resists bending." },
        ],
        "Loss factor" => &[
            Detent { value: 1.0, title: "Low loss · 1%", note: "The spruce keeps vibrating longer." },
            Detent { value: 2.0, title: "Reference · 2%", note: "The reference amount of loss in the wood." },
            Detent { value: 4.0, title: "High loss · 4%", note: "More vibration is absorbed within the board." },
        ],
        "Rib height" => &[
            Detent { value: 16.0, title: "Low · 16 mm", note: "Shallower ribs add less stiffness across the grain." },
            Detent { value: 22.0, title: "Reference · 22 mm", note: "Nominal height before each rib tapers toward the rim." },
            Detent { value: 30.0, title: "Tall · 30 mm", note: "Deeper ribs resist bending more strongly." },
        ],
        "Rib spacing" => &[
            Detent { value: 100.0, title: "Close · 100 mm", note: "More ribs fit across the board." },
            Detent { value: 125.0, title: "Reference · 125 mm", note: "Reference distance between neighbouring ribs." },
            Detent { value: 170.0, title: "Wide · 170 mm", note: "Leaves longer stretches of spruce between ribs." },
        ],
        "Crown radius" => &[
            Detent { value: 10.0, title: "Pronounced crown · 10 m", note: "A smaller radius makes a deeper arch." },
            Detent { value: 18.0, title: "Reference crown · 18 m", note: "The shallow dome of the reference board." },
            Detent { value: 50.0, title: "Shallow crown · 50 m", note: "A larger radius brings the board closer to flat." },
        ],
        "Bridge height" => &[
            Detent { value: 25.0, title: "Low · 25 mm", note: "A shorter bridge gives sideways string motion a shorter lever." },
            Detent { value: 34.0, title: "Reference · 34 mm", note: "Height of the reference hardwood bridge." },
            Detent { value: 45.0, title: "High · 45 mm", note: "A taller bridge adds leverage and mass." },
        ],
        "Rim grip" => &[
            Detent { value: 0.0, title: "Free edge (0%)", note: "Simply supported soundboard rim; edge free to tilt." },
            Detent { value: 0.5, title: "Semi-clamped (50%)", note: "Moderate perimeter restraint." },
            Detent { value: 1.0, title: "Clamped rim (100%)", note: "Firmly glued concert-grand hardwood rim." },
        ],
        "Ear spacing" => &[
            Detent { value: 0.18, title: "Human head (0.18 m)", note: "Realistic binaural ear spacing for headphones." },
            Detent { value: 0.50, title: "Stereo pair (0.50 m)", note: "Classic ORTF / spaced-pair recording image." },
        ],
        "Unison detune" => &[
            Detent { value: 0.0, title: "Pure unison (0 ct)", note: "Zero detuning between wires of a note (no beating)." },
            Detent { value: 0.2, title: "Close unison (0.2 ct)", note: "Tighter tuning keeps more body in a softly held note." },
            Detent { value: 0.6, title: "Open unison (0.6 ct)", note: "More shimmer as the wires drift in and out of phase." },
            Detent { value: 4.5, title: "Honky-tonk (4.5 ct)", note: "Wide saloon detuning with pronounced beating." },
        ],
        "Felt hardness" | "Hammer mass" | "Felt damping" | "Strike point" | "Action knocks"
        | "Damper strength" | "Pedal noise" | "Internal loss" | "Wire stiffness" => &[
            Detent { value: 1.0, title: "Reference (1.00×)", note: "Factory concert-grand reference calibration." },
        ],
        _ => &[],
    }
}

pub(super) fn control_card(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(CARD_BG)
        .stroke(Stroke::new(0.75, CARD_BORDER))
        .corner_radius(7.0)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_min_width((ui.available_width() - 2.0).max(60.0));
            let mut heading=title.to_ascii_lowercase();
            if let Some(first)=heading.get_mut(..1) { first.make_ascii_uppercase(); }
            ui.label(RichText::new(heading).text_style(TextStyle::Body).strong().color(MUTED));
            ui.add_space(5.0);
            body(ui);
        });
    ui.add_space(7.0);
}

#[inline]
fn to_norm(v: f32, p: &EngineParam) -> f32 {
    let lo = p.lo as f32;
    let hi = p.hi as f32;
    if p.log && lo > 0.0 && hi > lo {
        ((v.clamp(lo, hi) / lo).ln() / (hi / lo).ln()).clamp(0.0, 1.0)
    } else {
        ((v - lo) / (hi - lo).max(1e-6)).clamp(0.0, 1.0)
    }
}

#[inline]
fn from_norm(t: f32, p: &EngineParam) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let lo = p.lo as f32;
    let hi = p.hi as f32;
    if p.log && lo > 0.0 && hi > lo {
        lo * (hi / lo).powf(t)
    } else {
        lo + (hi - lo) * t
    }
}

// Paint-only interpolation: host gestures and model values always remain immediate.
fn displayed_norm(ctx: &Context, id: Id, target: f32) -> f32 {
    ctx.animate_value_with_time(id.with("painted-norm"),target,0.12)
}

/// Renders one tactile rotary knob cell with hoverable/clickable magnetic detent ticks around the rim.
pub(super) fn rotary_knob_cell(
    ui: &mut Ui,
    setter: &ParamSetter,
    p: &EngineParam,
    param: &FloatParam,
    label: &str,
    help: &str,
    cell_width: f32,
    active: bool,
    mut constrain: impl FnMut(f32)->f32,
    preset: &mut String,
) -> bool {
    let mut interacted = false;
    let detents = detents_for(p);
    ui.allocate_ui_with_layout(
        vec2(cell_width, 78.0),
        Layout::top_down(Align::Center),
        |ui| {
            ui.set_max_width(cell_width);
            let dial_size = 40.0;
            // Include the rim in the response; never claim raw pointer clicks through popups.
            let (rect, response) = ui.allocate_exact_size(vec2(dial_size + 10., dial_size + 10.), Sense::click_and_drag());
            response.widget_info(|| WidgetInfo::slider(ui.is_enabled(), param.value() as f64, label));

            // Check if pointer is hovering one of the rim detent dots first so detent tooltips take priority!
            let center = rect.center();
            let outer_r = dial_size * 0.45;
            let detent_r = outer_r + 4.0;
            let inner_r = dial_size * 0.32;
            let start_ang = std::f32::consts::FRAC_PI_4 * 3.0;
            let sweep = std::f32::consts::PI * 1.5;

            let mut hovered_detent: Option<usize> = None;
            if let Some(ptr) = response.hover_pos() {
                let mut best_d = 6.5f32;
                for (di, det) in detents.iter().enumerate() {
                    let dn = to_norm(det.value, p);
                    let ang = start_ang + sweep * dn;
                    let dp = pos2(center.x + detent_r * ang.cos(), center.y + detent_r * ang.sin());
                    let dist = ptr.distance(dp);
                    if dist < best_d {
                        best_d = dist;
                        hovered_detent = Some(di);
                    }
                }
            }

            let cur_val = param.value();
            let active_detent = detents.iter().find(|d| (to_norm(d.value, p) - to_norm(cur_val, p)).abs() < 0.015);
            let tooltip_text = if let Some(di) = hovered_detent {
                let det = &detents[di];
                format!("{} (click to snap)\n{}", det.title, det.note)
            } else if let Some(det) = active_detent {
                format!("{label} · {}\n{help}\nDrag vertically (Shift for fine) · click rim dots to snap · double-click to reset.", det.title)
            } else if !detents.is_empty() {
                format!("{label}\n{help}\nDrag vertically (Shift for fine) · hover/click rim dots for detents · double-click to reset.")
            } else {
                format!("{label}\n{help}\nDrag vertically (Shift for fine) · double-click to reset.")
            };

            let response = response.on_hover_text(tooltip_text);
            #[cfg(test)]
            trace_control(ui, "control", param, &response);

            if response.hovered() || response.dragged() || response.has_focus() || hovered_detent.is_some() {
                interacted = true;
            }
            // Click directly on a hovered rim detent dot to snap cleanly!
            if let Some(di) = hovered_detent {
                if response.clicked_by(PointerButton::Primary) && (param.value()-detents[di].value).abs()>1e-6 {
                    set_number(setter, param, constrain(detents[di].value));
                    *preset = "Custom setup".into();
                    interacted = true;
                }
            }
            if response.has_focus() {
                let inc = ui.input(|i| i.key_pressed(Key::ArrowRight) || i.key_pressed(Key::ArrowUp));
                let dec = ui.input(|i| i.key_pressed(Key::ArrowLeft) || i.key_pressed(Key::ArrowDown));
                if inc || dec {
                    let step = if ui.input(|i| i.modifiers.shift) { 0.005 } else { 0.025 };
                    let cur = to_norm(param.value(), p);
                    let next = from_norm(cur + if inc { step } else { -step }, p);
                    set_number(setter, param, constrain(next));
                    *preset = "Custom setup".into();
                }
            }
            // Track raw virtual drag position in egui temp data so magnetic detents feel smooth & escapable!
            let raw_id = response.id.with("raw_norm");
            if response.drag_started() {
                ui.ctx().data_mut(|d| d.insert_temp(raw_id, to_norm(param.value(), p)));
                setter.begin_set_parameter(param);
            }
            if response.dragged() {
                let fine = ui.input(|i| i.modifiers.shift);
                let sens = if fine { 720.0 } else { 170.0 };
                let delta = -response.drag_delta().y / sens;
                if delta.abs() > 0.0 {
                    let prev_raw = ui
                        .ctx()
                        .data(|d| d.get_temp::<f32>(raw_id))
                        .unwrap_or_else(|| to_norm(param.value(), p));
                    let raw = (prev_raw + delta).clamp(0.0, 1.0);
                    ui.ctx().data_mut(|d| d.insert_temp(raw_id, raw));
                    let mut out_val = from_norm(raw, p);
                    // Gentle magnetic detent pull when not holding Shift
                    if !fine {
                        for det in detents {
                            let dn = to_norm(det.value, p);
                            if (raw - dn).abs() < 0.022 {
                                out_val = det.value;
                                break;
                            }
                        }
                    }
                    let bounded=constrain(out_val);
                    if bounded!=out_val {ui.ctx().data_mut(|d|d.insert_temp(raw_id,to_norm(bounded,p)));}
                    setter.set_parameter(param, bounded);
                    *preset = "Custom setup".into();
                }
            }
            if response.drag_stopped() {
                ui.ctx().data_mut(|d| d.remove::<f32>(raw_id));
                setter.end_set_parameter(param);
            }
            if hovered_detent.is_none()
                && response.double_clicked_by(PointerButton::Primary)
            {
                set_number(setter, param, constrain(param.default_plain_value()));
                *preset = "Custom setup".into();
                interacted = true;
            }

            // Paint tactile rotary dial + rim detent dots
            let painter = ui.painter();
            let norm = displayed_norm(ui.ctx(),response.id,to_norm(param.value(), p));
            let hovered = response.hovered() || response.dragged() || hovered_detent.is_some();

            let arc_pts = |t0: f32, t1: f32, r: f32, steps: usize| -> Vec<Pos2> {
                (0..=steps)
                    .map(|k| {
                        let a = start_ang + sweep * (t0 + (t1 - t0) * k as f32 / steps as f32);
                        pos2(center.x + r * a.cos(), center.y + r * a.sin())
                    })
                    .collect()
            };

            // Recessed background arc
            painter.add(Shape::line(arc_pts(0.0, 1.0, outer_r, 28), Stroke::new(2.0, TRACK_BG)));

            // Active amber arc (from center for bipolar params, else from 0)
            let bipolar = p.lo < 0.0 && p.hi > 0.0;
            let (a0, a1) = if bipolar {
                let z = to_norm(0.0, p);
                (z.min(norm), z.max(norm))
            } else {
                (0.0, norm)
            };
            if (a1 - a0).abs() > 0.004 {
                painter.add(Shape::line(
                    arc_pts(a0, a1, outer_r, 24),
                    Stroke::new(2.0, if hovered || active { AMBER } else { AMBER.gamma_multiply(0.86) }),
                ));
            }

            // Hoverable / clickable rim detent ticks!
            for (di, det) in detents.iter().enumerate() {
                let dn = to_norm(det.value, p);
                let ang = start_ang + sweep * dn;
                let dp = pos2(center.x + detent_r * ang.cos(), center.y + detent_r * ang.sin());
                let is_hov = hovered_detent == Some(di);
                let is_at = (norm - dn).abs() < 0.015;
                let r_dot = if is_hov { 3.0 } else if is_at { 2.1 } else { 1.5 };
                let col = if is_hov || is_at {
                    AMBER
                } else {
                    Color32::from_rgb(112, 122, 126)
                };
                painter.circle_filled(dp, r_dot, col);
                if is_hov {
                    painter.circle_stroke(dp, 4.6, Stroke::new(0.75, AMBER.gamma_multiply(0.65)));
                }
            }

            // Inner matte cap with subtle bevel ring
            painter.circle_filled(center, inner_r, if hovered { DIAL_HOVER } else { DIAL_BG });
            painter.circle_stroke(
                center,
                inner_r,
                Stroke::new(
                    0.75,
                    if hovered || active {
                        AMBER.gamma_multiply(0.75)
                    } else {
                        Color32::from_rgb(62, 70, 76)
                    },
                ),
            );

            // Indicator needle
            let needle_ang = start_ang + sweep * norm;
            let p_in = pos2(center.x + inner_r * 0.28 * needle_ang.cos(), center.y + inner_r * 0.28 * needle_ang.sin());
            let p_out = pos2(center.x + inner_r * 0.84 * needle_ang.cos(), center.y + inner_r * 0.84 * needle_ang.sin());
            painter.line_segment([p_in, p_out], Stroke::new(2.0, if hovered || active { AMBER } else { Color32::from_rgb(230, 228, 214) }));

            // Compact label + value + tiny factory reset
            ui.add_space(2.0);
            let short_lbl = short_label(label);
            ui.add(
                Label::new(
                    RichText::new(short_lbl)
                        .text_style(TextStyle::Small)
                        .color(if hovered || active { Color32::from_rgb(236, 234, 222) } else { Color32::from_rgb(196, 200, 198) }),
                )
                .truncate(),
            )
            .on_hover_text(format!("{label}\n{help}"));

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                ui.label(
                    RichText::new(guide::value(p, param.value() as f64))
                        .text_style(TextStyle::Monospace)
                        .color(AMBER),
                );

            });
        },
    );
    interacted
}

fn short_label(label: &str) -> &str {
    match label {
        "Hammer felt hardness" => "Felt hardness",
        "Hammer shank stiffness" => "Shank stiffness",
        "Damper stopping power" => "Damper power",
        "Damper resting weight" => "Damper weight",
        "Tuning reference: A4" => "Pitch A4",
        "Wire bending stiffness" => "Wire stiffness",
        "Bridge downbearing" => "Downbearing",
        "Hammer strike angle" => "Strike angle",
        "Distance between ribs" => "Rib spacing",
        "Piano left / right" => "Piano X",
        "Piano front / back" => "Piano Y",
        "Listener left / right" => "Listener X",
        "Listener front / back" => "Listener Y",
        _ => label,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn soundboard_knobs_have_described_landmarks_including_reference() {
        for p in PARAMS.iter().filter(|p|p.tab==3 && p.kind==piano_engine::params::Kind::Slider) {
            let marks=detents_for(p); assert!(marks.len()>=3,"{}",p.name);
            assert!(marks.iter().any(|d|((p.get)(&GrandOptions::default()) as f32-d.value).abs()<1e-5));
            assert!(marks.iter().all(|d| d.value>=p.lo as f32 && d.value<=p.hi as f32 && !d.note.is_empty()));
        }
    }
    #[test]
    fn painted_knob_reading_moves_continuously_without_changing_its_target() {
        let ctx=Context::default();
        let mut observed=Vec::new();
        for frame in 0..30 {
            let target=if frame<3 { 0.0 } else { 1.0 };
            let _=ctx.run(RawInput { time: Some(frame as f64/60.0), ..Default::default() }, |ctx| {
                observed.push(displayed_norm(ctx,Id::new("actual-knob-paint"),target));
            });
        }
        assert_eq!(observed[0],0.0);
        assert_eq!(observed[29],1.0);
        assert!(observed.windows(2).all(|v| v[0]<=v[1]));
        assert!(observed.iter().any(|v| *v>0.0 && *v<1.0));
    }
}
