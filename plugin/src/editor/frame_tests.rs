//! Offscreen pictures of the ACTUAL editor driven by a REAL engine, for visual review and
//! film frames. egui's own tessellated meshes are filled by a plain CPU rasteriser: no
//! window, no GPU, no audio device, nothing opened on screen.
//!
//! Limits: this is not a native screenshot. Text and antialiasing are egui's; platform
//! compositing, native event delivery and real audio-device timing are absent.
//!
//! ```text
//! FELT_SHOTS_DIR=/abs/out FELT_SHOTS='action:tab=1,demo=stella,at=14;room:tab=0' \
//!   cargo test --release --features standalone --lib render_editor_shots -- --ignored --nocapture
//! ```
//! Per shot: `tab` 0..3, `demo` title substring, `at` seconds into it, `chord` 48+60+64,
//! `vel`, `hold` seconds held, `release` seconds since let go, `pedal` 0..1, `soft` 0/1,
//! `frames`/`fps` for a numbered sequence, `size` 1280x860, `scale` 1 or 2, and any
//! number of `p.<start of a quantity's name>=value`, e.g. `p.Room height=6,p.Wall splay=0.2`.
//! `switch_tab=0..5` clicks that real tab after preroll, before the numbered pictures.
//! A demo can be reviewed with `paused=1` and/or `seek=<seconds>` through its real transport.
//! A pictured instrument is built with those values as its starting values (only a host may
//! change a value later), so its reset markers treat them as the reference.
use super::*;
use std::collections::HashMap;

struct Texture { w: usize, h: usize, px: Vec<[f32; 4]> }

/// Premultiplied colour in gamma space, exactly what egui's own shaders blend.
pub(super) struct Canvas { pub w: usize, pub h: usize, px: Vec<[f32; 4]>, textures: HashMap<TextureId, Texture> }

fn unit(c: Color32) -> [f32; 4] { c.to_array().map(|v| v as f32 / 255.0) }

impl Canvas {
    pub(super) fn new(w: usize, h: usize) -> Self {
        Canvas { w, h, px: vec![[0.0, 0.0, 0.0, 1.0]; w * h], textures: HashMap::new() }
    }
    fn upload(&mut self, delta: &epaint::textures::TexturesDelta) {
        for (id, change) in &delta.set {
            let (size, pixels): ([usize; 2], Vec<[f32; 4]>) = match &change.image {
                ImageData::Color(image) => (image.size, image.pixels.iter().map(|&c| unit(c)).collect()),
                ImageData::Font(image) => (image.size, image.srgba_pixels(None).map(unit).collect()),
            };
            match change.pos {
                None => { self.textures.insert(*id, Texture { w: size[0], h: size[1], px: pixels }); }
                Some([x0, y0]) => {
                    let t = self.textures.get_mut(id).expect("partial update of an uploaded texture");
                    for y in 0..size[1] {
                        t.px[(y0 + y) * t.w + x0..(y0 + y) * t.w + x0 + size[0]]
                            .copy_from_slice(&pixels[y * size[0]..(y + 1) * size[0]]);
                    }
                }
            }
        }
        for id in &delta.free { self.textures.remove(id); }
    }
    /// One finished frame: uploads its textures, clears, and fills every clipped mesh.
    pub(super) fn paint(&mut self, ctx: &Context, output: &FullOutput) {
        self.upload(&output.textures_delta);
        self.px.fill([0.0, 0.0, 0.0, 1.0]);
        let scale = output.pixels_per_point;
        for clipped in ctx.tessellate(output.shapes.clone(), scale) {
            let epaint::Primitive::Mesh(mesh) = &clipped.primitive else { panic!("paint callbacks are not rasterised") };
            let clip = [
                ((clipped.clip_rect.min.x * scale).round() as i64).clamp(0, self.w as i64),
                ((clipped.clip_rect.min.y * scale).round() as i64).clamp(0, self.h as i64),
                ((clipped.clip_rect.max.x * scale).round() as i64).clamp(0, self.w as i64),
                ((clipped.clip_rect.max.y * scale).round() as i64).clamp(0, self.h as i64),
            ];
            let texture = self.textures.get(&mesh.texture_id).expect("mesh texture was uploaded");
            for t in mesh.indices.chunks_exact(3) {
                let v = [&mesh.vertices[t[0] as usize], &mesh.vertices[t[1] as usize], &mesh.vertices[t[2] as usize]];
                triangle(&mut self.px, self.w, clip, scale, v, texture);
            }
        }
    }
    pub(super) fn rgb(&self) -> Vec<u8> {
        self.px.iter().flat_map(|p| [p[0], p[1], p[2]].map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)).collect()
    }
}

fn texel(t: &Texture, u: f32, v: f32) -> [f32; 4] {
    let (x, y) = ((u * t.w as f32 - 0.5).clamp(0.0, t.w as f32 - 1.0), (v * t.h as f32 - 0.5).clamp(0.0, t.h as f32 - 1.0));
    let (x0, y0) = (x.floor() as usize, y.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(t.w - 1), (y0 + 1).min(t.h - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let (a, b, c, d) = (t.px[y0 * t.w + x0], t.px[y0 * t.w + x1], t.px[y1 * t.w + x0], t.px[y1 * t.w + x1]);
    std::array::from_fn(|k| (a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy)
}

/// Exact 1/256-pixel edge functions with the top-left rule, so the feathered edges egui
/// shares between triangles are covered exactly once.
fn triangle(px: &mut [[f32; 4]], width: usize, clip: [i64; 4], scale: f32, v: [&epaint::Vertex; 3], texture: &Texture) {
    let fixed = |p: Pos2| ((p.x * scale * 256.0).round() as i64, (p.y * scale * 256.0).round() as i64);
    let edge = |a: (i64, i64), b: (i64, i64), p: (i64, i64)| (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
    let (mut order, mut p) = ([0usize, 1, 2], [fixed(v[0].pos), fixed(v[1].pos), fixed(v[2].pos)]);
    let mut area = edge(p[0], p[1], p[2]);
    if area == 0 { return; }
    if area < 0 { order.swap(1, 2); p.swap(1, 2); area = -area; }
    let color = order.map(|i| unit(v[i].color));
    let uv = order.map(|i| v[i].uv);
    let flat = uv[0] == uv[1] && uv[1] == uv[2];
    let flat_texel = if flat { texel(texture, uv[0].x, uv[0].y) } else { [0.0; 4] };
    let top_left = |a: (i64, i64), b: (i64, i64)| (b.1 == a.1 && b.0 > a.0) || b.1 < a.1;
    let bias = [top_left(p[1], p[2]), top_left(p[2], p[0]), top_left(p[0], p[1])].map(|t| if t { 0 } else { -1 });
    let x0 = (p.iter().map(|q| q.0).min().unwrap() >> 8).max(clip[0]);
    let x1 = ((p.iter().map(|q| q.0).max().unwrap() + 255) >> 8).min(clip[2]);
    let y0 = (p.iter().map(|q| q.1).min().unwrap() >> 8).max(clip[1]);
    let y1 = ((p.iter().map(|q| q.1).max().unwrap() + 255) >> 8).min(clip[3]);
    let inverse = 1.0 / area as f32;
    for y in y0..y1 {
        for x in x0..x1 {
            let q = (x * 256 + 128, y * 256 + 128);
            let w = [edge(p[1], p[2], q), edge(p[2], p[0], q), edge(p[0], p[1], q)];
            if w[0] + bias[0] < 0 || w[1] + bias[1] < 0 || w[2] + bias[2] < 0 { continue; }
            let b = w.map(|w| w as f32 * inverse);
            let mut source: [f32; 4] = std::array::from_fn(|k| color[0][k] * b[0] + color[1][k] * b[1] + color[2][k] * b[2]);
            let sample = if flat { flat_texel } else {
                texel(texture, uv[0].x * b[0] + uv[1].x * b[1] + uv[2].x * b[2], uv[0].y * b[0] + uv[1].y * b[1] + uv[2].y * b[2])
            };
            for k in 0..4 { source[k] *= sample[k]; }
            let target = &mut px[y as usize * width + x as usize];
            for k in 0..4 { target[k] = source[k] + target[k] * (1.0 - source[3]); }
        }
    }
}

/// An uncompressed PNG (stored deflate blocks): no encoder dependency for a review tool.
pub(super) fn write_png(path: &std::path::Path, w: usize, h: usize, rgb: &[u8]) {
    fn crc(bytes: &[u8]) -> u32 {
        let mut c = !0u32;
        for &b in bytes {
            c ^= b as u32;
            for _ in 0..8 { c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 }; }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let sum = crc(&out[start..]);
        out.extend_from_slice(&sum.to_be_bytes());
    }
    let mut raw = Vec::with_capacity((w * 3 + 1) * h);
    for row in rgb.chunks_exact(w * 3) { raw.push(0); raw.extend_from_slice(row); }
    let mut data = vec![0x78, 0x01];
    let (mut a, mut b) = (1u32, 0u32);
    for (i, block) in raw.chunks(65535).enumerate() {
        data.push(u8::from((i + 1) * 65535 >= raw.len()));
        data.extend_from_slice(&(block.len() as u16).to_le_bytes());
        data.extend_from_slice(&(!(block.len() as u16)).to_le_bytes());
        data.extend_from_slice(block);
        for &v in block { a = (a + v as u32) % 65521; b = (b + a) % 65521; }
    }
    data.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut header = Vec::new();
    header.extend_from_slice(&(w as u32).to_be_bytes());
    header.extend_from_slice(&(h as u32).to_be_bytes());
    header.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &data);
    chunk(&mut out, b"IEND", &[]);
    std::fs::write(path, out).expect("write review picture");
}

/// The real plugin and the real editor, advanced together on one clock: audio in engine
/// blocks, a display snapshot at 30 Hz and an editor frame at 60 Hz, as in the app.
pub(super) struct Session {
    pub plugin: crate::PhysicalPiano,
    pub fixture: Fixture,
    pub canvas: Canvas,
    pub last: Option<FullOutput>,
    pub audio: Vec<[f32; 2]>,
    samples: u64,
}

impl Session {
    pub(super) fn new(size: Vec2, scale: f32, demos: Arc<Vec<Demo>>, instrument: piano_engine::GrandOptions) -> Self {
        let mut plugin = crate::PhysicalPiano::with_demos_from(|| demos, instrument);
        assert!(plugin.initialize_engine(48000.0, 512));
        let fixture = Fixture::from_shared(size, plugin.params.clone(), plugin.shared.clone(), plugin.demos.clone());
        fixture.ctx.set_pixels_per_point(scale);
        let canvas = Canvas::new((size.x * scale).round() as usize, (size.y * scale).round() as usize);
        let mut session = Session { plugin, fixture, canvas, last: None, audio: Vec::new(), samples: 0 };
        for _ in 0..3 { session.frame(); } // every frame's texture changes must reach the canvas
        session
    }
    pub(super) fn tab(&mut self, tab: usize) {
        if tab==5 {self.fixture.state.library=player::Library::offline();}
        self.fixture.state.tab = tab;
        self.fixture.state.active_param = PARAMS.iter().position(|p| p.tab == tab).unwrap_or(0);
    }
    pub(super) fn frame(&mut self) { self.input_frame(Vec::new()); }
    fn input_frame(&mut self, events: Vec<Event>) {
        let output = self.fixture.frame(events);
        self.canvas.upload(&output.textures_delta);
        self.last = Some(output);
    }
    fn click_tab(&mut self, tab: usize) {
        assert!(tab <= 5, "switch_tab=0..5");
        if tab==5 {self.fixture.state.library=player::Library::offline();}
        let widgets = self.fixture.ctx.data(|data| data.get_temp::<Vec<(String,Rect,Rect)>>(Id::new("compact:widgets"))).unwrap();
        let (_,rect,clip) = widgets.iter().find(|(name,_,_)| *name==format!("category:{tab}")).expect("a fresh actual tab response");
        let point = rect.intersect(*clip).center();
        assert!(self.fixture.screen().contains(point));
        for pressed in [true,false] {
            self.input_frame(vec![Event::PointerMoved(point),Event::PointerButton {
                pos: point, button: PointerButton::Primary, pressed, modifiers: Modifiers::default(),
            }]);
        }
        assert_eq!(self.fixture.state.tab,tab,"the real tab click must select its view");
    }
    /// Runs audio and editor together. Every editor frame is really laid out, so animation
    /// state is what a viewer of the running app would have reached.
    pub(super) fn advance(&mut self, seconds: f64, keep_audio: bool) {
        let end = self.samples + (seconds * 48000.0).round() as u64;
        while self.samples < end {
            let n = (end - self.samples).min(400) as usize;
            self.plugin.render_segments(n, || None);
            if keep_audio {
                for i in 0..n { self.audio.push([self.plugin.left[i], self.plugin.right[i]]); }
            }
            self.plugin.shared.demo_seconds.store((self.plugin.player.frame as f64 / 48000.0) as f32);
            self.samples += n as u64;
            if self.samples % 1600 == 0 { self.plugin.try_publish_snapshot(); }
            if self.samples % 800 == 0 { self.frame(); }
        }
    }
    pub(super) fn picture(&mut self) -> Vec<u8> {
        let output = self.last.take().expect("at least one editor frame");
        // Textures were uploaded as each frame was produced; only the meshes remain.
        let shapes_only = FullOutput { textures_delta: Default::default(), ..output };
        self.canvas.paint(&self.fixture.ctx, &shapes_only);
        self.last = Some(shapes_only);
        self.canvas.rgb()
    }
}

#[test]
#[ignore = "review tool: needs FELT_SHOTS_DIR (absolute, existing) and FELT_SHOTS"]
fn render_editor_shots() {
    let dir = std::path::PathBuf::from(std::env::var_os("FELT_SHOTS_DIR").expect("FELT_SHOTS_DIR"));
    assert!(dir.is_absolute() && dir.is_dir(), "an existing absolute output directory is required");
    let shots = std::env::var("FELT_SHOTS").expect("FELT_SHOTS");
    let _mode = EditorModeGuard::new(true);
    let demos = crate::demo::demos();
    for shot in shots.split(';').filter(|s| !s.trim().is_empty()) {
        let (name, options) = shot.split_once(':').unwrap_or((shot, ""));
        let options: HashMap<&str, &str> = options.split(',').filter_map(|o| o.split_once('=')).collect();
        let number = |key: &str, default: f64| options.get(key).map_or(default, |v| v.parse().expect("numeric shot option"));
        let (w, h) = options.get("size").map_or((1280.0, 860.0), |s| {
            let (w, h) = s.split_once('x').expect("size=WxH");
            (w.parse().unwrap(), h.parse().unwrap())
        });
        let mut instrument = piano_engine::GrandOptions::default();
        for (key, value) in &options {
            let Some(wanted) = key.strip_prefix("p.") else { continue };
            let found: Vec<_> = PARAMS.iter().filter(|p| p.name.to_lowercase().starts_with(&wanted.to_lowercase())).collect();
            assert_eq!(found.len(), 1, "p.{wanted} must name exactly one quantity");
            let value: f64 = value.parse().expect("numeric quantity");
            assert!(value >= found[0].lo && value <= found[0].hi, "{} is outside {}..{}", found[0].name, found[0].lo, found[0].hi);
            found[0].write(&mut instrument, value);
        }
        let mut s = Session::new(vec2(w, h), number("scale", 1.0) as f32, demos.clone(), instrument);
        s.tab(number("tab", 0.0) as usize);
        if options.contains_key("speed") { s.plugin.input(Input::DemoSpeed(number("speed",100.) as u8)); }
        s.plugin.input(Input::Sustain(number("pedal", 0.0) as f32, crate::shared::FROM_UI));
        s.plugin.input(Input::Soft(number("soft", 0.0) > 0.5, crate::shared::FROM_UI));
        s.advance(0.3, false);
        if let Some(wanted) = options.get("demo") {
            let index = demos.iter().position(|d| d.title.to_lowercase().contains(&wanted.to_lowercase()))
                .unwrap_or_else(|| panic!("no demo titled like {wanted:?} among {:?}", demos.iter().map(|d| &d.title).collect::<Vec<_>>()));
            s.plugin.input(Input::PlayDemo(index));
            s.advance(number("at", 5.0), false);
            if number("paused",0.0)>0.5 {s.plugin.input(Input::PauseDemo(index,true));}
            if options.contains_key("seek") {s.plugin.input(Input::SeekDemo(index,number("seek",0.0)));}
            if options.contains_key("paused") || options.contains_key("seek") {s.advance(0.1,false);}
        }
        if let Some(chord) = options.get("chord") {
            let keys: Vec<i32> = chord.split('+').map(|k| k.parse().expect("MIDI key")).collect();
            for &midi in &keys {
                s.plugin.input(Input::NoteOn { midi, velocity: number("vel", 80.0) as i32, from: crate::shared::FROM_UI });
            }
            s.advance(number("hold", 0.4), false);
            if options.contains_key("release") {
                for &midi in &keys {
                    s.plugin.input(Input::NoteOff { midi, from: crate::shared::FROM_UI, release: crate::shared::RELEASE_UNMEASURED });
                }
                s.advance(number("release", 0.1), false);
            }
        }
        if let Some(tab) = options.get("switch_tab") { s.click_tab(tab.parse().expect("numeric switch_tab")); }
        let frames = number("frames", 1.0) as usize;
        for i in 0..frames {
            if i > 0 { s.advance(1.0 / number("fps", 60.0), false); }
            let rgb = s.picture();
            let file = if frames == 1 { format!("{name}.png") } else { format!("{name}-{:04}.png", i + 1) };
            write_png(&dir.join(file), s.canvas.w, s.canvas.h, &rgb);
        }
        println!("shot {name}: {}x{} x{frames}", s.canvas.w, s.canvas.h);
    }
}
