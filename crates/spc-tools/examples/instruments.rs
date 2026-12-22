//! Print the measured traits and instrument guess of every sample of an SPC.
use spc_core::{brr::decode_sample, Apu, SpcFile};
use spc_tools::analysis::{analyze, AnalysisOptions};
use spc_tools::instrument::{classify, traits};

fn main() {
    for path in std::env::args().skip(1) {
        let spc = SpcFile::parse(&std::fs::read(&path).unwrap()).unwrap();
        let a = analyze(&spc, &AnalysisOptions::default());
        let apu = Apu::from_spc(&spc);
        println!("{path}");
        for (srcn, s) in &a.samples {
            let (st, lp) = apu.dsp.sample_addresses(&apu.ram, *srcn);
            let dec = decode_sample(&apu.ram, st, lp, 4096);
            let notes: Vec<_> = a.notes.iter().filter(|n| n.srcn == *srcn && n.end > n.start).collect();
            let t = traits(&dec, s.base_hz, &notes, &|n| a.midi_note(n.srcn, n.pitch));
            let g = classify(&t, !s.percussive, false);
            let n0 = notes.first().map(|n| format!("adsr {:02X} {:02X} gain {:02X}", n.adsr1, n.adsr2, n.gain)).unwrap_or_default();
            println!(
                "  {srcn:02X} {:<22} note {:5.1} atk {:6.0}ms sus {:5} bright {:4.2} odd/even {:5.2} fund {:4.2} loop {:5} zcr {:6.0} len {:5.0}ms  {n0}",
                g.label(), t.median_note.unwrap_or(f64::NAN), t.attack_ms, t.sustains, t.brightness, t.odd_even, t.fundamental, t.loop_len, t.zcr_hz, t.note_ms
            );
        }
    }
}
