//! Eight seconds of actual engine publications per selected plot. No interpolation of audio-rate contacts.
use super::*;
use std::collections::VecDeque;

const WINDOW: f64 = 8.;
// Group, name, unit. Keep per-note mechanical quantities ahead of performance counters.
const SIGNALS: &[(&str, &str, &str)] = &[
    ("Action", "Damper lift", "%"),
    ("Action", "Hammer lift", "%"),
    ("Action", "Key depression", "%"),
    ("Action", "Key speed", "m/s"),
    ("Action", "Hammer contact force · peak", "N"),
    ("Action", "Felt compression", "µm"),
    ("Action", "Shank flex", "µm"),
    ("Wires", "Wire midpoint displacement", "µm"),
    ("Wires", "Wire damping rate", "/s"),
    ("Wires", "Wire tension change", "N"),
    ("Pedals", "Sustain travel", "%"),
    ("Pedals", "Soft pedal travel", "%"),
    ("Soundboard", "Peak displacement", "µm"),
    ("Output", "Output peak", ""),
    ("Diagnostics", "Awake strings", ""),
    ("Diagnostics", "Render load", "%"),
    ("Diagnostics", "Over-budget blocks", ""),
];
fn label(i: usize) -> &'static str {
    SIGNALS
        .get(i)
        .map_or_else(|| PARAMS[i - SIGNALS.len()].name, |s| s.1)
}
struct Plot {
    id: u64,
    signal: usize,
    pin: Option<i32>,
    contact_cursor: Option<u64>,
    history: VecDeque<(f64, f32, Option<i32>)>,
}
impl Plot {
    fn new(id: u64, signal: usize) -> Self {
        Self {
            id,
            signal,
            pin: None,
            contact_cursor: None,
            history: VecDeque::new(),
        }
    }
}
pub(super) struct Inspect {
    plots: Vec<Plot>,
    serial: u64,
    paused: bool,
    generation: Option<u64>,
}
impl Inspect {
    pub(super) fn new() -> Self {
        Self {
            plots: vec![Plot::new(0, 0)],
            serial: 1,
            paused: false,
            generation: None,
        }
    }
}
fn read(
    s: &Snapshot,
    shared: &Shared,
    params: &PianoParams,
    plot: &Plot,
) -> Option<(f32, Option<i32>)> {
    let i = plot.signal;
    let note = if i <= 9 {
        Some(plot.pin.unwrap_or(s.focus_midi)).filter(|m| (21..=108).contains(m))
    } else {
        None
    };
    if i <= 9 && note.is_none() {
        return None;
    }
    let key = note.map_or(0, |k| (k - 21) as usize);
    let y = match i {
        0 => s.key_damper_lift[key] * 100.,
        1 => s.key_hammer_lift[key] * 100.,
        2 => s.key_depression * 100.,
        3 => s.key_speed,
        4 => {
            // Contact can start and finish between display frames. Use the actual
            // solver peak retained for this stroke, rather than sampling a zero tail.
            let trace=&s.action;
            let first=plot.contact_cursor.unwrap_or_else(||trace.latest_step.saturating_sub((1.0/(30.0*trace.internal_dt_s)) as u64));
            trace.contacts().filter(|c| c.peak_solve_step>=first && c.peak_solve_step<trace.latest_step &&
                trace.stroke(c.stroke_sequence).is_some_and(|stroke|Some(stroke.midi as i32)==note))
                .map(|c|c.peak_total_force_n as f32).fold(0., f32::max)
        }
        5 => s.felt_compression_m * 1e6,
        6 => s.shank_flex_m * 1e6,
        7 => {
            let n = s.shape_nodes[0];
            if n == 0 {
                return None;
            }
            (s.shape[0][(n - 1) / 2] + s.shape[0][n / 2]) * 0.5e6
        }
        8 => s.wire_damping,
        9 => s.wire_tension_change,
        10 => s.sustain_pos * 100.,
        11 => s.soft_pos * 100.,
        12 => s.board.iter().map(|v| v.abs()).fold(0., f32::max) * 1e6,
        13 => shared.output_peak.load(),
        14 => s.awake as f32,
        15 => shared.load.load() * 100.,
        16 => shared.over_budget.load(Ordering::Relaxed) as f32,
        i => match &params.settings[i - SIGNALS.len()] {
            Setting::Number(p) => p.value(),
            Setting::Switch(p) => u8::from(p.value()) as f32,
        },
    };
    y.is_finite().then_some((y, note))
}
pub(super) fn record(state: &mut State, generation: u64, now: f64) {
    let scope = &mut state.inspect;
    if scope.paused {
        return;
    }
    for p in &mut scope.plots {
        if scope.generation != Some(generation)
            || p.history
                .back()
                .is_some_and(|v| now < v.0)
        {
            p.history.clear();
            p.contact_cursor=None;
        }
        while p.history.len() >= 512 || p.history.front().is_some_and(|v| now - v.0 > WINDOW) {
            p.history.pop_front();
        }
        if let Some((y, note)) = read(&state.snap_to, &state.shared, &state.params, p) {
            p.history.push_back((now, y, note));
        }
        p.contact_cursor=Some(state.snap_to.action.latest_step);
    }
    scope.generation = Some(generation);
}
fn draw(ui: &mut Ui, p: &mut Plot, h: f32) -> bool {
    let mut remove = false;
    Frame::new()
        .fill(PANEL)
        .corner_radius(6.)
        .inner_margin(8.)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let old = p.signal;
                ComboBox::from_id_salt("signal")
                    .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                    .width(170.)
                    .selected_text(label(p.signal))
                    .show_ui(ui, |ui| {
                        ui.collapsing("Setup controls", |ui| {
                            for (i, param) in PARAMS.iter().enumerate() {
                                if ui.selectable_value(&mut p.signal, i + SIGNALS.len(), param.name).clicked() { ui.memory_mut(|m|m.close_popup()); }
                            }
                        });
                        let mut group = "";
                        for (i, &(g, name, _)) in SIGNALS.iter().enumerate() {
                            if group != g {
                                ui.weak(g);
                                group = g;
                            }
                            if ui.selectable_value(&mut p.signal, i, name).clicked() { ui.memory_mut(|m|m.close_popup()); }
                        }
                    });
                if old != p.signal {
                    p.history.clear();
                    p.pin = None;
                }
                if p.signal <= 1 {
                    let prev = p.pin;
                    ComboBox::from_id_salt("key")
                        .width(102.)
                        .selected_text(p.pin.map(note_name).unwrap_or_else(|| "Latest note".into()))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut p.pin, None, "Latest note");
                            for m in 21..=108 {
                                ui.selectable_value(&mut p.pin, Some(m), note_name(m));
                            }
                        });
                    if p.pin != prev {
                        p.history.clear();
                    }
                } else if p.signal <= 9 {
                    ui.weak("Latest note");
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    remove = ui.small_button("Remove").clicked();
                });
            });
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
            let painter = ui.painter_at(rect);
            let unit = SIGNALS.get(p.signal).map_or("", |s| s.2);
            let (lo, hi) = match p.signal {
                0..=2 | 10 | 11 => (0., 100.),
                13 => (0., 1.),
                i if i >= SIGNALS.len() => {
                    let q = &PARAMS[i - SIGNALS.len()];
                    (q.lo as f32, q.hi as f32)
                }
                _ => p
                    .history
                    .iter()
                    .fold((0.0f32, 0.001f32), |(lo, hi), s| (lo.min(s.1), hi.max(s.1))),
            };
            let area = Rect::from_min_max(rect.min + vec2(2., 14.), rect.max - vec2(2., 4.));
            for sec in 0..=8 {
                let x = area.left() + area.width() * sec as f32 / 8.;
                painter.vline(x, area.y_range(), Stroke::new(0.6, Color32::from_gray(46)));
            }
            let end = p.history.back().map_or(0., |v| v.0);
            let mut prev = None;
            for &(t, y, note) in &p.history {
                let pt = pos2(
                    area.right() - ((end - t) / WINDOW) as f32 * area.width(),
                    area.bottom() - ((y - lo) / (hi - lo)).clamp(0., 1.) * area.height(),
                );
                if p.signal==4 && y>0. {
                    painter.line_segment([pos2(pt.x,area.bottom()),pt],Stroke::new(1.8,AMBER));
                    painter.circle_filled(pt,2.,AMBER);
                } else if let Some((last, k, then)) = prev {
                    if k == note && t-then<=0.25 {
                        painter.line_segment([last, pt], Stroke::new(1.6, AMBER));
                    } else { painter.circle_filled(pt,1.6,AMBER); }
                }
                prev = Some((pt, note,t));
            }
            let axes = if p.history.is_empty() && p.signal <= 9 && p.pin.is_none() {
                "Waiting for a note".into()
            } else {
                format!("{lo:.2} – {hi:.2} {unit}")
            };
            painter.text(
                rect.right_top(),
                Align2::RIGHT_TOP,
                axes,
                FontId::monospace(10.),
                MUTED,
            );
        });
    remove
}
pub(super) fn paint(state: &mut State, ui: &mut Ui, size: Vec2) {
    let scope = &mut state.inspect;
    ui.set_min_size(size);
    ui.horizontal(|ui| {
        if ui.button("+ Add plot").clicked() {
            scope.plots.push(Plot::new(scope.serial, 10));
            scope.serial += 1;
        }
        if ui
            .selectable_label(
                scope.paused,
                if scope.paused {
                    "Resume plots"
                } else {
                    "Pause plots"
                },
            )
            .on_hover_text("Hold the traces for a closer look. The piano keeps playing.")
            .clicked()
        {
            scope.paused = !scope.paused;
        }
        ui.weak("Last 8 seconds · display rate");
    });
    let h = (size.y - 95.).clamp(72., 220.);
    let mut remove = None;
    ScrollArea::vertical()
        .id_salt("inspect.traces")
        .auto_shrink([false, false])
        .max_height((size.y - 40.).max(50.))
        .show(ui, |ui| {
            for p in &mut scope.plots {
                if ui.push_id(p.id, |ui| draw(ui, p, h)).inner {
                    remove = Some(p.id);
                }
            }
        });
    if let Some(id) = remove {
        scope.plots.retain(|p| p.id != id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hammer_peak_survives_a_complete_contact_between_display_reads() {
        let mut plugin=crate::PhysicalPiano::with_demos(||Default::default());
        assert!(plugin.initialize_engine(48000.,512));
        let mut state=State::new(plugin.params.clone(),plugin.shared.clone(),plugin.demos.clone(),Default::default());
        state.inspect.plots[0].signal=4;
        let p=&mut plugin.built.as_mut().unwrap().piano; state.snap_to=p.new_snapshot();
        p.fill_snapshot(&mut state.snap_to,60);record(&mut state,1,0.);
        p.note_on(60,2.); let mut measured=0.0_f64;
        for _ in 0..1600 { p.step(); }
        p.fill_snapshot(&mut state.snap_to,60);
        for c in state.snap_to.action.contacts(){ measured=measured.max(c.peak_total_force_n); }
        assert!(measured>0. && state.snap_to.hammer_force==[0.;3]);
        record(&mut state,1,1./30.); assert_eq!(state.inspect.plots[0].history.back().unwrap().1,measured as f32);
        for _ in 0..1600 {p.step();} p.fill_snapshot(&mut state.snap_to,60);record(&mut state,1,2./30.);
        assert_eq!(state.inspect.plots[0].history.back().unwrap().1,0.);
    }
    #[test]
    fn focused_wire_keeps_previous_notes_on_its_timeline() {
        let mut plugin=crate::PhysicalPiano::with_demos(||Default::default());
        assert!(plugin.initialize_engine(48000.,512));
        let mut state=State::new(plugin.params.clone(),plugin.shared.clone(),plugin.demos.clone(),Default::default());
        assert_eq!(state.tab,3); assert_eq!(state.inspect.plots.len(),1);
        let p=&mut plugin.built.as_mut().unwrap().piano;
        state.snap_to=p.new_snapshot();state.inspect.plots[0].signal=7;
        for (i,midi) in [60,64,67].into_iter().enumerate(){
            p.note_on(midi,2.); p.process(&mut [0.;512], &mut [0.;512]);
            p.fill_snapshot(&mut state.snap_to,midi); record(&mut state,1,i as f64/30.);
        }
        let history=&state.inspect.plots[0].history;
        assert_eq!(history.iter().map(|(_,_,k)|*k).collect::<Vec<_>>(),vec![Some(60),Some(64),Some(67)]);
        state.inspect.paused=true; record(&mut state,1,0.1);assert_eq!(state.inspect.plots[0].history.len(),3);
    }
}
