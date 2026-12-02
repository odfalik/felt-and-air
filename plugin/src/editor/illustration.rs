//! Shared vector drawing helpers and live cutaway illustrations.
pub(super) mod action;
use super::*;
use nih_plug_egui::egui::epaint::CubicBezierShape;

pub(super) const KEY: Color32 = super::kit::FELT;
pub(super) const EDGE: Color32 = AMBER;

pub(super) fn cubic(points: &mut Vec<Pos2>, b: Pos2, c: Pos2, d: Pos2, tolerance: f32) {
    let a = *points.last().unwrap();
    let curve = CubicBezierShape::from_points_stroke(
        [a, b, c, d],
        false,
        Color32::TRANSPARENT,
        Stroke::NONE,
    );
    points.extend(curve.flatten(Some(tolerance)).into_iter().skip(1));
}
