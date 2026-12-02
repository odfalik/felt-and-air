//! One key's unison, viewed obliquely: the wires share a bridge and one damper.
use super::kit;
use super::*;

// Fixed display magnification: a dying string never grows to fill the picture.
fn motion(m: f32) -> f32 {
    2.5 * (m * 8_000.).tanh()
}

pub(super) fn paint(state: &mut State, ui: &mut Ui, setter: &ParamSetter, size: Vec2) {
    let o = state.params.options();
    let midi = if (21..=108).contains(&state.snap.focus_midi) {
        state.snap.focus_midi
    } else {
        60
    };
    let Some(note) = state.preview_design.notes.iter().find(|n| n.midi == midi) else {
        return;
    };
    let wires = note.strings.len().min(3);
    let (r, response) = ui.allocate_exact_size(size, Sense::hover());
    #[cfg(test)]
    trace_left_target(ui, "strings-panel", response.rect);
    let p = ui.painter_at(r);
    p.rect_filled(r, 8., PANEL);
    p.text(
        r.left_top() + vec2(16., 12.),
        Align2::LEFT_TOP,
        format!(
            "{}  ·  {} {}",
            note_name(midi),
            wires,
            if wires == 1 { "string" } else { "strings" }
        ),
        FontId::proportional(15.),
        ui.visuals().text_color(),
    );
    let x0 = r.left() + 25.;
    let right = r.right() - 25.;
    let duplex = o.duplex && !note.duplex.is_empty();
    let bridge = if duplex {
        right - (right - x0) * 0.13
    } else {
        right
    };
    let span = bridge - x0;
    let cy = r.center().y + 4.;
    let gap = 8.;
    let top = cy - (wires.saturating_sub(1) as f32) * gap * 0.5;
    let bottom = 2. * cy - top;
    let endpoint = |x, color| {
        p.line_segment(
            [pos2(x, top - 9.), pos2(x, bottom + 9.)],
            Stroke::new(3., color),
        );
    };
    endpoint(x0, kit::STEEL);
    endpoint(bridge, kit::WOOD);
    let first = state
        .preview_design
        .notes
        .iter()
        .take_while(|n| n.midi != midi)
        .map(|n| n.strings.len() * (if n.two_polarisations { 2 } else { 1 }) + n.duplex.len())
        .sum::<usize>();
    for (i, wire) in note.strings.iter().take(wires).enumerate() {
        let y = top + i as f32 * gap;
        let n = state.snap.shape_nodes[i].min(state.snap.shape[i].len());
        let pts = if state.snap.focus_midi == midi && n >= 2 {
            (0..n)
                .map(|j| {
                    pos2(
                        x0 + span * j as f32 / (n - 1) as f32,
                        y - motion(state.snap.shape[i][j]),
                    )
                })
                .collect()
        } else {
            vec![pos2(x0, y), pos2(bridge, y)]
        };
        kit::wire(
            &p,
            &pts,
            wire,
            i,
            state
                .snap
                .string_level
                .get(first + i)
                .copied()
                .unwrap_or(0.),
            if kit::wound(wire) { 2.4 } else { 1.6 },
        );
        if duplex {
            p.line_segment(
                [pos2(bridge, y), pos2(right, y)],
                Stroke::new(1., kit::wire_color(wire, i).gamma_multiply(0.55)),
            );
        }
    }
    if note.has_damper {
        let d = state.snap.damper_span;
        let (center, width) = if state.snap.focus_midi == midi && d[1] > d[0] {
            ((d[0] + d[1]) * 0.5, (d[1] - d[0]) * span)
        } else {
            (0.22, 0.12 * span)
        };
        let lift = state.snap.key_damper_lift[(midi - 21) as usize].clamp(0., 1.);
        let height = bottom - top + 12.;
        let contact = pos2(x0 + center * span, bottom + 5. - lift * (height + 5.));
        kit::damper_head(&p, contact, width.clamp(24., 64.), height, 1.);
    }
    let sx = x0 + span * note.strike_ratio as f32;
    let handle = pos2(sx, bottom + 24.);
    p.line_segment(
        [pos2(sx, bottom + 4.), handle],
        Stroke::new(1., AMBER.gamma_multiply(0.75)),
    );
    p.circle_filled(handle, 3., AMBER);
    let caption = p.text(
        handle + vec2(-5., 6.),
        Align2::LEFT_TOP,
        "Hammer strike  ↔",
        FontId::proportional(12.),
        AMBER,
    );
    let hit=ui.interact(caption.union(Rect::from_center_size(handle,vec2(20.,22.))).expand(2.),ui.id().with("strings-strike-drag"),Sense::drag()).on_hover_cursor(CursorIcon::ResizeHorizontal).on_hover_text("Drag to move where the hammer strikes the strings. This changes the tone of new notes.");
    if hit.dragged() {
        let ratio = (note.strike_ratio / o.strike_position).max(0.04);
        let index = PARAMS
            .iter()
            .position(|p| p.name == "Strike point")
            .unwrap();
        if let Setting::Number(param) = &state.params.settings[index] {
            set_number(
                setter,
                param,
                (o.strike_position + hit.drag_delta().x as f64 / (span as f64 * ratio))
                    .clamp(0.5, 1.8) as f32,
            );
        }
        state.active_param = index;
        state.preset = "Custom setup".into();
    }
    p.text(
        pos2(bridge, top - 13.),
        Align2::RIGHT_BOTTOM,
        "Bridge",
        FontId::proportional(11.),
        MUTED,
    );
    p.text(
        r.left_bottom() + vec2(16., -10.),
        Align2::LEFT_BOTTOM,
        format!("Speaking length {:.2} m", note.strings[0].length),
        FontId::proportional(11.),
        MUTED,
    );
}
