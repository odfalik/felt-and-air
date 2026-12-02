//! Per-key intervals and pedal histories from the same timed events used for playback.
use piano_engine::midi::{MidiEvent, MidiKind, TrackHint};
#[derive(Clone, Copy)]
pub struct Note {
    pub on: f64,
    pub off: f64,
    pub velocity: u8,
    /// Assigned part (0 unknown, 1 left, 2 right); pitch alone is not a hand.
    pub hand: u8,
}
pub struct Score {
    pub keys: [Vec<Note>; 88],
    pub has_parts: bool,
    pedals: [Vec<(f64, i32)>; 3],
}
impl Score {
    pub fn new(events: &[MidiEvent]) -> Self {
        Self::from_annotated(events.iter().map(|e| (e,None)), events.last().map_or(0., |e| e.seconds))
    }
    pub(super) fn from_annotated<'a>(events: impl Iterator<Item=(&'a MidiEvent,Option<TrackHint>)>, end:f64) -> Self {
        Self::from_parts(events.map(|(event,hint)| (event,match hint {
            Some(TrackHint::LeftHand | TrackHint::LowerStaff) => 1,
            Some(TrackHint::RightHand | TrackHint::UpperStaff) => 2,
            None => 0,
        })),end)
    }
    pub(super) fn from_parts<'a>(events:impl Iterator<Item=(&'a MidiEvent,u8)>,end:f64)->Self {
        let mut s = Self {
            keys: std::array::from_fn(|_| Vec::new()),
            pedals: Default::default(), has_parts:false,
        };
        for (e, hand) in events {
            use MidiKind::*;
            match e.kind {
                NoteOn | NoteOff if (21..=108).contains(&e.a) => {
                    let lane = &mut s.keys[(e.a - 21) as usize];
                    if let Some(n) = lane.last_mut() {
                        n.off = n.off.min(e.seconds);
                    }
                    if e.kind == NoteOn {
                        lane.push(Note {
                            on: e.seconds,
                            off: end,
                            velocity: e.b.clamp(1, 127) as u8,
                            hand,
                        });
                    }
                }
                Sustain | Soft | Sostenuto => {
                    let lane = &mut s.pedals[match e.kind {
                        Sustain => 0,
                        Soft => 1,
                        _ => 2,
                    }];
                    let v = if e.kind == Sustain {
                        e.a
                    } else {
                        if e.a >= 64 {
                            127
                        } else {
                            0
                        }
                    };
                    if lane.last().map_or(0, |p| p.1) != v {
                        lane.push((e.seconds, v));
                    }
                }
                _ => {}
            }
        }
        s.has_parts=s.keys.iter().any(|k|!k.is_empty()) && s.keys.iter().flatten().all(|n|n.hand!=0);
        s
    }
    /// Current note at score time, including its onset but excluding its release.
    /// A retrigger on the same sample selects the new attack; unknown/silent = 0.
    pub fn hand_at(&self, k: usize, t: f64) -> u8 {
        let Some(lane) = self.keys.get(k) else { return 0; };
        let i = lane.partition_point(|n| n.on <= t);
        if i > 0 && (t == lane[i-1].on || t < lane[i-1].off) { lane[i-1].hand } else { 0 }
    }
    /// State immediately before the destination. Events on it are dispatched normally.
    pub fn chase(&self, t: f64) -> ([u8; 88], [(f64, i32); 3]) {
        let keys = std::array::from_fn(|k| self.held(k, t));
        let pedals = std::array::from_fn(|k| {
            let lane = &self.pedals[k];
            let i = lane.partition_point(|p| p.0 < t);
            if i > 0 {
                lane[i - 1]
            } else {
                (0., 0)
            }
        });
        (keys, pedals)
    }
    pub fn held(&self, k: usize, t: f64) -> u8 {
        let lane = &self.keys[k];
        let i = lane.partition_point(|n| n.on < t);
        if i > 0 && lane[i - 1].off >= t {
            lane[i - 1].velocity
        } else {
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn note(t:f64, key:i32)->MidiEvent { MidiEvent{seconds:t,kind:MidiKind::NoteOn,a:key,b:80} }
    #[test]
    fn unmarked_scores_are_playable_without_guessed_hands() {
        let s=Score::new(&[note(0.,36),note(0.,84)]);assert!(!s.has_parts);assert_eq!(s.keys[36-21][0].hand,0);assert_eq!(s.keys[84-21][0].hand,0);
    }
    #[test]
    fn authored_hands_survive_tempo_and_flight_reordering() {
        // Same channel, crossed pitches. The later, softer RH note leads further.
        let mut smf=b"MThd\0\0\0\x06\0\x01\0\x02\0\x64".to_vec();
        for (label,tick,key,vel) in [("LH",100,84,100),("RH",101,36,10)] {
            let mut track=vec![0,0xff,3,label.len() as u8];track.extend(label.bytes());
            track.extend([0,0xff,0x51,3,3,0xd0,0x90,tick,0x90,key,vel,30,0x80,key,0,0,0xff,0x2f,0]);
            smf.extend(b"MTrk");smf.extend((track.len() as u32).to_be_bytes());smf.extend(track);
        }
        let tagged=piano_engine::midi::parse_score_midi(&smf,1.,|v|v as f64);
        assert_eq!(tagged[0].0.a,36);
        let score=Score::from_annotated(tagged.iter().map(|(e,h)|(e,*h)),tagged.last().unwrap().0.seconds);
        assert_eq!(score.keys[36-21][0].hand,2);
        assert_eq!(score.keys[84-21][0].hand,1);
        let mut ordinary=piano_engine::midi::parse_midi(&smf);
        piano_engine::midi::lead_notes_by_flight(&mut ordinary,1.,|v|v as f64);
        assert_eq!(ordinary.len(),tagged.len());
        for (a,(b,_)) in ordinary.iter().zip(tagged) {assert_eq!((a.seconds.to_bits(),a.kind,a.a,a.b),(b.seconds.to_bits(),b.kind,b.a,b.b));}
    }
    #[test]
    fn bundled_bach_carries_both_staff_hints() {
        let bytes=include_bytes!("../../../assets/demos/05-bach-bwv846-prelude.mid");
        let events=piano_engine::midi::parse_score_midi(bytes,0.002,|_|2.0);
        for hint in [TrackHint::UpperStaff,TrackHint::LowerStaff] {
            assert!(events.iter().any(|(e,h)|e.kind==MidiKind::NoteOn && *h==Some(hint)));
        }
    }
    #[test]
    fn retrigger_selects_new_hand_at_exact_attack() {
        let mut events=vec![note(0.,36),note(0.,60),note(2.,60),note(2.,84)];
        events.push(MidiEvent{kind:MidiKind::NoteOff,..note(3.,60)});
        let hints=[TrackHint::LeftHand,TrackHint::RightHand,TrackHint::LeftHand,TrackHint::RightHand,TrackHint::LeftHand];
        let score=Score::from_annotated(events.iter().zip(hints.map(Some)),3.);
        assert_eq!(score.hand_at(39,0.),2);
        assert_eq!(score.hand_at(39,1.99),2);
        assert_eq!(score.hand_at(39,2.),1);
        assert_eq!(score.hand_at(39,3.),0);
        assert_eq!(score.hand_at(39,-1.),0);
        assert_eq!(score.hand_at(88,2.),0);
    }
}
