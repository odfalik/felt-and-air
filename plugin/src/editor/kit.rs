//! Instrument materials and shared part drawings. Callers supply measured positions.
use super::*;

pub(super) const FELT: Color32 = Color32::from_rgb(222, 219, 204);
pub(super) const WOOD: Color32 = Color32::from_rgb(170, 152, 118);
pub(super) const SPRUCE: Color32 = Color32::from_rgb(177, 145, 98);
pub(super) const STEEL: Color32 = Color32::from_rgb(165, 181, 187);
pub(super) const BRASS: Color32 = Color32::from_rgb(191, 155, 92);
pub(super) const IRON: Color32 = Color32::from_rgb(48, 61, 63);
pub(super) const LEATHER: Color32 = Color32::from_rgb(115, 78, 65);
pub(super) const WIRE_COLORS: [Color32; 3] = [
    Color32::from_rgb(190, 198, 197),
    Color32::from_rgb(147, 172, 181),
    Color32::from_rgb(178, 189, 172),
];

pub(super) fn wound(wire: &piano_engine::design::StringDesign) -> bool {
    // The scale's steel core supplies axial stiffness; winding adds linear mass.
    wire.rho_a > wire.ea / 2.0e11 * 7850.0 * 1.1
}
pub(super) fn wire_color(wire: &piano_engine::design::StringDesign, unison: usize) -> Color32 {
    if wound(wire) {
        [Color32::from_rgb(190, 143, 96), Color32::from_rgb(170, 121, 80), Color32::from_rgb(203, 158, 109)][unison.min(2)]
    } else { WIRE_COLORS[unison.min(2)] }
}
/// Steel or copper winding, lit by the real measured string displacement level.
pub(super) fn wire(p: &Painter, points: &[Pos2], design: &piano_engine::design::StringDesign,
    unison: usize, level: f32, width: f32) {
    let color = wire_color(design, unison);
    let glow = (level.max(0.0) / 0.0003).sqrt().clamp(0.0, 1.0);
    if glow > 0.001 {
        p.add(Shape::line(points.to_vec(), Stroke::new(width * 4.5, color.gamma_multiply(0.22 * glow))));
        p.add(Shape::line(points.to_vec(), Stroke::new(width * 2.8, color.gamma_multiply(0.28 * glow))));
    }
    p.add(Shape::line(points.to_vec(), Stroke::new(width * 1.45, color.gamma_multiply(0.50))));
    p.add(Shape::line(points.to_vec(), Stroke::new(width * 0.65, color.gamma_multiply(0.72 + 0.28 * glow))));
    p.add(Shape::line(points.iter().map(|v| *v - vec2(0.0, width * 0.25)).collect(),
        Stroke::new((width * 0.24).max(0.4), Color32::WHITE.gamma_multiply(0.12 + 0.25 * glow))));
    if wound(design) {
        for &at in points.iter().step_by(4) {
            p.line_segment([at - vec2(0.35, width * 0.75), at + vec2(0.35, width * 0.75)],
                Stroke::new(0.65, color.gamma_multiply(0.65)));
        }
    }
}

/// A filled, star-convex part; soft cast shadow is separate from its material.
pub(super) fn solid(p: &Painter, points: &[Pos2], color: Color32, shadow: f32) {
    if points.len() < 3 { return; }
    if shadow > 0.0 {
        for (offset, alpha) in [(vec2(1.0, 3.0), 0.11), (vec2(2.0, 5.0), 0.05)] {
            mesh(p, &points.iter().map(|v| *v + offset * shadow).collect::<Vec<_>>(), Color32::BLACK.gamma_multiply(alpha));
        }
    }
    p.add(Shape::convex_polygon(points.to_vec(), color, Stroke::NONE));
}
/// Uniform-colour felt surface retained as one mesh for the real paint oracle.
pub(super) fn felt_mesh(p: &Painter, points: &[Pos2], color: Color32, shadow: f32) {
    if shadow > 0.0 {
        p.add(Shape::convex_polygon(points.iter().map(|v| *v + vec2(1.0, 3.0) * shadow).collect(),
            Color32::BLACK.gamma_multiply(0.12), Stroke::NONE));
    }
    mesh(p, points, color);
    p.add(Shape::closed_line(points.to_vec(), Stroke::new(0.5, color)));
}
fn mesh(p: &Painter, points: &[Pos2], color: Color32) {
    let center = points.iter().fold(Vec2::ZERO, |sum, v| sum + v.to_vec2()) / points.len() as f32;
    let mut mesh = epaint::Mesh::default();
    mesh.colored_vertex(center.to_pos2(), color);
    for &v in points { mesh.colored_vertex(v, color); }
    for i in 0..points.len() { mesh.add_triangle(0, (i + 1) as u32, ((i + 1) % points.len() + 1) as u32); }
    p.add(Shape::mesh(mesh));
}
/// A shaded cylindrical pin or thin rod, not an outline around a flat part.
pub(super) fn rod(p: &Painter, a: Pos2, b: Pos2, width: f32, color: Color32) {
    p.line_segment([a + vec2(0.0, 2.0), b + vec2(0.0, 2.0)], Stroke::new(width + 2.0, Color32::BLACK.gamma_multiply(0.12)));
    p.line_segment([a, b], Stroke::new(width, color.gamma_multiply(0.7)));
    p.line_segment([a - vec2(0.0, width * 0.16), b - vec2(0.0, width * 0.16)], Stroke::new((width * 0.28).max(0.5), color));
}
pub(super) fn pin(p: &Painter, at: Pos2, radius: f32) {
    p.circle_filled(at + vec2(0.0, 1.5), radius + 1.0, Color32::BLACK.gamma_multiply(0.2));
    p.circle_filled(at, radius, BRASS.gamma_multiply(0.7));
    p.circle_filled(at - vec2(radius * 0.18, radius * 0.22), radius * 0.62, BRASS);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wire_material_comes_from_the_real_scale() {
        let design = piano_engine::make_grand(&piano_engine::GrandOptions::default());
        let bass = &design.notes.iter().find(|n| n.midi == 36).unwrap().strings[0];
        let plain = &design.notes.iter().find(|n| n.midi == 60).unwrap().strings[0];
        assert!(wound(bass));
        assert!(!wound(plain));
        assert_ne!(wire_color(bass, 0), wire_color(plain, 0));
        assert_eq!(wire_color(plain, 0), WIRE_COLORS[0]);
    }
}

/// The underside contact point rests on the wire at lift zero in every view.
pub(super) fn damper_head(p: &Painter, contact: Pos2, width: f32, height: f32, fade: f32) -> Rect {
    let rect = Rect::from_min_max(contact - vec2(width * 0.5, height), contact + vec2(width * 0.5, 0.0));
    p.rect_filled(rect.translate(vec2(1.5, 3.5)).expand(1.0), 3.0, Color32::BLACK.gamma_multiply(0.15 * fade));
    let wood = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + height * 0.43));
    p.rect_filled(wood, 2.0, WOOD.gamma_multiply(0.63 * fade));
    p.rect_filled(Rect::from_min_max(wood.min, pos2(wood.right(), wood.top() + height * 0.13)), 1.0, WOOD.gamma_multiply(fade));
    let felt = Rect::from_min_max(pos2(rect.left() + width * 0.045, wood.bottom()), pos2(rect.right() - width * 0.045, rect.bottom()));
    p.rect_filled(felt, 1.0, FELT.gamma_multiply(fade));
    p.rect_filled(Rect::from_min_max(pos2(felt.left(), felt.bottom() - height * 0.10), felt.max), 0.5, FELT.gamma_multiply(0.72 * fade));
    rect
}
