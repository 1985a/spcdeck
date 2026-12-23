//! Drawing of the terminal interface.

use spcdeck_i18n::{tr, trf};
use super::learn;
use super::{App, ExportDialog, Overlay, View, CH_COLORS};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use ratatui::Frame;
use spcdeck_engine::spc_tools::notes::{is_black_key, note_name};
use spcdeck_engine::{format_time, voice_is_percussive, voice_note, LoopMode, VisState};

pub const BG: Color = Color::Rgb(12, 13, 17);
pub const FG: Color = Color::Rgb(213, 215, 222);
pub const DIM: Color = Color::Rgb(125, 130, 146);
pub const FAINT: Color = Color::Rgb(58, 63, 76);
pub const ACCENT: Color = Color::Rgb(51, 209, 240);
pub const YELLOW: Color = Color::Rgb(255, 210, 61);
pub const GREEN: Color = Color::Rgb(61, 220, 132);
pub const RED: Color = Color::Rgb(255, 93, 93);
pub const KEY_WHITE: Color = Color::Rgb(206, 209, 218);
pub const KEY_BLACK: Color = Color::Rgb(30, 32, 40);

pub fn panel(title: &str) -> Block<'static> {
    Block::bordered()
        .border_style(Style::new().fg(FAINT))
        .title(Span::styled(format!(" {title} "), Style::new().fg(ACCENT)))
        .style(Style::new().bg(BG).fg(FG))
}

pub fn put(buf: &mut Buffer, x: u16, y: u16, sym: &str, fg: Color, bg: Option<Color>) {
    if let Some(c) = buf.cell_mut((x, y)) {
        c.set_symbol(sym);
        c.set_fg(fg);
        if let Some(b) = bg {
            c.set_bg(b);
        }
    }
}

pub fn draw(f: &mut Frame, app: &App) {
    let area = f.area();
    f.render_widget(Block::new().style(Style::new().bg(BG).fg(FG)), area);
    let vis = app.engine.vis();
    let bottom_h = if area.height >= 40 { 12 } else { 0 };
    let [header, transport, main, bottom, keys] =
        Layout::vertical([Constraint::Length(1), Constraint::Length(2), Constraint::Min(8), Constraint::Length(bottom_h), Constraint::Length(1)]).areas(area);
    draw_header(f, app, header);
    draw_transport(f, app, &vis, transport);
    match app.view {
        View::Channels => draw_channels(f, app, &vis, main),
        View::Roll => draw_roll(f, app, &vis, main),
        View::Learn => learn::draw_learn(f, app, &vis, main),
        View::Registers => draw_registers(f, &vis, main),
    }
    if bottom_h > 0 {
        let [l, m, r] = Layout::horizontal([Constraint::Percentage(36), Constraint::Percentage(34), Constraint::Percentage(30)]).areas(bottom);
        draw_playlist(f, app, l);
        draw_dsp(f, app, m);
        draw_info(f, app, r);
    }
    draw_keybar(f, app, keys);
    match &app.overlay {
        Overlay::Help => draw_help(f, area),
        Overlay::Export(d) => draw_export(f, d, area),
        Overlay::None => {}
    }
}

fn draw_header(f: &mut Frame, app: &App, area: Rect) {
    let e = &app.engine;
    let (title, game) = match &e.song {
        Some(s) => (s.title(), [s.spc.tags.game.as_str(), s.spc.tags.artist.as_str()].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(" · ")),
        None => ("—".into(), String::new()),
    };
    let bpm = e.analysis.as_ref().and_then(|a| a.bpm).map(|b| format!(" · ♩ {b:.0}")).unwrap_or_default();
    let audio = if e.has_audio() { trf!("{} Hz", e.output_rate) } else { tr("sin audio").into() };
    let left = vec![
        Span::styled(tr(" SPC Deck "), Style::new().bg(ACCENT).fg(BG).add_modifier(Modifier::BOLD)),
        Span::styled(" │ ", Style::new().fg(FAINT)),
        Span::styled(title, Style::new().fg(FG).add_modifier(Modifier::BOLD)),
        Span::styled(if game.is_empty() { String::new() } else { format!("  {game}") }, Style::new().fg(DIM)),
    ];
    let right = Line::from(vec![
        Span::styled(trf!("32 kHz→{audio} · ", audio), Style::new().fg(DIM)),
        Span::styled(e.settings.interpolation.name(), Style::new().fg(ACCENT)),
        Span::styled(format!("{bpm} "), Style::new().fg(DIM)),
    ])
    .right_aligned();
    f.render_widget(Paragraph::new(Line::from(left)), area);
    f.render_widget(Paragraph::new(right), area);
}

fn loop_label(mode: LoopMode) -> String {
    match mode {
        LoopMode::Count(n) => trf!("bucle ×{n}", n),
        LoopMode::Infinite => tr("bucle ∞").into(),
        LoopMode::Tags => tr("duración ID666").into(),
    }
}

fn draw_transport(f: &mut Frame, app: &App, vis: &VisState, area: Rect) {
    let e = &app.engine;
    let plan = e.plan();
    let pos = vis.song_pos;
    let (total, frac) = match plan.and_then(|p| p.total()) {
        Some(t) if t > 0 => (format_time(t), (pos as f64 / t as f64).min(1.0)),
        _ => {
            let l = e.analysis.as_ref().and_then(|a| a.song_loop);
            let frac = l.map(|l| if pos < l.start { 0.0 } else { ((pos - l.start) % l.length) as f64 / l.length as f64 }).unwrap_or(0.0);
            ("∞".into(), frac)
        }
    };
    let icon = if vis.finished {
        Span::styled("■", Style::new().fg(DIM))
    } else if vis.paused {
        Span::styled("⏸", Style::new().fg(YELLOW))
    } else {
        Span::styled("▶", Style::new().fg(GREEN))
    };
    let bar_w = area.width.saturating_sub(70).clamp(10, 70) as usize;
    let filled = ((bar_w as f64) * frac) as usize;
    let mut bar = vec![Span::styled("━".repeat(filled), Style::new().fg(FG))];
    bar.push(Span::styled("●", Style::new().fg(Color::White)));
    bar.push(Span::styled("─".repeat(bar_w.saturating_sub(filled)), Style::new().fg(FAINT)));
    let mut l1 = vec![icon, Span::raw(format!("  {}  ", format_time(pos)))];
    l1.extend(bar);
    l1.push(Span::raw(format!("  {total}   ")));
    let lp = loop_label(e.settings.loop_mode);
    l1.push(Span::styled(lp, Style::new().fg(YELLOW)));
    if let Some(l) = e.analysis.as_ref().and_then(|a| a.song_loop) {
        l1.push(Span::styled(trf!(" (intro {} + {})", format_time(l.start), format_time(l.length)), Style::new().fg(DIM)));
    } else if e.analyzing {
        l1.push(Span::styled(tr(" (analizando…)"), Style::new().fg(DIM)));
    }
    let ab = match e.settings.ab {
        Some((a, b)) if b == u64::MAX => format!("   A–B: {} → ?", format_time(a)),
        Some((a, b)) => format!("   A–B: {} → {}", format_time(a), format_time(b)),
        None => String::new(),
    };
    l1.push(Span::styled(ab, Style::new().fg(ACCENT)));

    let s = &e.settings;
    let mut l2 = vec![Span::styled(
        trf!("   tono {} st · velocidad {}% · tempo {}% · volumen {}% · {}{}", format!("{:+}", s.pitch_semitones), format!("{:.0}", s.speed * 100.0), format!("{:.0}", s.tempo * 100.0), format!("{:.0}", s.volume.clamp(0.0, 1.0).cbrt() * 100.0), e.playlist.repeat.name(), if e.playlist.shuffle { tr(" · aleatorio") } else { "" }),
        Style::new().fg(DIM),
    )];
    if let Some((m, t)) = &app.message {
        if t.elapsed().as_secs() < 6 {
            l2.push(Span::styled(format!("   {m}"), Style::new().fg(YELLOW)));
        }
    }
    f.render_widget(Paragraph::new(vec![Line::from(l1), Line::from(l2)]), area);
}

/// Range of MIDI notes shown on the small keyboards for a given width.
pub fn keyboard_range(width: u16) -> (i32, i32) {
    let octaves = ((width as i32) / 12).clamp(2, 7);
    let start = match octaves {
        7 => 24,
        6 => 24,
        5 => 36,
        4 => 36,
        3 => 48,
        _ => 48,
    };
    (start, start + octaves * 12)
}

fn draw_channels(f: &mut Frame, app: &App, vis: &VisState, area: Rect) {
    let block = panel(&trf!("{}  [Tab] cambia vista", View::Channels.title()));
    let inner = block.inner(area);
    f.render_widget(block, area);
    let e = &app.engine;
    let ana = e.analysis.as_deref();
    let left_w = 16u16;
    let right_w = 22u16;
    let kb_w = inner.width.saturating_sub(left_w + right_w + 2);
    let (lo, hi) = keyboard_range(kb_w);
    let kb_x = inner.x + left_w;
    let (spacing, kb_rows) = if inner.height > 8 * 3 {
        (3, 2)
    } else if inner.height > 8 * 2 {
        (2, 2)
    } else {
        (1, 1)
    };
    let buf = f.buffer_mut();
    // Ruler with octave labels.
    buf.set_string(inner.x, inner.y, tr(" #  ●  MS nota"), Style::new().fg(DIM));
    for n in (lo..hi).step_by(12) {
        let x = kb_x + (n - lo) as u16;
        buf.set_string(x, inner.y, note_name(n, app.notation), Style::new().fg(DIM));
    }
    buf.set_string(kb_x + (hi - lo) as u16 + 2, inner.y, tr("nivel     sample"), Style::new().fg(DIM));
    let mute = e.settings.effective_mute();
    for v in 0..8usize {
        let y = inner.y + 1 + (v as u16) * spacing;
        if y >= inner.y + inner.height {
            break;
        }
        let info = &vis.voices[v];
        let color = CH_COLORS[v];
        let muted = mute & (1 << v) != 0;
        let note = voice_note(info, ana, e.settings.pitch_semitones);
        let perc = voice_is_percussive(info, ana);
        let sounding = note.is_some() && info.env > 0;
        let ncol = if sounding && !muted { color } else { FAINT };
        buf.set_string(inner.x, y, format!(" {} ", v + 1), Style::new().fg(DIM));
        buf.set_string(inner.x + 3, y, "●", Style::new().fg(if muted { FAINT } else { color }));
        buf.set_string(inner.x + 6, y, "M", Style::new().fg(if e.settings.mute_mask & (1 << v) != 0 { RED } else { FAINT }));
        buf.set_string(inner.x + 7, y, "S", Style::new().fg(if e.settings.solo == Some(v as u8) { YELLOW } else { FAINT }));
        let label = match note {
            Some(_) if perc => "✕".to_string(),
            Some(n) => note_name(n.round() as i32, app.notation),
            None => "—".into(),
        };
        buf.set_string(inner.x + 9, y, format!("{label:<5}"), Style::new().fg(ncol).add_modifier(Modifier::BOLD));
        // Keyboard, one column per semitone. With room for two rows, the top row
        // holds the black keys and the bottom row the white keys' lower part.
        let sep = Color::Rgb(150, 153, 164);
        for n in lo..hi {
            let x = kb_x + (n - lo) as u16;
            let pressed = sounding && !perc && note.map(|m| m.round() as i32 == n).unwrap_or(false);
            let key_col = if pressed {
                if muted || info.releasing {
                    dim(color)
                } else {
                    color
                }
            } else {
                KEY_BLACK
            };
            let edge = matches!(n.rem_euclid(12), 4 | 11);
            if kb_rows == 1 {
                if is_black_key(n) {
                    put(buf, x, y, "▀", key_col, Some(KEY_WHITE));
                } else {
                    let bg = if pressed { key_col } else { KEY_WHITE };
                    put(buf, x, y, if edge { "▕" } else { " " }, sep, Some(bg));
                }
            } else if is_black_key(n) {
                put(buf, x, y, "█", key_col, Some(KEY_WHITE));
                put(buf, x, y + 1, "▏", sep, Some(KEY_WHITE));
            } else {
                let bg = if pressed { key_col } else { KEY_WHITE };
                put(buf, x, y, if edge { "▕" } else { " " }, sep, Some(bg));
                put(buf, x, y + 1, if edge { "▕" } else { " " }, sep, Some(bg));
            }
        }
        // Percussion lights a marker at the left of the keyboard instead.
        if perc && sounding {
            put(buf, kb_x.saturating_sub(1), y, "◆", color, None);
        }
        let mx = kb_x + (hi - lo) as u16 + 2;
        let lvl = (vis.voice_levels[v] * 10.0).round().clamp(0.0, 10.0) as usize;
        buf.set_string(mx, y, "▮".repeat(lvl), Style::new().fg(if muted { FAINT } else { color }));
        buf.set_string(mx + lvl as u16, y, "▯".repeat(10 - lvl), Style::new().fg(FAINT));
        let src = match spcdeck_engine::instrument_label(ana, info.srcn) {
            Some(k) => format!("{:02X} {}", info.srcn, k),
            None => format!("SRC {:02X}", info.srcn),
        };
        let room = (inner.x + inner.width).saturating_sub(mx + 11) as usize;
        buf.set_string(mx + 11, y, src.chars().take(room).collect::<String>(), Style::new().fg(DIM));
        if kb_rows == 2 && y + 1 < inner.y + inner.height {
            let env = (info.env as usize * 10 / 0x7FF).min(10);
            buf.set_string(mx, y + 1, format!("env {:<10}", "▪".repeat(env)), Style::new().fg(FAINT));
        }
    }
}

pub fn dim(c: Color) -> Color {
    match c {
        Color::Rgb(r, g, b) => Color::Rgb(r / 2, g / 2, b / 2),
        o => o,
    }
}

fn draw_roll(f: &mut Frame, app: &App, vis: &VisState, area: Rect) {
    let block = panel(&trf!("{}  · {} s visibles  [z Z] zoom", View::Roll.title(), format!("{:.0}", app.roll_secs)));
    let inner = block.inner(area);
    f.render_widget(block, area);
    let Some(a) = app.engine.timeline.clone() else {
        f.render_widget(Paragraph::new(tr("  Cargando…")).style(Style::new().fg(DIM)), inner);
        return;
    };
    let label_w = 6u16;
    let w = inner.width.saturating_sub(label_w) as i64;
    let h = inner.height as i64;
    if w < 10 || h < 4 {
        return;
    }
    let span = (app.roll_secs * 32000.0) as i64;
    let past = span / 4;
    let future = span - past;
    let notes = a.upcoming_notes(vis.song_pos, past as u64, future as u64);
    let tr = app.engine.settings.pitch_semitones;
    let range_src = app.engine.analysis.clone().unwrap_or_else(|| a.clone());
    let pitched: Vec<i32> = range_src.notes.iter().filter(|n| !range_src.is_percussive(n)).map(|n| range_src.note_number(n) + tr).collect();
    let (mut lo, mut hi) = (pitched.iter().copied().min().unwrap_or(48), pitched.iter().copied().max().unwrap_or(84));
    lo = lo.min(hi - h as i32 + 1).max(12);
    hi = hi.max(lo + h as i32 - 1);
    let per_row = ((hi - lo + 1) as f64 / h as f64).max(1.0);
    let buf = f.buffer_mut();
    let row_of = |n: i32| -> i64 { h - 1 - (((n - lo) as f64) / per_row).floor() as i64 };
    // Octave labels and guide lines.
    for n in (lo..=hi).filter(|n| n % 12 == 0) {
        let r = row_of(n);
        if (0..h).contains(&r) {
            let y = inner.y + r as u16;
            buf.set_string(inner.x, y, format!("{:<5}", note_name(n, app.notation)), Style::new().fg(DIM));
            for x in 0..w {
                put(buf, inner.x + label_w + x as u16, y, "·", FAINT, None);
            }
        }
    }
    for (s, e, n) in notes {
        let col = CH_COLORS[n.voice as usize];
        let perc = a.is_percussive(n);
        let key = if perc { lo } else { a.note_number(n) + tr };
        let r = row_of(key);
        if !(0..h).contains(&r) {
            continue;
        }
        let x0 = ((s + past) * w / span).max(0);
        let x1 = ((e + past) * w / span).min(w - 1).max(x0);
        for x in x0..=x1 {
            put(buf, inner.x + label_w + x as u16, inner.y + r as u16, if perc { "▪" } else { "█" }, col, None);
        }
    }
    let now_x = inner.x + label_w + (past * w / span) as u16;
    for y in 0..h {
        if let Some(c) = buf.cell_mut((now_x, inner.y + y as u16)) {
            if c.symbol() == "█" {
                c.set_bg(Color::White);
            } else {
                c.set_symbol("│");
                c.set_fg(Color::White);
            }
        }
    }
}

fn draw_registers(f: &mut Frame, vis: &VisState, area: Rect) {
    let block = panel(View::Registers.title());
    let inner = block.inner(area);
    f.render_widget(block, area);
    let r = &vis.dsp_regs;
    if r.len() < 128 {
        return;
    }
    let mut lines = vec![Line::styled(tr(" CH  VOL-L VOL-R  PITCH  SRCN  ADSR1 ADSR2  GAIN  ENVX  OUTX   estado"), Style::new().fg(DIM))];
    for v in 0..8 {
        let b = v * 16;
        let info = &vis.voices[v];
        let st = if !info.active {
            "—"
        } else if info.releasing {
            tr("liberación")
        } else {
            tr("activa")
        };
        lines.push(Line::from(vec![
            Span::styled(format!(" {}   ", v + 1), Style::new().fg(CH_COLORS[v])),
            Span::raw(format!(
                " {:02X}    {:02X}    {:04X}    {:02X}    {:02X}    {:02X}    {:02X}    {:02X}    {:02X}   {}",
                r[b],
                r[b + 1],
                (r[b + 2] as u16) | ((r[b + 3] as u16 & 0x3F) << 8),
                r[b + 4],
                r[b + 5],
                r[b + 6],
                r[b + 7],
                r[b + 8],
                r[b + 9],
                st
            )),
        ]));
    }
    lines.push(Line::raw(""));
    lines.push(Line::raw(format!(
        " MVOL {:02X}/{:02X}  EVOL {:02X}/{:02X}  FLG {:02X}  KON {:02X}  KOFF {:02X}  ENDX {:02X}",
        r[0x0C], r[0x1C], r[0x2C], r[0x3C], r[0x6C], r[0x4C], r[0x5C], r[0x7C]
    )));
    lines.push(Line::raw(format!(
        " EFB {:02X}  PMON {:02X}  NON {:02X}  EON {:02X}  DIR {:02X}  ESA {:02X}  EDL {:02X}",
        r[0x0D], r[0x2D], r[0x3D], r[0x4D], r[0x5D], r[0x6D], r[0x7D]
    )));
    let fir: Vec<String> = (0..8).map(|i| format!("{:02X}", r[0x0F + i * 0x10])).collect();
    lines.push(Line::raw(format!(" FIR  {}", fir.join(" "))));
    let c = vis.cpu;
    let flags: String = "NVPBHIZC".chars().enumerate().map(|(i, ch)| if c.psw & (0x80 >> i) != 0 { ch } else { '.' }).collect();
    lines.push(Line::raw(""));
    lines.push(Line::raw(format!(" SPC700  PC {:04X}  A {:02X}  X {:02X}  Y {:02X}  SP {:02X}  PSW {}", c.pc, c.a, c.x, c.y, c.sp, flags)));
    let p = vis.ports_out;
    lines.push(Line::raw(trf!(" Puertos de salida  {} {} {} {}", format!("{:02X}", p[0]), format!("{:02X}", p[1]), format!("{:02X}", p[2]), format!("{:02X}", p[3]))));
    f.render_widget(Paragraph::new(lines), inner);
}

fn draw_playlist(f: &mut Frame, app: &App, area: Rect) {
    let e = &app.engine;
    let block = panel(&trf!("Lista ({})", e.playlist.items.len()));
    let inner = block.inner(area);
    f.render_widget(block, area);
    let h = inner.height as usize;
    let start = app.cursor.saturating_sub(h.saturating_sub(1) / 2).min(e.playlist.items.len().saturating_sub(h));
    let mut lines = Vec::new();
    for (i, it) in e.playlist.items.iter().enumerate().skip(start).take(h) {
        let playing = e.playlist.current == Some(i);
        let mark = if playing { "▶ " } else { "  " };
        let dur = it.tag_seconds.map(|s| format_time((s * 32000.0) as u64)).unwrap_or_default();
        let w = inner.width.saturating_sub(10) as usize;
        let title: String = it.title.chars().take(w).collect();
        let mut style = Style::new().fg(if playing { Color::White } else { FG });
        if i == app.cursor {
            style = style.bg(Color::Rgb(29, 42, 68));
        }
        lines.push(Line::from(vec![
            Span::styled(mark, Style::new().fg(GREEN)),
            Span::styled(format!("{title:<w$}"), style),
            Span::styled(format!(" {dur:>5}"), Style::new().fg(DIM)),
        ]));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

fn check(on: bool) -> Span<'static> {
    if on {
        Span::styled("[x]", Style::new().fg(GREEN))
    } else {
        Span::styled("[ ]", Style::new().fg(DIM))
    }
}

fn draw_dsp(f: &mut Frame, app: &App, area: Rect) {
    let s = &app.engine.settings;
    let block = panel("DSP");
    let inner = block.inner(area);
    f.render_widget(block, area);
    let d = s.dsp_options;
    let lab = |t: &str| Span::styled(format!("{t:<14}"), Style::new().fg(DIM));
    let lines = vec![
        Line::from(vec![lab(tr("Interpolación")), Span::styled(format!("◂ {} ▸", s.interpolation.name()), Style::new().fg(ACCENT)), Span::styled("  i", Style::new().fg(FAINT))]),
        Line::from(vec![lab(tr("Tono")), Span::raw(format!("{:+} st", s.pitch_semitones)), Span::styled("        + -", Style::new().fg(FAINT))]),
        Line::from(vec![lab(tr("Velocidad")), Span::raw(format!("{:.0} %", s.speed * 100.0)), Span::styled("       [ ]", Style::new().fg(FAINT))]),
        Line::from(vec![lab(tr("Tempo")), Span::raw(format!("{:.0} %", s.tempo * 100.0)), Span::styled(tr("  (práctica) { }"), Style::new().fg(FAINT))]),
        Line::from(vec![lab(tr("Volumen")), Span::raw(format!("{:.0} %", s.volume.clamp(0.0, 1.0).cbrt() * 100.0)), Span::styled("       v V", Style::new().fg(FAINT))]),
        Line::from(vec![check(s.bass_boost), Span::raw(tr(" graves B   ")), check(s.lowpass), Span::raw(tr(" paso bajo P"))]),
        Line::from(vec![check(s.reverse_stereo), Span::raw(tr(" invertir R "))]),
        Line::from(vec![Span::styled(tr("Desactivar: "), Style::new().fg(DIM)), check(d.disable_echo), Span::raw(tr("eco E ")), check(d.disable_fir), Span::raw("FIR F")]),
        Line::from(vec![Span::raw("  "), check(d.disable_surround), Span::raw(tr("surr U ")), check(d.disable_pmod), Span::raw(tr("pmod M ")), check(d.disable_noise), Span::raw(tr("ruido Y"))]),
        Line::from(vec![Span::raw("  "), check(d.disable_envelope), Span::raw(tr("envolvente X"))]),
    ];
    f.render_widget(Paragraph::new(lines), inner);
}

fn draw_info(f: &mut Frame, app: &App, area: Rect) {
    let block = panel(tr("Canción"));
    let inner = block.inner(area);
    f.render_widget(block, area);
    let e = &app.engine;
    let mut lines = Vec::new();
    let lab = |t: &str| Span::styled(format!("{t:<10}"), Style::new().fg(DIM));
    if let Some(s) = &e.song {
        let t = &s.spc.tags;
        for (k, v) in [(tr("Juego"), &t.game), (tr("Artista"), &t.artist), (tr("Dump"), &t.dumper), (tr("Fecha"), &t.date)] {
            if !v.is_empty() {
                lines.push(Line::from(vec![lab(k), Span::raw(v.clone())]));
            }
        }
    }
    match &e.analysis {
        Some(a) => {
            let lp = match a.song_loop {
                Some(l) => trf!("intro {} + {}", format_time(l.start), format_time(l.length)),
                None => a.end.map(|x| trf!("sin bucle · {}", format_time(x))).unwrap_or(tr("no detectado").into()),
            };
            lines.push(Line::from(vec![lab(tr("Bucle")), Span::raw(lp)]));
            if let Some(b) = a.bpm {
                lines.push(Line::from(vec![lab(tr("Tempo")), Span::raw(format!("~{b:.0} BPM"))]));
            }
            let pitched = a.samples.values().filter(|s| !s.percussive).count();
            lines.push(Line::from(vec![lab(tr("Samples")), Span::raw(trf!("{} ({pitched} melódicos)", a.samples.len(), pitched))]));
        }
        None => lines.push(Line::styled(tr("Analizando…"), Style::new().fg(DIM))),
    }
    lines.push(Line::from(vec![lab(tr("Notación")), Span::raw(match app.notation {
        spcdeck_engine::spc_tools::Notation::Latin => tr("Do Re Mi (N)"),
        spcdeck_engine::spc_tools::Notation::English => "C D E (N)",
    })]));
    f.render_widget(Paragraph::new(lines), inner);
}

fn draw_keybar(f: &mut Frame, app: &App, area: Rect) {
    let keys: &[(&str, &str)] = match app.view {
        View::Learn => &[("␣", "play"), ("←→", tr("buscar")), ("{ }", tr("tempo")), (", .", tr("canal")), ("a", "A–B"), ("N", tr("notación")), (tr("Tab"), tr("vista")), ("?", tr("ayuda")), ("q", tr("salir"))],
        _ => &[("␣", "play"), ("←→", tr("buscar")), ("1-8", tr("silenciar")), ("F1-8", tr("solo")), ("i", tr("interp.")), ("l L", tr("vueltas")), ("b", tr("bucle ∞")), ("a", "A–B"), ("e", tr("exportar")), (tr("Tab"), tr("vista")), ("?", tr("ayuda")), ("q", tr("salir"))],
    };
    let mut spans = Vec::new();
    for (k, d) in keys {
        spans.push(Span::styled(format!(" {k} "), Style::new().bg(Color::Rgb(42, 46, 56)).fg(FG)));
        spans.push(Span::styled(format!(" {d}  "), Style::new().fg(DIM)));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h)
}

fn draw_help(f: &mut Frame, area: Rect) {
    let r = centered(area, 78, 32);
    f.render_widget(Clear, r);
    let block = panel(tr("Ayuda · cualquier tecla para cerrar"));
    let inner = block.inner(r);
    f.render_widget(block, r);
    let rows = [
        (tr("Espacio"), tr("reproducir / pausa")),
        ("← →", tr("retroceder / avanzar 5 s")),
        (tr("↑ ↓  Enter"), tr("moverse en la lista / reproducir")),
        ("n  p  s", tr("siguiente / anterior / detener")),
        ("1-8", tr("silenciar canal")),
        ("F1-F8   0", tr("escuchar solo un canal / quitar silencios")),
        ("i", tr("interpolación: lineal, cúbica, gaussiana, sinc")),
        ("+ -", tr("tono en semitonos")),
        ("[ ]", tr("velocidad (cambia el tono)")),
        ("{ }", tr("tempo sin cambiar el tono (para practicar)")),
        ("v V", tr("volumen")),
        ("l  L", tr("una vuelta más / menos del bucle")),
        ("b", tr("bucle infinito sí/no")),
        ("a  x", tr("marcar A, luego B (repetir tramo) / quitar")),
        ("r", tr("repetir: no, toda la lista, una pista")),
        ("S", tr("aleatorio sí/no")),
        (tr("Tab"), tr("vista: canales, rollo de piano, aprender, registros")),
        (", .", tr("aprender: elegir canal")),
        ("k", tr("practicar con teclado MIDI: apagada, esperar notas, ritmo")),
        ("o  K", tr("práctica: cualquier octava / silenciar la voz que tocas")),
        ("N", tr("notación Do-Re-Mi / C-D-E")),
        ("z Z", tr("rollo de piano: acercar / alejar")),
        ("B P R", tr("graves, paso bajo, invertir estéreo")),
        ("H", tr("volver a los valores de SNES real")),
        ("E F U M Y X", tr("desactivar eco, FIR, surround, pmod, ruido, envolvente")),
        ("e", tr("exportar: WAV, pistas, MIDI, tracker .it, samples")),
        ("q", tr("salir")),
    ];
    let lines: Vec<Line> = rows
        .iter()
        .map(|(k, d)| Line::from(vec![Span::styled(format!("  {k:<14}"), Style::new().fg(ACCENT)), Span::raw(*d)]))
        .collect();
    f.render_widget(Paragraph::new(lines), inner);
}

fn draw_export(f: &mut Frame, d: &ExportDialog, area: Rect) {
    let r = centered(area, 84, 15);
    f.render_widget(Clear, r);
    let block = panel(tr("Exportar"));
    let inner = block.inner(r);
    f.render_widget(block, r);
    let row = |i: usize, content: Vec<Span<'static>>| {
        let mut v = vec![Span::styled(if d.cursor == i { " ▸ " } else { "   " }, Style::new().fg(ACCENT))];
        v.extend(content);
        Line::from(v)
    };
    let lines = vec![
        row(0, vec![check(d.wav), Span::raw(tr(" WAV (mezcla)"))]),
        row(1, vec![check(d.stems), Span::raw(tr(" Pistas por canal (WAV)"))]),
        row(2, vec![check(d.midi), Span::raw(tr(" MIDI (.mid) editable, una pista por canal"))]),
        row(3, vec![check(d.it), Span::raw(tr(" Tracker Impulse (.it): samples, envolventes y notas"))]),
        row(4, vec![check(d.samples), Span::raw(tr(" Samples BRR → WAV (con bucle y nota raíz)"))]),
        row(5, vec![Span::raw(trf!(" Vueltas del bucle  ◂ {} ▸", d.loops))]),
        row(6, vec![Span::raw(trf!(" Frecuencia         ◂ {} Hz ▸", d.rate))]),
        row(7, vec![Span::styled(trf!(" Carpeta: {}", d.dir.display()), Style::new().fg(DIM))]),
        Line::raw(""),
        Line::styled(tr("   ↑↓ elegir · espacio marcar · ←→ cambiar · Enter exportar · Esc cancelar"), Style::new().fg(DIM)),
    ];
    f.render_widget(Paragraph::new(lines), inner);
}

fn color_hex(c: Color, default: &str) -> String {
    match c {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        Color::White => "#ffffff".into(),
        Color::Black => "#000000".into(),
        Color::Gray => "#a0a0a0".into(),
        Color::DarkGray => "#606060".into(),
        _ => default.into(),
    }
}

/// Render a test buffer to standalone HTML (used for screenshots in docs).
pub fn buffer_to_html(buf: &Buffer) -> String {
    let mut s = String::from("<!doctype html><meta charset=utf-8><body style=\"margin:0;background:#0c0d11\"><pre style=\"font:13px/1.25 'JetBrains Mono','DejaVu Sans Mono',monospace;margin:0;padding:12px;color:#d5d7de\">");
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            let c = &buf[(x, y)];
            let mut fg = color_hex(c.fg, "#d5d7de");
            let mut bg = color_hex(c.bg, "transparent");
            if c.modifier.contains(Modifier::REVERSED) {
                std::mem::swap(&mut fg, &mut bg);
            }
            let bold = if c.modifier.contains(Modifier::BOLD) { ";font-weight:700" } else { "" };
            let sym = match c.symbol() {
                "<" => "&lt;",
                ">" => "&gt;",
                "&" => "&amp;",
                other => other,
            };
            s.push_str(&format!("<span style=\"color:{fg};background:{bg}{bold}\">{sym}</span>"));
        }
        s.push('\n');
    }
    s.push_str("</pre>");
    s
}
