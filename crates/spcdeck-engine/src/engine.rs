//! High-level controller shared by the terminal and graphical interfaces.

use spcdeck_i18n::{tr, trf};
use crate::cache;
use crate::live::LiveNotes;
use crate::player::{PlaybackPlan, PlaybackSettings, Player, Song, VisState};
use crate::playlist::{load_source, source_bytes, Item, Playlist, Source};
use crate::session::Session;
use crate::tagloader::TagLoader;
use spc_core::{SpcFile, Tags};
use spc_tools::{analyze, analyze_with_progress, Analysis, AnalysisOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub type SharedPlayer = Arc<parking_lot::Mutex<Option<Player>>>;
pub type SharedVis = Arc<Mutex<VisState>>;

pub struct Engine {
    pub player: SharedPlayer,
    pub vis: SharedVis,
    #[cfg(feature = "audio")]
    audio: Option<crate::audio::AudioOutput>,
    pub audio_error: Option<String>,
    pub output_rate: u32,
    pub playlist: Playlist,
    /// Settings carried from song to song.
    pub settings: PlaybackSettings,
    pub song: Option<Arc<Song>>,
    pub analysis: Option<Arc<Analysis>>,
    /// Notes around the playing position (from the live look-ahead); what the
    /// piano roll and the learning view draw.
    pub timeline: Option<Arc<Analysis>>,
    live: LiveNotes,
    tags: TagLoader,
    /// List entries whose tags are still being read.
    pub tags_pending: usize,
    pub analyzing: bool,
    analysis_rx: Option<Receiver<(u64, Analysis)>>,
    /// A player being positioned in the background (song id, result).
    seek_rx: Option<(u64, Receiver<Player>)>,
    pub seeking: bool,
    seek_epoch: Arc<AtomicU64>,
    seek_target: u64,
    preview_seeking: bool,
    song_id: u64,
    /// Shared with analysis threads so a stale one stops when the song changes.
    current_id: Arc<AtomicU64>,
    prefetching: Arc<AtomicBool>,
    song_key: u64,
    last_pump: Instant,
    /// Save the playlist and position between runs.
    pub session_enabled: bool,
    last_session_save: Instant,
    last_tick: Instant,
    pub status: String,
}

impl Engine {
    /// `with_audio = false` runs silently (visuals still advance in real time).
    pub fn new(with_audio: bool) -> Self {
        let player: SharedPlayer = Arc::new(parking_lot::Mutex::new(None));
        let vis: SharedVis = Arc::new(Mutex::new(VisState::default()));
        let mut e = Engine {
            player: player.clone(),
            vis: vis.clone(),
            #[cfg(feature = "audio")]
            audio: None,
            audio_error: None,
            output_rate: 48000,
            playlist: Playlist::new(),
            settings: PlaybackSettings::default(),
            song: None,
            analysis: None,
            timeline: None,
            live: LiveNotes::new(),
            tags: TagLoader::new(),
            tags_pending: 0,
            analyzing: false,
            analysis_rx: None,
            seek_rx: None,
            seeking: false,
            seek_epoch: Arc::new(AtomicU64::new(0)),
            seek_target: 0,
            preview_seeking: false,
            song_id: 0,
            current_id: Arc::new(AtomicU64::new(0)),
            prefetching: Arc::new(AtomicBool::new(false)),
            song_key: 0,
            last_pump: Instant::now(),
            session_enabled: false,
            last_session_save: Instant::now(),
            last_tick: Instant::now(),
            status: String::new(),
        };
        if with_audio {
            #[cfg(feature = "audio")]
            match crate::audio::AudioOutput::open(player, vis) {
                Ok(out) => {
                    e.output_rate = out.sample_rate;
                    e.status = trf!("Audio: {} · {} Hz", out.device_name, out.sample_rate);
                    e.audio = Some(out);
                }
                Err(err) => e.audio_error = Some(err),
            }
            #[cfg(not(feature = "audio"))]
            {
                e.audio_error = Some(tr("compilado sin soporte de audio").into());
            }
        } else {
            e.status = tr("Sin audio (modo silencioso)").into();
        }
        e
    }

    #[cfg(feature = "audio")]
    pub fn choose_audio(&mut self, device: &str, buffer: u32) -> Result<(), String> {
        let audio = crate::audio::AudioOutput::prepare(self.player.clone(), self.vis.clone(), device, buffer)?;
        self.output_rate = audio.sample_rate;
        self.status = trf!("{} · {} Hz", audio.device_name, audio.sample_rate);
        drop(self.audio.take());
        audio.activate();
        self.audio = Some(audio);
        self.audio_error = None;
        Ok(())
    }
    #[cfg(feature = "audio")]
    pub fn audio_description(&self) -> Option<String> {
        self.audio.as_ref().map(|a| a.description())
    }
    pub fn has_audio(&self) -> bool {
        #[cfg(feature = "audio")]
        {
            self.audio.is_some()
        }
        #[cfg(not(feature = "audio"))]
        {
            false
        }
    }

    pub fn with_player<R>(&self, f: impl FnOnce(&mut Player) -> R) -> Option<R> {
        let mut g = self.player.lock();
        g.as_mut().map(f)
    }

    /// Play a short sound over whatever is playing (or paused). False when
    /// nothing is loaded, so there is no audio stream to play it on.
    pub fn audition(&self, pcm: Vec<i16>) -> bool {
        self.with_player(|p| p.audition(pcm)).is_some()
    }

    /// Add files, folders or .zip archives; returns how many songs. Instant:
    /// tags are read in the background.
    pub fn add_path(&mut self, path: &Path) -> usize {
        let before = self.playlist.items.len();
        let n = self.playlist.add_path(path);
        self.queue_tags(before);
        n
    }

    /// Hand the entries from `from` on that still need tags to the loader.
    fn queue_tags(&mut self, from: usize) {
        let entries: Vec<(usize, Source)> =
            self.playlist.items[from..].iter().enumerate().filter(|(_, it)| !it.loaded).map(|(i, it)| (from + i, it.source.clone())).collect();
        self.tags_pending += entries.len();
        self.tags.add(self.playlist.generation(), entries);
    }

    /// The rows on screen: read their tags before the rest.
    pub fn request_tags(&self, rows: std::ops::Range<usize>) {
        let end = rows.end.min(self.playlist.items.len());
        let want: Vec<usize> = (rows.start.min(end)..end).filter(|&i| !self.playlist.items[i].loaded).collect();
        self.tags.prioritize(self.playlist.generation(), want);
    }

    /// Specific rows on screen (e.g. search results): read their tags first.
    pub fn request_tag_rows(&self, rows: Vec<usize>) {
        let want: Vec<usize> = rows.into_iter().filter(|&i| self.playlist.items.get(i).map(|it| !it.loaded).unwrap_or(false)).collect();
        self.tags.prioritize(self.playlist.generation(), want);
    }

    /// Empty the list (playback of the current song continues).
    pub fn clear_playlist(&mut self) {
        self.playlist.clear();
        self.tags_pending = 0;
        self.save_session();
    }

    pub fn play_index(&mut self, idx: usize) -> Result<(), String> {
        let song = Arc::new(self.playlist.load(idx)?);
        if let Some(it) = self.playlist.items.get_mut(idx) {
            if !it.loaded {
                let spc = &song.spc;
                let name = it.title.clone();
                *it = Item::from_song(it.source.clone(), spc, &name);
            }
        }
        self.playlist.current = Some(idx);
        self.start_song(song);
        Ok(())
    }

    /// Per-load identity and stable playback fingerprint, independent of tags.
    pub fn practice_identity(&self) -> (u64, u64) {
        (self.song_id, self.song_key)
    }

    pub fn start_song(&mut self, song: Arc<Song>) {
        self.start_song_with_pause(song, false);
    }
    fn start_song_with_pause(&mut self, song: Arc<Song>, paused: bool) {
        self.cancel_seek();
        self.settings.ab = None;
        let mut player = Player::new(song.clone(), self.settings.clone());
        player.paused = paused;
        // Drop cached snapshots outside the audio lock.
        let previous = self.player.lock().replace(player);
        drop(previous);
        self.song = Some(song.clone());
        self.analysis = None;
        self.timeline = None;
        self.seek_rx = None;
        self.seeking = false;
        self.live.clear();
        self.song_id += 1;
        let id = self.song_id;
        self.current_id.store(id, Ordering::SeqCst);
        self.status = trf!("Reproduciendo: {}", song.title());
        self.song_key = cache::song_key(&song.spc);
        // Already analyzed before: instant.
        if let Some(a) = cache::load(self.song_key) {
            let a = Arc::new(a);
            self.analysis = Some(a.clone());
            self.with_player(|p| p.set_analysis(a));
            self.analyzing = false;
            self.analysis_rx = None;
            self.prefetch_next();
            return;
        }
        self.analyzing = true;
        let (tx, rx) = channel();
        self.analysis_rx = Some(rx);
        let spc = song.spc.clone();
        let current = self.current_id.clone();
        let key = self.song_key;
        std::thread::spawn(move || {
            let txp = tx.clone();
            let a = analyze_with_progress(&spc, &AnalysisOptions::default(), &mut |partial| {
                if current.load(Ordering::SeqCst) != id {
                    return false; // the user moved on
                }
                let _ = txp.send((id, partial.clone()));
                true
            });
            if a.complete {
                cache::store(key, &a);
            }
            let _ = tx.send((id, a));
        });
    }

    /// Analyze the song that will play next in the background, so it starts
    /// with its notes and loop already known.
    fn prefetch_next(&mut self) {
        let Some(idx) = self.playlist.peek_next() else { return };
        if Some(idx) == self.playlist.current {
            return;
        }
        let Some(item) = self.playlist.items.get(idx) else { return };
        if self.prefetching.swap(true, Ordering::SeqCst) {
            return;
        }
        let source = item.source.clone();
        let flag = self.prefetching.clone();
        std::thread::spawn(move || {
            if let Ok(song) = load_source(&source) {
                let key = cache::song_key(&song.spc);
                if !cache::exists(key) {
                    let a = analyze(&song.spc, &AnalysisOptions::default());
                    cache::store(key, &a);
                }
            }
            flag.store(false, Ordering::SeqCst);
        });
    }

    /// Where "Guardar" would write the current song, if it can be overwritten.
    pub fn current_file(&self) -> Option<PathBuf> {
        let i = self.playlist.current?;
        match &self.playlist.items.get(i)?.source {
            Source::File(p) => Some(p.clone()),
            _ => None,
        }
    }

    /// Write new tags for the current song, to its own file (`dest = None`) or to
    /// a new file. Playback continues; the list shows the new names.
    pub fn save_tags(&mut self, tags: &Tags, dest: Option<&Path>) -> Result<PathBuf, String> {
        let idx = self.playlist.current.ok_or(tr("no hay canción"))?;
        let source = self.playlist.items[idx].source.clone();
        let original = source_bytes(&source)?;
        let data = SpcFile::rewrite_tags(&original, tags).map_err(|e| e.to_string())?;
        let target = match (dest, &source) {
            (Some(d), _) => d.to_path_buf(),
            (None, Source::File(p)) => p.clone(),
            (None, _) => return Err(tr("esta canción está dentro de un .zip o en memoria: usa «Guardar como»").into()),
        };
        let tmp = target.with_extension("spc.tmp");
        std::fs::write(&tmp, &data).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &target).map_err(|e| format!("{}: {e}", target.display()))?;
        let mut spc = SpcFile::parse(&data).map_err(|e| e.to_string())?;
        if dest.is_none() {
            spc.script = self.song.as_ref().and_then(|s| s.spc.script.clone());
        }
        let new_source = if dest.is_some() { Source::File(target.clone()) } else { source };
        let stem = target.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        self.playlist.items[idx] = Item::from_song(new_source, &spc, &stem);
        if let Some(old) = &self.song {
            let song = Arc::new(Song { path: Some(target.clone()), display_name: old.display_name.clone(), spc });
            self.song = Some(song.clone());
            self.with_player(|p| p.song = song);
        }
        self.save_session();
        Ok(target)
    }

    /// Files changed on disk by someone else (tag repair, undo): refresh their
    /// rows and, if one is playing, its tags.
    pub fn files_changed(&mut self, paths: &[PathBuf]) {
        let current = self.playlist.current;
        let mut playing = None;
        for (i, item) in self.playlist.items.iter_mut().enumerate() {
            let Source::File(p) = &item.source else { continue };
            if !paths.contains(p) {
                continue;
            }
            let Ok(spc) = std::fs::read(p).map_err(|e| e.to_string()).and_then(|d| SpcFile::parse(&d).map_err(|e| e.to_string())) else { continue };
            let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            *item = Item::from_song(item.source.clone(), &spc, &stem);
            if Some(i) == current {
                playing = Some(spc);
            }
        }
        if let (Some(mut spc), Some(old)) = (playing, self.song.clone()) {
            spc.script = old.spc.script.clone();
            let song = Arc::new(Song { path: old.path.clone(), display_name: old.display_name.clone(), spc });
            self.song = Some(song.clone());
            self.with_player(|pl| pl.song = song);
        }
        self.save_session();
    }

    /// The playing song from this point on, as a new SPC (cuts the intro off).
    pub fn snapshot_here(&self) -> Option<SpcFile> {
        if self.song.as_ref()?.spc.sequence.is_some() {
            return None;
        }
        self.with_player(|p| {
            let pos = p.song_pos();
            let mut tags = p.song.spc.tags.clone();
            let gone = (pos / 32000) as u32;
            tags.play_seconds = tags.play_seconds.map(|s| s.saturating_sub(gone).max(1));
            tags.intro_ticks = None;
            tags.loop_ticks = None;
            tags.end_ticks = None;
            tags.loop_count = None;
            p.apu_mut().to_spc(tags)
        })
    }

    /// Play a song that isn't in the list (edited versions), from `pos`.
    pub fn play_unlisted(&mut self, song: Arc<Song>, pos: u64) {
        self.load_unlisted(song, pos, false);
    }
    pub fn load_unlisted(&mut self, song: Arc<Song>, pos: u64, paused: bool) {
        self.playlist.current = None;
        self.start_song_with_pause(song, paused || pos > 0);
        if pos > 0 {
            self.seek_background(pos, paused);
            self.preview_seeking = !paused;
        }
    }

    /// Exporting does not change playback or the target of tag edits.
    pub fn add_export(&mut self, path: &Path) {
        if !self.playlist.items.iter().any(|i| matches!(&i.source,Source::File(p) if p==path)) {
            self.add_path(path);
        }
        self.save_session();
    }

    /// Keep the live look-ahead in step with playback.
    pub fn update_timeline(&mut self) {
        let needs = |live: &LiveNotes, pos: u64| live.needs_reset(pos);
        let snap = {
            let live = &self.live;
            self.with_player(|p| {
                let pos = p.song_pos();
                (pos, if needs(live, pos) { Some(p.apu().clone()) } else { None })
            })
        };
        let Some((pos, copy)) = snap else { return };
        if let Some(apu) = copy {
            self.live.reset(&apu, pos);
        }
        // Right after a reset fill the next few seconds at once; afterwards a
        // small slice per frame keeps 30 s ready.
        let budget = if self.live.horizon() < pos + 32000 * 4 { Duration::from_millis(40) } else { Duration::from_millis(3) };
        self.live.advance(pos, budget);
        self.timeline = Some(self.live.timeline(self.analysis.as_deref()));
    }

    /// Store the user's tuning corrections with the cached analysis.
    fn store_analysis(&self) {
        if let Some(a) = &self.analysis {
            cache::store(self.song_key, a);
        }
    }

    /// Restore the playlist and position from the last run. Returns false if there was none.
    pub fn restore_session(&mut self) -> bool {
        self.session_enabled = true;
        let Some(s) = Session::load() else { return false };
        if s.items.is_empty() {
            return false;
        }
        self.playlist.add_items(s.items);
        self.queue_tags(0);
        let idx = s.current.unwrap_or(0).min(self.playlist.items.len() - 1);
        if self.play_index(idx).is_err() {
            return false;
        }
        let pos = s.position;
        self.with_player(|p| p.paused = true);
        if pos > 0 {
            // Never make the window wait: far positions are reached in the background.
            self.seek_background(pos, true);
        }
        true
    }

    /// Position a copy of the current song at `target` on another thread and
    /// swap it in when ready; playback (or the paused screen) carries on meanwhile.
    fn cancel_seek(&mut self) {
        self.preview_seeking = false;
        self.seek_epoch.fetch_add(1, Ordering::Relaxed);
        self.seek_rx = None;
        self.seeking = false;
    }
    pub fn jump(&mut self, target: u64) {
        let paused = self.with_player(|p| p.paused).unwrap_or(false);
        self.seek_background(target, paused);
    }
    pub fn seek_background(&mut self, target: u64, paused: bool) {
        let Some(song) = self.song.clone() else { return };
        let settings = self.settings.clone();
        let analysis = self.analysis.clone().filter(|a| a.complete);
        let id = self.song_id;
        let key = self.song_key;
        let (tx, rx) = channel();
        self.cancel_seek();
        let epoch = self.seek_epoch.clone();
        let request = epoch.load(Ordering::Relaxed);
        self.seek_target = target;
        self.seek_rx = Some((id, rx));
        self.seeking = true;
        std::thread::spawn(move || {
            // Knowing the loop lets the seek jump to the first pass instead of
            // emulating every minute; finding it is quick for looping songs.
            let valid = || epoch.load(Ordering::Relaxed) == request;
            std::thread::sleep(Duration::from_millis(35));
            if !valid() {
                return;
            }
            let mut p = Player::new(song.clone(), settings);
            if let Some(a) = analysis {
                p.set_analysis(a);
            } else if target > 32000 * 120 {
                let a = analyze_with_progress(&song.spc, &AnalysisOptions::default(), &mut |_| valid());
                if !a.complete || !valid() {
                    return;
                }
                cache::store(key, &a);
                p.set_analysis(Arc::new(a));
            }
            p.seek_while(target, valid);
            p.paused = paused;
            let _ = tx.send(p);
        });
    }

    pub fn save_session(&mut self) {
        if !self.session_enabled {
            return;
        }
        let pos = self.with_player(|p| p.song_pos()).unwrap_or(0);
        Session::save(&self.playlist.items, self.playlist.current, pos);
        self.last_session_save = Instant::now();
    }

    /// Call regularly from the UI loop: picks up analysis results, advances the
    /// playlist, and drives visuals when there is no audio device.
    /// Time since [`tick`](Self::tick) last ran.
    pub fn since_tick(&self) -> Duration {
        self.last_tick.elapsed()
    }

    /// Housekeeping: background results, the next song when one ends, the
    /// silent clock, saving the session. Call it often (every frame, or at
    /// least a few times per second even when nothing is drawn).
    pub fn tick(&mut self) {
        self.last_tick = Instant::now();
        if let Some((id, rx)) = &self.seek_rx {
            if let Ok(mut p) = rx.try_recv() {
                if *id == self.song_id {
                    match self.analysis.clone().filter(|a| a.complete) {
                        Some(a) => p.set_analysis(a),
                        None => {
                            // The seek thread finished the analysis first: use it.
                            if let Some(a) = p.analysis().cloned() {
                                self.analysis = Some(a);
                                self.analyzing = false;
                                self.analysis_rx = None;
                            }
                        }
                    }
                    let settings = self.settings.clone();
                    p.settings = settings;
                    p.apply_settings();
                    let previous = {
                        let mut g = self.player.lock();
                        if !self.preview_seeking {
                            p.paused = g.as_ref().map_or(p.paused, |old| old.paused);
                        }
                        g.replace(p)
                    };
                    self.preview_seeking = false;
                    drop(previous);
                }
                self.seek_rx = None;
                self.seeking = false;
            }
        }
        // Take the newest analysis message (partial ones keep coming while it runs).
        let mut newest = None;
        if let Some(rx) = &self.analysis_rx {
            while let Ok(m) = rx.try_recv() {
                newest = Some(m);
            }
        }
        if let Some((id, a)) = newest {
            if id == self.song_id {
                let complete = a.complete;
                let a = Arc::new(a);
                self.analysis = Some(a.clone());
                self.with_player(|p| p.set_analysis(a));
                if complete {
                    self.analyzing = false;
                    self.analysis_rx = None;
                    self.prefetch_next();
                }
            }
        }
        self.update_timeline();
        // Tags read in the background.
        let generation = self.playlist.generation();
        for (g, i, meta) in self.tags.results(4000) {
            if g != generation {
                continue;
            }
            self.tags_pending = self.tags_pending.saturating_sub(1);
            if let Some(it) = self.playlist.items.get_mut(i) {
                if it.loaded {
                    continue;
                }
                match meta {
                    Ok(m) => it.apply_meta(m),
                    Err(_) => {
                        it.title = trf!("[no es SPC] {}", it.title);
                        it.loaded = true;
                    }
                }
            }
        }
        if self.session_enabled && self.last_session_save.elapsed() > Duration::from_secs(30) {
            self.save_session();
        }
        if !self.has_audio() {
            let now = Instant::now();
            let dt = now.duration_since(self.last_pump).as_secs_f64().min(0.25);
            self.last_pump = now;
            let frames = (dt * self.output_rate as f64) as usize;
            if frames > 0 {
                let rate = self.output_rate;
                let cap = self.with_player(|p| {
                    let mut buf = vec![0f32; frames * 2];
                    p.render(&mut buf, rate);
                    p.capture()
                });
                if let (Some(v), Ok(mut g)) = (cap, self.vis.lock()) {
                    *g = v;
                }
            }
        }
        let finished = self.with_player(|p| p.finished).unwrap_or(false);
        if finished && !self.seeking {
            match self.playlist.current.and_then(|_| self.playlist.next_after_finish()) {
                Some(i) => {
                    if let Err(e) = self.play_index(i) {
                        self.status = e;
                    }
                }
                None => {
                    self.with_player(|p| p.paused = true);
                }
            }
        }
    }

    pub fn vis(&self) -> VisState {
        self.vis.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn plan(&self) -> Option<PlaybackPlan> {
        self.with_player(|p| p.plan())
    }

    /// Change settings for the current song and the following ones.
    pub fn update_settings(&mut self, f: impl FnOnce(&mut PlaybackSettings)) {
        f(&mut self.settings);
        let s = self.settings.clone();
        self.with_player(|p| {
            p.settings = s;
            p.apply_settings();
        });
    }

    /// Correct the base pitch of one sample by `semitones` (for drivers whose
    /// samples are tuned differently than the detector guessed).
    pub fn set_tuning_offset(&mut self, srcn: u8, semitones: f64) {
        if let Some(a) = &self.analysis {
            let mut copy = (**a).clone();
            if semitones == 0.0 {
                copy.tuning_offsets.remove(&srcn);
            } else {
                copy.tuning_offsets.insert(srcn, semitones);
            }
            let a = Arc::new(copy);
            self.analysis = Some(a.clone());
            self.with_player(|p| p.set_analysis(a));
            self.store_analysis();
            self.live.touch();
        }
    }

    pub fn toggle_pause(&mut self) {
        if self.preview_seeking {
            self.preview_seeking = false;
            return;
        }
        if self.with_player(|p| p.finished).unwrap_or(false) {
            self.with_player(|p| {
                p.restart();
                p.paused = false;
            });
            return;
        }
        self.with_player(|p| p.paused = !p.paused);
    }

    pub fn seek_to(&mut self, pos: u64) {
        self.cancel_seek();
        self.with_player(|p| p.seek(pos));
    }

    pub fn seek_by_seconds(&mut self, secs: f64) {
        let cur = if self.seeking { self.seek_target } else { self.with_player(|p| p.song_pos()).unwrap_or(0) };
        self.jump((cur as f64 + secs * 32000.).max(0.) as u64);
    }

    pub fn next(&mut self) {
        if let Some(i) = self.playlist.next() {
            if let Err(e) = self.play_index(i) {
                self.status = e;
            }
        }
    }

    pub fn prev(&mut self) {
        // Like most players: restart unless we're at the very beginning.
        let pos = self.with_player(|p| p.song_pos()).unwrap_or(0);
        if pos > 32000 * 3 {
            self.with_player(|p| p.restart());
            return;
        }
        if let Some(i) = self.playlist.prev() {
            if let Err(e) = self.play_index(i) {
                self.status = e;
            }
        }
    }

    pub fn stop(&mut self) {
        self.cancel_seek();
        self.with_player(|p| {
            p.restart();
            p.paused = true;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The demo changed so each pass of its loop is half a second of melody and
    /// then 7.5 s of silence: the analysis takes the silence for the song's end.
    fn gap_song() -> Arc<Song> {
        let mut spc = spc_core::demo::demo_spc();
        for row in 0..72usize {
            let at = 0x0800 + row * 8;
            if !(8..12).contains(&row) {
                spc.ram[at + 7] = 0; // no key-on
                spc.ram[at + 6] = 0xFF; // key-off everything
            }
        }
        Arc::new(Song { path: None, display_name: "gap".into(), spc })
    }

    #[test]
    #[cfg(feature = "audio")]
    #[ignore = "Requires a configured audio endpoint"]
    fn switch_outputs_and_return_to_auto() {
        let mut engine = Engine::new(false);
        let devices = crate::audio::devices();
        let second = devices.iter().find(|s| s.contains("Secundaria")).expect("ALSA test endpoint");
        for (name, n) in [("", 64), (second.as_str(), 128), ("", 0)] {
            engine.choose_audio(name, n).unwrap();
            let out = engine.audio.as_ref().unwrap();
            let start = Instant::now();
            while out.observed_frames() == 0 && start.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(out.observed_frames() > 0);
            eprintln!("Audio solicitado {n} · {}", out.description());
        }
        let name = engine.audio.as_ref().unwrap().device_name.clone();
        assert!(engine.choose_audio("missing-spcdeck-device-123456789", 64).is_err());
        assert_eq!(engine.audio.as_ref().unwrap().device_name, name);
    }

    #[test]
    fn preview_seeks_resume_unless_paused() {
        let mut e = Engine::new(false);
        for pause in [false, true] {
            e.play_unlisted(gap_song(), 32000);
            assert!(e.with_player(|p| p.paused).unwrap());
            if pause {
                e.toggle_pause();
            }
            let start = Instant::now();
            while e.seeking && start.elapsed() < Duration::from_secs(5) {
                e.tick();
                std::thread::sleep(Duration::from_millis(3));
            }
            assert!(!e.seeking);
            assert_eq!(e.with_player(|p| p.paused), Some(pause));
            assert!(e.with_player(|p| p.song_pos()).unwrap() >= 31999);
        }
    }

    #[test]
    #[cfg(feature = "audio")]
    #[ignore = "Uses the virtual ALSA backend"]
    fn audio_while_reading_ram_and_seeking() {
        assert!(crate::audio::devices().iter().any(|s| s.contains("Secundaria")));
        let mut e = Engine::new(false);
        e.choose_audio("", 1024).unwrap();
        e.update_settings(|s| s.loop_mode = crate::LoopMode::Infinite);
        e.play_unlisted(gap_song(), 0);
        let mut reads = 0;
        for target in [16000, 64000, 42000, 125000, 32000] {
            e.jump(target);
            let start = Instant::now();
            while e.seeking || start.elapsed() < Duration::from_millis(240) {
                assert!(start.elapsed() < Duration::from_secs(8));
                e.tick();
                for row in 0..32 {
                    let bytes = e.with_player(|p| p.apu().ram[row * 16..row * 16 + 512].to_vec()).unwrap();
                    std::hint::black_box(bytes);
                    reads += 1;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(e.with_player(|p| !p.paused).unwrap());
        }
        eprintln!("ALSA stress · {reads} reads, 5 seeks · {}", e.audio_description().unwrap());
        assert!(e.audio.as_ref().unwrap().observed_frames() > 0);
    }

    #[test]
    fn last_seek_wins_and_preview_keeps_tags_separate() {
        let mut e = Engine::new(false);
        e.playlist.add_memory("demo", spc_core::demo::demo_spc().to_bytes());
        e.play_index(0).unwrap();
        e.play_unlisted(gap_song(), 0);
        assert!(e.playlist.current.is_none());
        assert!(e.save_tags(&Default::default(), None).is_err());
        e.with_player(|p| p.paused = true);
        e.jump(32000 * 90);
        e.jump(32000 * 3);
        let started = Instant::now();
        while e.seeking && started.elapsed() < Duration::from_secs(10) {
            e.tick();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!e.seeking);
        let (pos, paused) = e.with_player(|p| (p.song_pos(), p.paused)).unwrap();
        assert!(paused && pos.abs_diff(32000 * 3) <= 1);
    }

    #[test]
    fn notes_keep_coming_in_infinite_loop_after_the_analysis_ends() {
        let song = gap_song();
        let full = spc_tools::analyze(&song.spc, &AnalysisOptions::default());
        // Reproduce the bug: the analysis stops at the silence...
        assert!(full.song_loop.is_none() && full.end.is_some(), "loop {:?} end {:?}", full.song_loop, full.end);
        // ...so the second pass (melody again at 9.0 s) has nothing to show.
        let second_pass = 32000 * 9 + 8000;
        assert!(full.upcoming_notes(second_pass, 32000, 32000).is_empty());

        // The live timeline follows playback in infinite loop mode.
        let mut e = Engine::new(false);
        e.settings.loop_mode = crate::player::LoopMode::Infinite;
        e.start_song(song);
        e.seek_to(second_pass - 32000);
        e.update_timeline();
        let tl = e.timeline.clone().unwrap();
        let ahead = tl.upcoming_notes(second_pass - 32000, 0, 32000 * 2);
        assert!(ahead.iter().any(|(_, _, n)| n.voice == 0), "no melody ahead in the live timeline");
        // Far later (minute 12), still notes.
        let later = 32000 * 60 * 12 + 32000 * 9 % (32000 * 8);
        e.seek_to(later);
        e.update_timeline();
        let tl = e.timeline.clone().unwrap();
        assert!(!tl.upcoming_notes(later, 0, 32000 * 9).is_empty(), "no notes at minute 12");
    }

    /// Session and analysis cache both live under XDG dirs; point them at a temp dir.
    #[test]
    fn session_and_cache_survive_a_restart() {
        let tmp = std::env::temp_dir().join(format!("spcdeck_engine_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        std::env::set_var("XDG_STATE_HOME", tmp.join("state"));
        std::env::set_var("XDG_CACHE_HOME", tmp.join("cache"));
        let song = tmp.join("demo.spc");
        std::fs::write(&song, spc_core::demo::demo_spc_bytes()).unwrap();

        // First run: open the file, let the analysis finish (it gets cached), save at 6 s.
        let mut e = Engine::new(false);
        e.session_enabled = true;
        assert_eq!(e.playlist.add_path(&song), 1);
        e.play_index(0).unwrap();
        let t0 = Instant::now();
        while e.analyzing && t0.elapsed() < Duration::from_secs(30) {
            e.tick();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(e.analysis.as_ref().unwrap().complete);
        e.seek_to(32000 * 6);
        e.save_session();

        // Second run: list, song and position come back, and the analysis is instant.
        let mut e2 = Engine::new(false);
        let t0 = Instant::now();
        assert!(e2.restore_session());
        assert!(t0.elapsed() < Duration::from_millis(500), "restore blocked for {:?}", t0.elapsed());
        while e2.seeking && t0.elapsed() < Duration::from_secs(30) {
            e2.tick();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(e2.playlist.items.len(), 1);
        assert_eq!(e2.playlist.current, Some(0));
        assert!(!e2.analyzing, "analysis should come from the cache");
        assert!(e2.analysis.as_ref().unwrap().song_loop.is_some());
        let pos = e2.with_player(|p| p.song_pos()).unwrap();
        assert!(pos >= 32000 * 6 && pos < 32000 * 7, "pos {pos}");
        assert!(e2.with_player(|p| p.paused).unwrap());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}

/// The GUI hands the engine to a helper thread between frames.
#[allow(dead_code)]
fn _engine_is_send() {
    fn need<T: Send>() {}
    need::<Engine>();
}
