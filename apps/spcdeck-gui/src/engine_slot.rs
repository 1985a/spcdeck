//! Keeps the engine running when the window is not drawn.
//!
//! The window only gets frames while the compositor shows it: on another
//! workspace, minimised or in the scratchpad there are none, and the engine's
//! housekeeping (going to the next song, the desktop media controls) would stop.
//! So the engine lives behind a lock: the interface holds it while it draws a
//! frame and lets go in between; a helper thread ticks it whenever no frame
//! has done so for a moment.

use parking_lot::{ArcMutexGuard, Mutex, RawMutex};
use spcdeck_engine::Engine;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Weak};
use std::time::Duration;

#[cfg(feature = "mpris")]
pub type SharedMedia = Arc<Mutex<Option<spcdeck_engine::media::MediaKeys>>>;

pub struct EngineSlot {
    shared: Arc<Mutex<Engine>>,
    guard: Option<ArcMutexGuard<RawMutex, Engine>>,
}

impl EngineSlot {
    /// Starts held (by the interface).
    pub fn new(engine: Engine) -> Self {
        let shared = Arc::new(Mutex::new(engine));
        let guard = Some(shared.lock_arc());
        EngineSlot { shared, guard }
    }

    /// Take the engine for a frame (waits if the helper is using it).
    pub fn acquire(&mut self) {
        if self.guard.is_none() {
            self.guard = Some(self.shared.lock_arc());
        }
    }

    /// Let the helper use it until the next frame.
    pub fn release(&mut self) {
        self.guard = None;
    }

    /// Start the helper thread. It stops by itself when the app goes away.
    pub fn start_helper(&self, #[cfg(feature = "mpris")] media: SharedMedia) {
        let weak: Weak<Mutex<Engine>> = Arc::downgrade(&self.shared);
        std::thread::Builder::new()
            .name("spcdeck-fondo".into())
            .spawn(move || loop {
                std::thread::sleep(Duration::from_millis(100));
                let Some(shared) = weak.upgrade() else { return };
                let Some(mut e) = shared.try_lock_for(Duration::from_millis(20)) else { continue };
                // Frames are ticking it: nothing to do.
                if e.since_tick() < Duration::from_millis(300) {
                    continue;
                }
                e.tick();
                #[cfg(feature = "mpris")]
                if let Some(m) = media.lock().as_mut() {
                    // Raise/quit need the window; they wait for the next frame.
                    let _ = m.update(&mut e);
                }
            })
            .expect("helper thread");
    }
}

impl Deref for EngineSlot {
    type Target = Engine;
    fn deref(&self) -> &Engine {
        self.guard.as_deref().expect("engine used outside a frame")
    }
}

impl DerefMut for EngineSlot {
    fn deref_mut(&mut self) -> &mut Engine {
        self.guard.as_deref_mut().expect("engine used outside a frame")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spcdeck_engine::spc_core::demo::demo_spc_bytes;
    use spcdeck_engine::LoopMode;
    use std::time::Instant;

    /// No frames at all (window hidden): the helper still moves on to the next song.
    #[test]
    fn next_song_without_frames() {
        let mut e = Engine::new(false);
        e.playlist.add_memory("uno", demo_spc_bytes());
        e.playlist.add_memory("dos", demo_spc_bytes());
        e.settings.loop_mode = LoopMode::Count(1);
        e.settings.fade_seconds = Some(0.5);
        e.play_index(0).unwrap();
        // Close to the end of the first song.
        let t0 = Instant::now();
        while e.analyzing && t0.elapsed() < Duration::from_secs(20) {
            e.tick();
            std::thread::sleep(Duration::from_millis(10));
        }
        let end = e.plan().and_then(|p| p.total()).unwrap();
        e.seek_to(end.saturating_sub(32000));
        let mut slot = EngineSlot::new(e);
        slot.start_helper(
            #[cfg(feature = "mpris")]
            Arc::new(Mutex::new(None)),
        );
        slot.release();
        std::thread::sleep(Duration::from_millis(3500));
        slot.acquire();
        assert_eq!(slot.playlist.current, Some(1), "should be on the second song");
    }
}
