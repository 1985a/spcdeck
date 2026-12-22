//! Time the startup path (session restore) with a saved position of `secs`.
use spcdeck_engine::Engine;
use std::time::Instant;
fn main() {
    let secs: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(780);
    let tmp = std::env::temp_dir().join("spcdeck_startup");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    std::env::set_var("XDG_STATE_HOME", tmp.join("state"));
    std::env::set_var("XDG_CACHE_HOME", tmp.join("cache"));
    let song = tmp.join("demo.spc");
    std::fs::write(&song, spcdeck_engine::spc_core::demo::demo_spc_bytes()).unwrap();
    let mut e = Engine::new(false);
    e.session_enabled = true;
    e.playlist.add_path(&song);
    e.play_index(0).unwrap();
    while e.analyzing { e.tick(); std::thread::sleep(std::time::Duration::from_millis(5)); }
    e.with_player(|p| p.seek(secs * 32000));
    e.save_session();
    for run in 0..2 {
        let t = Instant::now();
        let mut e2 = Engine::new(false);
        e2.restore_session();
        let a = t.elapsed();
        e2.tick();
        let first = t.elapsed();
        while e2.seeking { e2.tick(); std::thread::sleep(std::time::Duration::from_millis(2)); }
        println!("arranque {run}: restaurar {:.0} ms, ventana lista {:.0} ms, posición recuperada {:.0} ms ({})", a.as_secs_f64() * 1000.0, first.as_secs_f64() * 1000.0, t.elapsed().as_secs_f64() * 1000.0, spcdeck_engine::format_time(e2.vis().song_pos.max(e2.with_player(|p| p.song_pos()).unwrap())));
        if run == 0 { let _ = std::fs::remove_dir_all(tmp.join("cache")); }
    }
}
