//! One editor for the host and the standalone. Geometry is cached per rebuild, heat map
//! uploads happen at the snapshot rate, painting at 60 Hz. All controls use host gestures.
mod board_view;
mod inspect;
mod player;
mod guide;
#[cfg(test)]
#[path = "editor/headless_tests.rs"]
mod headless_tests;
mod illustration;
mod kit;
mod knob;
mod room_view;
mod strings_view;
use crate::{demo::Demo, presets, setup::Setup, shared::*, PianoParams, Setting};
use nih_plug::prelude::*;
use nih_plug_egui::{create_egui_editor, egui::*, resizable_window::ResizableWindow};
use piano_engine::{design::RoomShape, params::PARAMS, GrandOptions, PianoDesign, Snapshot, Vec2 as Point};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{atomic::Ordering, Arc},
    time::{Duration, Instant},
};

const AMBER: Color32 = Color32::from_rgb(224, 174, 103);
const MUTED: Color32 = Color32::from_rgb(141, 148, 151);
const BG: Color32 = Color32::from_rgb(18, 22, 25);
const PANEL: Color32 = Color32::from_rgb(25, 30, 34);

struct State {
    params: Arc<PianoParams>,
    shared: Arc<Shared>,
    demos: Arc<Vec<Demo>>,
    tab: usize,
    preset: String,
    demo: usize,
    octave: i32,
    velocity: i32,
    mouse_note: Option<i32>,
    key_notes: BTreeMap<Key, i32>,
    // Only musical key-down events acquire these flags, never pedal buttons/MIDI.
    key_sustain_down: bool,
    key_soft_down: bool,
    key_sostenuto_down: bool,
    view: Option<Arc<BoardView>>,
    /// What is drawn: `snap_from` gliding to `snap_to`, the newest engine reading.
    snap: Snapshot,
    snap_from: Snapshot,
    snap_to: Snapshot,
    snap_at: f64,
    snap_every: f64,
    frame: u64,
    texture: Option<TextureHandle>,
    board_scale: f32,
    setups: BTreeMap<String, Setup>,
    setup_name: String,
    saving: bool,
    message: String,
    ui_cost: f32,
    inspect: inspect::Inspect,
    library: player::Library,
    last_playing: i32,
    active_param: usize,
    scroll_debug: Option<(Rect, Vec2, Vec2)>,
    last_wheel: Option<(Vec2, Option<Pos2>)>,
    preview_values: Vec<f64>,
    preview_design: PianoDesign,
    action_art: illustration::action::ActionIllustration,
}

pub fn create(
    params: Arc<PianoParams>,
    shared: Arc<Shared>,
    demos: Arc<Vec<Demo>>,
) -> Option<Box<dyn Editor>> {
    let setups = setup_path()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|s| serde_json::from_slice(&s).ok())
        .unwrap_or_default();
    let state = State::new(params.clone(), shared, demos, setups);
    create_egui_editor(
        params.editor_state.clone(),
        state,
        |ctx, _| theme(ctx),
        |ctx, setter, s| s.show(ctx, setter),
    )
}
/// `out` = `from` moved the share `t` of the way to `to`. Everything that is a position or
/// a level glides; identities and histories are taken whole from the newer reading. Readings
/// of different shape (another key in focus, a rebuilt instrument) do not blend at all.
fn blend_snapshots(out:&mut Snapshot,from:&Snapshot,to:&Snapshot,t:f32) {
    out.clone_from(to);
    if t>=1.0 { return; }
    let mix=|a:f32,b:f32|a+(b-a)*t;
    let slide=|out:&mut [f32],from:&[f32]| if out.len()==from.len() {
        for (o,f) in out.iter_mut().zip(from) { *o=mix(*f,*o); }
    };
    slide(&mut out.board,&from.board);
    slide(&mut out.string_level,&from.string_level);
    slide(&mut out.key_hammer_lift,&from.key_hammer_lift);
    slide(&mut out.key_damper_lift,&from.key_damper_lift);
    out.sustain_pos=mix(from.sustain_pos,to.sustain_pos);
    out.soft_pos=mix(from.soft_pos,to.soft_pos);
    if from.focus_midi==to.focus_midi && from.shape_nodes==to.shape_nodes {
        for i in 0..3 { slide(&mut out.shape[i],&from.shape[i]); }
        slide(&mut out.hammer_force,&from.hammer_force);
        out.damper_lift=mix(from.damper_lift,to.damper_lift);
        out.key_depression=mix(from.key_depression,to.key_depression);
        out.shank_flex_m=mix(from.shank_flex_m,to.shank_flex_m);
        out.felt_compression_m=mix(from.felt_compression_m,to.felt_compression_m);
    }
}

fn theme(ctx: &Context) {
    let mut style = Style::default();
    style.visuals = Visuals::dark();
    style.visuals.panel_fill = BG;
    style.visuals.window_fill = PANEL;
    style.visuals.extreme_bg_color = Color32::from_rgb(12, 16, 19);
    style.visuals.selection.bg_fill = AMBER;
    style.visuals.selection.stroke = Stroke::new(0.75, BG);
    style.visuals.widgets.active.bg_fill = AMBER;
    style.visuals.widgets.active.fg_stroke.color = BG;
    style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(37, 43, 47);
    style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(59, 63, 65);
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(0.75, Color32::from_rgb(51, 58, 62));
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(0.75, Color32::from_rgb(69, 74, 76));
    style.visuals.widgets.active.bg_stroke = Stroke::new(0.75, AMBER);
    style.spacing.item_spacing = vec2(10.0, 9.0);
    style.spacing.slider_width = 160.0;
    style
        .text_styles
        .insert(TextStyle::Heading, FontId::proportional(23.0));
    style
        .text_styles
        .insert(TextStyle::Body, FontId::proportional(13.0));
    style
        .text_styles
        .insert(TextStyle::Small, FontId::proportional(11.0));
    style.text_styles.insert(TextStyle::Button, FontId::proportional(13.0));
    style.text_styles.insert(TextStyle::Monospace, FontId::monospace(11.0));
    ctx.set_style(style);
}
fn setup_path() -> Option<PathBuf> {
    crate::paths::support_dir().map(|dir| dir.join("setups.json"))
}
fn set_number(setter: &ParamSetter, p: &FloatParam, v: f32) {
    setter.begin_set_parameter(p);
    setter.set_parameter(p, v);
    setter.end_set_parameter(p);
}
fn set_switch(setter: &ParamSetter, p: &BoolParam, v: bool) {
    setter.begin_set_parameter(p);
    setter.set_parameter(p, v);
    setter.end_set_parameter(p);
}
#[cfg(test)]
fn trace_control(ui: &Ui, kind: &str, param: &impl Param, response: &Response) {
    ui.ctx().data_mut(|data| {
        data.insert_temp(
            Id::new(format!("{kind}:{}", param.name())),
            (response.rect, ui.clip_rect(), response.enabled()),
        )
    });
}
#[cfg(test)]
fn trace_left_target(ui:&Ui,name:&str,rect:Rect) {
    let snapshot=(rect,ui.clip_rect());
    ui.ctx().data_mut(|data|data.insert_temp(Id::new(format!("left:{name}")),snapshot));
}
fn bounded_selector_menu(ui:&mut Ui,width:f32) {
    let inner=(width-Frame::popup(ui.style()).total_margin().sum().x).max(0.0);
    ui.set_width(ui.available_width().min(inner));
    ui.style_mut().wrap_mode=Some(TextWrapMode::Wrap);
}
#[cfg(test)]
type SelectorTrace=(String,Id,Rect,Rect);
#[cfg(test)]
fn trace_selector(ui:&Ui,name:&str,response:&Response) {
    let snapshot=(name.to_owned(),response.id,response.rect,ui.clip_rect());
    ui.ctx().data_mut(|data| {
        let id=Id::new("selector:responses");
        let mut responses=data.get_temp::<Vec<SelectorTrace>>(id).unwrap_or_default();
        responses.push(snapshot); data.insert_temp(id,responses);
    });
}
#[cfg(test)]
fn trace_compact_widget(ui:&Ui,name:&str,response:&Response) {
    // Snapshot fields outside the Context lock; never query focus inside data_mut.
    let snapshot=(name.to_owned(),response.rect,ui.clip_rect());
    ui.ctx().data_mut(|data| {
        let id=Id::new("compact:widgets");
        let mut widgets=data.get_temp::<Vec<(String,Rect,Rect)>>(id).unwrap_or_default();
        widgets.push(snapshot);
        data.insert_temp(id,widgets);
    });
}
/// A double-click restores the host's factory value on the control itself.
fn double_reset<P: Param>(response:&Response,setter:&ParamSetter,param:&P)->bool {
    if !response.double_clicked() {return false;}
    setter.begin_set_parameter(param); setter.set_parameter(param,param.default_plain_value()); setter.end_set_parameter(param); true
}
fn grid_label(index: i32) -> String {
    crate::setup::grid_scale(index)
        .map(|v| format!("{v}×"))
        .unwrap_or_else(|| "—".into())
}
fn volume_icon(ui: &mut Ui) {
    let (r, response) = ui.allocate_exact_size(vec2(20.0, 18.0), Sense::hover());
    let c = r.center();
    let color = ui.visuals().text_color();
    ui.painter().rect_filled(
        Rect::from_center_size(c + vec2(-5.0, 0.0), vec2(4.0, 6.0)),
        0.0,
        color,
    );
    ui.painter().add(Shape::convex_polygon(
        vec![
            c + vec2(-3.0, -3.0),
            c + vec2(1.0, -6.0),
            c + vec2(1.0, 6.0),
            c + vec2(-3.0, 3.0),
        ],
        color,
        Stroke::NONE,
    ));
    for radius in [4.0, 7.0] {
        let points = (0..=12)
            .map(|i| {
                let a = -0.7 + i as f32 / 12.0 * 1.4;
                c + vec2(1.0 + radius * a.cos(), radius * a.sin())
            })
            .collect();
        ui.painter()
            .add(Shape::line(points, Stroke::new(1.0, color)));
    }
    response.on_hover_text("Volume");
}
fn controls_scroll<R>(
    ui: &mut Ui,
    tab: usize,
    height: f32,
    body: impl FnOnce(&mut Ui) -> R,
) -> scroll_area::ScrollAreaOutput<R> {
    ScrollArea::vertical()
        .id_salt(("controls", tab))
        .max_height(height)
        .scroll_bar_visibility(scroll_area::ScrollBarVisibility::AlwaysVisible)
        .show(ui, body)
}

#[cfg(target_os = "macos")]
fn terminate_standalone_app() {
    use std::ffi::{c_char, c_void, CString};
    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }
    unsafe {
        let cls = objc_getClass(CString::new("NSApplication").unwrap().as_ptr());
        let shared_sel = sel_registerName(CString::new("sharedApplication").unwrap().as_ptr());
        let term_sel = sel_registerName(CString::new("terminate:").unwrap().as_ptr());
        let msg0: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        let msg1: extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
            std::mem::transmute(objc_msgSend as *const ());
        let app = msg0(cls, shared_sel);
        if !app.is_null() {
            msg1(app, term_sel, std::ptr::null_mut());
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn terminate_standalone_app() {
    std::process::exit(0);
}

/// Whether any window of the standalone app can be seen at all: not minimised, not hidden,
/// not on another Space, not fully covered. A plug-in's host decides this for itself by
/// closing the editor, so there the answer is always yes.
#[cfg(target_os = "macos")]
fn standalone_window_visible() -> bool {
    use std::ffi::{c_char, c_void, CString};
    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }
    const VISIBLE: usize = 1 << 1; // NSWindowOcclusionStateVisible
    unsafe {
        let sel = |name: &str| sel_registerName(CString::new(name).unwrap().as_ptr());
        let object: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void = std::mem::transmute(objc_msgSend as *const ());
        let number: extern "C" fn(*mut c_void, *mut c_void) -> usize = std::mem::transmute(objc_msgSend as *const ());
        let at: extern "C" fn(*mut c_void, *mut c_void, usize) -> *mut c_void = std::mem::transmute(objc_msgSend as *const ());
        let app = object(objc_getClass(CString::new("NSApplication").unwrap().as_ptr()), sel("sharedApplication"));
        if app.is_null() { return true; }
        let windows = object(app, sel("windows"));
        if windows.is_null() { return true; }
        let count = number(windows, sel("count"));
        count == 0 || (0..count).any(|i| number(at(windows, sel("objectAtIndex:"), i), sel("occlusionState")) & VISIBLE != 0)
    }
}

#[cfg(not(target_os = "macos"))]
fn standalone_window_visible() -> bool { true }
fn key_rects(r:Rect)->[(i32,Rect);88]{
    let ww=r.width()/52.;let mut whites=0;
    std::array::from_fn(|k|{let m=k as i32+21;let x=r.left()+whites as f32*ww;
        let rect=if black(m){Rect::from_min_size(pos2(x-0.30*ww,r.top()),vec2(0.6*ww,r.height()*0.63))}
            else{whites+=1;Rect::from_min_size(pos2(x,r.top()),vec2(ww-1.,r.height()))};(m,rect)})
}
fn black(m: i32) -> bool {
    matches!(m % 12, 1 | 3 | 6 | 8 | 10)
}
fn note_name(m: i32) -> String {
    if m < 0 {
        return "Play a note".into();
    }
    format!(
        "{}{}",
        ["C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"][(m % 12) as usize],
        m / 12 - 1
    )
}
fn value_label(format: &str, v: f64) -> String {
    let n = if format.contains(".0") {
        format!("{v:.0}")
    } else if format.contains(".1") {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    };
    let fmt = format.replace("%%", "%");
    if let Some(start) = fmt.find('%') {
        let end = fmt[start..]
            .find('f')
            .map(|i| start + i + 1)
            .unwrap_or(start + 1);
        format!("{}{}{}", &fmt[..start], n, &fmt[end..]).replace(" deg", "°")
    } else {
        n
    }
}
impl State {
    fn new(
        params: Arc<PianoParams>,
        shared: Arc<Shared>,
        demos: Arc<Vec<Demo>>,
        setups: BTreeMap<String, Setup>,
    ) -> Self {
        let options = params.options();
        let preview_values = PARAMS.iter().map(|p| (p.get)(&options)).collect();
        let preview_design = piano_engine::make_grand(&options);
        Self {
            params,
            shared,
            demos,
            tab: 3,
            preset: presets::NAMES[0].into(),
            demo: 0,
            octave: 4,
            velocity: 80,
            mouse_note: None,
            key_notes: BTreeMap::new(),
            key_sustain_down: false,
            key_soft_down: false,
            key_sostenuto_down: false,
            view: None,
            snap: Snapshot::default(),
            snap_from: Snapshot::default(),
            snap_to: Snapshot::default(),
            snap_at: 0.0,
            snap_every: 1.0/30.0,
            frame: u64::MAX,
            texture: None,
            board_scale: 2e-8,
            setups,
            setup_name: String::new(),
            saving: false,
            message: String::new(),
            ui_cost: 0.0,
            inspect: inspect::Inspect::new(),
            library: Default::default(), last_playing:-1,
            active_param: PARAMS.iter().position(|p|p.tab==3).unwrap_or(0),
            scroll_debug: None,
            last_wheel: None,
            preview_values,
            preview_design,
            action_art: illustration::action::ActionIllustration::default(),
        }
    }
    fn sync_preview(&mut self) {
        let options = self.params.options();
        if PARAMS
            .iter()
            .zip(&self.preview_values)
            .any(|(p, value)| (p.get)(&options) != *value)
        {
            for (p, value) in PARAMS.iter().zip(&mut self.preview_values) {
                *value = (p.get)(&options);
            }
            // Pure geometry/design only: never construct or step a Piano on the UI thread.
            self.preview_design = piano_engine::make_grand(&options);
        }
    }
    /// Takes a new engine reading when one is published, and on every frame glides the
    /// displayed reading toward it, so 30 Hz readings move at the display's own rate.
    fn refresh(&mut self, ctx: &Context) {
        let now=ctx.input(|input|input.time);
        let frame = self.shared.display_frames.load(Ordering::Acquire);
        if frame != self.frame {
            let mut observed=None;
            if let Ok(d) = self.shared.display.try_lock() {
                let generation=d.generation;
                self.view = d.view.clone();
                // Leave from what is on screen now, never from the reading it was heading to.
                std::mem::swap(&mut self.snap_from,&mut self.snap);
                self.snap_to.clone_from(&d.snap);
                self.frame = frame;
                drop(d);
                self.snap_every=(now-self.snap_at).clamp(1.0/120.0,0.1);
                self.snap_at=now;
                // The generation and owned Snapshot were captured together; decode outside the lock.
                self.action_art.receive(generation,&self.snap_to.action,now);
                observed=Some(generation);
            }
            if let (4,Some(generation))=(self.tab,observed) { inspect::record(self,generation,now); }
        }
        let t=((now-self.snap_at)/self.snap_every).clamp(0.0,1.0) as f32;
        blend_snapshots(&mut self.snap,&self.snap_from,&self.snap_to,t);
        if self.tab == 3 {
            board_view::update_texture(self,ctx);
        }
    }
    fn show(&mut self, ctx: &Context, setter: &ParamSetter) {
        let start = Instant::now();
        ctx.input(|i| {
            if i.raw_scroll_delta != Vec2::ZERO {
                self.last_wheel = Some((i.raw_scroll_delta, i.pointer.hover_pos()));
            }
        });
        #[cfg(test)]
        ctx.data_mut(|data|data.insert_temp(Id::new("compact:widgets"),Vec::<(String,Rect,Rect)>::new()));
        // Nobody watching: keep the sound, drop the picture. Nothing is laid out or painted
        // and the audio thread stops copying readings until a window can be seen again.
        let visible = cfg!(test) || !STANDALONE.load(Ordering::Relaxed) || standalone_window_visible();
        self.shared.visible.store(visible, Ordering::Relaxed);
        if !visible {
            // No repaint is requested, so the last real picture stays in the window until
            // it can be seen again; this function is still called on every frame.
            self.release_ui();
            return;
        }
        let playing=self.shared.demo_playing.load(Ordering::Relaxed);
        if playing!=self.last_playing { if playing>=0 { self.demo=playing as usize; } self.last_playing=playing; }
        self.refresh(ctx);
        self.sync_preview();
        self.computer_keys(ctx);
        // Losing focus releases only this editor's notes, never another source's keys.
        if !ctx.input(|i| i.focused) {
            self.release_ui();
        }
        ResizableWindow::new("piano").min_size(vec2(800.0,600.0)).show(ctx,&self.params.editor_state.clone(),|ui| {
            Frame::new().inner_margin(14.0).show(ui,|ui| {
                self.header(ui,setter);
                ui.separator();
                // One category selection drives the visualization and its controls together.
                ui.horizontal(|ui| {
                    ui.scope(|ui| {
                        ui.style_mut().visuals.selection.bg_fill=Color32::TRANSPARENT;
                        ui.style_mut().visuals.selection.stroke=Stroke::new(0.75,AMBER);
                        ui.style_mut().visuals.widgets.inactive.bg_stroke=Stroke::NONE;
                        ui.style_mut().visuals.widgets.hovered.bg_stroke=Stroke::NONE;
                        ui.style_mut().visuals.widgets.active.bg_stroke=Stroke::NONE;
                        ui.style_mut().visuals.widgets.active.fg_stroke.color=AMBER;
                        let mut selected=None;
                        for (i,name) in [(3,"Soundboard"),(1,"Action"),(2,"Strings"),(0,"Room"),(4,"Inspect"),(5,"Player")] {
                            let tab_response=ui.selectable_label(self.tab==i,name).on_hover_text(if i==5 {"Browse music to play on this piano."} else if i==4 {"Watch two readings over time."} else {guide::category_help(i)});
                            #[cfg(test)]
                            trace_compact_widget(ui,&format!("category:{i}"),&tab_response);
                            if self.tab==i { selected=Some(tab_response.rect); }
                            if tab_response.clicked() {
                                self.tab=i;
                                self.active_param=PARAMS.iter().position(|p|p.tab==i).unwrap_or(0);
                                self.frame=u64::MAX;
                                selected=Some(tab_response.rect);
                            }
                        }
                        if let Some(rect)=selected {
                            // Only the navigation marker eases; input/view selection is immediate.
                            let x=ui.ctx().animate_value_with_time(Id::new("category:marker-x"),rect.left(),0.14);
                            let width=ui.ctx().animate_value_with_time(Id::new("category:marker-width"),rect.width(),0.14);
                            ui.painter().rect_filled(Rect::from_min_size(pos2(x,rect.bottom()-1.5),vec2(width,1.5)),0.75,AMBER);
                        }
                    });
                    if self.shared.building.load(Ordering::Relaxed) { ui.label(RichText::new("Rebuilding…").small().color(AMBER)); }
                });
                ui.separator();
                // Preserve the common footer reservation; scroll short body content.
                let h=(ui.available_height()-185.0).max(100.0);
                let body_width=(ui.available_width()-ui.spacing().item_spacing.x).max(0.0);
                let right=(body_width*0.46).min(440.0);
                let left=body_width-right;
                let feed_h=if self.tab==5 {(h*0.56).min((h-165.).max(28.))} else {0.};
                if self.tab==5 {
                    let size=vec2(ui.available_width(),h-feed_h);
                    ui.allocate_ui_with_layout(size,Layout::top_down(Align::Min),|ui|player::paint(self,ui,size));
                } else if self.tab==4 {
                    let size=vec2(ui.available_width(),h);
                    ui.allocate_ui_with_layout(size,Layout::top_down(Align::Min),|ui|inspect::paint(self,ui,size));
                } else {
                ui.allocate_ui_with_layout(vec2(ui.available_width(),h),Layout::left_to_right(Align::Min),|ui| {
                    ui.set_min_height(h);
                    ui.allocate_ui_with_layout(vec2(left,h),Layout::top_down(Align::Min),|ui| {
                        ui.set_max_width(left);
                        ui.set_max_height(h);
                        let canvas_size = vec2(left, h);
                        match self.tab {
                            0 => room_view::paint(self, ui, setter, canvas_size),
                            1 => {
                                let opts = self.params.options();
                                self.action_art.paint(
                                    ui,
                                    &self.snap,
                                    &opts,
                                    &self.preview_design,
                                    PARAMS[self.active_param].name,
                                    canvas_size,
                                );
                            }
                            2 => strings_view::paint(self, ui, setter, canvas_size),
                            _ => board_view::paint(self, ui, canvas_size),
                        }
                    });
                    ui.allocate_ui_with_layout(vec2(right,h),Layout::top_down(Align::Min),|ui| {
                        ui.set_max_width(right); ui.set_max_height(h);
                        let top=ui.cursor().top();
                        // Physical labels and contextual hover help live on the controls, not a second heading.
                        ui.style_mut().spacing.scroll=style::ScrollStyle::solid();
                        let remaining=(h-(ui.cursor().top()-top)-4.0).max(100.0);
                        let scroll=controls_scroll(ui,self.tab,remaining,|ui|self.controls(ui,setter));
                        self.scroll_debug=Some((scroll.inner_rect,scroll.content_size,scroll.state.offset));
                    });
                });
                }
                if self.tab!=5 {ui.separator();}
                self.keyboard(ui,feed_h);
                ui.horizontal(|ui| {
                    let help_response=ui.menu_button("Keyboard help",|ui| {
                        ui.label("A W S E D F T G Y H U J K O L P ;");
                        ui.label(format!("Z/X octave {} · C/V velocity {}",self.octave,self.velocity));
                        ui.label("Hold Space for sustain, comma for soft pedal, period for sostenuto.");
                    });
                    #[cfg(test)]
                    trace_compact_widget(ui,"footer:help",&help_response.response);

                });
            });
        });
        if self.saving {
            Window::new("Save setup")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label("Give this setup a name");
                    let _name_response=ui.text_edit_singleline(&mut self.setup_name);
                    #[cfg(test)]
                    let name_focused=_name_response.has_focus();
                    #[cfg(test)]
                    ui.ctx().data_mut(|data| {
                        data.insert_temp(Id::new("editor:setup-name"),_name_response.rect);
                        data.insert_temp(Id::new("editor:setup-name-focused"),name_focused);
                    });
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!self.setup_name.trim().is_empty(), Button::new("Save"))
                            .clicked()
                        {
                            self.setups
                                .insert(self.setup_name.trim().into(), self.capture());
                            self.message = match self.save_setups() {
                                Ok(()) => "Setup saved".into(),
                                Err(e) => format!("Could not save: {e}"),
                            };
                            self.saving = false;
                        }
                        let cancel_response=ui.button("Cancel");
                        #[cfg(test)]
                        ui.ctx().data_mut(|data|data.insert_temp(Id::new("editor:setup-cancel"),cancel_response.rect));
                        if cancel_response.clicked() {
                            self.saving = false;
                        }
                    });
                });
        }
        self.ui_cost = self.ui_cost * 0.95 + start.elapsed().as_secs_f32() * 1000.0 * 0.05;
        ctx.request_repaint_after(Duration::from_millis(16));
    }
    fn header(&mut self, ui: &mut Ui, setter: &ParamSetter) {
        ui.horizontal_wrapped(|ui| {
            ui.vertical(|ui| {
                let title_response=ui.heading(RichText::new("Felt & Air").color(Color32::from_rgb(232, 231, 221)));
                #[cfg(test)]
                trace_compact_widget(ui,"header:title",&title_response);
            });
            ui.add_space(16.0);
            let selector_height=2.0*ui.spacing().interact_size.y+ui.spacing().item_spacing.y;
            ui.allocate_ui_with_layout(vec2(235.0,selector_height),Layout::top_down(Align::Min),|ui| {
                ui.set_width(235.0);
                let preset_response=ComboBox::from_id_salt("preset")
                    .width(235.0)
                    .truncate()
                    .selected_text(&self.preset)
                    .show_ui(ui, |ui| {
                        bounded_selector_menu(ui,235.0);
                        for (i, n) in presets::NAMES.iter().enumerate() {
                            if ui.selectable_label(self.preset == *n, *n).clicked() {
                                self.apply_setup(setter, &presets::setup(i,self.params.grid.value(),self.params.volume.value()));
                                self.preset = (*n).into();
                            }
                        }
                        ui.separator();
                        for (name, setup) in self.setups.clone() {
                            let saved_response=ui.button(format!("Saved · {name}"));
                            #[cfg(test)]
                            trace_selector(ui,&format!("setup:{name}"),&saved_response);
                            if saved_response.clicked() {
                                self.apply_setup(setter, &setup);
                                self.preset = name;
                            }
                        }
                        #[cfg(test)]
                        {
                            let snapshot=(ui.min_rect(),ui.clip_rect());
                            ui.ctx().data_mut(|data|data.insert_temp(Id::new("selector:popup:preset"),snapshot));
                        }
                    });
                preset_response.response.clone().on_hover_text(self.preset.clone());
                #[cfg(test)]
                {
                    trace_compact_widget(ui,"header:preset",&preset_response.response);
                    trace_selector(ui,"preset",&preset_response.response);
                }
                ui.horizontal(|ui| {
                    let save_response=ui.small_button("Save setup…");
                    #[cfg(test)]
                    ui.ctx().data_mut(|data|data.insert_temp(Id::new("editor:save-open"),save_response.rect));
                    #[cfg(test)]
                    trace_compact_widget(ui,"header:save",&save_response);
                    if save_response.clicked() {
                        self.saving = true;
                    }
                    if !self.message.is_empty() {
                        ui.label(RichText::new(&self.message).small().color(MUTED));
                    }
                });
            });
            ui.separator();
            ui.allocate_ui_with_layout(vec2(240.0,selector_height),Layout::top_down(Align::Min),|ui| {
                ui.set_width(240.0);
                let demo_response=ComboBox::from_id_salt("demo")
                    .width(240.0)
                    .truncate()
                    .selected_text(
                        self.shared.track(&self.demos,self.demo)
                            .map_or("No demos installed", |d| d.title.as_str()),
                    )
                    .show_ui(ui, |ui| {
                        bounded_selector_menu(ui,240.0);
                        for (i, d) in self.demos.iter().enumerate() {
                            let _demo_item=ui.selectable_value(&mut self.demo, i, &d.title)
                                .on_hover_text(&d.note);
                            #[cfg(test)]
                            trace_selector(ui,&format!("demo-item:{i}"),&_demo_item);
                        }
                        #[cfg(test)]
                        {
                            let snapshot=(ui.min_rect(),ui.clip_rect());
                            ui.ctx().data_mut(|data|data.insert_temp(Id::new("selector:popup:demo"),snapshot));
                        }
                    });
                demo_response.response.clone().on_hover_text(
                    self.shared.track(&self.demos,self.demo).map_or("No demos installed",|d|d.title.as_str()));
                #[cfg(test)]
                {
                    trace_compact_widget(ui,"header:demo",&demo_response.response);
                    trace_selector(ui,"demo",&demo_response.response);
                }
                ui.horizontal(|ui| {
                    let playing = self.shared.demo_playing.load(Ordering::Relaxed);
                    let current = playing == self.demo as i32;
                    let paused = self.shared.demo_paused.load(Ordering::Relaxed);
                    let play_response=ui.add_enabled(
                        self.shared.track(&self.demos,self.demo).is_some(),
                        Button::new(if current && !paused { "⏸ Pause" } else { "▶ Play" }),
                    );
                    #[cfg(test)]
                    trace_compact_widget(ui,"header:play",&play_response);
                    if play_response.clicked() {
                        self.shared.send(if current { Input::PauseDemo(self.demo,!paused) } else { Input::PlayDemo(self.demo) });
                    }
                    let seconds = self.shared.demo_seconds.load();
                    let elapsed_response=ui.label(
                        RichText::new(format!(
                            "{}:{:02}",
                            seconds as u32 / 60,
                            seconds as u32 % 60
                        ))
                        .monospace()
                        .small(),
                    );
                    #[cfg(test)]
                    trace_compact_widget(ui,"header:elapsed",&elapsed_response);
                    if playing >= 0 {
                        if let Some(d) = self.shared.track(&self.demos,playing as usize) {
                            ui.add(
                                ProgressBar::new(
                                    (seconds / d.seconds.max(0.001) as f32).clamp(0.0, 1.0),
                                )
                                .desired_width(140.0),
                            );
                        }
                    }
                });
            });
            ui.separator();
            // Reserve the complete existing two-row group BEFORE wrapped placement.
            // 20 icon + slider rail + DragValue minimum + 18 reset + three gaps.
            let volume_group_size=vec2(
                20.0+ui.spacing().slider_width+ui.spacing().interact_size.x+18.0+3.0*ui.spacing().item_spacing.x,
                2.0*ui.spacing().interact_size.y+ui.spacing().item_spacing.y,
            );
            ui.allocate_ui_with_layout(volume_group_size,Layout::top_down(Align::Min),|ui| {
                ui.horizontal(|ui| {
                    volume_icon(ui);
                    let mut vol = self.params.volume.value();
                    let response = ui
                        .add(Slider::new(&mut vol, 0.0..=3.0).clamping(SliderClamping::Edits).fixed_decimals(2))
                        .on_hover_text("Volume");
                    #[cfg(test)]
                    trace_control(ui, "control", &self.params.volume, &response);
                    response
                        .widget_info(|| WidgetInfo::slider(ui.is_enabled(), vol as f64, "Volume"));
                    if response.changed() {
                        set_number(setter, &self.params.volume, vol);
                        self.preset = "Custom setup".into();
                    }
                    if double_reset(&response,setter,&self.params.volume) {
                        self.preset = "Custom setup".into();
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Grid").on_hover_text(
                        "Soundboard simulation grid spacing. Wider spacing reduces CPU work.",
                    );
                    let grid_response=ComboBox::from_id_salt("grid")
                        .width(70.0)
                        .selected_text(grid_label(self.params.grid.value()))
                        .show_ui(ui, |ui| {
                            let range = self.params.grid.range();
                            let a = range.unnormalize(0.0);
                            let b = range.unnormalize(1.0);
                            for i in a.min(b)..=a.max(b) {
                                if ui
                                    .selectable_label(self.params.grid.value() == i, grid_label(i))
                                    .clicked()
                                    && self.params.grid.value() != i
                                {
                                    setter.begin_set_parameter(&self.params.grid);
                                    setter.set_parameter(&self.params.grid, i);
                                    setter.end_set_parameter(&self.params.grid);
                                    self.preset = "Custom setup".into();
                                }
                            }
                        });
                    #[cfg(test)]
                    trace_compact_widget(ui,"header:grid",&grid_response.response);
                    if double_reset(&grid_response.response,setter,&self.params.grid) {
                        self.preset = "Custom setup".into();
                    }
                });
            });
        });
    }
    fn controls(&mut self, ui: &mut Ui, setter: &ParamSetter) {
        let tab = self.tab;
        let groups: &[(&str, &[&str])] = match tab {
            0 => &[
                (
                    "SPACE & GEOMETRY",
                    &[
                        "Room (walls, floor, ceiling, reverberation)",
                        "Binaural head shadow",
                        "Room shape",
                        "Room length",
                        "Room width",
                        "Room height",
                        "Ceiling slope",
                        "Wall splay",
                        "Wall skew",
                        "Wall absorption",
                    ],
                ),
                (
                    "LISTENER & LID",
                    &[
                        "Lid angle",
                        "Ear height",
                        "Ear spacing",
                        "Piano position, along the keyboard",
                        "Piano position, along the strings",
                        "Listener position, along the keyboard",
                        "Listener position, along the strings",
                    ],
                ),
            ],
            1 => &[
                (
                    "HAMMER & FELT",
                    &["Felt hardness", "Hammer mass", "Felt damping", "Strike point"],
                ),
                (
                    "ACTION MECHANICS",
                    &["Let-off distance", "Shank springiness", "Action knocks"],
                ),
                (
                    "DAMPERS & PEDAL",
                    &["Damper strength", "Damper weight", "Pedal noise"],
                ),
                (
                    "THIS PIANO",
                    &["Hand-built variation", "Piano number"],
                ),
            ],
            2 => &[
                (
                    "TUNING & WIRE",
                    &[
                        "Pitch of A4",
                        "Unison detune",
                        "Internal loss",
                        "Wire stiffness",
                        "Downbearing angle",
                        "Strike angle",
                    ],
                ),
                (
                    "PHYSICS OPTIONS",
                    &[
                        "Stretch tuning (octaves tuned by matching overtones)",
                        "Longitudinal motion (stretching: phantom partials, bass ring)",
                        "Duplex lengths behind the bridge (treble shimmer)",
                        "Sideways string motion (of struck strings)",
                        "Damped strings keep ringing faintly (costs as much as holding the pedal)",
                    ],
                ),
            ],
            _ => &[
                (
                    "SPRUCE PLATE",
                    &[
                        "Thickness",
                        "Loss factor",
                        "Crown radius",
                        "Air loading (the air's mass and drag on the board)",
                    ],
                ),
                (
                    "RIBS, RIM & BRIDGE",
                    &["Rib height", "Rib spacing", "Rim grip", "Bridge height"],
                ),
            ],
        };

        let avail = (ui.available_width() - 4.0).max(200.0);
        let cols: usize = if avail >= 310.0 { 3 } else { 2 };

        for &(title, names) in groups {
            let group_indices: Vec<usize> = names
                .iter()
                .filter_map(|&name| PARAMS.iter().position(|p| p.name == name && p.tab == tab))
                .collect();
            if group_indices.is_empty() {
                continue;
            }
            knob::control_card(ui, title, |ui| {
                // 1) Switches & Room shape selector cleanly stacked at top of card
                for &index in &group_indices {
                    let p = &PARAMS[index];
                    let setting = &self.params.settings[index];
                    let (label, why) = guide::copy(p.name);
                    let help = if p.help.is_empty() {
                        why.into()
                    } else {
                        format!("{why}\n{}", p.help)
                    };
                    match setting {
                        Setting::Switch(param) => {
                            ui.horizontal(|ui| {
                                let mut value = param.value();
                                let response = ui.checkbox(&mut value, label).on_hover_text(&help);
                                #[cfg(test)]
                                trace_control(ui, "control", param, &response);
                                if response.hovered() || response.changed() {
                                    self.active_param = index;
                                }
                                if response.changed() {
                                    set_switch(setter, param, value);
                                    self.preset = "Custom setup".into();
                                }
                                if double_reset(&response,setter,param) {self.active_param=index;self.preset="Custom setup".into();}
                            });
                            ui.add_space(2.0);
                        }
                        Setting::Number(param) if p.name == "Room shape" => {
                            // The named plans are starting points for three real quantities.
                            let number=|name:&str|PARAMS.iter().position(|q|q.name==name).and_then(|i|match &self.params.settings[i] {
                                Setting::Number(f)=>Some(f),_=>None});
                            let (splay,skew)=(number("Wall splay").expect("wall splay"),number("Wall skew").expect("wall skew"));
                            let cur = RoomShape::from_value(param.value() as f64);
                            let plan=piano_engine::design::room_plan_name(cur,splay.value() as f64,skew.value() as f64);
                            let mut chosen=None;
                            ui.horizontal(|ui| {
                                ui.label(label).on_hover_text(&help);
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let resp = ComboBox::from_id_salt("room-shape-select")
                                        .width(148.0)
                                        .selected_text(plan)
                                        .show_ui(ui, |ui| {
                                            for named in piano_engine::design::ROOM_PLANS {
                                                if ui.selectable_label(plan == named.0, named.0).clicked() && plan != named.0 {
                                                    chosen=Some(named);
                                                }
                                            }
                                        });
                                    #[cfg(test)]
                                    trace_control(ui, "control", param, &resp.response);
                                    if resp.response.double_clicked() {chosen=Some(piano_engine::design::ROOM_PLANS[0]);}
                                    if resp.response.hovered() {
                                        self.active_param = index;
                                    }
                                });
                            });
                            if let Some((_,shape,to_splay,to_skew))=chosen {
                                set_number(setter, param, shape as i32 as f32);
                                set_number(setter, splay, to_splay as f32);
                                set_number(setter, skew, to_skew as f32);
                                self.active_param = index;
                                self.preset = "Custom setup".into();
                            }
                            ui.add_space(4.0);
                        }
                        _ => {}
                    }
                }

                // 2) Tactile rotary knob grid (3-up or 2-up cleanly inside the card!)
                let knob_indices: Vec<usize> = group_indices
                    .iter()
                    .copied()
                    .filter(|&i| {
                        matches!(self.params.settings[i], Setting::Number(_))
                            && PARAMS[i].name != "Room shape"
                    })
                    .collect();
                if !knob_indices.is_empty() {
                    let gap = 6.0;
                    let inner_w = (ui.available_width() - gap * (cols as f32 - 1.0)).max(120.0);
                    let cell_w = (inner_w / cols as f32).floor();
                    for row in knob_indices.chunks(cols) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for &index in row {
                                let p = &PARAMS[index];
                                let Setting::Number(param) = &self.params.settings[index] else {
                                    continue;
                                };
                                let (label, why) = guide::copy(p.name);
                                let help = if p.help.is_empty() {
                                    why.into()
                                } else {
                                    format!("{why}\n{}", p.help)
                                };
                                if knob::rotary_knob_cell(
                                    ui,
                                    setter,
                                    p,
                                    param,
                                    label,
                                    &help,
                                    cell_w,
                                    self.active_param == index,
                                    |v| {
                                        if p.kind != piano_engine::params::Kind::Position { return v; }
                                        let room=&self.preview_design.room;
                                        let o=self.params.options();
                                        let listener=p.name.starts_with("Listener");
                                        let axis_x=p.name.ends_with("the keyboard");
                                        let (x,y)=if listener {(o.listener_x,o.listener_y)}else{(o.piano_x,o.piano_y)};
                                        let q=room_view::bounded_position(room,&room.floor_polygon(),listener,if axis_x {v as f64}else{x},if axis_x {y}else{v as f64});
                                        let partner=PARAMS.iter().position(|s| s.kind==p.kind && s.name!=p.name && s.name.starts_with(if listener {"Listener"}else{"Piano"})).unwrap();
                                        if let Setting::Number(f)=&self.params.settings[partner] {
                                            let other=if axis_x {q.y}else{q.x} as f32;
                                            if (f.value()-other).abs()>1e-5 {set_number(setter,f,other);}
                                        }
                                        if axis_x {q.x as f32}else{q.y as f32}
                                    },
                                    &mut self.preset,
                                ) {
                                    self.active_param = index;
                                }
                            }
                        });
                        ui.add_space(4.0);
                    }
                }
            });
        }
    }
    fn keyboard(&mut self, ui: &mut Ui, feed_h:f32) {
        // Paint against the exact forthcoming keyboard rect. No second pitch scale,
        // horizontal scroll, or separator between note onsets and their keys.
        if feed_h>0. {
            let (feed,_)=ui.allocate_exact_size(vec2(ui.available_width(),feed_h),Sense::hover());
            let gap=ui.spacing().item_spacing.y;
            let feed=Rect::from_min_max(feed.min,feed.right_bottom()+vec2(0.,gap));
            player::waterfall(self,ui,feed);
        }
        let (r, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 90.0), Sense::click_and_drag());
        #[cfg(test)]
        trace_compact_widget(ui,"footer:keyboard",&response);
        #[cfg(test)]
        ui.ctx().data_mut(|data| data.insert_temp(Id::new("editor:keyboard"), r));
        let p = ui.painter();
        let rects=key_rects(r);
        // Keybed frame behind keys
        p.rect_filled(r.expand(1.5), 3.0, Color32::from_rgb(12, 15, 17));
        let key_hints = ["A", "W", "S", "E", "D", "F", "T", "G", "Y", "H", "U", "J", "K", "O", "L", "P", ";"];
        let base_midi = (self.octave + 1) * 12;

        for is_black in [false, true] {
            for (m, kr) in rects.iter().filter(|(m, _)| black(*m) == is_black) {
                let sources=self.shared.held[*m as usize].load(Ordering::Relaxed);
                let down = sources != 0
                    || self.mouse_note == Some(*m)
                    || self.key_notes.values().any(|n| n == m);
                let vel = (self.shared.velocity[*m as usize].load(Ordering::Relaxed) as f32 / 127.0).clamp(0.25, 1.0);
                let color = if sources==FROM_DEMO && self.shared.demo_key_hand[(*m-21) as usize].load(Ordering::Relaxed)==1 {
                    Color32::from_rgb((73.+44.*vel) as u8,(140.+45.*vel) as u8,(190.+49.*vel) as u8)
                } else if sources==FROM_DEMO && self.shared.demo_key_hand[(*m-21) as usize].load(Ordering::Relaxed)==0 {
                    Color32::from_rgb((106.+55.*vel) as u8,(138.+53.*vel) as u8,(128.+48.*vel) as u8)
                } else if down {
                    // Velocity-scaled amber glow: softer touch = warm gold, forte = luminous amber
                    Color32::from_rgb(
                        (182.0 + 64.0 * vel) as u8,
                        (134.0 + 58.0 * vel) as u8,
                        (74.0 + 38.0 * vel) as u8,
                    )
                } else if is_black {
                    Color32::from_rgb(24, 28, 31)
                } else {
                    Color32::from_rgb(224, 222, 212)
                };
                p.rect_filled(*kr, 2.0, color);
                if !is_black && !down {
                    // Subtle ivory front bevel lip
                    let lip = Rect::from_min_max(pos2(kr.left(), kr.bottom() - 4.0), kr.max);
                    p.rect_filled(lip, 1.5, Color32::from_rgb(196, 194, 184));
                } else if is_black && !down {
                    // Subtle raised ebony top highlight
                    let cap = Rect::from_min_max(kr.min + vec2(1.0, 1.0), pos2(kr.right() - 1.0, kr.bottom() - 5.0));
                    p.rect_filled(cap, 1.5, Color32::from_rgb(36, 42, 46));
                }
                // Faint computer-keyboard key hints on the active octave
                let off = *m - base_midi;
                if (0..key_hints.len() as i32).contains(&off) {
                    let hint = key_hints[off as usize];
                    let pos = if is_black {
                        kr.center_bottom() + vec2(0.0, -6.0)
                    } else {
                        kr.center_bottom() + vec2(0.0, -19.0)
                    };
                    p.text(
                        pos,
                        Align2::CENTER_BOTTOM,
                        hint,
                        FontId::proportional(8.5),
                        if down {
                            BG
                        } else if is_black {
                            Color32::from_rgb(132, 138, 142)
                        } else {
                            Color32::from_rgb(122, 126, 124)
                        },
                    );
                }
                if *m % 12 == 0 && !is_black {
                    p.text(
                        kr.center_bottom() + vec2(0.0, -5.0),
                        Align2::CENTER_BOTTOM,
                        note_name(*m),
                        FontId::proportional(9.0),
                        if down { BG } else { Color32::from_gray(82) },
                    );
                }
            }
        }
        let held = ui.input(|i| i.pointer.primary_down());
        let pos = response.interact_pointer_pos();
        let hit = if held && (response.dragged() || response.is_pointer_button_down_on()) {
            pos.and_then(|pos| {
                rects
                    .iter()
                    .filter(|(m, _)| black(*m))
                    .chain(rects.iter().filter(|(m, _)| !black(*m)))
                    .find(|(_, r)| r.contains(pos))
                    .map(|(m, _)| *m)
            })
        } else {
            None
        };
        if hit != self.mouse_note {
            if let Some(m) = self.mouse_note {
                self.shared.send(Input::NoteOff {
                    midi: m,
                    from: FROM_MOUSE,
                    release: crate::shared::RELEASE_UNMEASURED,
                });
            }
            if let Some(m) = hit {
                self.shared.send(Input::NoteOn {
                    midi: m,
                    velocity: self.velocity,
                    from: FROM_MOUSE,
                });
            }
            self.mouse_note = hit;
        }

        // Piano order, fixed geometry: moving positions never reflow the footer.
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
        let width = 124.0;
        let gap = 10.0;
        let left = row.center().x - (3.0 * width + 2.0 * gap) * 0.5;
        for (i, (label, position, event, trace, help)) in [
            (
                "Soft pedal", self.snap.soft_pos,
                Input::Soft(!self.shared.soft.load(Ordering::Relaxed), FROM_UI),
                "soft", "Una corda: the fill follows the real pedal position. Hold comma on the computer keyboard.",
            ),
            (
                "Sostenuto", if self.shared.sostenuto.load(Ordering::Relaxed) { 1.0 } else { 0.0 },
                Input::Sostenuto(!self.shared.sostenuto.load(Ordering::Relaxed), FROM_UI),
                "sostenuto", "Holds only the notes already down when pressed. Hold period on the computer keyboard.",
            ),
            (
                "Sustain", self.snap.sustain_pos,
                Input::Sustain(if self.shared.sustain.load(Ordering::Relaxed) > 0 { 0.0 } else { 1.0 }, FROM_UI),
                "sustain", "The fill follows the real pedal position, including half-pedal MIDI. Click to toggle; hold Space for full sustain.",
            ),
        ].into_iter().enumerate() {
            let rect = Rect::from_min_size(pos2(left + i as f32 * (width + gap), row.top()), vec2(width, row.height()));
            let response = ui.interact(rect, ui.id().with(("footer-pedal", trace)), Sense::click()).on_hover_text(help);
            response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
            #[cfg(test)]
            {
                trace_compact_widget(ui, &format!("footer:{trace}"), &response);
                ui.ctx().data_mut(|data| data.insert_temp(Id::new(format!("editor:pedal-{trace}")), rect));
            }
            let painter = ui.painter();
            let fill = if response.hovered() { ui.visuals().widgets.hovered.bg_fill } else { PANEL };
            painter.rect_filled(rect, 4.0, fill);
            painter.text(rect.left_center() + vec2(9.0, -2.0), Align2::LEFT_CENTER,
                label, TextStyle::Body.resolve(ui.style()), ui.visuals().text_color());
            painter.text(rect.right_center() + vec2(-9.0, -2.0), Align2::RIGHT_CENTER,
                format!("{:.0}%", position * 100.0), TextStyle::Small.resolve(ui.style()), MUTED);
            let track = Rect::from_min_max(rect.left_bottom() + vec2(9.0, -7.0), rect.right_bottom() + vec2(-9.0, -4.0));
            painter.rect_filled(track, 1.5, Color32::from_rgb(43, 48, 49));
            if position > 0.0 {
                painter.rect_filled(Rect::from_min_size(track.min, vec2(track.width() * position.clamp(0.0, 1.0), track.height())),
                    1.5, AMBER.gamma_multiply(0.85));
            }
            if response.clicked() { self.shared.send(event); }
        }
        let settings = ui.painter().text(row.right_center(), Align2::RIGHT_CENTER,
            format!("Octave {} · Velocity {}", self.octave, self.velocity), FontId::proportional(11.0), MUTED);
        let _settings_response = ui.interact(settings, ui.id().with("keyboard-settings"), Sense::hover())
            .on_hover_text("Computer-keyboard settings: Z/X changes octave; C/V changes velocity.");
        #[cfg(test)]
        trace_compact_widget(ui, "footer:settings", &_settings_response);
    }
    fn computer_keys(&mut self, ctx: &Context) {
        let keys = [
            Key::A,
            Key::W,
            Key::S,
            Key::E,
            Key::D,
            Key::F,
            Key::T,
            Key::G,
            Key::Y,
            Key::H,
            Key::U,
            Key::J,
            Key::K,
            Key::O,
            Key::L,
            Key::P,
            Key::Semicolon,
        ];
        for event in ctx.input(|i| i.events.clone()) {
            if let Event::Key {
                key,
                pressed,
                repeat,
                modifiers,
                ..
            } = event
            {
                if pressed
                    && !repeat
                    && STANDALONE.load(Ordering::Relaxed)
                    && (modifiers.command || modifiers.mac_cmd)
                    && matches!(key, Key::Q | Key::W)
                {
                    self.release_ui();
                    terminate_standalone_app();
                    return;
                }
                if repeat || (pressed && (modifiers.command || modifiers.alt || self.saving || (self.tab==5 && ctx.memory(|m|m.has_focus(Id::new("player.search")))))) {
                    continue;
                }
                if let Some(i) = keys.iter().position(|k| *k == key) {
                    if pressed {
                        let midi = (self.octave + 1) * 12 + i as i32;
                        if (21..=108).contains(&midi) {
                            self.key_notes.insert(key, midi);
                            self.shared.send(Input::NoteOn {
                                midi,
                                velocity: self.velocity,
                                from: FROM_UI,
                            });
                        }
                    } else if let Some(midi) = self.key_notes.remove(&key) {
                        self.shared.send(Input::NoteOff {
                            midi,
                            from: FROM_UI,
                            release: crate::shared::RELEASE_UNMEASURED,
                        });
                    }
                } else {
                    match key {
                        Key::Z if pressed => self.octave = (self.octave - 1).max(0),
                        Key::X if pressed => self.octave = (self.octave + 1).min(7),
                        Key::C if pressed => self.velocity = (self.velocity - 15).max(10),
                        Key::V if pressed => self.velocity = (self.velocity + 15).min(127),
                        Key::Space if pressed || self.key_sustain_down => {
                            self.key_sustain_down = pressed;
                            self.shared.send(Input::Sustain(if pressed { 1.0 } else { 0.0 }, FROM_UI));
                        }
                        Key::Comma if pressed || self.key_soft_down => {
                            self.key_soft_down = pressed;
                            self.shared.send(Input::Soft(pressed, FROM_UI));
                        }
                        Key::Period if pressed || self.key_sostenuto_down => {
                            self.key_sostenuto_down = pressed;
                            self.shared.send(Input::Sostenuto(pressed, FROM_UI));
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    fn release_ui(&mut self) {
        for (_, midi) in std::mem::take(&mut self.key_notes) {
            self.shared.send(Input::NoteOff {
                midi,
                from: FROM_UI,
                release: crate::shared::RELEASE_UNMEASURED,
            });
        }
        if let Some(midi) = self.mouse_note.take() {
            self.shared.send(Input::NoteOff {
                midi,
                from: FROM_MOUSE,
                release: crate::shared::RELEASE_UNMEASURED,
            });
        }
        if std::mem::take(&mut self.key_sustain_down) {
            self.shared.send(Input::Sustain(0.0,FROM_UI));
        }
        if std::mem::take(&mut self.key_soft_down) {
            self.shared.send(Input::Soft(false,FROM_UI));
        }
        if std::mem::take(&mut self.key_sostenuto_down) {
            self.shared.send(Input::Sostenuto(false,FROM_UI));
        }
    }
    fn apply_options(&self, setter: &ParamSetter, o: &GrandOptions) {
        for (p, s) in PARAMS.iter().zip(&self.params.settings) {
            let v = (p.get)(o);
            match s {
                Setting::Number(f) if (f.value() as f64 - v).abs() > 1e-6 => {
                    set_number(setter, f, v as f32)
                }
                Setting::Switch(b) if b.value() != (v >= 0.5) => set_switch(setter, b, v >= 0.5),
                _ => {}
            }
        }
    }
    fn capture(&self) -> Setup {
        self.params.capture_setup()
    }
    fn apply_setup(&self, setter: &ParamSetter, s: &Setup) {
        let mut o = self.params.options();
        for (p, v) in PARAMS.iter().zip(&s.values) {
            p.write(&mut o, *v);
        }
        self.apply_options(setter, &o);
        set_number(setter, &self.params.volume, s.volume);
        setter.begin_set_parameter(&self.params.grid);
        setter.set_parameter(&self.params.grid, s.grid.clamp(0, 3));
        setter.end_set_parameter(&self.params.grid);
    }
    fn save_setups(&self) -> Result<(), String> {
        let path = setup_path().ok_or("No home directory")?;
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        let temp = path.with_extension("json.tmp");
        std::fs::write(
            &temp,
            serde_json::to_vec_pretty(&self.setups).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        std::fs::rename(temp, path).map_err(|e| e.to_string())
    }
}
impl Drop for State {
    fn drop(&mut self) {
        self.release_ui();
    }
}

#[cfg(test)]
mod control_tests {
    use super::*;

    #[test]
    fn actual_controls_scroll_container_accepts_point_and_line_wheel() {
        for unit in [MouseWheelUnit::Point, MouseWheelUnit::Line] {
            let ctx = Context::default();
            let mut result = None;
            for frame in 0..8 {
                let mut input = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 860.0))),
                    time: Some(frame as f64 / 60.0),
                    ..Default::default()
                };
                input.events.push(Event::PointerMoved(pos2(100.0, 100.0)));
                if frame == 1 {
                    let amount = if unit == MouseWheelUnit::Point {
                        120.0
                    } else {
                        3.0
                    };
                    input.events.push(Event::MouseWheel {
                        unit,
                        delta: vec2(0.0, -amount),
                        modifiers: Modifiers::default(),
                    });
                }
                let _ = ctx.run(input, |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        ui.set_max_width(440.0);
                        // Exact app container, no mock host, copied parameter UI,
                        // native window or audio device. This is not native-wheel proof.
                        let scroll = controls_scroll(ui, 0, 240.0, |ui| {
                            ui.allocate_exact_size(vec2(400.0, 1200.0), Sense::hover());
                        });
                        result =
                            Some((scroll.inner_rect, scroll.content_size, scroll.state.offset));
                    });
                });
            }
            let (viewport, content, offset) = result.unwrap();
            assert!(viewport.height() <= 240.0);
            assert!(viewport.contains(pos2(100.0, 100.0)));
            assert!(content.y > viewport.height());
            assert!(
                offset.y > 0.0,
                "logical wheel did not move controls: {unit:?} {offset:?}"
            );
        }
    }

    #[test]
    fn reset_targets_match_the_factory_recital_setup() {
        let params = PianoParams::new();
        let options = presets::setup(0,2,0.8).options().unwrap();
        for (meta, param) in PARAMS.iter().zip(&params.settings) {
            match param {
                Setting::Number(p) => {
                    assert_eq!(p.default_plain_value(), (meta.get)(&options) as f32);
                    assert_eq!(p.unmodulated_plain_value(), p.default_plain_value());
                    assert!(!guide::value(meta, p.default_plain_value() as f64).is_empty());
                }
                Setting::Switch(p) => {
                    assert_eq!(p.default_plain_value(), (meta.get)(&options) >= 0.5);
                    assert_eq!(p.unmodulated_plain_value(), p.default_plain_value());
                }
            }
        }
        let setup = params.capture_setup();
        assert_eq!(params.volume.default_plain_value(), setup.volume);
        assert_eq!(params.grid.default_plain_value(), setup.grid);
        assert_eq!(
            grid_label(params.grid.default_plain_value()),
            format!("{}×", crate::setup::grid_scale(setup.grid).unwrap())
        );
    }
}
