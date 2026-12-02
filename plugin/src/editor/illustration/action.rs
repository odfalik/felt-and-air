//! Live rotational hammer cutaway + down-the-rail perspective bank of neighboring hammers,
//! driven by real measured engine `ActionTrace` and 30 Hz `Snapshot` telemetry (per-key hammer
//! and damper lifts, felt compression, shank flex, key depression, and live unison wire waves).
use super::*;
use crate::editor::kit;
use crate::editor::kit::WIRE_COLORS;
use piano_engine::piano::{ActionPhase, ActionPose, ActionPoseRecord, ActionStroke, ActionTrace};
use piano_engine::{GrandOptions, Snapshot};

const CROWN: Pos2 = Pos2::new(408.0, 100.0);
const PIVOT: Pos2 = Pos2::new(660.0, 222.0);
const CURVE_TOLERANCE: f32 = 0.25;
const LOOKBEHIND_S: f64 = 0.060;
const STALE_S: f64 = 0.100;
const CONTACT_CUE_S: f64 = 0.090;
const VIEW_GAP_MIN_M: f64 = -0.008;
const VIEW_GAP_MAX_M: f64 = 0.064;

#[derive(Clone, Copy, Debug, PartialEq)]
struct MotionPose {
    head_m: f64,
    key_m: f64,
    damper: f64,
    flex_m: f64,
    compression_m:f64,
    string_m: [f64; 3],
    phase: ActionPhase,
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct Provenance {
    lower_step: u64,
    upper_step: u64,
    alpha: f64,
    cursor_s: f64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct SampledPose {
    draw: MotionPose,
    source: Provenance,
    meta: ActionStroke,
}
#[derive(Clone, Copy)]
struct ContactCue {
    pose: MotionPose,
    pose_step: u64,
    solve_step: u64,
    _wire: usize,
    meta: ActionStroke,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum RenderState {
    Neutral,
    Buffering,
    AwaitingBracket,
    Unavailable(Option<SampledPose>),
    Live(SampledPose),
    Paused(SampledPose),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    None,
    Felt,
    Hammer,
    Shank,
    String,
    Gap,
    Damper,
    Key,
}
fn selected_part(name: &str) -> Part {
    match name {
        "Felt hardness" | "Felt damping" => Part::Felt,
        "Hammer mass" => Part::Hammer,
        "Shank springiness" => Part::Shank,
        "Strike point" | "Strike angle" => Part::String,
        "Let-off distance" => Part::Gap,
        "Damper strength" | "Damper weight" | "Pedal noise" => Part::Damper,
        "Action knocks" => Part::Key,
        _ => Part::None,
    }
}

#[cfg(test)]
#[allow(dead_code)]
#[derive(Clone)]
pub(in crate::editor) struct PaintTrace {
    pub panel: Rect,
    pub clip: Rect,
    pub status: &'static str,
    pub identity: Option<(u64, i16, u64)>,
    pub bracket: Option<(u64, u64, f64, f64)>,
    pub cue_steps: Option<(u64, u64, u64)>,
    pub felt_color: Color32,
    pub reference_color: Color32,
    pub cue_color: Color32,
}

/// Rotate point `p` around `PIVOT` by `angle` radians (screen space, +Y down).
#[inline]
fn rotate_around_pivot(p: Pos2, angle: f32) -> Pos2 {
    let (s, c) = angle.sin_cos();
    let d = p - PIVOT;
    pos2(PIVOT.x + d.x * c - d.y * s, PIVOT.y + d.x * s + d.y * c)
}

/// Solve exact rigid-body pivot rotation `Δθ` around `PIVOT` so that `CROWN` shifts
/// vertically by `dy_down` (positive = downward away from string, in cutaway units).
#[inline]
fn pivot_angle_for_drop(dy_down: f32) -> f32 {
    let r0 = CROWN - PIVOT; // (-252, -122)
    let radius = r0.length();
    let theta0 = r0.y.atan2(r0.x); // ~ -2.69 rad (upper-left quadrant)
    let target_y = (r0.y + dy_down).clamp(-radius * 0.90, radius * 0.90);
    // Keep hammer on the left side of the pivot (cos < 0): theta = PI - asin(y/R) wrapped to (-PI, PI]
    let sin_val = (target_y / radius).clamp(-0.98, 0.98);
    let mut theta = std::f32::consts::PI - sin_val.asin();
    if theta > std::f32::consts::PI {
        theta -= std::f32::consts::TAU;
    }
    let mut delta = theta - theta0;
    while delta > std::f32::consts::PI {
        delta -= std::f32::consts::TAU;
    }
    while delta < -std::f32::consts::PI {
        delta += std::f32::consts::TAU;
    }
    delta
}

// A retained hammer or the idle C4 preview may differ from the latest focused key.
// Its damper must follow that key's measured lift, not a zero/other-key focus field.
fn damper_lift_for_key(snap: &Snapshot, midi: i32) -> f32 {
    if snap.focus_midi == midi {
        snap.damper_lift.clamp(0.0, 1.0)
    } else {
        snap.key_damper_lift.get((midi - 21) as usize).copied().unwrap_or(0.0).clamp(0.0, 1.0)
    }
}

const WIPPEN_PIVOT: Pos2 = Pos2::new(635.0, 268.0);
const DAMPER_PIVOT: Pos2 = Pos2::new(620.0, 280.0);
const KNUCKLE_CONTACT: Pos2 = Pos2::new(584.5, 217.5);
fn hinge(point: Pos2, pivot: Pos2, angle: f32) -> Pos2 {
    let d = point - pivot;
    let (s, c) = angle.sin_cos();
    pivot + vec2(d.x * c - d.y * s, d.x * s + d.y * c)
}
const BALANCE: Pos2 = Pos2::new(475.0,304.0);
const CAP: Pos2 = Pos2::new(594.0,274.0);
fn key_point(v:Pos2, d:f32)->Pos2 { hinge(v,BALANCE,-0.05*d) }
// Solve the angle of a rigid flat contact face. In the lever's coordinates
// the follower has fixed normal distance h and can slide along its face.
fn face_angle(pivot:Pos2, follower:Pos2, h:f32)->f32 {
    let v=follower-pivot;
    (-v.y).atan2(-v.x)+(h/v.length()).asin()
}
fn wippen_point(point:Pos2, depression:f32)->Pos2 {
    hinge(point,WIPPEN_PIVOT,face_angle(WIPPEN_PIVOT,key_point(CAP,depression),CAP.y-WIPPEN_PIVOT.y))
}
fn jack_points(depression:f32, rest_drop:f32, let_off:f32)->[Pos2;3] {
    let tip=rotate_around_pivot(KNUCKLE_CONTACT,pivot_angle_for_drop(rest_drop));
    let base=pos2(tip.x-7.0,263.0);
    // The jack toes out about its own pin at the end of key travel. No
    // interpolated hammer rise: once escaped it cannot prop up the head.
    let trip=((depression-let_off+0.12)/0.12).clamp(0.,1.);
    [base,pos2(base.x,tip.y),tip].map(|v|wippen_point(hinge(v,base,-0.85*trip),depression))
}
fn repetition_points(depression: f32, rest_drop: f32) -> [Pos2; 2] {
    let tip = rotate_around_pivot(pos2(581.0, 216.8), pivot_angle_for_drop(rest_drop));
    [pos2(614.0, 258.0), tip].map(|v| wippen_point(v, depression))
}
fn damper_guide(lift: f32) -> [Pos2; 2] {
    let rise = lift.clamp(0.0, 1.0) * 22.0;
    [pos2(315.0, 85.0 - rise), pos2(315.0, 256.0 - rise)]
}
fn damper_lever(point: Pos2, lift: f32) -> Pos2 {
    hinge(point,DAMPER_PIVOT,face_angle(DAMPER_PIVOT,damper_guide(lift)[1],256.0-DAMPER_PIVOT.y))
}

fn rect_points(a: Pos2, b: Pos2) -> [Pos2; 4] {
    [a, pos2(b.x, a.y), b, pos2(a.x, b.y)]
}

pub(in crate::editor) struct ActionIllustration {
    felt: Vec<Pos2>,
    molding: Vec<Pos2>,
    seam: Vec<Pos2>,
    generation: Option<u64>,
    last_step: u64,
    last_sequence: u64,
    anchor_engine_s: f64,
    anchor_ui_s: f64,
    progress_ui_s: f64,
    suspended: bool,
    initial_fill: bool,
    initial_step: u64,
    owner_unavailable: bool,
    frozen: Option<SampledPose>,
}

impl Default for ActionIllustration {
    fn default() -> Self {
        let mut felt = vec![pos2(400.0, 100.0), pos2(418.0, 100.0)];
        cubic(&mut felt, pos2(432.0, 100.0), pos2(438.0, 109.0), pos2(438.0, 124.0), CURVE_TOLERANCE);
        cubic(&mut felt, pos2(438.0, 141.0), pos2(434.0, 170.0), pos2(427.0, 182.0), CURVE_TOLERANCE);
        cubic(&mut felt, pos2(419.0, 183.0), pos2(410.0, 175.0), pos2(404.0, 163.0), CURVE_TOLERANCE);
        cubic(&mut felt, pos2(396.0, 149.0), pos2(392.0, 133.0), pos2(393.0, 119.0), CURVE_TOLERANCE);
        cubic(&mut felt, pos2(393.0, 107.0), pos2(395.0, 100.0), pos2(400.0, 100.0), CURVE_TOLERANCE);
        felt.pop();
        let mut molding = vec![pos2(418.0, 135.0)];
        cubic(&mut molding, pos2(427.0, 134.0), pos2(432.0, 143.0), pos2(431.0, 155.0), CURVE_TOLERANCE);
        cubic(&mut molding, pos2(431.0, 164.0), pos2(429.0, 178.0), pos2(424.0, 182.0), CURVE_TOLERANCE);
        cubic(&mut molding, pos2(416.0, 178.0), pos2(410.0, 160.0), pos2(412.0, 147.0), CURVE_TOLERANCE);
        cubic(&mut molding, pos2(412.0, 140.0), pos2(414.0, 136.0), pos2(418.0, 135.0), CURVE_TOLERANCE);
        molding.pop();
        let mut seam = vec![pos2(398.0, 119.0)];
        cubic(&mut seam, pos2(398.0, 146.0), pos2(408.0, 167.0), pos2(420.0, 177.0), CURVE_TOLERANCE);

        Self {
            felt,
            molding,
            seam,
            generation: None,
            last_step: 0,
            last_sequence: 0,
            anchor_engine_s: 0.0,
            anchor_ui_s: 0.0,
            progress_ui_s: 0.0,
            suspended: true,
            initial_fill: false,
            initial_step: 0,
            owner_unavailable: false,
            frozen: None,
        }
    }
}

impl ActionIllustration {
    fn invalidate(&mut self) {
        self.generation = None;
        self.frozen = None;
        self.suspended = true;
        self.initial_fill = false;
        self.owner_unavailable = false;
    }

    pub(in crate::editor) fn receive(&mut self, generation: u64, trace: &ActionTrace, now: f64) {
        let first = trace.poses().next();
        if !trace.valid
            || !now.is_finite()
            || !trace.internal_dt_s.is_finite()
            || trace.internal_dt_s <= 0.0
            || trace.sample_stride_steps == 0
            || first.is_none()
            || trace.current_stroke().is_none()
        {
            self.invalidate();
            return;
        }
        let changed = self.generation != Some(generation);
        if changed {
            self.invalidate();
            self.generation = Some(generation);
            self.anchor_engine_s = trace.latest_step as f64 * trace.internal_dt_s - LOOKBEHIND_S;
            self.anchor_ui_s = now;
            self.progress_ui_s = now;
            self.initial_step = first.unwrap().pose.pose_step;
            self.initial_fill = true;
            self.suspended = false;
        } else if trace.latest_step < self.last_step || now < self.progress_ui_s {
            self.suspended = true;
            return;
        }
        let distance = first.unwrap().sequence.wrapping_sub(self.last_sequence);
        let gap = !changed && distance > 1 && distance < (1u64 << 63);
        let fresh = changed || trace.latest_step > self.last_step;
        if !changed && now - self.progress_ui_s > STALE_S {
            self.suspended = true;
        }
        if gap {
            self.suspended = true;
        } else if fresh && self.suspended {
            let candidate = trace.latest_step as f64 * trace.internal_dt_s - LOOKBEHIND_S;
            let forward = self.frozen.is_none_or(|shown| candidate >= shown.source.cursor_s);
            match Self::sample(trace, candidate) {
                Ok(Some(_)) if forward => {
                    self.anchor_engine_s = candidate;
                    self.anchor_ui_s = now;
                    self.suspended = false;
                    self.initial_fill = false;
                    self.owner_unavailable = false;
                }
                Err(_) => self.owner_unavailable = true,
                _ => {}
            }
        }
        if fresh {
            self.progress_ui_s = now;
        }
        self.last_step = trace.latest_step;
        self.last_sequence = trace.pose_sequence;
    }

    fn measured(meta: &ActionStroke, pose: &ActionPose) -> Option<MotionPose> {
        if !(0..128).contains(&meta.midi)
            || !(1..=3).contains(&meta.string_count)
            || !meta.hammer_mass_kg.is_finite()
            || meta.hammer_mass_kg <= 0.0
            || !meta.let_off_requested_m.is_finite()
            || !meta.check_distance_m.is_finite()
            || !meta.rest_distance_m.is_finite()
        {
            return None;
        }
        let head = match pose.phase {
            ActionPhase::Flight => pose.eta_m,
            ActionPhase::Returning | ActionPhase::Checked | ActionPhase::Rest => {
                let origin = &meta.return_origin;
                if !origin.valid
                    || !origin.reference_observed
                    || pose.pose_step < origin.transition_pose_step
                {
                    return None;
                }
                origin.origin_m - pose.hy_m
            }
            ActionPhase::Invalid => return None,
        };
        (head.is_finite() && pose.ky_m.is_finite()
            && pose
                .string_along_m
                .iter()
                .take(meta.string_count as usize)
                .all(|x| x.is_finite()))
        .then_some(MotionPose {
            head_m: head,
            key_m: pose.ky_m,
            damper: pose.damper_lift,
            flex_m:if pose.shank_observed() {pose.eta_m-pose.xi_m}else{0.},
            compression_m: if pose.phase==ActionPhase::Flight {pose.string_along_m.iter().take(meta.string_count as usize).map(|s|(head-s).max(0.)).fold(0.,f64::max)}else{0.},
            string_m: pose.string_along_m,
            phase: pose.phase,
        })
    }

    fn exact(trace: &ActionTrace, record: &ActionPoseRecord, cursor: f64) -> Result<Option<SampledPose>, u64> {
        let meta = trace.stroke(record.stroke_sequence).ok_or(record.stroke_sequence)?;
        Ok(Self::measured(meta, &record.pose).map(|draw| SampledPose {
            draw,
            meta: *meta,
            source: Provenance {
                lower_step: record.pose.pose_step,
                upper_step: record.pose.pose_step,
                alpha: 0.0,
                cursor_s: cursor,
            },
        }))
    }

    fn sample(trace: &ActionTrace, cursor: f64) -> Result<Option<SampledPose>, u64> {
        let mut records = trace.poses().peekable();
        let mut before: Option<&ActionPoseRecord> = None;
        while let Some(first) = records.next() {
            let step = first.pose.pose_step;
            let time = step as f64 * trace.internal_dt_s;
            if !time.is_finite() {
                return Ok(None);
            }
            let mut last = first;
            let mut upper = before
                .filter(|old| old.stroke_sequence == first.stroke_sequence)
                .map(|_| first);
            while records.peek().is_some_and(|record| record.pose.pose_step == step) {
                let record = records.next().unwrap();
                if before.is_some_and(|old| old.stroke_sequence == record.stroke_sequence) {
                    upper = Some(record);
                }
                last = record;
            }
            if time == cursor {
                return Self::exact(trace, last, cursor);
            }
            if time < cursor {
                before = Some(last);
                continue;
            }
            let Some(lower) = before else {
                return Ok(None);
            };
            let lower_time = lower.pose.pose_step as f64 * trace.internal_dt_s;
            if lower_time == cursor {
                return Self::exact(trace, lower, cursor);
            }
            let meta = trace.stroke(lower.stroke_sequence).ok_or(lower.stroke_sequence)?;
            let Some(upper) = upper else {
                return Ok(None);
            };
            let a = Self::measured(meta, &lower.pose);
            let b = Self::measured(meta, &upper.pose);
            let (Some(a), Some(b)) = (a, b) else {
                return Ok(None);
            };
            let span = time - lower_time;
            if span <= 0.0 || span > 2.0 * trace.sample_stride_steps as f64 * trace.internal_dt_s + 1e-12 {
                return Ok(None);
            }
            let alpha = if a.phase == b.phase {
                (cursor - lower_time) / span
            } else {
                0.0
            };
            let draw = MotionPose {
                head_m: a.head_m + (b.head_m - a.head_m) * alpha,
                key_m: a.key_m + (b.key_m - a.key_m) * alpha,
                damper:a.damper+(b.damper-a.damper)*alpha,
                flex_m:a.flex_m+(b.flex_m-a.flex_m)*alpha,
                compression_m:a.compression_m+(b.compression_m-a.compression_m)*alpha,
                string_m: std::array::from_fn(|i| a.string_m[i] + (b.string_m[i] - a.string_m[i]) * alpha),
                phase: a.phase,
            };
            return Ok(Some(SampledPose {
                draw,
                meta: *meta,
                source: Provenance {
                    lower_step: lower.pose.pose_step,
                    upper_step: if alpha == 0.0 {
                        lower.pose.pose_step
                    } else {
                        upper.pose.pose_step
                    },
                    alpha,
                    cursor_s: cursor,
                },
            }));
        }
        Ok(None)
    }

    fn render_state(&mut self, trace: &ActionTrace, now: f64) -> RenderState {
        if self.generation.is_none() || !trace.valid {
            return RenderState::Neutral;
        }
        if !now.is_finite() || now < self.anchor_ui_s || now - self.progress_ui_s > STALE_S {
            self.suspended = true;
        }
        if !self.suspended {
            let cursor = self.anchor_engine_s + (now - self.anchor_ui_s);
            let first = trace.poses().next().unwrap().pose.pose_step;
            if self.initial_fill && cursor < self.initial_step as f64 * trace.internal_dt_s && first == self.initial_step {
                return RenderState::Buffering;
            }
            if self.frozen.is_some_and(|shown| cursor < shown.source.cursor_s) {
                self.suspended = true;
            } else {
                match Self::sample(trace, cursor) {
                    Ok(Some(sample)) => {
                        self.initial_fill = false;
                        self.owner_unavailable = false;
                        self.frozen = Some(sample);
                        return RenderState::Live(sample);
                    }
                    Err(_) => {
                        self.owner_unavailable = true;
                        self.suspended = true;
                    }
                    Ok(None) => {
                        self.owner_unavailable = false;
                        self.suspended = true;
                    }
                }
            }
        }
        if self.owner_unavailable {
            RenderState::Unavailable(self.frozen)
        } else {
            self.frozen.map_or(RenderState::AwaitingBracket, RenderState::Paused)
        }
    }

    fn recent_contact(trace: &ActionTrace, cursor: f64) -> Option<ContactCue> {
        let mut chosen: Option<ContactCue> = None;
        for contact in trace.contacts() {
            let Some(meta) = trace.stroke(contact.stroke_sequence) else {
                continue;
            };
            for (pose, solve_step) in [
                (&contact.entry_pose, contact.entry_solve_step),
                (&contact.peak_pose, contact.peak_solve_step),
            ] {
                let time = pose.pose_step as f64 * trace.internal_dt_s;
                if !pose.force_observed()
                    || pose.pose_step != solve_step.saturating_add(1)
                    || time > cursor
                    || cursor - time > CONTACT_CUE_S
                {
                    continue;
                }
                let Some(wire) = pose
                    .force_n
                    .iter()
                    .take(meta.string_count as usize)
                    .position(|f| f.is_finite() && *f > 0.0)
                else {
                    continue;
                };
                let Some(measured) = Self::measured(meta, pose) else {
                    continue;
                };
                if chosen.is_none_or(|old| pose.pose_step > old.pose_step) {
                    chosen = Some(ContactCue {
                        pose: measured,
                        pose_step: pose.pose_step,
                        solve_step,
                        _wire: wire,
                        meta: *meta,
                    });
                }
            }
        }
        chosen
    }

    // One part set for the foreground and every receding hammer.
    fn hammer(&self, p: &Painter, xf: impl Fn(Pos2) -> Pos2, angle: f32,
        flex: f32, compression: f32, mass: f32, felt: Color32, fade: f32, scale: f32) {
        let rotated = |v| xf(rotate_around_pivot(v, angle));
        let shank = [pos2(420.0, 162.0), pos2(548.0, 191.0 + flex), pos2(661.0, 218.0),
            pos2(659.0, 225.0), pos2(548.0, 201.0 + flex), pos2(423.0, 174.0)];
        kit::solid(p, &shank.map(rotated), kit::WOOD.gamma_multiply(fade), scale);
        kit::rod(p, rotated(pos2(444.0, 168.0)), rotated(pos2(658.0, 220.0)), 1.1 * scale,
            kit::WOOD.gamma_multiply(0.48 * fade));
        let felt_pt = |v: Pos2| {
            let mut v = CROWN + (v - CROWN) * mass;
            v.y += compression * (1.0 - (v.y - CROWN.y) / 45.0).clamp(0.0, 1.0);
            rotated(v)
        };
        let outer: Vec<_> = self.felt.iter().map(|&v| felt_pt(v)).collect();
        kit::felt_mesh(p, &outer, felt.gamma_multiply(fade), scale);
        // Layered felt follows the same measured pose, not an independent animation.
        for (factor, color) in [(0.90, Color32::from_rgb(239, 234, 218)), (0.77, Color32::from_rgb(225, 221, 204))] {
            let layer: Vec<_> = self.felt.iter().map(|&v| felt_pt(pos2(416.0, 151.0) + (v - pos2(416.0, 151.0)) * factor)).collect();
            kit::solid(p, &layer, color.gamma_multiply(fade), 0.0);
        }
        let core: Vec<_> = self.molding.iter().map(|&v| felt_pt(v)).collect();
        kit::solid(p, &core, kit::WOOD.gamma_multiply(fade), 0.0);
        p.add(Shape::line(self.seam.iter().map(|&v| felt_pt(v)).collect(),
            Stroke::new((0.75 * scale).max(0.4), kit::WOOD.gamma_multiply(0.58 * fade))));
        for v in [pos2(401.0, 124.0), pos2(407.0, 136.0), pos2(415.0, 117.0),
            pos2(425.0, 128.0), pos2(419.0, 157.0), pos2(405.0, 151.0)] {
            p.line_segment([felt_pt(v), felt_pt(v + vec2(1.1, 2.0))],
                Stroke::new((0.45 * scale).max(0.3), Color32::WHITE.gamma_multiply(0.32 * fade)));
        }
        // Knuckle leather under the shank; its position is rigidly attached.
        let knuckle = [pos2(576.0, 205.0), pos2(595.0, 207.0), pos2(592.0, 219.0), pos2(577.0, 216.0)];
        kit::solid(p, &knuckle.map(rotated), kit::LEATHER.gamma_multiply(fade), scale * 0.5);
        kit::pin(p, xf(PIVOT), (3.0 * scale).max(1.0));
    }

    pub(in crate::editor) fn paint(&mut self, ui: &mut Ui, snap: &Snapshot,
        options: &GrandOptions, design: &piano_engine::PianoDesign, active: &str, size: Vec2) -> Response {
        let trace = &snap.action;
        let now = ui.ctx().input(|input| input.time);
        let state = self.render_state(trace, now);
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 8.0, PANEL);
        let part = selected_part(active);
        let moving = matches!(state, RenderState::Live(_));
        let shown = match state {
            RenderState::Live(s) | RenderState::Paused(s) => Some(s),
            RenderState::Unavailable(s) => s,
            _ => None,
        };
        let pose = shown.map(|s| s.draw);
        let hero_midi = shown.map(|s| s.meta.midi as i32)
            .or_else(|| (snap.focus_midi >= 21).then_some(snap.focus_midi)).unwrap_or(60);
        let hero_index = (hero_midi - 21).clamp(0, 87) as usize;
        let note = design.notes.iter().find(|n| n.midi == hero_midi).unwrap_or(&design.notes[39]);
        let scale = ((rect.width() - 32.0) / 520.0).min((rect.height() - 32.0) / 280.0).clamp(0.45, 2.2);
        let origin = pos2(rect.center().x - 460.0 * scale,
            rect.center().y - 10.0 - 205.0 * scale);
        let screen = |v: Pos2| pos2(origin.x + v.x * scale, origin.y + v.y * scale);
        // The una corda shift goes into the page in this side projection.
        let hammer_screen = screen;
        let units_per_m = 104.0 / 0.050;
        let rest_drop = (design.action.rest_distance * units_per_m) as f32;
        let drop = pose.map(|v| (-v.head_m.clamp(-VIEW_GAP_MAX_M, -VIEW_GAP_MIN_M) * units_per_m) as f32)
            .unwrap_or((1.0 - snap.key_hammer_lift[hero_index].clamp(0.0, 1.05)) * rest_drop);
        let angle = pivot_angle_for_drop(drop);
        let depression = pose.map(|v| (v.key_m / design.action.key_travel.max(1e-6)) as f32)
            .unwrap_or(if snap.focus_midi == hero_midi { snap.key_depression } else { 0.0 }).clamp(0.0, 1.0);
        let key = |v| key_point(v,depression);
        let felt_fill = if options.hammer_hardness > 1.5 { Color32::from_rgb(232, 230, 220) }
            else if options.hammer_hardness < 0.7 { Color32::from_rgb(218, 210, 192) } else { KEY };

        // Front section only; the other keys do not share this string plane.
        let bracket=[pos2(649.,220.),pos2(678.,220.),pos2(687.,286.),pos2(675.,287.),pos2(665.,242.),pos2(649.,236.)];
        kit::solid(&p,&bracket.map(hammer_screen),kit::IRON,scale);
        // Actual damper position, its guide wire and mechanically linked lever.
        if note.has_damper {
            let lift = pose.map_or_else(||damper_lift_for_key(snap,hero_midi),|v|v.damper as f32);
            let guide = damper_guide(lift);
            kit::rod(&p, screen(guide[0]), screen(guide[1]), 1.5 * scale, kit::STEEL);
            let lever = [pos2(300.0, 256.0), pos2(333.0,256.0), pos2(620.0, 276.0), pos2(680.0, 282.0),
                pos2(680.0, 287.0), pos2(620.0, 284.0), pos2(300.0, 261.0)];
            kit::solid(&p, &lever.map(|v| screen(damper_lever(v, lift))), kit::WOOD, scale * 0.5);
            kit::solid(&p, &rect_points(pos2(612.0, 273.0), pos2(646.0, 300.0)).map(screen), kit::IRON, scale * 0.5);
            kit::pin(&p, screen(DAMPER_PIVOT), 2.2 * scale);
            // The guide and head already show the measured lift. No separate pedal marker.
        }


        // Balance rail and a shaped wooden key, not a line with a pivot dot.
        kit::solid(&p, &rect_points(pos2(440.0, 316.0), pos2(510.0, 337.0)).map(hammer_screen), kit::WOOD.gamma_multiply(0.58), scale);
        kit::solid(&p, &rect_points(pos2(449.0, 311.0), pos2(501.0, 319.0)).map(hammer_screen), kit::FELT.gamma_multiply(0.45), 0.0);
        kit::rod(&p, hammer_screen(pos2(475.0, 290.0)), hammer_screen(pos2(475.0, 315.0)), 2.4 * scale, kit::BRASS);
        // Keytops are exterior geometry: the shared action still uses its measured key travel.
        let sharp = crate::editor::black(hero_midi);
        let front = if sharp { 305.0 } else { 236.0 };
        let key_body = [pos2(front, 298.0), pos2(704.0, 298.0), pos2(704.0, 313.0), pos2(front, 319.0)];
        kit::solid(&p, &key_body.map(|v| hammer_screen(key(v))), kit::WOOD, scale);
        if sharp {
            let top = [pos2(front,298.0),pos2(front+4.5,281.0),pos2(397.0,281.0),pos2(399.0,298.0)];
            kit::solid(&p, &top.map(|v|hammer_screen(key(v))), Color32::from_rgb(49,47,45), scale*0.4);
            p.line_segment([hammer_screen(key(top[1])),hammer_screen(key(top[2]))],Stroke::new(scale,Color32::from_gray(106)));
        } else {
            kit::solid(&p, &rect_points(pos2(front, 294.0), pos2(397.0, 298.0)).map(|v| hammer_screen(key(v))), KEY, 0.0);
        }
        p.line_segment([hammer_screen(key(pos2(346.0, 300.0))), hammer_screen(key(pos2(699.0, 300.0)))],
            Stroke::new(1.0 * scale, kit::WOOD.gamma_multiply(0.42)));

        // Capstan, wippen and repetition geometry is linked to the measured key.
        let wippen = |v: Pos2| wippen_point(v, depression);
        kit::rod(&p, hammer_screen(key(pos2(CAP.x, 298.0))), hammer_screen(key(CAP)), 4.8 * scale, kit::BRASS);
        kit::solid(&p, &rect_points(pos2(492.0, 253.0), pos2(638.0, 268.0)).map(|v| hammer_screen(wippen(v))), kit::WOOD.gamma_multiply(0.82), scale);
        kit::solid(&p, &rect_points(pos2(CAP.x-10.0,264.0),pos2(CAP.x+10.0,CAP.y)).map(|v| hammer_screen(wippen(v))), kit::LEATHER, 0.0);
        kit::pin(&p, hammer_screen(WIPPEN_PIVOT), 3.0 * scale);
        let repetition = repetition_points(depression, rest_drop);
        let jack = jack_points(depression,rest_drop,(design.action.key_at_let_off/design.action.key_travel) as f32);
        kit::rod(&p, hammer_screen(repetition[0]), hammer_screen(repetition[1]), 4.5 * scale, kit::WOOD);
        kit::pin(&p, hammer_screen(repetition[0]), 2.2 * scale);
        kit::rod(&p, hammer_screen(jack[0]), hammer_screen(jack[1]), 5.5 * scale, kit::WOOD);
        kit::rod(&p, hammer_screen(jack[1]), hammer_screen(jack[2]), 5.0 * scale, kit::WOOD);
        kit::pin(&p, hammer_screen(jack[0]), 2.2 * scale);
        // The check's leather lip is fixed on a key-mounted stem. Regulate
        // it against the moulding tail at the model's held check distance.
        let origin_m=shown.filter(|s|s.meta.return_origin.valid).map_or(0.,|s|s.meta.return_origin.origin_m);
        let check_drop=((design.action.check_distance-origin_m)*units_per_m) as f32;
        let tail=rotate_around_pivot(CROWN+(pos2(430.,164.)-CROWN)*(options.hammer_mass as f32).sqrt().clamp(0.84,1.20),pivot_angle_for_drop(check_drop));
        let lip=hinge(tail,BALANCE,0.05); // undo full key depression
        let pad=[lip,lip+vec2(9.,-6.),lip+vec2(16.,5.),lip+vec2(5.,11.)];
        kit::rod(&p,hammer_screen(key(pos2(lip.x+8.,301.))),hammer_screen(key(lip+vec2(9.,6.))),3.*scale,kit::STEEL);
        kit::solid(&p,&pad.map(|v|hammer_screen(key(v))),kit::LEATHER,scale*0.6);
        kit::solid(&p, &rect_points(pos2(646.0, 211.0), pos2(680.0, 233.0)).map(hammer_screen), kit::WOOD, scale);
        self.hammer(&p, hammer_screen, angle, (pose.map_or(0.,|v|v.flex_m as f32) * 3200.0).clamp(-10.0, 10.0),
            (pose.map_or(0.,|v|v.compression_m as f32) * units_per_m as f32).clamp(0.0, 6.0),
            (options.hammer_mass as f32).sqrt().clamp(0.84, 1.20), felt_fill, 1.0, scale);


        // Unison wires use measured displacement only for the matching focused note.
        let wire_count = note.strings.len().clamp(1, 3);
        let first_string:usize=design.notes.iter().take_while(|n|n.midi!=hero_midi).map(|n|n.strings.len()*(if n.two_polarisations {2}else{1})+n.duplex.len()).sum();
        for i in 0..wire_count {
            let y = screen(pos2(408.0, 97.0 - i as f32 * 5.0)).y;
            let n = snap.shape_nodes[i].min(snap.shape[i].len());
            let points = if snap.focus_midi == hero_midi && n >= 2 {
                (0..n).map(|j|pos2(rect.left()+18.0+(rect.width()-36.0)*j as f32/(n-1) as f32,
                    y-(snap.shape[i][j]*8000.).tanh()*2.5*scale)).collect()
            } else {vec![pos2(rect.left()+18.0,y),pos2(rect.right()-18.0,y)]};
            kit::wire(&p, &points, &note.strings[i], i,
                snap.string_level.get(first_string + i).copied().unwrap_or(0.0),
                (if kit::wound(&note.strings[i]) { 1.8 } else { 1.2 }) * scale);
        }
        if note.has_damper {
            let lift = pose.map_or_else(||damper_lift_for_key(snap,hero_midi),|v|v.damper as f32);
            kit::damper_head(&p, screen(pos2(315.0, 97.0 - lift * 22.0)), 58.0 * scale, 26.0 * scale, 1.0);
        }
        let cue = if moving { Self::recent_contact(trace, shown.unwrap().source.cursor_s) } else { None };
        let caption = shown.map(|s|format!("{} · {:.1} g hammer",note_name(s.meta.midi as i32),s.meta.hammer_mass_kg*1000.0))
            .unwrap_or_else(||"Grand action".into());
        p.text(pos2(rect.left()+14.0,rect.bottom()-8.0),Align2::LEFT_BOTTOM,caption,FontId::proportional(11.0),MUTED);
        #[cfg(test)] {
            let status = match state { RenderState::Neutral=>"Neutral",RenderState::Buffering=>"Buffering",
                RenderState::AwaitingBracket=>"AwaitingBracket",RenderState::Unavailable(_)=>"Unavailable",
                RenderState::Paused(_)=>"Paused",RenderState::Live(_)=>"Live" };
            let snapshot = PaintTrace { panel:rect,clip:p.clip_rect(),status,
                identity:shown.map(|s|(self.generation.unwrap(),s.meta.midi,s.meta.stroke_sequence)),
                bracket:shown.map(|s|(s.source.lower_step,s.source.upper_step,s.source.alpha,s.source.cursor_s)),
                cue_steps:cue.map(|c|(c.meta.stroke_sequence,c.pose_step,c.solve_step)),felt_color:felt_fill,
                reference_color:if part==Part::String {EDGE} else {WIRE_COLORS[0]},cue_color:EDGE };
            ui.ctx().data_mut(|data|data.insert_temp(Id::new("action:paint"),snapshot));
        }
        response.on_hover_text("Side view of one key, its hammer and its damper.")
    }
}

#[cfg(test)]
#[path = "action_consumer_tests.rs"]
mod action_consumer_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pivot_rotation_preserves_distance_to_flange_and_sweeps_monotonically() {
        let r0 = (CROWN - PIVOT).length();
        let mut prev_y = -1e9f32;
        for drop in [0.0f32, 20.0, 45.0, 70.0, 95.0] {
            let a = pivot_angle_for_drop(drop);
            let moved = rotate_around_pivot(CROWN, a);
            assert!(((moved - PIVOT).length() - r0).abs() < 1e-3);
            assert!((moved.y - (CROWN.y + drop)).abs() < 1e-2);
            assert!(moved.y > prev_y);
            prev_y = moved.y;
        }
    }
}
