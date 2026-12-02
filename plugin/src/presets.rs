//! Factory setups are complete instruments; applying one never inherits the preceding setup.
use piano_engine::GrandOptions;

pub const NAMES: &[&str] = &[
    "Recital Grand",
    "After Hours",
    "Studio Pair",
    "At the Bench",
    "Concert Hall",
    "Felt at Midnight",
    "Sunday Saloon",
    "Glasshouse",
];

pub fn setup(i:usize,grid:i32,volume:f32)->crate::setup::Setup {
    if i==4 { return serde_json::from_str(include_str!("../../assets/setups/concert-hall.json")).expect("valid factory Concert Hall"); }
    let o=instrument(i);
    crate::setup::Setup {values:piano_engine::params::PARAMS.iter().map(|p|(p.get)(&o)).collect(),grid,volume}
}

const CLOSE_UNISON_CENTS:f64=0.20;
pub(crate) fn recital()->GrandOptions {
    GrandOptions {unison_detune_cents:CLOSE_UNISON_CENTS,..GrandOptions::default()}
}
fn instrument(i:usize)->GrandOptions {
    let d = GrandOptions::default();
    match i {
        0 => recital(),
        1 => GrandOptions { // After Hours
            serial: 7.0,
            room_lx: 6.0,
            room_ly: 5.0,
            room_lz: 3.0,
            room_absorption: 0.35,
            piano_x: 1.5,
            piano_y: 1.3,
            listener_x: 3.4,
            listener_y: 2.5,
            lid_angle_deg: 22.0,
            hammer_hardness: 0.75,
            ear_spacing_m: 0.23,
            ..d
        },
        2 => GrandOptions { // Studio Pair
            serial: 21.0,
            wall_skew: 0.16,
            room_lx: 6.0,
            room_ly: 5.0,
            room_lz: 3.0,
            room_absorption: 0.49,
            piano_x: 1.5,
            piano_y: 1.5,
            listener_x: 2.45,
            listener_y: 2.6,
            ear_spacing_m: 0.55,
            lid_angle_deg: 49.0,
            unison_detune_cents: 0.38,
            ..d
        },
        3 => GrandOptions { // At the Bench
            unison_detune_cents: CLOSE_UNISON_CENTS,
            serial: 12.0,
            listener_x: 2.5,
            listener_y: 1.1,
            piano_x: 1.8,
            piano_y: 1.6,
            ear_spacing_m: 0.18,
            binaural_head: true,
            lid_angle_deg: 32.0,
            ..d
        },
        5 => GrandOptions { // Felt at Midnight
            serial: 16.0,
            lid_angle_deg: 9.0,
            hammer_hardness: 0.38,
            felt_damping: 1.65,
            string_loss: 1.23,
            room_absorption: 0.36,
            key_thump: 0.75,
            ..d
        },
        6 => GrandOptions { // Sunday Saloon
            serial: 47.0,
            unison_detune_cents: 3.7,
            irregularity: 1.7,
            hammer_hardness: 1.58,
            lid_angle_deg: 24.0,
            string_loss: 1.42,
            board_thickness_mm: 7.3,
            ..d
        },
        7 => GrandOptions { // Glasshouse
            serial: 82.0,
            ceiling_slope_deg: 6.0,
            lid_angle_deg: 57.0,
            room_lx: 13.0,
            room_ly: 9.0,
            room_lz: 6.0,
            room_absorption: 0.1,
            string_loss: 0.8,
            unison_detune_cents: 0.28,
            hammer_mass: 0.87,
            strike_position: 0.83,
            ..d
        },
        _ => d,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_preset_resets_all_prior_custom_settings_cleanly() {
        for i in 0..NAMES.len() {
            let mut from_clean = GrandOptions::default();
            let setup=setup(i,2,0.8);
            assert_eq!(setup.values.len(),piano_engine::params::PARAMS.len());
            for (p,v) in piano_engine::params::PARAMS.iter().zip(&setup.values){p.write(&mut from_clean,*v);}

            let mut from_dirty = GrandOptions::default();
            from_dirty.room_lx = 24.0;
            from_dirty.room_shape = 1.0;
            from_dirty.ceiling_slope_deg = -12.0;
            from_dirty.wall_splay = 0.25;
            from_dirty.wall_skew = -0.20;
            from_dirty.binaural_head = true;
            from_dirty.hammer_hardness = 3.8;
            from_dirty.unison_detune_cents = 4.5;
            from_dirty.board_thickness_mm = 11.5;
            from_dirty.rim_clamp = 0.15;
            for (p,v) in piano_engine::params::PARAMS.iter().zip(&setup.values){p.write(&mut from_dirty,*v);}
            assert_eq!(from_clean,setup.options().unwrap());

            assert_eq!(from_clean, from_dirty, "preset {i} ({}) leaked prior state", NAMES[i]);
        }
    }
}
