use spc_core::demo::*;
use spc_core::{Apu, DspEvent, Interpolation, SpcFile};

#[test]
fn demo_roundtrips_through_file_format() {
    let bytes = demo_spc_bytes();
    let spc = SpcFile::parse(&bytes).unwrap();
    assert_eq!(spc.tags.title, "Demo");
    assert_eq!(spc.tags.play_seconds, Some(25));
    assert_eq!(spc.tags.fade_ms, Some(5000));
    assert_eq!(spc.regs.pc, 0x0200);
    assert_eq!(spc.to_bytes()[..0x10200], bytes[..0x10200]);
}

#[test]
fn demo_keys_notes_on_schedule() {
    let spc = demo_spc();
    let mut apu = Apu::from_spc(&spc);
    apu.dsp.record_events = true;
    let mut peak = 0i32;
    for _ in 0..(32000 * 10) {
        let (l, r) = apu.run_sample();
        peak = peak.max((l as i32).abs()).max((r as i32).abs());
    }
    assert!(peak > 3000, "demo should be audible, peak {peak}");
    let melody: Vec<(u64, u16)> = apu
        .dsp
        .events
        .iter()
        .filter_map(|e| match *e {
            DspEvent::KeyOn { voice: 0, sample, pitch, .. } => Some((sample, pitch)),
            _ => None,
        })
        .collect();
    // First melody note after the 8-row intro.
    let first = melody[0].0 as i64;
    let expected = (DEMO_INTRO_ROWS as u64 * DEMO_SAMPLES_PER_ROW) as i64;
    assert!((first - expected).abs() < 200, "first melody key-on at {first}, expected ~{expected}");
    assert_eq!(melody[0].1, demo_pitch(DEMO_MELODY[0][0]));
    // Eighth notes: 2 rows apart.
    let gap = melody[1].0 - melody[0].0;
    assert!((gap as i64 - 2 * DEMO_SAMPLES_PER_ROW as i64).abs() < 40, "gap {gap}");
    assert_eq!(melody[3].1, demo_pitch(DEMO_MELODY[0][3]));
}

#[test]
fn all_interpolations_produce_sound() {
    for interp in Interpolation::ALL {
        let mut apu = Apu::from_spc(&demo_spc());
        apu.dsp.interpolation = interp;
        let mut energy = 0f64;
        for _ in 0..64000 {
            let (l, _) = apu.run_sample();
            energy += (l as f64).powi(2);
        }
        assert!(energy > 1e9, "{interp:?} energy {energy}");
    }
}

#[test]
fn muting_a_voice_removes_it_but_keeps_it_running() {
    let mut a = Apu::from_spc(&demo_spc());
    let mut b = Apu::from_spc(&demo_spc());
    b.dsp.mute_mask = 0xFF;
    let mut silent = true;
    for _ in 0..64000 {
        a.run_sample();
        let (l, r) = b.run_sample();
        if l != 0 || r != 0 {
            silent = false;
        }
    }
    assert!(silent);
    // Same CPU state: muting doesn't disturb the song.
    assert_eq!(a.cpu, b.cpu);
    assert!(b.dsp.voice_info(1).active);
}

#[test]
fn tempo_scales_song_speed_not_pitch() {
    let mut slow = Apu::from_spc(&demo_spc());
    slow.tempo = 0.5;
    slow.dsp.record_events = true;
    for _ in 0..(32000 * 4) {
        slow.run_sample();
    }
    let first = slow
        .dsp
        .events
        .iter()
        .find_map(|e| match *e {
            DspEvent::KeyOn { voice: 0, sample, pitch, .. } => Some((sample, pitch)),
            _ => None,
        })
        .unwrap();
    let expected = 2 * DEMO_INTRO_ROWS as u64 * DEMO_SAMPLES_PER_ROW;
    assert!((first.0 as i64 - expected as i64).abs() < 400, "{} vs {}", first.0, expected);
    assert_eq!(first.1, demo_pitch(DEMO_MELODY[0][0]));
}
