//! Print the first notes of a voice: notes_dump file.spc voice count
use spc_tools::{analyze, AnalysisOptions};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let spc = if a[1] == "demo" { spc_core::demo::demo_spc() } else { spc_core::SpcFile::parse(&std::fs::read(&a[1]).unwrap()).unwrap() };
    let v: u8 = a[2].parse().unwrap();
    let n: usize = a[3].parse().unwrap();
    let an = analyze(&spc, &AnalysisOptions::default());
    for x in an.notes.iter().filter(|x| x.voice == v).take(n) {
        println!("{:>7} {:>7} nota {:>3} pitch {:04X} keyed {}", x.start, x.end, an.note_number(x), x.pitch, x.keyed);
    }
}
