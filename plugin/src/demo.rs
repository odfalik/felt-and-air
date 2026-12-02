//! Prepared performances from the repository catalog. No filesystem discovery.
use piano_engine::midi::{parse_indexed_score, MidiEvent, ScoreEvent};
use sha2::{Digest,Sha256};
use piano_engine::midi_velocity_to_hammer_speed;
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Genre { Jazz, Classical, Other }

pub mod score;
pub struct Demo {
    pub score: score::Score,
    pub genre: Genre,
    pub built_in: bool,
    pub title: String,
    pub note: String,
    pub events: Vec<MidiEvent>,
    pub seconds: f64,
}

pub(crate) fn decode_score(bytes:&[u8], let_off_m:f64) -> Option<(Vec<MidiEvent>,score::Score)> {
    decode_score_channels(bytes,let_off_m,0xffff)
}
pub(crate) fn decode_score_channels(bytes:&[u8],let_off_m:f64,channels:u16)->Option<(Vec<MidiEvent>,score::Score)> {
    let tagged=parse_indexed_score(bytes,let_off_m,midi_velocity_to_hammer_speed,channels);
    let end=tagged.last()?.event.seconds;
    let hands=verified_hands(bytes,channels,&tagged);
    let score=score::Score::from_parts(tagged.iter().map(|e| {
        let hand=e.attack.and_then(|(i,_)|hands?.get(i)).map_or(0,|h|*h-b'0');
        (&e.event,hand)
    }),end);
    Some((tagged.into_iter().map(|e|e.event).collect(),score))
}

#[derive(serde::Deserialize)]
struct Parts { source_sha256:String, channels:u16, attacks_sha256:String, hand_by_note_id:String }
fn verified_hands(bytes:&[u8],channels:u16,tagged:&[ScoreEvent])->Option<&'static [u8]> {
    static DATA:OnceLock<Vec<Parts>>=OnceLock::new();
    let data=DATA.get_or_init(||serde_json::from_str(include_str!("../../assets/demos/hands/parts.json")).expect("packaged hand sidecars"));
    let file=format!("{:x}",Sha256::digest(bytes));
    let side=data.iter().find(|p|p.channels==channels && p.source_sha256==file)?;
    let hands=side.hand_by_note_id.as_bytes();
    let count=tagged.iter().filter(|e|e.attack.is_some()).count();
    if count!=hands.len() || !hands.iter().all(|h|matches!(h,b'0'..=b'2')) {return None;}
    let mut order=vec![[0;10];count];
    for e in tagged {if let Some((i,tick))=e.attack {
        order[i][..8].copy_from_slice(&tick.to_le_bytes());
        order[i][8]=e.event.a as u8; order[i][9]=e.event.b as u8;
    }}
    let mut hash=Sha256::new(); for attack in order {hash.update(attack);}
    (format!("{:x}",hash.finalize())==side.attacks_sha256).then_some(hands)
}

pub fn demos() -> Arc<Vec<Demo>> {
    static DEMOS: OnceLock<Arc<Vec<Demo>>> = OnceLock::new();
    DEMOS.get_or_init(|| Arc::new(crate::repo_library::bundled_demos())).clone()
}

/// The audio thread's place in a demo.
#[derive(Default)]
pub struct Player {
    pub paused: bool,
    pub index: Option<usize>,
    pub next: usize,
    pub frame: u64, // whole score frames, not rendered device frames
    pub subframe: u64, // hundredths of a score frame, carried across blocks and speed changes
    pub tail_frames: u64, // release time stays in device frames
}

impl Player {
    pub fn start(&mut self, index: usize) {
        self.index = Some(index);
        self.next = 0;
        self.frame = 0;
        self.subframe = 0;
        self.tail_frames = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn header_lists_the_repository_manifest_in_order() {
        let entries=crate::repo_library::known_catalog(); let demos=demos();
        assert_eq!(demos.len(),26);
        assert!(demos.iter().map(|d|&d.title).eq(entries.iter().map(|e|&e.title)));
        assert!(demos.iter().all(|d|!d.events.is_empty() && d.seconds.is_finite() && d.seconds>0.0));
    }
    #[test]
    fn satie_ids_survive_flight_and_stale_source_still_plays() {
        let bytes=include_bytes!("../../assets/demos/04-satie-gymnopedie-1.mid");
        let tagged=parse_indexed_score(bytes,0.002,midi_velocity_to_hammer_speed,0xffff);
        let (events,score)=decode_score(bytes,0.002).unwrap();
        assert!(score.has_parts);
        for (id,want) in [(40,1),(42,2),(45,1)] {
            let e=tagged.iter().find(|e|e.attack.is_some_and(|(i,_)|i==id)).unwrap();
            assert_eq!(e.event.a,66); assert_eq!(score.hand_at(45,e.event.seconds),want);
        }
        let mut stale=bytes.to_vec(); stale.push(0);
        let (unassigned,score)=decode_score(&stale,0.002).unwrap();
        assert!(!score.has_parts && score.keys.iter().flatten().all(|n|n.hand==0));
        assert_eq!(unassigned.len(),events.len());
        for (a,b) in events.iter().zip(unassigned) {assert_eq!((a.seconds.to_bits(),a.kind,a.a,a.b),(b.seconds.to_bits(),b.kind,b.a,b.b));}
        assert!(!decode_score_channels(bytes,0.002,1).unwrap().1.has_parts);
    }
}
