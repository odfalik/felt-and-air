//! One repository-backed library and transport. Browsing is silent; Play owns any
//! asynchronous preparation request. Audio only reads immutable prepared collections.
use super::*;
use crate::{demo::Genre, repo_library as repo};
use std::thread::{spawn, JoinHandle};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Collection {
    #[default]
    All,
    Jazz,
    Classical,
    Other,
}
impl Collection {
    fn name(self) -> &'static str {
        match self {
            Self::All => "All pieces",
            Self::Jazz => "Jazz",
            Self::Classical => "Classical",
            Self::Other => "Other",
        }
    }
    fn matches(self, e: &repo::Entry) -> bool {
        match self {
            Self::All => true,
            Self::Jazz => e.genre() == Genre::Jazz,
            Self::Classical => e.genre() == Genre::Classical,
            Self::Other => e.genre() == Genre::Other,
        }
    }
}
struct Intent {
    entries: Vec<repo::Entry>,
    name: String,
    sha: String,
    seconds: f64,
    paused: bool,
    revision: u64,
}
struct Prepared {
    tracks: Vec<(String, Demo)>,
}
fn adjacent(at: Option<usize>, len: usize, forward: bool) -> Option<usize> {
    match (at, forward) {
        (Some(i), true) if i + 1 < len => Some(i + 1),
        (Some(i), false) if i > 0 => Some(i - 1),
        (None, _) if len > 0 => Some(0),
        _ => None,
    }
}
pub(super) struct Library {
    collection: Collection,
    query: String,
    entries: Vec<repo::Entry>,
    catalog_job: Option<JoinHandle<Result<Vec<repo::Entry>, String>>>,
    prepare_job: Option<JoinHandle<Result<Prepared, String>>>,
    intent: Option<Intent>,
    entered: bool,
    online: bool,
    selected: Option<usize>,
    last_queue: Option<usize>,
    notice: String,
}
impl Default for Library {
    fn default() -> Self {
        Self {
            collection: Collection::All,
            query: String::new(),
            entries: repo::known_catalog(),
            catalog_job: None,
            prepare_job: None,
            intent: None,
            entered: false,
            online: true,
            selected: None,
            last_queue: None,
            notice: String::new(),
        }
    }
}
impl Library {
    #[cfg(test)]
    pub(super) fn offline() -> Self {
        Self { online: false, ..Default::default() }
    }
    fn refresh(&mut self) {
        if self.catalog_job.is_none() && self.online {
            self.catalog_job = Some(spawn(|| repo::catalog(true)));
        }
    }
    fn poll(&mut self, shared: &Arc<Shared>, demos: &Arc<Vec<Demo>>) {
        if !self.entered {
            self.entered = true;
            self.refresh();
        }
        if self.catalog_job.as_ref().is_some_and(|h| h.is_finished()) {
            match self.catalog_job.take().unwrap().join().unwrap_or_else(|_| Err("Library update interrupted".into())) {
                Ok(rows) => self.entries = rows,
                Err(e) => self.notice = e,
            }
        }
        if self.prepare_job.as_ref().is_some_and(|h| h.is_finished()) {
            match self.prepare_job.take().unwrap().join().unwrap_or_else(|_| Err("Preparation interrupted".into())) {
                Ok(prepared) => {
                    for (sha, demo) in prepared.tracks {
                        if let Err(e) = shared.downloads.add(sha, demo) {
                            self.notice = e;
                            self.intent = None;
                            break;
                        }
                    }
                }
                Err(e) => {
                    self.notice = e;
                    self.intent = None;
                }
            }
        }
        self.prepare_or_play(shared, demos);
    }
    fn request(
        &mut self,
        shared: &Arc<Shared>,
        demos: &Arc<Vec<Demo>>,
        entries: Vec<repo::Entry>,
        name: String,
        sha: String,
        seconds: f64,
        paused: bool,
    ) {
        // A different title pauses the old performance while its collection is prepared.
        // A later header/transport action invalidates this explicit Play request.
        let old = shared.demo_playing.load(Ordering::Relaxed);
        if old >= 0 && !shared.demo_paused.load(Ordering::Relaxed) {
            shared.send(Input::PauseDemo(old as usize, true));
        }
        self.notice.clear();
        self.intent = Some(Intent {
            entries,
            name,
            sha,
            seconds,
            paused,
            revision: shared.transport_revision.load(Ordering::Acquire),
        });
        self.prepare_or_play(shared, demos);
    }
    fn prepare_or_play(&mut self, shared: &Arc<Shared>, demos: &Arc<Vec<Demo>>) {
        let Some(intent) = &self.intent else { return };
        if intent.revision != shared.transport_revision.load(Ordering::Acquire) {
            self.intent = None;
            return;
        }
        let handles: Option<Vec<usize>> = intent.entries.iter().map(|e| e.ready(demos, &shared.downloads)).collect();
        if let Some(handles) = handles {
            let offset = intent.entries.iter().position(|e| e.sha == intent.sha).unwrap_or(0);
            let queue = match shared.collections.add(intent.name.clone(), handles) {
                Ok(q) => q,
                Err(e) => {
                    self.notice = e;
                    self.intent = None;
                    return;
                }
            };
            let intent = self.intent.take().unwrap();
            self.emit(shared, queue, offset, intent.seconds, intent.paused);
        } else if self.prepare_job.is_none() {
            let missing: Vec<_> =
                intent.entries.iter().filter(|e| e.ready(demos, &shared.downloads).is_none()).cloned().collect();
            self.prepare_job = Some(spawn(move || {
                let mut tracks = Vec::new();
                for entry in missing {
                    tracks.push((entry.playback_key(), repo::download(&entry)?));
                }
                Ok(Prepared { tracks })
            }));
        }
    }
    fn emit(&mut self, shared: &Shared, queue: usize, offset: usize, seconds: f64, paused: bool) {
        if let Some(id) = shared.collections.get(queue).and_then(|c| c.tracks.get(offset)).copied() {
            self.selected = Some(id);
            self.last_queue = Some(queue);
            shared.send(Input::PlayQueue { queue, offset, seconds, paused });
        }
    }
    fn entries_for_collection(&self) -> Vec<repo::Entry> {
        self.entries.iter().filter(|e| self.collection.matches(e)).cloned().collect()
    }
    fn can_step(&self, shared: &Shared, demos: &[Demo], forward: bool) -> bool {
        if self.intent.is_some() {
            return false;
        }
        let active = shared.demo_playing.load(Ordering::Relaxed);
        let current = if active >= 0 { Some(active as usize) } else { self.selected };
        let q = shared.demo_queue.load(Ordering::Relaxed);
        if let Some(c) = (if q >= 0 {
            Some(q as usize)
        } else if active < 0 {
            self.last_queue
        } else {
            None
        })
        .and_then(|q| shared.collections.get(q))
        {
            return adjacent(current.and_then(|i| c.tracks.iter().position(|&id| id == i)), c.tracks.len(), forward)
                .is_some();
        }
        let entries: Vec<_> = self.entries.iter().filter(|e| self.collection.matches(e)).collect();
        adjacent(
            current.and_then(|i| entries.iter().position(|e| e.ready(demos, &shared.downloads) == Some(i))),
            entries.len(),
            forward,
        )
        .is_some()
    }
    fn next(&mut self, shared: &Arc<Shared>, demos: &Arc<Vec<Demo>>, forward: bool) {
        let active = shared.demo_playing.load(Ordering::Relaxed);
        let queue = shared.demo_queue.load(Ordering::Relaxed);
        let queue = if queue >= 0 {
            Some(queue as usize)
        } else if active < 0 {
            self.last_queue
        } else {
            None
        };
        let current = if active >= 0 { Some(active as usize) } else { self.selected };
        let paused = active < 0 || shared.demo_paused.load(Ordering::Relaxed);
        if let Some(queue) = queue {
            if let Some(c) = shared.collections.get(queue) {
                let at = current.and_then(|id| c.tracks.iter().position(|&i| i == id));
                let next = adjacent(at, c.tracks.len(), forward);
                if let Some(offset) = next {
                    self.emit(shared, queue, offset, 0.0, paused);
                }
                return;
            }
        }
        let entries = self.entries_for_collection();
        let at = current.and_then(|id| entries.iter().position(|e| e.ready(demos, &shared.downloads) == Some(id)));
        let next = adjacent(at, entries.len(), forward);
        if let Some(e) = next.and_then(|i| entries.get(i)) {
            self.request(shared, demos, entries.clone(), self.collection.name().into(), e.sha.clone(), 0.0, paused);
        }
    }
}
fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}
#[cfg(test)]
fn trace(ui: &Ui, name: &str, response: &Response) {
    ui.ctx().data_mut(|d| d.insert_temp(Id::new(format!("player:{name}")), response.rect));
}

pub(super) fn paint(state: &mut State, ui: &mut Ui, size: Vec2) {
    let shared = state.shared.clone();
    let demos = state.demos.clone();
    let lib = &mut state.library;
    lib.poll(&shared, &demos);
    let playing = shared.demo_playing.load(Ordering::Relaxed);
    if playing >= 0 && lib.intent.is_none() {
        lib.selected = Some(playing as usize);
    }
    let queue = shared.demo_queue.load(Ordering::Relaxed);
    if queue >= 0 {
        lib.last_queue = Some(queue as usize);
    }
    if lib.selected.is_none() {
        lib.selected = lib.entries.first().and_then(|e| e.ready(&demos, &shared.downloads));
    }
    ui.set_min_size(size);
    ui.horizontal(|ui| {
        ui.heading("Player");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add(
                TextEdit::singleline(&mut lib.query)
                    .id(Id::new("player.search"))
                    .hint_text("Find a piece or composer…")
                    .desired_width(220.0),
            );
        });
    });
    ui.horizontal(|ui| {
        for collection in [Collection::All, Collection::Jazz, Collection::Classical, Collection::Other] {
            if collection == Collection::Other && !lib.entries.iter().any(|e| e.genre() == Genre::Other) {
                continue;
            }
            let response = ui.selectable_label(lib.collection == collection, collection.name());
            #[cfg(test)]
            trace(ui, collection.name(), &response);
            if response.clicked() {
                lib.collection = collection;
            }
        }
        if ui.add_enabled(lib.catalog_job.is_none(), Button::new("Refresh")).clicked() {
            lib.refresh();
        }
        if lib.catalog_job.is_some() {
            ui.weak("Updating library…");
        }
    });
    if !lib.notice.is_empty() {
        ui.label(RichText::new(&lib.notice).small().color(MUTED));
    }
    ui.separator();
    let query = lib.query.trim().to_lowercase();
    let rows: Vec<_> = lib
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            lib.collection.matches(e)
                && (query.is_empty()
                    || e.title.to_lowercase().contains(&query)
                    || e.artist.to_lowercase().contains(&query))
        })
        .map(|(i, _)| i)
        .collect();
    let height = (size.y - (ui.cursor().top() - ui.min_rect().top()) - 8.0).max(80.0);
    let left = (size.x * 0.3).clamp(210.0, 320.0);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(vec2(left, height), Layout::top_down(Align::Min), |ui| {
            ui.set_width(left);
            ScrollArea::vertical().id_salt("player.library").max_height(height).auto_shrink([false, false]).show_rows(
                ui,
                56.0,
                rows.len(),
                |ui, range| {
                    for row in range {
                        let entry = &lib.entries[rows[row]];
                        let id = entry.ready(&demos, &shared.downloads);
                        let live = id.is_some_and(|id| playing == id as i32);
                        let paused = shared.demo_paused.load(Ordering::Relaxed);
                        let waiting = lib.intent.as_ref().is_some_and(|i| i.sha == entry.sha);
                        let mut action = false;
                        ui.push_id(&entry.sha, |ui| {
                            ui.horizontal(|ui| {
                                let response = ui.add_sized(
                                    vec2(52.0, 24.0),
                                    Button::new(if (live && !paused) || waiting { "Pause" } else { "Play" }),
                                );
                                action = response.clicked();
                                ui.vertical(|ui| {
                                    ui.add(
                                        Label::new(RichText::new(&entry.title).strong().color(if live {
                                            AMBER
                                        } else {
                                            ui.visuals().text_color()
                                        }))
                                        .truncate(),
                                    )
                                    .on_hover_text(format!("{}\n{}\n{}\n{}", entry.title, entry.description, entry.license, entry.credit_url));
                                    let length = id
                                        .and_then(|i| shared.track(&demos, i))
                                        .map(|d| format!(" · {}", clock(d.seconds)))
                                        .unwrap_or_default();
                                    ui.label(RichText::new(format!("{}{}", entry.artist, length)).small().color(MUTED));
                                });
                            })
                        });
                        if action {
                            let entry = lib.entries[rows[row]].clone();
                            if waiting {
                                lib.intent = None;
                            } else if live {
                                shared.send(Input::PauseDemo(id.unwrap(), !paused));
                            } else {
                                lib.request(
                                    &shared,
                                    &demos,
                                    lib.entries_for_collection(),
                                    lib.collection.name().into(),
                                    entry.sha,
                                    0.0,
                                    false,
                                );
                            }
                        }
                    }
                },
            );
            if rows.is_empty() {
                ui.weak("No pieces match this view.");
            }
        });
        ui.separator();
        let width = (size.x - left - 24.0).max(100.0);
        ui.allocate_ui_with_layout(vec2(width, height), Layout::top_down(Align::Min), |ui| {
            ui.set_width(width);
            let current = lib.selected.and_then(|id| shared.track(&demos, id));
            let title = lib
                .intent
                .as_ref()
                .and_then(|i| i.entries.iter().find(|e| e.sha == i.sha))
                .map(|e| e.title.as_str())
                .or_else(|| current.map(|d| d.title.as_str()))
                .unwrap_or("Choose a piece");
            ui.add(Label::new(RichText::new(title).strong()).wrap()).on_hover_text(title);
            ui.horizontal(|ui| {
                let previous = ui.add_enabled(lib.can_step(&shared, &demos, false), Button::new("Previous"));
                #[cfg(test)]
                trace(ui, "previous", &previous);
                if previous.clicked() {
                    lib.next(&shared, &demos, false);
                }
                let paused = shared.demo_paused.load(Ordering::Relaxed);
                let response = ui.add_sized(
                    vec2(52.0, 24.0),
                    Button::new(if lib.intent.is_some() || (playing >= 0 && !paused) { "Pause" } else { "Play" }),
                );
                #[cfg(test)]
                trace(ui, "play", &response);
                if response.clicked() {
                    if lib.intent.is_some() {
                        lib.intent = None;
                    } else if playing >= 0 {
                        shared.send(Input::PauseDemo(playing as usize, !paused));
                    } else if let Some((q, offset)) = lib.last_queue.and_then(|q| {
                        shared
                            .collections
                            .get(q)
                            .and_then(|c| c.tracks.iter().position(|&id| Some(id) == lib.selected))
                            .map(|offset| (q, offset))
                    }) {
                        lib.emit(&shared, q, offset, 0.0, false);
                    } else {
                        let entries = lib.entries_for_collection();
                        let selected = entries
                            .iter()
                            .find(|e| e.ready(&demos, &shared.downloads) == lib.selected)
                            .or_else(|| entries.first());
                        if let Some(e) = selected {
                            lib.request(
                                &shared,
                                &demos,
                                entries.clone(),
                                lib.collection.name().into(),
                                e.sha.clone(),
                                0.0,
                                false,
                            );
                        }
                    }
                }
                let next = ui.add_enabled(lib.can_step(&shared, &demos, true), Button::new("Next"));
                #[cfg(test)]
                trace(ui, "next", &next);
                if next.clicked() {
                    lib.next(&shared, &demos, true);
                }
                if let Some(q) = lib.last_queue.and_then(|q| shared.collections.get(q)) {
                    ui.weak(&q.name);
                }
            });
            if lib.intent.is_some() {
                ui.weak("Preparing this collection…");
            }
            let id = lib.selected;
            if let Some(demo) = id.and_then(|i| shared.track(&demos, i)) {
                let mut seconds = if playing == id.unwrap() as i32 { shared.demo_seconds.load() as f64 } else { 0.0 };
                ui.horizontal(|ui| {
                    ui.spacing_mut().slider_width = (width - 100.0).max(80.0);
                    ui.label(RichText::new(clock(seconds)).monospace().small());
                    let response = ui.add(Slider::new(&mut seconds, 0.0..=demo.seconds.max(0.001)).show_value(false));
                    #[cfg(test)]
                    trace(ui, "seek", &response);
                    if response.changed() {
                        if playing == id.unwrap() as i32 {
                            shared.send(Input::SeekDemo(id.unwrap(), seconds));
                        } else if let Some(queue) = lib.last_queue {
                            if let Some(offset) =
                                shared.collections.get(queue).and_then(|c| c.tracks.iter().position(|&i| Some(i) == id))
                            {
                                lib.emit(&shared, queue, offset, seconds, true);
                            }
                        } else {
                            let entries = lib.entries_for_collection();
                            if let Some(e) = entries.iter().find(|e| e.ready(&demos, &shared.downloads) == id) {
                                lib.request(
                                    &shared,
                                    &demos,
                                    entries.clone(),
                                    lib.collection.name().into(),
                                    e.sha.clone(),
                                    seconds,
                                    true,
                                );
                            }
                        }
                    }
                    ui.label(RichText::new(clock(demo.seconds)).monospace().small());
                });
                let hands = shared.demo_hands.load(Ordering::Relaxed);
                ui.horizontal(|ui| {
                    let help = "Practice the two marked parts. Staff assignments are not fingerings.";
                    let percent=shared.demo_speed.load(Ordering::Relaxed);
                    ui.small("Speed");
                    ComboBox::from_id_salt("practice-speed").width(58.0).selected_text(format!("{percent}%")).show_ui(ui,|ui| {
                        let mut custom=percent;
                        if ui.add(Slider::new(&mut custom,50..=150).suffix("%")).changed() {shared.send(Input::DemoSpeed(custom));}
                        for rate in [50,75,100,125,150] {
                            if ui.selectable_label(percent==rate,format!("{rate}%")).clicked() {shared.send(Input::DemoSpeed(rate));}
                        }
                    }).response.on_hover_text("Change the speed of the score without changing pitch.");
                    ui.separator();
                    if demo.score.has_parts {
                    ui.small("Practice hands").on_hover_text(help);
                    for (bit, label, color) in [(1, "L", LEFT_BLUE), (2, "R", AMBER)] {
                        let mut enabled = hands & bit != 0;
                        let response = ui.checkbox(&mut enabled, RichText::new(label).color(color)).on_hover_text(help);
                        #[cfg(test)] trace(ui, label, &response);
                        if response.changed() { shared.send(Input::DemoHands(hands ^ bit)); }
                    }
                    } else { ui.weak("Full performance").on_hover_text("No marked hand parts; every note plays."); }
                    let mut pedals = shared.demo_pedals.load(Ordering::Relaxed);
                    let response = ui.checkbox(&mut pedals, "Pedals").on_hover_text("Recorded sustain, sostenuto and soft pedal only. Your own pedals stay active.");
                    #[cfg(test)] trace(ui, "pedals", &response);
                    if response.changed() { shared.send(Input::DemoPedals(pedals)); }
                });

            } else {
                ui.weak("Press Play to prepare the score.");
            }
        });
    });
}

const LEFT_BLUE: Color32 = Color32::from_rgb(115, 181, 230);

/// A future onset is above the key; at its score time its leading edge reaches
/// the keybed. The far edge reaches the same place at note-off (not pedal-up).
fn note_bar(key:Rect,field:Rect,on:f64,off:f64,now:f64,px_per_second:f32)->Option<Rect> {
    if off<=now || on>now+field.height() as f64/px_per_second as f64 {return None;}
    let y=|time:f64| field.bottom()-(time-now) as f32*px_per_second;
    let width=(0.76*key.width()).max(1.0);
    let rect=Rect::from_min_max(pos2(key.center().x-width*0.5,y(off).min(y(on)-2.)),pos2(key.center().x+width*0.5,y(on))).intersect(field);
    rect.is_positive().then_some(rect)
}
pub(super) fn waterfall(state:&State,ui:&mut Ui,field:Rect) {
    let p=ui.painter_at(field);p.rect_filled(field,0.,PANEL);
    let keys=key_rects(field);
    for &(m,r) in &keys {if black(m) {p.rect_filled(Rect::from_min_max(pos2(r.left(),field.top()),pos2(r.right(),field.bottom())),0.,Color32::BLACK.gamma_multiply(0.13));}}
    let Some(id)=state.library.selected else{return};
    let Some(d)=state.shared.track(&state.demos,id) else{return};
    let now=if state.shared.demo_playing.load(Ordering::Relaxed)==id as i32 {state.shared.demo_seconds.load() as f64} else {0.};
    let hands=state.shared.demo_hands.load(Ordering::Relaxed);
    let horizon=(field.height()/65.).clamp(1.5,4.0) as f64; let scale=field.height()/horizon as f32;
    for sec in (now.ceil() as i64)..=((now+horizon).floor() as i64) {p.hline(field.x_range(),field.bottom()-(sec as f64-now) as f32*scale,Stroke::new(0.5,Color32::from_gray(46)));}
    for dark in [false,true] { for &(m,key) in &keys { if black(m)!=dark {continue;}
        let lane=&d.score.keys[(m-21) as usize];let first=lane.partition_point(|n|n.off<=now);
        for (j,n) in lane[first..].iter().take_while(|n|n.on<=now+horizon).enumerate(){
            let Some(rect)=note_bar(key,field,n.on,n.off,now,scale) else{continue};
            let col=if !d.score.has_parts {Color32::from_rgb(161,191,176)}else if n.hand==1 {LEFT_BLUE} else {AMBER};
            let enabled=!d.score.has_parts || hands&n.hand!=0;
            let velocity=n.velocity as f32/127.;
            let brightness=(0.34+0.66*velocity.sqrt()*velocity)*if enabled {1.} else {0.42};
            if enabled && velocity>0.65 {p.rect_filled(rect.expand(1.2).intersect(field),2.,col.gamma_multiply((velocity-0.65)*0.5));}
            p.rect_filled(rect,1.5,col.gamma_multiply(brightness));
            if n.on<=now && enabled {p.hline(rect.x_range(),field.bottom()-1.,Stroke::new(2.,col));}
            if ui.rect_contains_pointer(rect) {ui.interact(rect,ui.id().with(("feed-note",id,m,first+j)),Sense::hover()).on_hover_text(format!("{} · {:.2} s · velocity {}",note_name(m),n.off-n.on,n.velocity));}
        }
    }}
}

#[cfg(test)]
mod tests {
    use super::*;
    struct PlayerFixture {
        piano: crate::PhysicalPiano,
        state: State,
        ctx: Context,
        frame: u64,
    }
    impl PlayerFixture {
        fn new() -> Self {
            let mut piano = crate::PhysicalPiano::with_demos(|| Arc::new(Vec::new()));
            assert!(piano.initialize_engine(48000.0, 512));
            for entry in repo::known_catalog().into_iter().take(5) {
                piano.shared.downloads.add(entry.playback_key(), repo::download(&entry).unwrap()).unwrap();
            }
            let mut state =
                State::new(piano.params.clone(), piano.shared.clone(), piano.demos.clone(), BTreeMap::new());
            state.library = Library::offline();
            state.library.entries.truncate(5); // this transport fixture uses the five factory pieces
            let ctx = Context::default();
            theme(&ctx);
            let mut f = Self { piano, state, ctx, frame: 0 };
            f.draw(Vec::new());
            f.draw(Vec::new());
            f
        }
        fn draw(&mut self, events: Vec<Event>) {
            let _ = self.ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 480.0))),
                    time: Some(self.frame as f64 / 60.0),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        let size = ui.available_size();
                        paint(&mut self.state, ui, size);
                    });
                },
            );
            self.frame += 1;
        }
        fn click(&mut self, name: &str) {
            let rect = self
                .ctx
                .data(|d| d.get_temp::<Rect>(Id::new(format!("player:{name}"))))
                .expect("fresh actual Player response");
            for pressed in [true, false] {
                self.draw(vec![
                    Event::PointerMoved(rect.center()),
                    Event::PointerButton {
                        pos: rect.center(),
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::default(),
                    },
                ]);
            }
            self.piano.drain_editor_inputs();
            self.draw(Vec::new());
        }
        fn audio(&mut self, seconds: f64) {
            for _ in 0..(seconds * 48000.0 / 512.0).ceil() as usize {
                self.piano.render_segments(512, || None);
                assert!(self.piano.left.iter().chain(&self.piano.right).all(|v| v.is_finite()));
            }
            self.piano.shared.demo_seconds.store((self.piano.player.frame as f64 / 48000.0) as f32);
            self.draw(Vec::new());
        }
    }
    #[test]
    fn waterfall_arrives_at_the_real_key_positions() {
        for w in [772.,1252.] {
            let field=Rect::from_min_size(pos2(14.,200.),vec2(w,180.));
            let keyboard=Rect::from_min_size(field.left_bottom(),vec2(w,90.));
            let keys=key_rects(keyboard);
            for (m,k) in keys {let n=note_bar(k,field,1.,2.,1.,60.).unwrap();
                assert!((n.center().x-k.center().x).abs()<0.001,"note {m} at width {w}");
                assert_eq!(n.bottom(),keyboard.top());
                assert!(n.width()<k.width() && n.height()>50.);
            }
            assert!(note_bar(keys[0].1,field,1.,2.,2.,60.).is_none());
            let soon=note_bar(keys[0].1,field,1.,2.,0.,60.).unwrap();
            assert_eq!(soon.bottom(),keyboard.top()-60.);
        }
    }
    #[test]
    fn actual_player_browsing_and_paused_navigation_are_silent_and_collection_owned() {
        let mut f = PlayerFixture::new();
        assert!(f.piano.shared.inputs.is_empty() && f.piano.player.index.is_none());
        f.click("Jazz");
        assert!(f.piano.player.index.is_none() && f.piano.shared.inputs.is_empty());
        f.click("next");
        assert_eq!(f.piano.player.index, Some(1));
        assert!(f.piano.player.paused);
        f.audio(0.05);
        assert_eq!(f.piano.player.frame, 0);
        assert!(f.piano.left.iter().all(|v| *v == 0.0));
        let queue = f.piano.shared.demo_queue.load(Ordering::Relaxed);
        f.click("Classical");
        f.click("next");
        assert_eq!(f.piano.player.index, Some(2));
        assert!(f.piano.player.paused);
        assert_eq!(f.piano.shared.demo_queue.load(Ordering::Relaxed), queue);
        f.click("previous");
        assert_eq!(f.piano.player.index, Some(1));
        f.click("play");
        assert!(!f.piano.player.paused);
        f.audio(0.1);
        let frame = f.piano.player.frame;
        f.click("play");
        f.audio(0.05);
        assert_eq!(f.piano.player.frame, frame);
        f.click("seek");
        let sought = f.piano.player.frame;
        assert!(f.piano.player.paused && sought > frame);
        f.audio(0.05);
        assert_eq!(f.piano.player.frame, sought);
        f.click("play");
        assert_eq!(f.piano.player.frame, sought);
        f.audio(0.05);
        assert!(f.piano.player.frame > sought);
    }
    #[test]
    fn practice_controls_are_independent_and_do_not_start_playback() {
        let mut f = PlayerFixture::new();
        f.click("Classical"); f.click("next"); // Satie has a reviewed Sonnet note-ID annotation
        assert!(f.piano.player.paused);
        for (button, hands, pedals) in [("L",2,true),("pedals",2,false),("R",0,false),("pedals",0,true),("L",1,true),("R",3,true)] {
            f.click(button);
            assert_eq!(f.piano.shared.demo_hands.load(Ordering::Relaxed),hands);
            assert_eq!(f.piano.shared.demo_pedals.load(Ordering::Relaxed),pedals);
            assert!(f.piano.player.paused);
        }
    }
    #[test]
    fn automatic_end_uses_the_started_collection_not_the_browsing_filter() {
        let mut f = PlayerFixture::new();
        f.click("Jazz");
        f.click("play");
        let queue = f.piano.shared.demo_queue.load(Ordering::Relaxed);
        f.click("Classical");
        f.piano.shared.send(Input::DemoSpeed(75));
        let duration = f.piano.shared.track(&f.piano.demos, 0).unwrap().seconds;
        f.piano.shared.send(Input::SeekDemo(0, duration));
        f.piano.drain_editor_inputs();
        f.audio(4.2);
        assert_eq!(f.piano.player.index, Some(1));
        assert_eq!(f.piano.shared.demo_queue.load(Ordering::Relaxed), queue);
        assert_eq!(f.piano.shared.demo_speed.load(Ordering::Relaxed),75);
        let position=f.piano.player.frame; f.audio(512.0/48000.0);
        assert_eq!(f.piano.player.frame-position,384);
        for id in [1, 2] {
            let end = f.piano.shared.track(&f.piano.demos, id).unwrap().seconds;
            f.piano.shared.send(Input::SeekDemo(id, end));
            f.piano.drain_editor_inputs();
            f.audio(4.2);
        }
        assert!(f.piano.player.index.is_none());
        f.click("Classical");
        f.click("previous");
        assert_eq!(f.piano.player.index, Some(1));
        assert!(f.piano.player.paused);
        assert_eq!(f.piano.shared.demo_queue.load(Ordering::Relaxed), queue);
    }
    #[test]
    fn completed_preparation_cannot_override_a_later_header_transport_action() {
        let mut f = PlayerFixture::new();
        let mut entry = repo::known_catalog().remove(4);
        let source = entry.clone();
        entry.sha = "1111111111111111111111111111111111111111".into();
        f.state.library.intent = Some(Intent {
            entries: vec![entry.clone()],
            name: "Classical".into(),
            sha: entry.sha.clone(),
            seconds: 0.0,
            paused: false,
            revision: f.piano.shared.transport_revision.load(Ordering::Acquire),
        });
        f.state.library.prepare_job =
            Some(spawn(move || Ok(Prepared { tracks: vec![(entry.sha, repo::download(&source).unwrap())] })));
        f.piano.shared.send(Input::PlayDemo(0));
        f.piano.drain_editor_inputs();
        let end = std::time::Instant::now() + Duration::from_secs(2);
        while !f.state.library.prepare_job.as_ref().unwrap().is_finished() {
            assert!(std::time::Instant::now() < end);
            std::thread::yield_now();
        }
        f.draw(Vec::new());
        assert!(f.state.library.intent.is_none() && f.piano.shared.inputs.is_empty());
        assert_eq!(f.piano.player.index, Some(0));
    }
}
