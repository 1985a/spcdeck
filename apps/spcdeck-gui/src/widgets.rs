//! Custom-painted widgets: piano keyboards, seek bar, level meters.

use crate::theme::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Painter, Rect, Sense, Stroke, StrokeKind, Ui};
use spcdeck_engine::spc_tools::notes::{is_black_key, note_name_ascii, pitch_class_name};
use spcdeck_engine::spc_tools::Notation;

/// Geometry of a piano keyboard laid over a rectangle.
pub struct KeyLayout {
    pub rect: Rect,
    pub lo: i32,
    pub hi: i32,
    white_w: f32,
}

impl KeyLayout {
    pub fn new(rect: Rect, lo: i32, hi: i32) -> Self {
        let whites = (lo..hi).filter(|n| !is_black_key(*n)).count().max(1);
        KeyLayout { rect, lo, hi, white_w: rect.width() / whites as f32 }
    }
    fn white_index(&self, n: i32) -> usize {
        (self.lo..n).filter(|k| !is_black_key(*k)).count()
    }
    /// Horizontal span of key `n`.
    pub fn span(&self, n: i32) -> (f32, f32) {
        let x = self.rect.left() + self.white_index(n) as f32 * self.white_w;
        if is_black_key(n) {
            let bw = self.white_w * 0.62;
            (x - bw / 2.0, x + bw / 2.0)
        } else {
            (x, x + self.white_w)
        }
    }
    pub fn contains(&self, n: i32) -> bool {
        n >= self.lo && n < self.hi
    }
    /// The key under a point (black keys sit on top of the white ones).
    pub fn key_at(&self, p: egui::Pos2) -> Option<i32> {
        if !self.rect.contains(p) {
            return None;
        }
        let in_black_zone = p.y < self.rect.top() + self.rect.height() * 0.6;
        if in_black_zone {
            if let Some(n) = (self.lo..self.hi).filter(|&n| is_black_key(n)).find(|&n| {
                let (a, b) = self.span(n);
                p.x >= a && p.x < b
            }) {
                return Some(n);
            }
        }
        (self.lo..self.hi).filter(|&n| !is_black_key(n)).find(|&n| {
            let (a, b) = self.span(n);
            p.x >= a && p.x < b
        })
    }
    /// Rectangle of key `n` (the visible part for black keys).
    pub fn key_rect(&self, n: i32) -> Rect {
        let (x0, x1) = self.span(n);
        let bottom = if is_black_key(n) { self.rect.top() + self.rect.height() * 0.6 } else { self.rect.bottom() };
        Rect::from_min_max(pos2(x0, self.rect.top()), pos2(x1, bottom))
    }
}

/// Paint a keyboard. `pressed` lists (note, colour). With `labels`, white keys get
/// their names (octave only on Do/C).
pub fn paint_keyboard(p: &Painter, kl: &KeyLayout, pressed: &[(i32, Color32)], labels: Option<Notation>) {
    let r = kl.rect;
    p.rect_filled(r, 4.0, Color32::from_rgb(44, 47, 58));
    let label_size = (kl.white_w * 0.42).clamp(8.0, 14.0);
    for n in kl.lo..kl.hi {
        if is_black_key(n) {
            continue;
        }
        let (x0, x1) = kl.span(n);
        let col = pressed.iter().find(|q| q.0 == n).map(|q| q.1);
        let key = Rect::from_min_max(pos2(x0 + 0.5, r.top()), pos2(x1 - 0.5, r.bottom()));
        p.rect_filled(key, egui::CornerRadius { nw: 0, ne: 0, sw: 3, se: 3 }, col.unwrap_or(KEY_WHITE));
        if let Some(notation) = labels {
            let text = if n % 12 == 0 { note_name_ascii(n, notation) } else { pitch_class_name(n, notation, true).to_string() };
            let c = if col.is_some() { Color32::from_rgb(15, 16, 20) } else if n % 12 == 0 { Color32::from_rgb(40, 42, 52) } else { Color32::from_rgb(120, 124, 138) };
            if kl.white_w > 14.0 {
                p.text(pos2((x0 + x1) / 2.0, r.bottom() - 4.0), Align2::CENTER_BOTTOM, text, FontId::proportional(label_size), c);
            }
        }
    }
    for n in kl.lo..kl.hi {
        if !is_black_key(n) {
            continue;
        }
        let (x0, x1) = kl.span(n);
        let col = pressed.iter().find(|q| q.0 == n).map(|q| q.1);
        let key = Rect::from_min_max(pos2(x0, r.top()), pos2(x1, r.top() + r.height() * 0.6));
        p.rect_filled(key, egui::CornerRadius { nw: 0, ne: 0, sw: 3, se: 3 }, col.unwrap_or(KEY_BLACK));
    }
}

/// A seek bar. Returns Some(fraction) when the user clicks or drags.
pub fn seek_bar(ui: &mut Ui, frac: f32, ab: Option<(f32, f32)>, loop_start: Option<f32>) -> Option<f32> {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click_and_drag());
    let p = ui.painter();
    let track = Rect::from_center_size(rect.center(), vec2(rect.width(), 6.0));
    p.rect_filled(track, 3.0, LINE);
    let fx = track.left() + track.width() * frac.clamp(0.0, 1.0);
    p.rect_filled(Rect::from_min_max(track.min, pos2(fx, track.bottom())), 3.0, TEXT);
    if let Some(ls) = loop_start {
        let x = track.left() + track.width() * ls;
        p.line_segment([pos2(x, rect.top() + 2.0), pos2(x, rect.bottom() - 2.0)], Stroke::new(1.5, MUTED));
    }
    if let Some((a, b)) = ab {
        for f in [a, b] {
            if (0.0..=1.0).contains(&f) {
                let x = track.left() + track.width() * f;
                p.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(2.0, YELLOW));
            }
        }
    }
    p.circle_filled(pos2(fx, track.center().y), if resp.hovered() || resp.dragged() { 7.0 } else { 5.0 }, Color32::WHITE);
    if resp.clicked() || resp.drag_stopped() {
        if let Some(pos) = resp.interact_pointer_pos() {
            return Some(((pos.x - track.left()) / track.width()).clamp(0.0, 1.0));
        }
    }
    None
}

/// Horizontal level bar.
pub fn level_bar(p: &Painter, rect: Rect, level: f32, color: Color32) {
    p.rect_filled(rect, 3.0, LINE);
    let w = rect.width() * level.clamp(0.0, 1.0);
    p.rect_filled(Rect::from_min_size(rect.min, vec2(w, rect.height())), 3.0, color);
}

/// Small rounded "chip" toggle. Returns true when clicked.
pub fn chip(ui: &mut Ui, on: bool, text: &str, on_color: Color32) -> bool {
    chip_response(ui, on, text, on_color).clicked()
}

/// A [`chip`] that explains itself on hover.
pub fn chip_tip(ui: &mut Ui, on: bool, text: &str, on_color: Color32, tip: &str) -> bool {
    chip_response(ui, on, text, on_color).on_hover_text(tip).clicked()
}

fn chip_response(ui: &mut Ui, on: bool, text: &str, on_color: Color32) -> egui::Response {
    let font = FontId::proportional(13.0);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font.clone(), TEXT);
    let size = vec2(galley.size().x + 22.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let p = ui.painter();
    let (bg, fg, border) = if on { (on_color, Color32::from_rgb(15, 16, 20), on_color) } else { (Color32::from_rgb(28, 30, 38), Color32::from_rgb(195, 198, 209), Color32::from_rgb(44, 47, 58)) };
    let bg = if resp.hovered() && !on { Color32::from_rgb(36, 39, 49) } else { bg };
    p.rect_filled(rect, 14.0, bg);
    p.rect_stroke(rect, 14.0, Stroke::new(1.0, border), StrokeKind::Inside);
    p.text(rect.center(), Align2::CENTER_CENTER, text, font, fg);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Section caption.
pub fn caption(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).size(12.0).color(MUTED));
}

/// One line of text in a fixed width: if it does not fit it scrolls by itself
/// (pause, slide to the end, pause, slide back) and the cut edge fades out.
/// The space taken never depends on the text, so nothing around it moves.
pub fn marquee(ui: &mut Ui, text: &str, font: FontId, color: Color32, width: f32, bg: Color32) {
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, color);
    let (rect, _) = ui.allocate_exact_size(vec2(width.max(1.0), galley.size().y), Sense::hover());
    let overflow = galley.size().x - rect.width();
    let mut offset = 0.0f32;
    if overflow > 0.0 {
        let time = ui.input(|i| i.time);
        let pause = 1.5;
        let travel = overflow as f64 / 35.0;
        let cycle = 2.0 * (travel + pause);
        let t = time % cycle;
        let f = if t < pause {
            0.0
        } else if t < pause + travel {
            (t - pause) / travel
        } else if t < 2.0 * pause + travel {
            1.0
        } else {
            (1.0 - (t - 2.0 * pause - travel) / travel).max(0.0)
        };
        offset = f as f32 * overflow;
        ui.ctx().request_repaint();
    }
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    p.galley(pos2(rect.left() - offset, rect.top()), galley, color);
    if overflow > 0.0 {
        // Fade on the side where text is hidden.
        let fade = 18.0;
        for k in 0..12 {
            let a = (k as f32 / 11.0 * 255.0) as u8;
            let c = Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), a);
            let w = fade / 12.0;
            if offset < overflow - 0.5 {
                let x = rect.right() - fade + k as f32 * w;
                p.rect_filled(Rect::from_min_max(pos2(x, rect.top()), pos2(x + w + 0.5, rect.bottom())), 0.0, c);
            }
            if offset > 0.5 {
                let x = rect.left() + fade - (k as f32 + 1.0) * w;
                p.rect_filled(Rect::from_min_max(pos2(x, rect.top()), pos2(x + w + 0.5, rect.bottom())), 0.0, c);
            }
        }
    }
}
