//! A spruce soundboard lit by a slow envelope of real vibration energy, with ribs,
//! crown, rim and bridges in the same instrument view.

use super::*;
use piano_engine::design::point_in_polygon;


/// A true slice along the spruce grain, crossing the ribs below and bridges above.
struct BoardSection { origin: Point, direction: Point, lo: f64, hi: f64 }
impl BoardSection {
    fn new(outline: &[Point], grain: f64) -> Self {
        let bounds = |coordinate: fn(&Point) -> f64| outline.iter().map(coordinate).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo,hi),v| (lo.min(v),hi.max(v)));
        let (x0,x1) = bounds(|p| p.x);
        let (y0,y1) = bounds(|p| p.y);
        let mut section = Self { origin: Point { x: (x0+x1)*0.5, y: (y0+y1)*0.5 }, direction: Point { x: grain.cos(), y: grain.sin() }, lo: f64::INFINITY, hi: f64::NEG_INFINITY };
        for (&a,&b) in outline.iter().zip(outline.iter().cycle().skip(1)) {
            if let Some(t) = section.crossing(a,b) { section.lo=section.lo.min(t); section.hi=section.hi.max(t); }
        }
        section
    }
    fn crossing(&self, a: Point, b: Point) -> Option<f64> {
        let normal = |q: Point| -(q.x-self.origin.x)*self.direction.y+(q.y-self.origin.y)*self.direction.x;
        let (a_n,b_n) = (normal(a),normal(b));
        if a_n*b_n > 0.0 || (a_n-b_n).abs() < 1e-12 { return None; }
        let u = a_n/(a_n-b_n);
        let q = Point { x: a.x+u*(b.x-a.x)-self.origin.x, y: a.y+u*(b.y-a.y)-self.origin.y };
        Some(q.x*self.direction.x+q.y*self.direction.y)
    }
}
fn crown_height(x: f64, half_span: f64, radius: f64) -> f64 {
    if radius <= 0.0 { return 0.0; }
    (radius*radius-x*x).max(0.0).sqrt()-(radius*radius-half_span*half_span).max(0.0).sqrt()
}

/// A display envelope of squared, real board/string readings. It changes light only,
/// never engine geometry, force, or motion. One 200 ms time constant at any display rate.
#[derive(Clone, Default)]
struct BoardGlow {
    generation: u64,
    at: f64,
    nodes: Vec<f32>,
    strings: Vec<f32>,
}
impl BoardGlow {
    fn update(&mut self, generation: u64, board: &[f32], strings: &[f32], now: f64) {
        let reset = self.generation != generation || self.nodes.len() != board.len() || self.strings.len() != strings.len();
        let dt = if reset { 1.0 / 60.0 } else { (now - self.at).max(0.0) as f32 };
        if reset {
            self.nodes = vec![0.0; board.len()];
            self.strings = vec![0.0; strings.len()];
        }
        self.generation = generation;
        self.at = now;
        let alpha = 1.0 - (-dt / 0.2).exp();
        for (energy, sample) in self.nodes.iter_mut().zip(board).chain(self.strings.iter_mut().zip(strings)) {
            *energy += alpha * (sample * sample - *energy);
        }
    }
}
const BOARD_LIGHT: Color32 = Color32::from_rgb(255, 228, 147);
fn light(energy: f32, amplitude: f32) -> f32 { 1.0 - (-energy / (amplitude * amplitude)).exp() }

/// The real board's energy is interpolated spatially; opposite phases cannot cancel the
/// light. Fixed exposure preserves quiet/loud differences instead of auto-normalizing.
pub(super) fn update_texture(state: &mut State, ctx: &Context) {
    let Some(v) = state.view.clone() else { return };
    let now = ctx.input(|i| i.time);
    let grain = v.grain_angle;
    let image = ctx.data_mut(|data| {
        let envelope = data.get_temp_mut_or_default::<BoardGlow>(Id::new("board:energy"));
        envelope.update(v.generation, &state.snap.board, &state.snap.string_level, now);
        state.board_scale = envelope.nodes.iter().copied().fold(0.0_f32, f32::max).sqrt();
        let wood = [91u8, 65, 44]; // unlit spruce in shadow; reserve the light tones for motion
        let glow = BOARD_LIGHT.to_array();
        let colors = v.pixels.iter().enumerate().map(|(pixel, (indices, weights))| {
            let energy = (0..4).map(|k| envelope.nodes.get(indices[k] as usize).copied().unwrap_or(0.0) * weights[k]).sum();
            let amount = light(energy, 1.4e-6).sqrt();
            let x = v.min.x + (v.max.x-v.min.x) * ((pixel % v.width) as f64+0.5) / v.width as f64;
            let y = v.max.y - (v.max.y-v.min.y) * ((pixel / v.width) as f64+0.5) / v.height as f64;
            let across_grain = -x*grain.sin()+y*grain.cos();
            let shade = 1.0 + 0.025 * (across_grain*850.0).sin() + 0.01 * (across_grain*1630.0).sin();
            let channel = |k: usize| ((wood[k] as f32 * shade as f32)*(1.0-amount)+glow[k] as f32*amount).round() as u8;
            Color32::from_rgba_unmultiplied(channel(0), channel(1), channel(2), 211)
        }).collect();
        ColorImage { size: [v.width, v.height], pixels: colors }
    });
    if let Some(t) = &mut state.texture { t.set(image, TextureOptions::LINEAR); }
    else { state.texture = Some(ctx.load_texture("board", image, TextureOptions::LINEAR)); }
}

fn beam(p: &Painter, a: Pos2, b: Pos2, width: f32, color: Color32) {
    let d = (b-a).normalized();
    let n = vec2(-d.y,d.x) * width * 0.5;
    kit::solid(p, &[a-n,b-n,b+n,a+n], color.gamma_multiply(0.8), 0.65);
    p.line_segment([a+n*0.5,b+n*0.5], Stroke::new(width*0.2, color));
}

fn section_mesh(section: &BoardSection, rect: Rect, thickness: f64, radius: f64) -> epaint::Mesh {
    let scale = (rect.width()-12.0) / (section.hi-section.lo) as f32;
    let mid = (section.hi+section.lo)*0.5;
    let half = (section.hi-section.lo)*0.5;
    let mut mesh = epaint::Mesh::default();
    for i in 0..=32 {
        let t = section.lo+(section.hi-section.lo)*i as f64/32.0;
        let x = rect.left()+6.0+(t-section.lo) as f32*scale;
        let top = rect.center().y+8.0-crown_height(t-mid,half,radius) as f32*scale;
        mesh.colored_vertex(pos2(x,top),kit::SPRUCE);
        mesh.colored_vertex(pos2(x,top+thickness as f32*scale),kit::SPRUCE.gamma_multiply(0.62));
    }
    for i in 0..32 { mesh.add_triangle(2*i,2*i+1,2*i+2); mesh.add_triangle(2*i+1,2*i+3,2*i+2); }
    mesh
}

fn paint_section(p: &Painter, rect: Rect, v: &BoardView, section: &BoardSection) {
    let scale = (rect.width()-12.0) / (section.hi-section.lo) as f32;
    let half = (section.hi-section.lo)*0.5;
    let mid = (section.hi+section.lo)*0.5;
    let to = |t: f64, z: f64| pos2(rect.left()+6.0+(t-section.lo) as f32*scale, rect.center().y+8.0-z as f32*scale);
    let timber = |t: f64, width: f64, bottom: f64, height: f64, color: Color32| {
        let r = Rect::from_two_pos(to(t-width*0.5,bottom+height),to(t+width*0.5,bottom));
        kit::solid(p,&[r.left_top(),r.right_top(),r.right_bottom(),r.left_bottom()],color.gamma_multiply(0.78),0.65);
        p.rect_filled(Rect::from_min_size(r.min,vec2(r.width(),r.height()*0.2)),0.0,color);
    };
    for &(a,b,height) in &v.ribs {
        if let Some(t) = section.crossing(a,b) {
            let top = crown_height(t-mid,half,v.crown_radius)-v.thickness;
            timber(t,v.rib_width,top-height,height,kit::WOOD);
        }
    }
    p.add(Shape::mesh(section_mesh(section,rect,v.thickness,v.crown_radius)));
    for bridge in &v.bridges {
        for edge in bridge.windows(2) {
            if let Some(t) = section.crossing(edge[0],edge[1]) {
                let dx=edge[1].x-edge[0].x; let dy=edge[1].y-edge[0].y;
                let sine=((section.direction.x*dy-section.direction.y*dx)/(dx*dx+dy*dy).sqrt()).abs();
                timber(t,v.bridge_width/sine.max(0.01),crown_height(t-mid,half,v.crown_radius),v.bridge_height,kit::WOOD);
            }
        }
    }
    p.text(pos2(rect.left()+6.0,rect.center().y-30.0),Align2::LEFT_BOTTOM,"Crown & ribs",FontId::proportional(11.0),MUTED);
}

pub(super) fn paint(state: &State, ui: &mut Ui, size: Vec2) {
    let active = PARAMS[state.active_param].name;
    let (r,response) = ui.allocate_exact_size(size,Sense::hover());
    #[cfg(test)]
    trace_left_target(ui,"board-panel",response.rect);
    response.on_hover_text("A cutaway of the spruce and the ribs beneath it. The section follows the grain; its crown, rib and bridge dimensions come from this instrument. Light shows its real vibration energy.");
    let p=ui.painter_at(r);
    p.rect_filled(r,8.0,PANEL);
    let Some(v)=&state.view else {
        p.text(r.center(),Align2::CENTER_CENTER,"Building the instrument…",FontId::proportional(16.0),MUTED);
        return;
    };
    let (face,section_rect) = if r.height() >= 360.0 {
        let section = Rect::from_min_max(pos2(r.left()+28.0,r.bottom()-102.0),r.right_bottom()-vec2(28.0,12.0));
        (Rect::from_min_max(r.left_top()+vec2(24.0,20.0),pos2(r.right()-24.0,section.top()-12.0)),section)
    } else {
        let section=Rect::from_min_max(pos2(r.left()+18.0,r.bottom()-60.0),r.right_bottom()-vec2(18.0,8.0));
        (Rect::from_min_max(r.left_top()+vec2(18.0,18.0),pos2(r.right()-18.0,section.top()-12.0)),section)
    };
    let aspect=((v.max.x-v.min.x)/(v.max.y-v.min.y)) as f32;
    let h=face.height().min(face.width()/aspect);
    let br=Rect::from_center_size(face.center(),vec2(h*aspect,h));
    let scale=br.width()/(v.max.x-v.min.x) as f32;
    let to=|q: Point| pos2(br.left()+(q.x-v.min.x) as f32*scale,br.bottom()-(q.y-v.min.y) as f32*scale);
    let outline: Vec<_>=v.outline.iter().map(|q|to(*q)).collect();
    kit::solid(&p,&outline,kit::SPRUCE.gamma_multiply(0.82),0.8);
    // These are the actual grid-quantized stretches, not a decorative count/spacing.
    for &(a,b,_) in &v.ribs { beam(&p,to(a),to(b),v.rib_width as f32*scale,kit::WOOD); }
    if let Some(texture)=&state.texture {
        // The plate grid describes motion, not the timber boundary. Clip the UVs
        // to the actual board silhouette instead of using a mask made from grid cells.
        let mut mesh=epaint::Mesh::with_texture(texture.id());
        for &pos in &outline { mesh.vertices.push(epaint::Vertex{pos,uv:pos2((pos.x-br.left())/br.width(),(pos.y-br.top())/br.height()),color:Color32::WHITE}); }
        for i in 1..outline.len()-1 {mesh.add_triangle(0,i as u32,i as u32+1);}
        p.add(Shape::mesh(mesh));
    }
    let rim_color=if active=="Rim grip" { AMBER.gamma_multiply(0.6) } else { kit::WOOD.gamma_multiply(0.45+0.2*v.rim_clamp as f32) };
    p.add(Shape::closed_line(outline,Stroke::new(1.0,rim_color)));
    for bridge in &v.bridges {
        for edge in bridge.windows(2) { beam(&p,to(edge[0]),to(edge[1]),v.bridge_width as f32*scale,kit::WOOD); }
    }
    let energy=ui.ctx().data_mut(|data|data.get_temp_mut_or_default::<BoardGlow>(Id::new("board:energy")).strings.clone());
    for (i,q) in v.string_bridge.iter().enumerate() {
        let amount=light(energy.get(i).copied().unwrap_or(0.0),5e-7);
        if amount>0.001 {
            for (radius,alpha) in [(0.025,0.06),(0.016,0.13),(0.006,0.8)] { p.circle_filled(to(*q),radius*scale,BOARD_LIGHT.gamma_multiply(alpha*amount)); }
        }
    }
    let section=BoardSection::new(&v.outline,v.grain_angle);
    p.text(br.center_bottom()+vec2(0.0,5.0),Align2::CENTER_TOP,"Cutaway",FontId::proportional(11.0),MUTED);
    paint_section(&p,section_rect,v,&section);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_board_energy_is_phase_independent_finite_and_generation_owned() {
        let design = piano_engine::make_grand(&GrandOptions::default());
        let mut piano = piano_engine::Piano::new(&design, &piano_engine::PianoOptions::default()).unwrap();
        piano.note_on(60, 2.5);
        let mut snapshot = piano.new_snapshot();
        let mut positive = BoardGlow::default();
        let mut negative = BoardGlow::default();
        let mut saw_energy = false;
        for frame in 0..30 {
            for _ in 0..1600 { let (left,right) = piano.step(); assert!(left.is_finite() && right.is_finite()); }
            piano.fill_snapshot(&mut snapshot, 60);
            let inverted: Vec<_> = snapshot.board.iter().map(|v| -*v).collect();
            let now = frame as f64 / 30.0;
            positive.update(1, &snapshot.board, &snapshot.string_level, now);
            negative.update(1, &inverted, &snapshot.string_level, now);
            assert_eq!(positive.nodes, negative.nodes);
            assert!(positive.nodes.iter().chain(&positive.strings).all(|e| e.is_finite() && *e >= 0.0));
            saw_energy |= positive.nodes.iter().any(|e| *e > 1e-20);
        }
        assert!(saw_energy, "the real struck board must light the envelope");
        let replacement = piano_engine::Piano::new(&design, &piano_engine::PianoOptions::default()).unwrap();
        let silent = replacement.new_snapshot();
        positive.update(2, &silent.board, &silent.string_level, 1.1);
        assert!(positive.nodes.iter().chain(&positive.strings).all(|e| *e == 0.0));
    }
    #[test]
    fn section_intersects_actual_ribs_and_preserves_crown_radius() {
        let design = piano_engine::make_grand(&GrandOptions::default());
        let piano = piano_engine::Piano::new(&design, &piano_engine::PianoOptions::default()).unwrap();
        let section = BoardSection::new(&design.board.outline, design.board.grain_angle);
        assert!(section.lo.is_finite() && section.hi.is_finite() && section.hi > section.lo);
        let mut crossed = 0;
        for (a,b,height) in piano.plate().ribs() {
            if let Some(t) = section.crossing(a,b) {
                assert!(t >= section.lo && t <= section.hi && height > 0.0);
                let point = Point { x: section.origin.x+t*section.direction.x, y: section.origin.y+t*section.direction.y };
                assert!(point_in_polygon(&design.board.outline, point));
                crossed += 1;
            }
        }
        assert!(crossed > 3, "the section must cross real ribs, not decorative lines");
        let half = (section.hi-section.lo)*0.5;
        assert_eq!(crown_height(half,half,design.board.crown_radius),0.0);
        assert!(crown_height(0.0,half,design.board.crown_radius) > crown_height(0.0,half,design.board.crown_radius*2.0));
        assert_eq!(crown_height(0.0,half,0.0),0.0);
        let rect=Rect::from_min_size(Pos2::ZERO,vec2(600.0,80.0));
        let mesh=section_mesh(&section,rect,design.board.thickness,design.board.crown_radius);
        let scale=(rect.width()-12.0)/(section.hi-section.lo) as f32;
        assert_eq!(mesh.vertices.len(),66);
        assert_eq!(mesh.indices.len(),192);
        for pair in mesh.vertices.chunks_exact(2) {
            assert_eq!(pair[0].pos.x,pair[1].pos.x);
            assert!((pair[1].pos.y-pair[0].pos.y-design.board.thickness as f32*scale).abs()<0.0001);
        }
        assert!(mesh.vertices[32].pos.y<mesh.vertices[0].pos.y);
        assert_eq!(mesh.vertices[0].color,kit::SPRUCE);
    }
}
