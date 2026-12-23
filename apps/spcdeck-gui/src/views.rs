//! The four central views: channel keyboards, piano roll, learning mode, registers.

use spcdeck_i18n::{tr, trf};
use crate::app::DeckApp;
use crate::theme::*;
use crate::widgets::{caption, chip, level_bar, paint_keyboard, KeyLayout};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, RichText, Sense, Stroke};
use spcdeck_engine::spc_tools::notes::{note_name_ascii, pitch_class_name, staff_position};
use spcdeck_engine::spc_tools::{Analysis, Notation};
use spcdeck_engine::{voice_is_percussive, voice_note, VisState};

const SR: i64 = 32000;

fn sounding_notes(app: &DeckApp, vis: &VisState, voices: &[u8]) -> Vec<(i32, Color32, u8)> {
    let ana = app.engine.analysis.as_deref();
    let semis = app.engine.settings.pitch_semitones;
    let mute = app.engine.settings.effective_mute();
    let mut out = Vec::new();
    for &v in voices {
        let info = &vis.voices[v as usize];
        if info.env == 0 || voice_is_percussive(info, ana) {
            continue;
        }
        if let Some(m) = voice_note(info, ana, semis) {
            let mut c = CHANNELS[v as usize];
            if info.releasing || mute & (1 << v) != 0 {
                c = dim(c, 0.55);
            }
            out.push((m.round() as i32, c, v));
        }
    }
    out
}

pub fn channels(app: &mut DeckApp, ui: &mut egui::Ui, vis: &VisState) {
    let avail = ui.available_size();
    let row_h = ((avail.y - 24.0) / 8.0 - 10.0).clamp(44.0, 84.0);
    let info_w = 172.0;
    let meter_w = 104.0;
    // C1–C8 by default, widened by whole octaves when the song goes lower or higher.
    let all: Vec<u8> = (0..8).collect();
    let semis = app.engine.settings.pitch_semitones;
    let range = app.engine.analysis.as_deref().and_then(|a| pitched_range(a, &all, semis));
    let (lo, hi) = keyboard_span(range);
    let (ruler, _) = ui.allocate_exact_size(vec2(avail.x, 16.0), Sense::hover());
    let kb_left = ruler.left() + info_w + 12.0;
    let kb_right = ruler.right() - meter_w - 12.0;
    let ruler_kl = KeyLayout::new(Rect::from_min_max(pos2(kb_left, ruler.top()), pos2(kb_right, ruler.bottom())), lo, hi);
    for n in (lo..hi).step_by(12) {
        let (x, _) = ruler_kl.span(n);
        ui.painter().text(pos2(x + 2.0, ruler.center().y), Align2::LEFT_CENTER, note_name_ascii(n, app.notation), FontId::monospace(11.0), MUTED);
    }
    ui.painter().text(pos2(ruler.right() - meter_w, ruler.center().y), Align2::LEFT_CENTER, tr("Volumen L/R"), FontId::monospace(11.0), MUTED);

    let ana = app.engine.analysis.clone();
    let mute = app.engine.settings.effective_mute();
    for v in 0..8usize {
        let (rect, _) = ui.allocate_exact_size(vec2(avail.x, row_h), Sense::hover());
        ui.add_space(4.0);
        let p = ui.painter().clone();
        p.rect_filled(rect, 10.0, CARD);
        p.rect_stroke(rect, 10.0, Stroke::new(1.0, Color32::from_rgb(35, 38, 47)), egui::StrokeKind::Inside);
        let info = &vis.voices[v];
        let color = CHANNELS[v];
        let muted = mute & (1 << v) != 0;
        let note = voice_note(info, ana.as_deref(), semis);
        let perc = voice_is_percussive(info, ana.as_deref());
        let sounding = note.is_some() && info.env > 0;
        let top = if row_h < 58. { rect.center().y - 7. } else { rect.top() + 8. };
        let icon = if perc { "\u{f569}" } else { "\u{f11c}" };
        p.text(pos2(rect.left() + 17., top + 7.), Align2::CENTER_CENTER, icon, FontId::proportional(12.), color);
        p.text(
            pos2(rect.left() + 30.0, top + 7.0),
            Align2::LEFT_CENTER,
            if row_h < 58. { format!("{}", v + 1) } else { trf!("Canal {}", v + 1) },
            FontId::proportional(14.0),
            TEXT,
        );
        let label = match note {
            Some(_) if perc => tr("perc.").to_string(),
            Some(n) => note_name_ascii(n.round() as i32, app.notation),
            None => "—".into(),
        };
        p.text(
            pos2(rect.left() + info_w, top + 7.0),
            Align2::RIGHT_CENTER,
            label,
            FontId::monospace(16.0),
            if sounding && !muted { color } else { Color32::from_rgb(111, 116, 135) },
        );
        // Mute / solo buttons.
        let by = if row_h < 58. { rect.center().y - 13. } else { rect.bottom() - 32. };
        for (i, (txt, on, on_col)) in
            [("M", app.engine.settings.mute_mask & (1 << v) != 0, RED), ("S", app.engine.settings.solo == Some(v as u8), YELLOW)]
                .into_iter()
                .enumerate()
        {
            let r = Rect::from_min_size(pos2(rect.left() + if row_h < 58. { 46. } else { 12. } + i as f32 * 38.0, by), vec2(32.0, 26.0));
            let resp = ui.interact(r, ui.scope_id().with(("ms", v, i)), Sense::click());
            let bg = if on {
                on_col
            } else if resp.hovered() {
                Color32::from_rgb(40, 43, 54)
            } else {
                Color32::from_rgb(35, 38, 47)
            };
            p.rect_filled(r, 6.0, bg);
            p.text(r.center(), Align2::CENTER_CENTER, txt, FontId::proportional(12.0), if on { BG } else { Color32::from_rgb(195, 198, 209) });
            if resp.on_hover_text(if i == 0 { tr("Silenciar") } else { tr("Solo") }).clicked() {
                app.engine.update_settings(|s| {
                    if i == 0 {
                        s.solo = None;
                        s.mute_mask ^= 1 << v;
                    } else {
                        s.solo = if s.solo == Some(v as u8) { None } else { Some(v as u8) };
                    }
                });
            }
        }
        let src_label = match ana.as_ref().and_then(|a| a.samples.get(&info.srcn)) {
            Some(s) => match s.instrument {
                Some(g) => format!("{} {:02X}", g.short_label(), info.srcn),
                None if s.percussive => trf!("SRC {} · perc.", format!("{:02X}", info.srcn)),
                None => format!("SRC {:02X}", info.srcn),
            },
            None => format!("SRC {:02X}", info.srcn),
        };
        if row_h >= 58. {
            p.text(
                pos2(rect.left() + 88., by + 13.),
                Align2::LEFT_CENTER,
                if perc { tr("Percusión").into() } else { src_label },
                FontId::monospace(10.5),
                MUTED,
            );
        }
        // Keyboard.
        let kr = Rect::from_min_max(pos2(kb_left, rect.top() + 8.0), pos2(kb_right, rect.bottom() - 8.0));
        let kl = KeyLayout::new(kr, lo, hi);
        let pressed: Vec<(i32, Color32)> = if sounding && !perc {
            vec![(note.unwrap().round() as i32, if muted || info.releasing { dim(color, 0.55) } else { color })]
        } else {
            vec![]
        };
        paint_keyboard(&p, &kl, &pressed, None);
        if perc && sounding {
            p.circle_filled(pos2(kb_left - 7.0, kr.center().y), 4.0, color);
        }
        // Meters.
        let mx = rect.right() - meter_w - 6.0;
        let lvl = vis.voice_levels[v];
        let pan = (info.vol_r as f32).abs() / ((info.vol_l as f32).abs() + (info.vol_r as f32).abs()).max(1.0);
        for (i, (ch, f)) in [("L", 1.0 - pan), ("R", pan)].into_iter().enumerate() {
            let y = rect.top() + 14.0 + i as f32 * 14.0;
            p.text(pos2(mx, y), Align2::LEFT_CENTER, ch, FontId::monospace(10.0), MUTED);
            level_bar(
                &p,
                Rect::from_min_size(pos2(mx + 12.0, y - 3.0), vec2(meter_w - 18.0, 6.0)),
                lvl * f * 2.0,
                if muted { dim(color, 0.4) } else { color },
            );
        }
        if row_h >= 58. {
            p.text(pos2(mx, rect.top() + 41.), Align2::LEFT_TOP, format!("ENVX {:02X}", info.env >> 4), FontId::monospace(11.), MUTED);
        }
        if muted {
            p.rect_filled(rect, 10.0, Color32::from_rgba_unmultiplied(15, 16, 20, 110));
        }
    }
}

/// Keys shown in the channel view: C1–C8, plus whole octaves to cover `range`.
fn keyboard_span(range: Option<(i32, i32)>) -> (i32, i32) {
    let (mn, mx) = range.unwrap_or((24, 107));
    ((mn.div_euclid(12) * 12).clamp(-24, 24), ((mx.div_euclid(12) + 1) * 12).clamp(108, 128))
}

fn pitched_range(a: &Analysis, voices: &[u8], semis: i32) -> Option<(i32, i32)> {
    let ns: Vec<i32> = a.notes.iter().filter(|n| voices.contains(&n.voice) && !a.is_percussive(n)).map(|n| a.note_number(n) + semis).collect();
    Some((*ns.iter().min()?, *ns.iter().max()?))
}

pub fn roll(app: &mut DeckApp, ui: &mut egui::Ui, vis: &VisState) {
    // Zoom toolbar.
    ui.horizontal(|ui| {
        caption(ui, tr("Tiempo"));
        if ui.small_button("−").on_hover_text(tr("Ver más tiempo")).clicked() {
            app.roll_secs = (app.roll_secs * 1.25).min(40.0);
        }
        ui.label(RichText::new(format!("{:.0} s", app.roll_secs)).monospace());
        if ui.small_button("+").on_hover_text(tr("Acercar en el tiempo")).clicked() {
            app.roll_secs = (app.roll_secs / 1.25).max(1.5);
        }
        ui.separator();
        caption(ui, tr("Tono"));
        if ui.small_button("−").on_hover_text(tr("Ver más notas")).clicked() {
            app.roll_rows = Some((app.roll_rows.unwrap_or(36) as f32 * 1.25).min(96.0) as i32);
        }
        if ui.small_button("+").on_hover_text(tr("Acercar en tono")).clicked() {
            app.roll_rows = Some((app.roll_rows.unwrap_or(36) as f32 / 1.25).max(8.0) as i32);
        }
        if ui.small_button(tr("Ajustar")).on_hover_text(tr("Volver al zoom automático")).clicked() {
            app.roll_secs = 12.0;
            app.roll_rows = None;
            app.roll_center = None;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(tr("Rueda: tiempo · Shift+rueda: tono · Arrastrar: subir/bajar")).size(12.0).color(MUTED));
        });
    });
    let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
    let p = ui.painter().clone();
    p.rect_filled(rect, 10.0, Color32::from_rgb(19, 20, 26));
    let Some(a) = app.engine.timeline.clone() else {
        p.text(rect.center(), Align2::CENTER_CENTER, tr("Cargando…"), FontId::proportional(16.0), MUTED);
        return;
    };
    let semis = app.engine.settings.pitch_semitones;
    let all: Vec<u8> = (0..8).collect();
    // Vertical range: automatic (fit the song), or the user's zoom around a centre.
    let full = app.engine.analysis.clone();
    let auto = full.as_deref().and_then(|f| pitched_range(f, &all, semis)).or_else(|| pitched_range(&a, &all, semis)).unwrap_or((48, 84));
    let (lo, hi) = match app.roll_rows {
        None if app.roll_center.is_none() => (auto.0 - 2, auto.1 + 3),
        rows => {
            let rows = rows.unwrap_or(auto.1 - auto.0 + 5);
            let centre = app.roll_center.unwrap_or((auto.0 + auto.1) as f32 / 2.0);
            let lo = (centre - rows as f32 / 2.0).round() as i32;
            (lo.clamp(0, 127 - rows), lo.clamp(0, 127 - rows) + rows)
        }
    };
    // Mouse: wheel zooms time, Shift+wheel zooms pitch, dragging pans pitch.
    if resp.hovered() {
        let (wheel, shift) = ui.input(|i| {
            let w: f32 = i
                .raw
                .events
                .iter()
                .map(|e| match e {
                    egui::Event::MouseWheel { delta, .. } => delta.y + delta.x,
                    _ => 0.0,
                })
                .sum();
            (w, i.modifiers.shift)
        });
        if wheel != 0.0 {
            let f = if wheel > 0.0 { 1.0 / 1.15 } else { 1.15 };
            if shift {
                let rows = (app.roll_rows.unwrap_or(hi - lo) as f32 * f).clamp(8.0, 96.0) as i32;
                app.roll_rows = Some(rows);
                app.roll_center.get_or_insert((lo + hi) as f32 / 2.0);
            } else {
                app.roll_secs = (app.roll_secs * f).clamp(1.5, 40.0);
            }
        }
    }
    let perc_lane = 22.0;
    let label_w = 44.0;
    let area = Rect::from_min_max(pos2(rect.left() + label_w, rect.top() + 8.0), pos2(rect.right() - 8.0, rect.bottom() - perc_lane - 8.0));
    let row_h = area.height() / (hi - lo + 1) as f32;
    if resp.dragged() {
        let dy = resp.drag_delta().y;
        let c = app.roll_center.unwrap_or((lo + hi) as f32 / 2.0) + dy / row_h;
        app.roll_center = Some(c.clamp(6.0, 120.0));
        app.roll_rows.get_or_insert(hi - lo);
    }
    let span = (app.roll_secs as f64 * SR as f64) as i64;
    let past = span / 4;
    let future = span - past;
    let x_of = |t: i64| area.left() + (t + past) as f32 / (past + future) as f32 * area.width();
    let y_of = |n: i32| area.bottom() - (n - lo + 1) as f32 * row_h;
    let p = p.with_clip_rect(rect);
    for n in lo..=hi {
        if spcdeck_engine::spc_tools::notes::is_black_key(n) {
            p.rect_filled(Rect::from_min_max(pos2(area.left(), y_of(n)), pos2(area.right(), y_of(n) + row_h)), 0.0, Color32::from_rgb(23, 24, 31));
        }
        let label_every = if row_h >= 13.0 { 1 } else { 12 };
        if n % 12 == 0 {
            p.line_segment([pos2(area.left(), y_of(n) + row_h), pos2(area.right(), y_of(n) + row_h)], Stroke::new(1.0, LINE));
        }
        if n % label_every == 0 || n % 12 == 0 {
            let c = if n % 12 == 0 { MUTED } else { Color32::from_rgb(100, 104, 118) };
            p.text(pos2(rect.left() + 8.0, y_of(n) + row_h / 2.0), Align2::LEFT_CENTER, note_name_ascii(n, app.notation), FontId::monospace(11.0), c);
        }
    }
    let pos = vis.song_pos as i64;
    if let Some(bpm) = full.as_ref().and_then(|f| f.bpm) {
        let beat = (SR as f64 * 60.0 / bpm) as i64;
        let mut t = -(pos % beat) - past / beat * beat;
        let mut k = (pos / beat) - past / beat;
        while t < future {
            if t > -past {
                let bar = k.rem_euclid(4) == 0;
                let c = if bar { Color32::from_rgb(40, 43, 54) } else { Color32::from_rgb(28, 30, 38) };
                p.line_segment([pos2(x_of(t), area.top()), pos2(x_of(t), area.bottom() + perc_lane)], Stroke::new(1.0, c));
            }
            t += beat;
            k += 1;
        }
    }
    let mute = app.engine.settings.effective_mute();
    let names = row_h >= 12.0;
    for (s, e, n) in a.upcoming_notes(vis.song_pos, past as u64, future as u64) {
        let mut col = CHANNELS[n.voice as usize];
        if mute & (1 << n.voice) != 0 {
            col = dim(col, 0.35);
        }
        let x0 = x_of(s).max(area.left());
        let x1 = x_of(e).min(area.right()).max(x0 + 2.0);
        if a.is_percussive(n) {
            let y = area.bottom() + 6.0 + (n.voice as f32 % 3.0) * 4.0;
            p.rect_filled(Rect::from_min_max(pos2(x0, y), pos2((x0 + 4.0).max(x1.min(x0 + 6.0)), y + 4.0)), 1.0, col);
            continue;
        }
        let k = a.note_number(n) + semis;
        if k < lo || k > hi {
            continue;
        }
        let r = Rect::from_min_max(pos2(x0, y_of(k) + 1.0), pos2(x1, y_of(k) + row_h - 1.0));
        p.rect_filled(r, 3.0, col);
        if names && r.width() > 26.0 {
            p.text(
                pos2(r.left() + 4.0, r.center().y),
                Align2::LEFT_CENTER,
                note_name_ascii(k, app.notation),
                FontId::proportional((row_h * 0.7).min(12.0)),
                BG,
            );
        }
    }
    let nx = x_of(0);
    p.line_segment([pos2(nx, rect.top() + 4.0), pos2(nx, rect.bottom() - 4.0)], Stroke::new(2.0, Color32::WHITE));
    p.text(pos2(area.right(), rect.bottom() - 4.0), Align2::RIGHT_BOTTOM, tr("percusión"), FontId::proportional(11.0), MUTED);
}

pub fn learn(app: &mut DeckApp, ui: &mut egui::Ui, vis: &VisState) {
    // Toolbar: which channels to follow, notation, practice tempo.
    ui.horizontal_wrapped(|ui| {
        caption(ui, tr("Canal"));
        if chip(ui, app.focus.is_none(), tr("Auto"), TEXT) {
            app.focus = None;
            app.practice.hands = 0;
        }
        for v in 0..8u8 {
            let src = app.engine.analysis.clone().or_else(|| app.engine.timeline.clone());
            let used = src.as_ref().map(|a| a.notes.iter().any(|n| n.voice == v && !a.is_percussive(n))).unwrap_or(true);
            if used && chip(ui, app.focus == Some(v), &format!("{}", v + 1), CHANNELS[v as usize]) {
                app.focus = Some(v);
                app.practice.hands = 0;
            }
        }
        ui.separator();
        if chip(ui, app.notation == Notation::Latin, tr("Do Re Mi"), ACCENT) {
            app.notation = Notation::Latin;
        }
        if chip(ui, app.notation == Notation::English, "C D E", ACCENT) {
            app.notation = Notation::English;
        }
        ui.separator();
        caption(ui, tr("Tempo de práctica"));
        ui.spacing_mut().slider_width = 160.0;
        let mut tp = app.engine.settings.tempo * 100.0;
        if ui.add(egui::Slider::new(&mut tp, 25.0..=150.0).suffix(" %").fixed_decimals(0)).changed() {
            app.engine.update_settings(|s| s.tempo = tp / 100.0);
        }
        for pct in [50.0, 75.0, 100.0] {
            if ui.small_button(format!("{pct:.0}%")).clicked() {
                app.engine.update_settings(|s| s.tempo = pct / 100.0);
            }
        }
    });
    app.practice_toolbar(ui);
    if let Some(a) = app.engine.analysis.as_deref() {
        let semis = app.engine.settings.pitch_semitones;
        let tonality = spcdeck_engine::spc_tools::score::tonality(a, app.notation, semis);
        let keys = sounding_notes(app, vis, &[0, 1, 2, 3, 4, 5, 6, 7]).iter().map(|x| x.0).collect::<Vec<_>>();
        let chord = spcdeck_engine::spc_tools::score::chord(&keys, app.notation);
        ui.colored_label(
            app.accent(),
            trf!("\u{f51f}   Tonalidad estimada · {tonality}      Acorde · {chord}      Pulso · {} BPM", tonality, chord, format!("{:.0}", a.bpm.unwrap_or(120.) * app.engine.settings.tempo * app.engine.settings.speed)),
        );
    }
    ui.add_space(6.0);
    let mut avail = ui.available_rect_before_wrap();
    avail.max.y = avail.max.y.max(avail.top() + 150.);
    let side_w = if avail.width() > 620.0 { (avail.width() * 0.36).clamp(264.0, 340.0) } else { 0.0 };
    let main = Rect::from_min_max(avail.min, pos2(avail.right() - side_w - if side_w > 0.0 { 12.0 } else { 0.0 }, avail.bottom()));
    ui.allocate_rect(avail, Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(main, 10.0, Color32::from_rgb(19, 20, 26));

    let voices: Vec<u8> = if app.practice.hands != 0 || app.practice.practice.mode != spcdeck_engine::practice::PracticeMode::Off {
        app.practice_voices()
    } else {
        match app.focus {
            Some(v) => vec![v],
            None => (0..8).collect(),
        }
    };
    let semis = app.engine.settings.pitch_semitones;
    // Whole-song analysis decides the keyboard range; the live timeline gives the notes.
    let ana = app.engine.analysis.clone().or_else(|| app.engine.timeline.clone());
    let tl = app.engine.timeline.clone();
    // Fit the keyboard to the notes being followed; if they span too much,
    // centre it on the melody.
    let max_oct = ((main.width() / (7.0 * 16.0)) as i32).clamp(2, 7);
    let fit = |range: Option<(i32, i32)>| -> Option<(i32, i32)> {
        let (mn, mx) = range?;
        let need = ((mx - mn) / 12 + 1).max(2);
        (need <= max_oct).then(|| {
            let lo = mn.div_euclid(12) * 12;
            let oct = need.max((max_oct).min(need + 1));
            let lo = (lo - ((oct - need) / 2) * 12).clamp(-24, 120 - oct * 12);
            (lo, lo + oct * 12)
        })
    };
    let (lo, hi) = ana
        .as_ref()
        .and_then(|a| {
            fit(pitched_range(a, &voices, semis)).or_else(|| {
                let m = melody_voice(a)?;
                fit(pitched_range(a, &[m], semis))
            })
        })
        .unwrap_or((48, 48 + max_oct.min(4) * 12));
    let (lo, hi) = if app.practice.pc_keys { (app.practice.pc_base, app.practice.pc_base + 36) } else { (lo, hi) };
    let kb_h = (main.height() * 0.27).clamp(66.0, 150.0);
    let kr = Rect::from_min_max(pos2(main.left() + 10.0, main.bottom() - kb_h - 10.0), pos2(main.right() - 10.0, main.bottom() - 10.0));
    let kl = KeyLayout::new(kr, lo, hi);
    let fall = Rect::from_min_max(pos2(kr.left(), main.top() + 10.0), pos2(kr.right(), kr.top() - 6.0));
    let window = 3 * SR;

    // Guides: octave lines and beats.
    for n in (lo..hi).step_by(12) {
        let (x, _) = kl.span(n);
        p.line_segment([pos2(x, fall.top()), pos2(x, fall.bottom())], Stroke::new(1.0, Color32::from_rgb(30, 32, 41)));
    }
    if let Some(a) = &tl {
        if let Some(bpm) = a.bpm {
            let beat = (SR as f64 * 60.0 / bpm) as i64;
            let pos = vis.song_pos as i64;
            let start = app.engine.settings.repeat_range().map_or(0, |r| r.0 as i64);
            let mut t = beat - (pos - start).rem_euclid(beat);
            while t < window {
                let y = fall.bottom() - t as f32 / window as f32 * fall.height();
                p.line_segment([pos2(fall.left(), y), pos2(fall.right(), y)], Stroke::new(1.0, Color32::from_rgb(28, 30, 38)));
                t += beat;
            }
        }
        for (s, e, n) in a.upcoming_notes(vis.song_pos, 0, window as u64) {
            if !voices.contains(&n.voice) || a.is_percussive(n) {
                continue;
            }
            let k = a.note_number(n) + semis;
            if !kl.contains(k) {
                continue;
            }
            let (x0, x1) = kl.span(k);
            let yb = fall.bottom() - (s.max(0) as f32 / window as f32) * fall.height();
            let yt = (fall.bottom() - (e.min(window) as f32 / window as f32) * fall.height()).min(yb - 4.0);
            if yb < fall.top() {
                continue;
            }
            let r = Rect::from_min_max(pos2(x0 + 2.0, yt.max(fall.top())), pos2(x1 - 2.0, yb));
            let col = CHANNELS[n.voice as usize];
            p.rect_filled(r, 5.0, col);
            if r.height() > 16.0 && r.width() > 14.0 {
                p.text(
                    pos2(r.center().x, r.bottom() - 3.0),
                    Align2::CENTER_BOTTOM,
                    pitch_class_name(k, app.notation, true),
                    FontId::proportional((r.width() * 0.45).clamp(9.0, 13.0)),
                    BG,
                );
            }
        }
    } else {
        p.text(fall.center(), Align2::CENTER_CENTER, tr("Cargando…"), FontId::proportional(15.0), MUTED);
    }
    // "Now" line just above the keys.
    p.rect_filled(Rect::from_min_max(pos2(kr.left(), kr.top() - 4.0), pos2(kr.right(), kr.top() - 1.0)), 1.0, ACCENT);
    let pressed = sounding_notes(app, vis, &voices);
    // The player's own keys go first so they show over the song's notes.
    let mut pk: Vec<(i32, Color32)> = crate::practice_ui::user_keys(&app.practice);
    pk.extend(pressed.iter().map(|x| (x.0, x.1)));
    paint_keyboard(&p, &kl, &pk, Some(app.notation));
    crate::practice_ui::paint_overlay(&p, &kl, &app.practice, ui.input(|i| i.time));
    let scoring = app.practice.practice.mode != spcdeck_engine::practice::PracticeMode::Off;
    if side_w == 0. {
        crate::practice_ui::paint_score(&p, fall, &app.practice, app.notation);
    }
    // Mouse: play the on-screen keys.
    let resp = ui.interact(kr, ui.scope_id().with("practice_keys"), Sense::click_and_drag());
    let down = ui.input(|i| i.focused && i.pointer.primary_down());
    let under =
        if down && (resp.is_pointer_button_down_on() || resp.dragged()) { resp.interact_pointer_pos().and_then(|q| kl.key_at(q)) } else { None };
    app.practice.mouse(under);
    if side_w > 0.0 {
        let mut side = Rect::from_min_max(pos2(avail.right() - side_w, avail.top()), avail.max);
        if scoring {
            crate::practice_ui::paint_score(&p, side, &app.practice, app.notation);
            side.min.y += if app.practice.practice.waiting() { 128. } else { 120. };
        }
        if side.height() >= 78. {
            staff_panel(app, &p.with_clip_rect(side.intersect(p.clip_rect())), side, vis, &pressed, ana.as_deref(), tl.as_deref());
        }
    }
}

/// Melodic voice to follow when "Todos" is selected.
pub(crate) fn melody_voice(a: &Analysis) -> Option<u8> {
    (0..8u8)
        .filter_map(|v| {
            let ns: Vec<i32> = a.notes.iter().filter(|n| n.voice == v && !a.is_percussive(n)).map(|n| a.note_number(n)).collect();
            (!ns.is_empty()).then(|| (v, ns.iter().sum::<i32>() as f64 / ns.len() as f64 + (ns.len() as f64).ln()))
        })
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
        .map(|x| x.0)
}

fn staff_panel(
    app: &DeckApp,
    p: &egui::Painter,
    rect: Rect,
    vis: &VisState,
    pressed: &[(i32, Color32, u8)],
    ana: Option<&Analysis>,
    tl: Option<&Analysis>,
) {
    p.rect_filled(rect, 10.0, CARD);
    let x = rect.left() + 16.0;
    let mut y = rect.top() + 14.0;
    p.text(pos2(x, y), Align2::LEFT_TOP, tr("Ahora"), FontId::proportional(12.0), MUTED);
    y += 18.0;
    let mut sorted = pressed.to_vec();
    sorted.sort_by_key(|n| -n.0);
    let mut cx = x;
    if sorted.is_empty() {
        p.text(pos2(cx, y), Align2::LEFT_TOP, "—", FontId::proportional(22.0), MUTED);
    }
    for (n, c, _) in &sorted {
        let r = p.text(pos2(cx, y), Align2::LEFT_TOP, note_name_ascii(*n, app.notation), FontId::proportional(24.0), *c);
        cx = r.right() + 12.0;
        if cx > rect.right() - 60.0 {
            break;
        }
    }
    y += 40.0;

    let follow = app.practice_voices().first().copied().or(app.focus).or_else(|| ana.and_then(melody_voice));
    let semis = app.engine.settings.pitch_semitones;
    let mut upcoming: Vec<i32> = Vec::new();
    if let (Some(a), Some(v)) = (tl, follow) {
        let mut list: Vec<(i64, i32)> = a
            .upcoming_notes(vis.song_pos, 0, (8 * SR) as u64)
            .into_iter()
            .filter(|(s, _, n)| n.voice == v && *s > 0 && n.keyed && !a.is_percussive(n))
            .map(|(s, _, n)| (s, a.note_number(n) + semis))
            .collect();
        list.sort_by_key(|x| x.0);
        upcoming = list.into_iter().map(|x| x.1).take(14).collect();
    }

    if rect.height() < 165. {
        return;
    }
    // Grand staff.
    // Half the distance between staff lines; room is reserved for ledger
    // lines down to two octaves below/above the staves (positions ±16).
    const SPAN: i32 = 16;
    let reserved = if rect.height() < 290. { 80. } else { 188. };
    let step = ((rect.height() - reserved) / (2 * SPAN + 4) as f32).clamp(2.45, 8.0);
    let mid = y + (SPAN as f32 + 1.0) * step; // middle C
    let y_of = |pos: i32| mid - pos as f32 * step;
    let left = x;
    let right = rect.right() - 16.0;
    for pos in [10, 8, 6, 4, 2, -2, -4, -6, -8, -10] {
        p.line_segment([pos2(left, y_of(pos)), pos2(right, y_of(pos))], Stroke::new(1.0, Color32::from_rgb(110, 115, 130)));
    }
    p.line_segment([pos2(left, y_of(10)), pos2(left, y_of(-10))], Stroke::new(1.5, Color32::from_rgb(110, 115, 130)));
    p.text(pos2(left + 4.0, y_of(4)), Align2::LEFT_CENTER, tr("Sol"), FontId::proportional(11.0), MUTED);
    p.text(pos2(left + 4.0, y_of(-4)), Align2::LEFT_CENTER, tr("Fa"), FontId::proportional(11.0), MUTED);
    let draw_note = |n: i32, col: Color32, nx: f32| {
        let (real, sharp) = staff_position(n);
        // Notes beyond the reserved range are drawn an octave closer, marked 8va/8vb.
        let mut pos = real;
        let mut shifts = 0i32;
        while pos > SPAN {
            pos -= 7;
            shifts += 1;
        }
        while pos < -SPAN {
            pos += 7;
            shifts -= 1;
        }
        let mark = match shifts {
            1 => "8va",
            -1 => "8vb",
            s if s > 1 => "15ma",
            s if s < -1 => "15mb",
            _ => "",
        };
        if !mark.is_empty() {
            let dy = if shifts > 0 { -2.2 } else { 2.2 };
            p.text(pos2(nx, y_of(pos) + dy * step), Align2::CENTER_CENTER, mark, FontId::proportional(9.0), col);
        }
        let ledgers: Vec<i32> = if pos >= 12 {
            (12..=pos).step_by(2).collect()
        } else if pos <= -12 {
            (pos..=-12).filter(|q| q % 2 == 0).collect()
        } else if (-1..=1).contains(&pos) {
            vec![0]
        } else {
            vec![]
        };
        for q in ledgers {
            // Ledger lines stick out past the notehead so they stay visible.
            p.line_segment([pos2(nx - step * 2.1, y_of(q)), pos2(nx + step * 2.1, y_of(q))], Stroke::new(1.4, Color32::from_rgb(170, 175, 190)));
        }
        p.add(egui::Shape::ellipse_filled(pos2(nx, y_of(pos)), vec2(step * 1.15, step * 0.85), col));
        if sharp {
            p.text(pos2(nx - step * 1.3 - 1.0, y_of(pos)), Align2::RIGHT_CENTER, "#", FontId::proportional((step * 2.0).clamp(10.0, 14.0)), col);
        }
    };
    let now_x = left + 48.0;
    // Chord: one notehead per pitch (the "Ahora" list already names every channel),
    // and notes a second apart are placed side by side, as in printed music.
    let mut chord: Vec<(i32, Color32)> = Vec::new();
    for (n, c, _) in &sorted {
        if !chord.iter().any(|(m, _)| m == n) {
            chord.push((*n, *c));
        }
    }
    chord.sort_by_key(|(n, _)| staff_position(*n).0);
    let mut prev: Option<(i32, bool)> = None;
    for (n, c) in &chord {
        let pos = staff_position(*n).0;
        let shifted = matches!(prev, Some((pp, was)) if pos - pp == 1 && !was);
        draw_note(*n, *c, if shifted { now_x + step * 2.3 } else { now_x });
        prev = Some((pos, shifted));
    }
    p.line_segment([pos2(now_x + 30.0, y_of(SPAN)), pos2(now_x + 30.0, y_of(-SPAN))], Stroke::new(1.0, Color32::from_rgb(52, 56, 70)));
    let fcol = follow.map(|v| dim(CHANNELS[v as usize], 0.7)).unwrap_or(MUTED);
    let room = ((right - now_x - 40.0) / 30.0) as usize;
    for (i, n) in upcoming.iter().take(room).enumerate() {
        draw_note(*n, fcol, now_x + 54.0 + i as f32 * 30.0);
    }
    y = y_of(-SPAN) + step * 2.0 + 10.0;

    if rect.height() < 290. {
        return;
    }
    let who = follow.map(|v| trf!("Siguientes · canal {}", v + 1)).unwrap_or(tr("Siguientes").into());
    p.text(pos2(x, y), Align2::LEFT_TOP, who, FontId::proportional(12.0), MUTED);
    y += 18.0;
    let mut cx = x;
    let col = follow.map(|v| CHANNELS[v as usize]).unwrap_or(TEXT);
    for (idx, n) in upcoming.iter().enumerate() {
        let mut name = note_name_ascii(*n, app.notation);
        if app.practice.fingers {
            let left = follow.is_some_and(|v| app.practice.left(v));
            let start = idx.saturating_sub(2).min(upcoming.len().saturating_sub(5));
            if let Some(digit) = spcdeck_engine::spc_tools::score::finger_hint(*n, &upcoming[start..(start + 5).min(upcoming.len())], left) {
                name.push_str(&format!("({digit})"));
            } else {
                name.push_str("(?)");
            }
        }
        let w = name.chars().count() as f32 * 9.0 + 10.0;
        if cx + w > rect.right() - 10.0 {
            cx = x;
            y += 22.0;
            if y > rect.bottom() - 60.0 {
                break;
            }
        }
        p.text(pos2(cx, y), Align2::LEFT_TOP, name, FontId::proportional(16.0), col);
        cx += w;
    }
    let tip = tr("Baja el tempo y usa A–B para repetir.");
    p.text(pos2(x, rect.bottom() - 14.0), Align2::LEFT_BOTTOM, tip, FontId::proportional(11.0), MUTED);
}

pub fn registers(ui: &mut egui::Ui, vis: &VisState) {
    let r = &vis.dsp_regs;
    if r.len() < 128 {
        return;
    }
    egui::Frame::new().fill(CARD).corner_radius(10.0).inner_margin(14).show(ui, |ui| {
        egui::Grid::new("regs").striped(true).spacing(vec2(22.0, 6.0)).show(ui, |ui| {
            for h in [tr("Canal"), "VOL L", "VOL R", "PITCH", "SRCN", "ADSR1/2", "GAIN", "ENVX", "OUTX", tr("Estado")] {
                ui.label(RichText::new(h).monospace().color(MUTED));
            }
            ui.end_row();
            for v in 0..8 {
                let b = v * 16;
                let info = &vis.voices[v];
                ui.label(RichText::new(format!("● {}", v + 1)).monospace().color(CHANNELS[v]));
                for s in [
                    format!("{:02X}", r[b]),
                    format!("{:02X}", r[b + 1]),
                    format!("{:04X}", (r[b + 2] as u16) | ((r[b + 3] as u16 & 0x3F) << 8)),
                    format!("{:02X}", r[b + 4]),
                    format!("{:02X} {:02X}", r[b + 5], r[b + 6]),
                    format!("{:02X}", r[b + 7]),
                    format!("{:02X}", r[b + 8]),
                    format!("{:02X}", r[b + 9]),
                ] {
                    ui.label(RichText::new(s).monospace());
                }
                let st = if !info.active {
                    "—"
                } else if info.releasing {
                    tr("liberación")
                } else {
                    tr("activa")
                };
                ui.label(RichText::new(st).color(MUTED));
                ui.end_row();
            }
        });
    });
    ui.add_space(10.0);
    let chips = [
        format!("MVOL {:02X}/{:02X}", r[0x0C], r[0x1C]),
        format!("EVOL {:02X}/{:02X}", r[0x2C], r[0x3C]),
        format!("FLG {:02X}", r[0x6C]),
        format!("KON {:02X}", r[0x4C]),
        format!("KOFF {:02X}", r[0x5C]),
        format!("ENDX {:02X}", r[0x7C]),
        format!("EFB {:02X}", r[0x0D]),
        format!("PMON {:02X}", r[0x2D]),
        format!("NON {:02X}", r[0x3D]),
        format!("EON {:02X}", r[0x4D]),
        format!("DIR {:02X}", r[0x5D]),
        format!("ESA {:02X}", r[0x6D]),
        format!("EDL {:02X}", r[0x7D]),
        format!("FIR {}", (0..8).map(|i| format!("{:02X}", r[0x0F + i * 0x10])).collect::<Vec<_>>().join(" ")),
    ];
    ui.horizontal_wrapped(|ui| {
        for c in chips {
            chip(ui, false, &c, TEXT);
        }
    });
    ui.add_space(10.0);
    let c = vis.cpu;
    let flags: String = "NVPBHIZC".chars().enumerate().map(|(i, ch)| if c.psw & (0x80 >> i) != 0 { ch } else { '·' }).collect();
    let po = vis.ports_out;
    ui.label(
        RichText::new(format!("SPC700   PC {:04X}   A {:02X}   X {:02X}   Y {:02X}   SP {:02X}   PSW {}", c.pc, c.a, c.x, c.y, c.sp, flags))
            .monospace()
            .size(14.0),
    );
    ui.label(RichText::new(trf!("Puertos de salida   {} {} {} {}", format!("{:02X}", po[0]), format!("{:02X}", po[1]), format!("{:02X}", po[2]), format!("{:02X}", po[3]))).monospace().color(MUTED));
}

#[cfg(test)]
mod tests {
    #[test]
    fn channel_keyboard_reaches_the_lowest_note() {
        assert_eq!(super::keyboard_span(None), (24, 108));
        assert_eq!(super::keyboard_span(Some((40, 90))), (24, 108));
        // C0 (12) and B-1 (11) get their octave; very high notes widen the top.
        assert_eq!(super::keyboard_span(Some((12, 90))), (12, 108));
        assert_eq!(super::keyboard_span(Some((11, 110))), (0, 120));
        // Killer Instinct goes down to F#-2.
        assert_eq!(super::keyboard_span(Some((-6, 88))), (-12, 108));
    }
}
