//! Minimal Standard MIDI File reader: notes and the three pedals, with tempo changes,
//! flattened to a list of timed events.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MidiKind {
    /// a: note, b: release velocity (0 unknown).
    NoteOff,
    /// a: note, b: velocity.
    NoteOn,
    /// a: position 0..127.
    Sustain,
    Soft,
    Sostenuto,
}

#[derive(Clone, Copy, Debug)]
pub struct MidiEvent {
    pub seconds: f64,
    pub kind: MidiKind,
    pub a: i32,
    pub b: i32,
}

pub fn read_midi_file(path: &str) -> Vec<MidiEvent> {
    match std::fs::read(path) {
        Ok(d) => parse_midi(&d),
        Err(_) => Vec::new(),
    }
}

pub fn parse_midi(d: &[u8]) -> Vec<MidiEvent> {
    decode(d, 0xffff, |event, _, _| event)
}

/// Per-track annotations, never inferred from channel or track number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackHint { LeftHand, RightHand, LowerStaff, UpperStaff }
fn track_hint(label: &[u8]) -> Option<TrackHint> {
    let text = std::str::from_utf8(label).ok()?.trim().to_ascii_lowercase();
    match text.as_str() {
        "lh" | "l.h." | "left hand" | "left-hand" => Some(TrackHint::LeftHand),
        "rh" | "r.h." | "right hand" | "right-hand" => Some(TrackHint::RightHand),
        _ => match text.split_once(':').filter(|(_, tail)| tail.bytes().all(|b| b.is_ascii_digit())).map_or(text.as_str(), |(name, _)| name) {
            "lower" => Some(TrackHint::LowerStaff), "upper" => Some(TrackHint::UpperStaff), _ => None,
        },
    }
}
/// Preserve the note's track annotation alongside it through the stable flight-time sort.
pub fn parse_score_midi(d: &[u8], let_off: f64, speed: fn(i32)->f64) -> Vec<(MidiEvent, Option<TrackHint>)> {
    parse_score_midi_channels(d,let_off,speed,0xffff)
}
/// Select zero-based MIDI channels without dropping the shared tempo map or track labels.
pub fn parse_score_midi_channels(d:&[u8],let_off:f64,speed:fn(i32)->f64,channels:u16)->Vec<(MidiEvent,Option<TrackHint>)> {
    parse_indexed_score(d,let_off,speed,channels).into_iter().map(|n|(n.event,n.hint)).collect()
}
/// Source attack ID is assigned after channel selection in stable tick/track/event order,
/// before velocity-dependent flight compensation can reorder adjacent notes.
pub struct ScoreEvent { pub event: MidiEvent, pub hint: Option<TrackHint>, pub attack: Option<(usize,u64)> }
pub fn parse_indexed_score(d:&[u8], let_off:f64, speed:fn(i32)->f64, channels:u16)->Vec<ScoreEvent> {
    let mut id=0;
    let mut notes=decode(d,channels,|mut event,hint,tick| {
        let attack=(event.kind==MidiKind::NoteOn).then(||{let n=id;id+=1;(n,tick)});
        lead_note(&mut event,let_off,speed);
        ScoreEvent{event,hint,attack}
    });
    notes.sort_by(|a,b| a.event.seconds.partial_cmp(&b.event.seconds).unwrap());
    notes
}
fn decode<T>(d: &[u8], channels:u16, mut emit: impl FnMut(MidiEvent, Option<TrackHint>,u64)->T) -> Vec<T> {
    let mut out = Vec::new();
    if d.len() < 14 || &d[0..4] != b"MThd" {
        return out;
    }
    let be = |p: usize, n: usize| d[p..p + n].iter().fold(0u32, |v, &b| v << 8 | b as u32);
    let header = be(4, 4) as usize;
    let tracks = be(10, 2) as usize;
    let division = be(12, 2);
    if division == 0 || division & 0x8000 != 0 {
        return out; // SMPTE time is not supported
    }
    let mut p = 8 + header;

    // (tick, kind or tempo, a, b); tempo carries microseconds per quarter in a.
    let mut raw = Vec::new();
    let mut hints = Vec::new();
    for track in 0..tracks {
        if p + 8 > d.len() || &d[p..p + 4] != b"MTrk" {
            break;
        }
        let len = be(p + 4, 4) as usize;
        p += 8;
        let end = d.len().min(p + len);
        hints.push(None);
        let mut conflict = false;
        let mut tick = 0u64;
        let mut status = 0u8;
        let var = |p: &mut usize| {
            let mut v = 0u32;
            while *p < end {
                let c = d[*p];
                *p += 1;
                v = v << 7 | (c & 0x7f) as u32;
                if c & 0x80 == 0 {
                    break;
                }
            }
            v
        };
        while p < end {
            tick += var(&mut p) as u64;
            if p >= end {
                break;
            }
            if d[p] & 0x80 != 0 {
                status = d[p];
                p += 1;
            }
            if status == 0xff {
                let meta = if p < end { d[p] } else { 0 };
                p += 1;
                let l = var(&mut p) as usize;
                if meta == 0x51 && l == 3 && p + 3 <= end {
                    raw.push((tick, None, be(p, 3) as i32, 0, track));
                } else if meta == 0x03 && l <= 80 && p + l <= end && !conflict {
                    if let Some(label) = track_hint(&d[p..p+l]) {
                        conflict = hints[track].is_some_and(|prior| prior != label);
                        hints[track] = (!conflict).then_some(label);
                    }
                }
                p += l;
            } else if status == 0xf0 || status == 0xf7 {
                p += var(&mut p) as usize;
            } else {
                let hi = status & 0xf0;
                let a = if p < end { d[p] as i32 } else { 0 };
                p += 1;
                let mut b = 0;
                if hi != 0xc0 && hi != 0xd0 {
                    b = if p < end { d[p] as i32 } else { 0 };
                    p += 1;
                }
                if channels & (1 << (status & 0x0f)) == 0 { continue; }
                match (hi, a) {
                    (0x90, _) if b > 0 => raw.push((tick, Some(MidiKind::NoteOn), a, b, track)),
                    (0x80, _) => raw.push((tick, Some(MidiKind::NoteOff), a, b, track)),
                    (0x90, _) => raw.push((tick, Some(MidiKind::NoteOff), a, 0, track)),
                    (0xb0, 64) => raw.push((tick, Some(MidiKind::Sustain), b, 0, track)),
                    (0xb0, 67) => raw.push((tick, Some(MidiKind::Soft), b, 0, track)),
                    (0xb0, 66) => raw.push((tick, Some(MidiKind::Sostenuto), b, 0, track)),
                    _ => {}
                }
            }
        }
        p = end;
    }
    raw.sort_by_key(|e| e.0);
    let (mut seconds, mut us_per_quarter, mut last, mut pedal) = (0.0f64, 500000.0f64, 0u64, -1);
    for (tick, kind, a, b, track) in raw {
        seconds += (tick - last) as f64 * us_per_quarter * 1e-6 / division as f64;
        last = tick;
        let Some(kind) = kind else {
            us_per_quarter = a as f64;
            continue;
        };
        if kind == MidiKind::Sustain {
            if a == pedal {
                continue;
            }
            pedal = a;
        }
        out.push(emit(MidiEvent { seconds, kind, a, b }, hints[track],tick));
    }
    out
}

fn lead_note(e: &mut MidiEvent, let_off: f64, speed: fn(i32)->f64) {
    if e.kind == MidiKind::NoteOn { e.seconds = (e.seconds - let_off / speed(e.b)).max(0.0); }
}

/// A recorded note-on marks the hammer reaching the string. The simulated hammer is let go a
/// little earlier and flies there, so start each note early by its flight time.
pub fn lead_notes_by_flight(events: &mut [MidiEvent], let_off_metres: f64, speed_of: fn(i32) -> f64) {
    for e in events.iter_mut() {
        lead_note(e, let_off_metres, speed_of);
    }
    events.sort_by(|a, b| a.seconds.partial_cmp(&b.seconds).unwrap());
}
