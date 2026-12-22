//! Time adding a big folder: biglist /path/to/folder
use spcdeck_engine::Engine;
use std::time::Instant;
fn main() {
    let dir = std::env::args().nth(1).unwrap();
    let mut e = Engine::new(false);
    let t = Instant::now();
    let n = e.add_path(std::path::Path::new(&dir));
    let listed = t.elapsed();
    e.play_index(0).unwrap();
    let playing = t.elapsed();
    while e.tags_pending > 0 && t.elapsed().as_secs() < 120 {
        e.tick();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let titled = e.playlist.items.iter().filter(|i| i.loaded).count();
    println!("{n} canciones · lista lista en {:.0} ms · sonando en {:.0} ms · todas las etiquetas en {:.2} s ({titled} leídas)",
        listed.as_secs_f64() * 1000.0, playing.as_secs_f64() * 1000.0, t.elapsed().as_secs_f64());
    println!("ejemplo: {} | {}", e.playlist.items[5000].title, e.playlist.items[5000].game);
}
