//! "Aprender" view: falling notes over a big labelled keyboard, plus a grand staff
//! with the notes sounding now and the ones coming next.

use spcdeck_i18n::{tr, trf};
use super::draw::{panel, put, ACCENT, BG, DIM, FAINT, FG, KEY_BLACK, KEY_WHITE, YELLOW};
use super::{App, CH_COLORS};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;
use ratatui::Frame;
use spcdeck_engine::spc_tools::notes::{is_black_key, note_name, pitch_class_name, staff_position};
use spcdeck_engine::spc_tools::Analysis;
use spcdeck_engine::{voice_is_percussive, voice_note, VisState};

const WINDOW: i64 = 32000 * 3; // falling-notes look-ahead (song time)

struct Keyboard {
    lo: i32,
    hi: i32,
    kw: u16,
}

impl Keyboard {
    /// x offset of the left edge of white key `n`, or of the boundary a black key sits on.
    fn white_index(&self, n: i32) -> u16 {
        (self.lo..n).filter(|&k| !is_black_key(k)).count() as u16
    }
    /// Columns (relative) occupied by note `n` in the falling area.
    fn columns(&self, n: i32) -> (u16, u16) {
        let wi = self.white_index(n);
        if is_black_key(n) {
            let x = wi * self.kw;
            (x.saturating_sub(1), x)
        } else {
            let x = wi * self.kw;
            if self.kw >= 4 {
                (x + 1, x + self.kw - 2)
            } else {
                (x + 1, x + 1)
            }
        }
    }
    fn width(&self) -> u16 {
        self.white_index(self.hi) * self.kw
    }
}

fn focus_voices(app: &App) -> Vec<u8> {
    match app.focus {
        Some(v) => vec![v],
        None => (0..8).collect(),
    }
}

/// Melodic voice to follow when no channel is selected: the highest-sounding busy voice.
pub fn melody_voice(a: &Analysis) -> Option<u8> {
    (0..8u8)
        .filter_map(|v| {
            let notes: Vec<i32> = a.notes.iter().filter(|n| n.voice == v && !a.is_percussive(n)).map(|n| a.note_number(n)).collect();
            if notes.len() < 4 {
                return None;
            }
            let avg = notes.iter().sum::<i32>() as f64 / notes.len() as f64;
            Some((v, avg + (notes.len() as f64).ln()))
        })
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
        .map(|x| x.0)
}

pub fn draw_learn(f: &mut Frame, app: &App, vis: &VisState, area: Rect) {
    let focus_txt = match app.focus {
        Some(v) => trf!("canal {}", v + 1),
        None => tr("todos los canales").into(),
    };
    let pr = &app.practice;
    let practising = pr.mode != spcdeck_engine::practice::PracticeMode::Off;
    let title = if practising {
        trf!("Aprender · {focus_txt} · práctica: {}  [k] modo · [o] octava · [K] silenciar tu voz · [espacio] saltar nota", focus_txt, pr.mode.name())
    } else {
        trf!("Aprender · {focus_txt}  [, .] cambia canal · [k] practicar · [N] notación · [{{ }}] tempo", focus_txt)
    };
    let block = panel(&title);
    let mut inner = block.inner(area);
    f.render_widget(block, area);
    // Practice status line.
    if inner.height > 12 {
        let s = &pr.stats;
        let mut spans = Vec::new();
        #[cfg(feature = "midi")]
        spans.push(Span::styled(
            match app.midi.connected() {
                Some(n) => format!(" MIDI: {}  ", n.split(':').next().unwrap_or(n)),
                None => tr(" MIDI: conecta un teclado (se detecta solo)  ").to_string(),
            },
            Style::new().fg(DIM),
        ));
        if practising {
            spans.push(Span::styled(trf!("Aciertos {}  Fallos {}  ", s.hits, s.wrong + s.missed), Style::new().fg(FG)));
            if let Some(a) = s.accuracy() {
                spans.push(Span::styled(trf!("Precisión {a} %  ", a = format!("{:.0}", a)), Style::new().fg(FG)));
            }
            spans.push(Span::styled(trf!("Racha {} (mejor {})  ", s.streak, s.best_streak), Style::new().fg(DIM)));
            if let Some(ms) = s.mean_timing_ms().filter(|_| pr.mode == spcdeck_engine::practice::PracticeMode::Rhythm) {
                spans.push(Span::styled(trf!("Ritmo ±{ms} ms  ", ms = format!("{:.0}", ms)), Style::new().fg(DIM)));
            }
            if pr.waiting() && !pr.due().is_empty() {
                let names: Vec<String> = pr.due().iter().map(|&k| note_name(k, app.notation)).collect();
                spans.push(Span::styled(trf!("Toca: {}", names.join(" + ")), Style::new().fg(YELLOW).add_modifier(Modifier::BOLD)));
            }
        } else {
            spans.push(Span::styled(tr("[k] para practicar con un teclado MIDI: Esperar notas o Ritmo"), Style::new().fg(DIM)));
        }
        f.render_widget(ratatui::widgets::Paragraph::new(ratatui::text::Line::from(spans)), Rect { height: 1, ..inner });
        inner = Rect { y: inner.y + 1, height: inner.height - 1, ..inner };
    }
    let right_w = if inner.width > 90 { 36 } else { 0 };
    let [left, right] = Layout::horizontal([Constraint::Min(30), Constraint::Length(right_w)]).areas(inner);

    let e = &app.engine;
    // Whole-song analysis for the keyboard range, live timeline for the notes.
    let ana = e.analysis.clone().or_else(|| e.timeline.clone());
    let tl = e.timeline.clone();
    let semis = e.settings.pitch_semitones;
    let voices = focus_voices(app);

    // Keyboard size and range.
    let kw: u16 = if left.width >= 7 * 4 * 3 { 4 } else { 3 };
    let octaves = ((left.width / (7 * kw)) as i32).clamp(2, 5);
    let (mut lo, mut hi) = (48, 48 + octaves * 12);
    if let Some(a) = &ana {
        let range = |vs: &[u8]| -> Option<(i32, i32)> {
            let ns: Vec<i32> = a.notes.iter().filter(|n| vs.contains(&n.voice) && !a.is_percussive(n)).map(|n| a.note_number(n) + semis).collect();
            Some((*ns.iter().min()?, *ns.iter().max()?))
        };
        // Follow the selected channels; if they span too much, centre on the melody.
        let mut r = range(&voices);
        if let Some((mn, mx)) = r {
            if (mx - mn) / 12 + 1 > octaves {
                r = melody_voice(a).and_then(|m| range(&[m])).or(r);
            }
        }
        if let Some((mn, mx)) = r {
            let mid = (mn + mx) / 2;
            lo = ((mid - octaves * 6).div_euclid(12) * 12).clamp(12, 108 - octaves * 12);
            if mn < lo {
                lo = (mn.div_euclid(12) * 12).max(12);
            }
            hi = lo + octaves * 12;
        }
    }
    let kb = Keyboard { lo, hi, kw };
    let kb_w = kb.width();
    let x0 = left.x + left.width.saturating_sub(kb_w) / 2;
    let kb_h = 4u16;
    let fall_h = left.height.saturating_sub(kb_h + 1);
    let fall_top = left.y;
    let kb_y = left.y + fall_h + 1;

    // Notes sounding now (live, from the DSP).
    let mut pressed: Vec<(i32, Color, bool)> = Vec::new();
    // The player's keys first (judged right/wrong), then the notes being waited for.
    let fb = pr.feedback(std::time::Duration::from_millis(600));
    for k in pr.held() {
        let col = match fb.iter().rev().find(|x| x.0 == k).map(|x| x.1) {
            Some(true) => Color::Rgb(61, 220, 132),
            Some(false) => Color::Rgb(255, 93, 93),
            None => Color::Rgb(140, 170, 255),
        };
        pressed.push((k, col, false));
    }
    for &k in pr.due() {
        if pr.ignore_octave {
            for n in (lo..hi).filter(|n| n.rem_euclid(12) == k.rem_euclid(12)) {
                pressed.push((n, YELLOW, false));
            }
        } else {
            pressed.push((k, YELLOW, false));
        }
    }
    for v in &voices {
        let info = &vis.voices[*v as usize];
        if voice_is_percussive(info, ana.as_deref()) || info.env == 0 {
            continue;
        }
        if let Some(m) = voice_note(info, ana.as_deref(), semis) {
            pressed.push((m.round() as i32, CH_COLORS[*v as usize], info.releasing));
        }
    }

    let buf = f.buffer_mut();

    // Falling notes.
    if fall_h >= 3 {
        // Guide lines at every C and beat lines.
        for n in (lo..hi).filter(|n| n % 12 == 0) {
            let x = x0 + kb.white_index(n) * kw;
            for y in 0..fall_h {
                put(buf, x, fall_top + y, "▏", Color::Rgb(34, 37, 46), None);
            }
        }
        if let Some(a) = &tl {
            if let Some(bpm) = a.bpm {
                let beat = (32000.0 * 60.0 / bpm) as i64;
                let pos = vis.song_pos as i64;
                let first = (pos / beat + 1) * beat;
                let mut t = first;
                while t - pos < WINDOW {
                    let row = fall_h as i64 - 1 - (t - pos) * fall_h as i64 / WINDOW;
                    if row >= 0 {
                        for x in 0..kb_w {
                            if let Some(c) = buf.cell_mut((x0 + x, fall_top + row as u16)) {
                                if c.symbol() == " " {
                                    c.set_symbol("┈");
                                    c.set_fg(Color::Rgb(34, 37, 46));
                                }
                            }
                        }
                    }
                    t += beat;
                }
            }
            for (s, en, n) in a.upcoming_notes(vis.song_pos, 0, WINDOW as u64) {
                if !voices.contains(&n.voice) || a.is_percussive(n) {
                    continue;
                }
                let key = a.note_number(n) + semis;
                if key < lo || key >= hi {
                    continue;
                }
                let s = s.max(0);
                let en = en.min(WINDOW);
                if en <= 0 || s >= WINDOW {
                    continue;
                }
                let row_of = |t: i64| fall_h as i64 - 1 - t * fall_h as i64 / WINDOW;
                let (r_bottom, r_top) = (row_of(s), row_of(en.max(s + 1)));
                let (c0, c1) = kb.columns(key);
                let col = CH_COLORS[n.voice as usize];
                for r in r_top.max(0)..=r_bottom.min(fall_h as i64 - 1) {
                    for c in c0..=c1 {
                        put(buf, x0 + c, fall_top + r as u16, "█", col, None);
                    }
                }
                // Name in the note head (the bottom end reaches the keys first).
                if r_bottom >= 0 && r_bottom < fall_h as i64 && c1 > c0 {
                    let name = pitch_class_name(key, app.notation, true);
                    let short: String = name.chars().take((c1 - c0 + 1) as usize).collect();
                    for (i, ch) in short.chars().enumerate() {
                        if let Some(cell) = buf.cell_mut((x0 + c0 + i as u16, fall_top + r_bottom as u16)) {
                            cell.set_symbol(&ch.to_string());
                            cell.set_fg(BG);
                            cell.set_bg(col);
                        }
                    }
                }
            }
        } else {
            buf.set_string(x0 + 2, fall_top + fall_h / 2, tr("Cargando…"), Style::new().fg(DIM));
        }
    }
    // "Now" line.
    for x in 0..kb_w {
        put(buf, x0 + x, kb_y - 1, "▁", ACCENT, None);
    }

    // Big keyboard.
    let press_of = |n: i32| pressed.iter().find(|p| p.0 == n).map(|p| if p.2 { super::draw::dim(p.1) } else { p.1 });
    for n in lo..hi {
        if is_black_key(n) {
            continue;
        }
        let x = x0 + kb.white_index(n) * kw;
        let bg = press_of(n).unwrap_or(KEY_WHITE);
        for row in 0..3u16 {
            for c in 0..kw {
                let sym = if c == 0 { "▏" } else { " " };
                put(buf, x + c, kb_y + row, sym, Color::Rgb(140, 143, 154), Some(bg));
            }
        }
        // Octave number only on each Do/C, so the row stays readable.
        let label = if n % 12 == 0 { note_name(n, app.notation) } else { pitch_class_name(n, app.notation, kw < 4).to_string() };
        let label: String = label.chars().take(kw as usize).collect();
        let is_c = n % 12 == 0;
        buf.set_string(x, kb_y + 3, format!("{label:<w$}", w = kw as usize), Style::new().fg(if is_c { FG } else { DIM }).add_modifier(if is_c { Modifier::BOLD } else { Modifier::empty() }));
        if let Some(col) = press_of(n) {
            buf.set_string(x, kb_y + 3, format!("{label:<w$}", w = kw as usize), Style::new().fg(col).add_modifier(Modifier::BOLD));
        }
    }
    for n in lo..hi {
        if !is_black_key(n) {
            continue;
        }
        let x = x0 + kb.white_index(n) * kw;
        let bg = press_of(n).unwrap_or(KEY_BLACK);
        for row in 0..2u16 {
            put(buf, x.saturating_sub(1), kb_y + row, " ", FG, Some(bg));
            put(buf, x, kb_y + row, " ", FG, Some(bg));
        }
    }

    if right_w > 0 {
        draw_side(f, app, vis, ana.as_deref(), tl.as_deref(), &pressed, right);
    }
}

fn draw_side(f: &mut Frame, app: &App, vis: &VisState, ana: Option<&Analysis>, tl: Option<&Analysis>, pressed: &[(i32, Color, bool)], area: Rect) {
    let buf = f.buffer_mut();
    let x = area.x + 1;
    let mut y = area.y;
    buf.set_string(x, y, tr("Ahora"), Style::new().fg(DIM));
    y += 1;
    let mut cx = x;
    if pressed.is_empty() {
        buf.set_string(cx, y, "—", Style::new().fg(FAINT));
    }
    let mut sorted = pressed.to_vec();
    sorted.sort_by_key(|p| -p.0);
    for (n, col, _) in &sorted {
        let s = note_name(*n, app.notation);
        if cx + s.chars().count() as u16 + 2 > area.x + area.width {
            break;
        }
        buf.set_string(cx, y, &s, Style::new().fg(*col).add_modifier(Modifier::BOLD));
        cx += s.chars().count() as u16 + 2;
    }
    y += 2;

    // Upcoming notes of the followed voice.
    let follow = app.focus.or_else(|| ana.and_then(melody_voice));
    let mut upcoming: Vec<i32> = Vec::new();
    if let (Some(a), Some(v)) = (tl, follow) {
        let mut list: Vec<(i64, i32)> = a
            .upcoming_notes(vis.song_pos, 0, 32000 * 8)
            .into_iter()
            .filter(|(s, _, n)| n.voice == v && *s > 0 && n.keyed && !a.is_percussive(n))
            .map(|(s, _, n)| (s, a.note_number(n) + app.engine.settings.pitch_semitones))
            .collect();
        list.sort_by_key(|x| x.0);
        upcoming = list.into_iter().map(|x| x.1).take(12).collect();
    }
    let who = follow.map(|v| trf!("Siguientes (canal {})", v + 1)).unwrap_or(tr("Siguientes").into());
    buf.set_string(x, y, who, Style::new().fg(DIM));
    y += 1;
    let col = follow.map(|v| CH_COLORS[v as usize]).unwrap_or(FG);
    let mut cx = x;
    let mut lines = 0;
    for n in &upcoming {
        let s = note_name(*n, app.notation);
        let w = s.chars().count() as u16 + 1;
        if cx + w > area.x + area.width {
            lines += 1;
            if lines >= 2 {
                break;
            }
            cx = x;
            y += 1;
        }
        buf.set_string(cx, y, &s, Style::new().fg(col));
        cx += w;
    }
    y += 2;

    // Grand staff: one text row per staff step. Full range A5..E2 when there is
    // room, otherwise just the two staves (F5..G2).
    let avail = (area.y + area.height).saturating_sub(y + 2);
    let span: i32 = if avail >= 25 { 12 } else if avail >= 21 { 10 } else { 0 };
    if span > 0 {
        let top = y + 1;
        let width = area.width.saturating_sub(2);
        let row_of = move |p: i32| top + (span - p.clamp(-span, span)) as u16;
        buf.set_string(x, y, tr("Pentagrama"), Style::new().fg(DIM));
        for p in [10, 8, 6, 4, 2, -2, -4, -6, -8, -10] {
            for c in 0..width {
                put(buf, x + c, row_of(p), "─", Color::Rgb(90, 95, 110), None);
            }
        }
        buf.set_string(x, row_of(4), tr("Sol"), Style::new().fg(DIM));
        buf.set_string(x, row_of(-4), tr("Fa"), Style::new().fg(DIM));
        let draw_note = |n: i32, col: Color, cx: u16, buf: &mut ratatui::buffer::Buffer| {
            let (p, sharp) = staff_position(n);
            // Ledger lines.
            let ledgers: Vec<i32> = if p >= 12 {
                (12..=p).step_by(2).collect()
            } else if p <= -12 {
                (p..=-12).filter(|q| q % 2 == 0).collect()
            } else if p == 0 || p == 1 || p == -1 {
                vec![0]
            } else {
                vec![]
            };
            for q in ledgers {
                if (-span..=span).contains(&q) {
                    put(buf, cx - 1, row_of(q), "─", Color::Rgb(140, 145, 160), None);
                    put(buf, cx + 1, row_of(q), "─", Color::Rgb(140, 145, 160), None);
                }
            }
            put(buf, cx, row_of(p), "●", col, None);
            if sharp {
                put(buf, cx - 1, row_of(p), "♯", col, None);
            }
        };
        let now_x = x + 6;
        for (n, col, _) in &sorted {
            draw_note(*n, *col, now_x, buf);
        }
        put(buf, now_x + 2, row_of(0), "┊", FAINT, None);
        for (i, n) in upcoming.iter().take(((width.saturating_sub(10)) / 3) as usize).enumerate() {
            draw_note(*n, super::draw::dim(col), now_x + 4 + i as u16 * 3, buf);
        }
        y = row_of(-span) + 2;
    }
    let s = &app.engine.settings;
    if y < area.y + area.height {
        buf.set_string(x, y, trf!("Tempo de práctica {}%", format!("{:.0}", s.tempo * 100.0)), Style::new().fg(if (s.tempo - 1.0).abs() > 1e-6 { YELLOW } else { DIM }));
    }
}
