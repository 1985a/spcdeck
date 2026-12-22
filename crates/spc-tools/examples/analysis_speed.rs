//! How long a full 8-minute analysis takes (worst case: no loop found).
//! cargo run --release -p spc-tools --example analysis_speed
use spc_tools::{analyze, AnalysisOptions};

fn main() {
    let spc = spc_core::demo::demo_spc();
    let opts = AnalysisOptions { max_seconds: 480.0, stop_when_loop_found: false };
    let t = std::time::Instant::now();
    let a = analyze(&spc, &opts);
    let s = t.elapsed().as_secs_f64();
    let song = a.analyzed as f64 / 32000.0;
    println!("{song:.0} s de canción analizados en {s:.2} s ({:.0}× tiempo real), {} notas", song / s, a.notes.len());
}
