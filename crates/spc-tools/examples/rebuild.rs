//! Rebuild an SPC from its analyzed notes (no edits): `rebuild in.spc out.spc`
use spc_tools::arrange::{build_spc, Arrangement};
use spc_tools::{analyze, AnalysisOptions};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let spc = if a[1] == "demo" { spc_core::demo::demo_spc() } else { spc_core::SpcFile::parse(&std::fs::read(&a[1]).unwrap()).unwrap() };
    let an = analyze(&spc, &AnalysisOptions::default());
    let arr = Arrangement::from_analysis(&spc, &an);
    let out = build_spc(&spc, &arr).unwrap();
    std::fs::write(&a[2], out.to_bytes()).unwrap();
    println!("{} notas → {}", arr.notes.len(), a[2]);
}
