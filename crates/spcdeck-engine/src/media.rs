//! Desktop media controls over MPRIS (D-Bus): media keys, `playerctl`, the
//! Waybar/Polybar `mpris` modules and desktop widgets see what plays and can
//! control it.

use spcdeck_i18n::tr;
use crate::engine::Engine;
use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig, SeekDirection};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

/// What the app should do in response to a desktop request that the engine
/// cannot handle alone.
#[derive(Debug, PartialEq)]
pub enum MediaRequest {
    Raise,
    Quit,
}

pub struct MediaKeys {
    controls: MediaControls,
    rx: Receiver<MediaControlEvent>,
    shown_song: Option<String>,
    shown_state: Option<(bool, u64)>,
    last_push: Instant,
    shown_volume: f64,
    force: bool,
}

/// True when a D-Bus session bus can be reached.
fn session_bus_available() -> bool {
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some() {
        return true;
    }
    std::env::var_os("XDG_RUNTIME_DIR").map(|d| std::path::Path::new(&d).join("bus").exists()).unwrap_or(false)
}

/// Perceived volume level (what the volume slider shows, 0..1+) from the gain.
fn level_of(gain: f64) -> f64 {
    gain.max(0.0).cbrt()
}

impl MediaKeys {
    /// Register on the session bus as `org.mpris.MediaPlayer2.spcdeck.instance<pid>`
    /// (the MPRIS naming for players that can run more than once; `playerctl`
    /// lists it as `spcdeck`). `None` without a session bus.
    pub fn new() -> Option<MediaKeys> {
        if !session_bus_available() || std::env::var_os("SPCDECK_NO_MPRIS").is_some() {
            return None;
        }
        let name = format!("spcdeck.instance{}", std::process::id());
        let mut controls = MediaControls::new(PlatformConfig { display_name: tr("SPC Deck"), dbus_name: &name, hwnd: None }).ok()?;
        let (tx, rx) = channel();
        controls
            .attach(move |e| {
                let _ = tx.send(e);
            })
            .ok()?;
        Some(MediaKeys {
            controls,
            rx,
            shown_song: None,
            shown_state: None,
            last_push: Instant::now() - Duration::from_secs(10),
            shown_volume: -1.0,
            force: false,
        })
    }

    /// Apply pending desktop requests to the engine and publish its state.
    /// Call it from the app's loop (a few times per second is plenty).
    pub fn update(&mut self, engine: &mut Engine) -> Option<MediaRequest> {
        let mut request = None;
        while let Ok(e) = self.rx.try_recv() {
            let paused = engine.with_player(|p| p.paused || p.finished).unwrap_or(true);
            match e {
                MediaControlEvent::Play if paused => engine.toggle_pause(),
                MediaControlEvent::Pause if !paused => engine.toggle_pause(),
                MediaControlEvent::Toggle => engine.toggle_pause(),
                MediaControlEvent::Next => engine.next(),
                MediaControlEvent::Previous => engine.prev(),
                MediaControlEvent::Stop => engine.stop(),
                MediaControlEvent::Seek(d) => engine.seek_by_seconds(if d == SeekDirection::Forward { 5.0 } else { -5.0 }),
                MediaControlEvent::SeekBy(d, by) => {
                    let s = by.as_secs_f64();
                    engine.seek_by_seconds(if d == SeekDirection::Forward { s } else { -s });
                }
                MediaControlEvent::SetPosition(MediaPosition(p)) => engine.jump((p.as_secs_f64() * 32000.0) as u64),
                MediaControlEvent::SetVolume(v) => {
                    let level = v.clamp(0.0, 1.6);
                    engine.update_settings(|s| s.volume = (level * level * level).max(0.0));
                }
                MediaControlEvent::Raise => request = Some(MediaRequest::Raise),
                MediaControlEvent::Quit => request = Some(MediaRequest::Quit),
                _ => {}
            }
            // Publish the result once the player has applied it (next audio block).
            self.last_push = Instant::now() - Duration::from_millis(850);
            self.force = true;
        }
        self.publish(engine);
        request
    }

    fn publish(&mut self, engine: &Engine) {
        let Some(song) = engine.song.clone() else { return };
        let key = format!("{}|{}|{}", song.display_name, song.spc.tags.title, song.spc.tags.game);
        let total = engine.plan().and_then(|p| p.total());
        if self.shown_song.as_deref() != Some(key.as_str()) {
            let tags = &song.spc.tags;
            let title = if tags.title.is_empty() { song.display_name.as_str() } else { tags.title.as_str() };
            let _ = self.controls.set_metadata(MediaMetadata {
                title: Some(title),
                album: (!tags.game.is_empty()).then_some(tags.game.as_str()),
                artist: (!tags.artist.is_empty()).then_some(tags.artist.as_str()),
                cover_url: None,
                duration: total.map(|t| Duration::from_secs_f64(t as f64 / 32000.0)),
            });
            self.shown_song = Some(key);
            self.shown_state = None;
        }
        let vis = engine.vis();
        let playing = !(vis.paused || vis.finished);
        let pos = vis.song_pos;
        // Position is published as a snapshot: refresh it on changes and every second.
        let changed = match self.shown_state {
            Some((was_playing, at)) => was_playing != playing || (!playing && at != pos),
            None => true,
        };
        let due = self.last_push.elapsed() >= Duration::from_secs(1);
        if changed || (due && (playing || self.force)) {
            self.force = false;
            let progress = Some(MediaPosition(Duration::from_secs_f64(pos as f64 / 32000.0)));
            let _ = self.controls.set_playback(if vis.finished {
                MediaPlayback::Stopped
            } else if playing {
                MediaPlayback::Playing { progress }
            } else {
                MediaPlayback::Paused { progress }
            });
            self.shown_state = Some((playing, pos));
            self.last_push = Instant::now();
        }
        let level = level_of(engine.settings.volume);
        if (level - self.shown_volume).abs() > 0.005 {
            let _ = self.controls.set_volume(level);
            self.shown_volume = level;
        }
    }
}
