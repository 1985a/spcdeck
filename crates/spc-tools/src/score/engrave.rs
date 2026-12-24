//! Engraved study score for the PDF: a piano grand staff (treble from middle C
//! up, bass below), two bars per system and four systems per page, with
//! noteheads, stems, beams, ties, accidentals and rests drawn from Noto Music.
use super::Note;
use crate::{music_glyphs as glyph, notes::is_black_key};
use spcdeck_i18n::trf;
use std::{
    collections::{BTreeMap, HashMap},
    fmt::Write,
};

type Glyph = (&'static str, (i32, i32, i32, i32));

/// Staff space in points, and in the font's units.
const SP: f64 = 5.5;
const S: f64 = SP / 244.;
/// Font y of the bottom staff line.
const LINE1: f64 = 12.;
const LEFT: f64 = 40.;
const RIGHT: f64 = 559.;
const NOTES_X: f64 = 86.;
const BAR_W: f64 = (RIGHT - NOTES_X) / 2.;
const FIRST_TREBLE: f64 = 690.;
const SYSTEM_H: f64 = 176.;
const GAP: f64 = 10. * SP;
const STAFF_H: f64 = 4. * SP;
const STEPS_PER_BAR: u64 = 16;
const BARS_PER_SYSTEM: u64 = 2;
const SYSTEMS_PER_PAGE: u64 = 4;
const STEM: f64 = 3.5 * SP;

const GLYPHS: [(&str, Glyph); 16] = [
    ("Gc", glyph::G_CLEF),
    ("Fc", glyph::F_CLEF),
    ("Hb", glyph::HEAD_BLACK),
    ("Hh", glyph::HEAD_HALF),
    ("Hw", glyph::WHOLE),
    ("Rw", glyph::REST_WHOLE),
    ("Rh", glyph::REST_HALF),
    ("Rq", glyph::REST_QUARTER),
    ("R8", glyph::REST_EIGHTH),
    ("R16", glyph::REST_16TH),
    ("Sh", glyph::SHARP),
    ("Na", glyph::NATURAL),
    ("F8", glyph::FLAG_8TH),
    ("F16", glyph::FLAG_16TH),
    ("Br", glyph::BRACE),
    ("Qn", glyph::QUARTER_NOTE),
];

fn bounds(name: &str) -> (f64, f64, f64, f64) {
    let (_, (a, b, c, d)) = GLYPHS.iter().find(|g| g.0 == name).expect("glyph").1;
    (a as f64, b as f64, c as f64, d as f64)
}
fn width(name: &str) -> f64 {
    let (x0, _, x1, _) = bounds(name);
    (x1 - x0) * S
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Accidental {
    Sharp,
    Natural,
}

/// One notated symbol of a staff: a chord, or a rest when `keys` is empty.
#[derive(Clone, Debug)]
struct Item {
    at: u64,
    len: u64,
    keys: Vec<i32>,
    accidentals: Vec<Option<Accidental>>,
    tie_in: bool,
    tie_out: bool,
}

/// Diatonic position (C0 = 0) of a key, spelled with sharps.
fn place(key: i32) -> (i32, bool) {
    let sharp = is_black_key(key);
    let white = key - i32::from(sharp);
    (white.div_euclid(12) * 7 + [0, 0, 1, 1, 2, 3, 3, 4, 4, 5, 5, 6][white.rem_euclid(12) as usize], sharp)
}

/// Split [a, b) into written values that never cross a bar line. Notes may be
/// dotted and syncopated; rests keep to the beat.
fn pieces(mut a: u64, b: u64, rest: bool) -> Vec<(u64, u64)> {
    const NOTE: [(u64, u64); 8] = [(16, 16), (12, 4), (8, 4), (6, 2), (4, 2), (3, 1), (2, 1), (1, 1)];
    const REST: [(u64, u64); 5] = [(16, 16), (8, 8), (4, 4), (2, 2), (1, 1)];
    let mut out = Vec::new();
    while a < b {
        let r = a % STEPS_PER_BAR;
        let values: &[(u64, u64)] = if rest { &REST } else { &NOTE };
        let &(v, _) = values.iter().find(|&&(v, align)| r % align == 0 && a + v <= b && r + v <= STEPS_PER_BAR).unwrap_or(&(1, 1));
        out.push((a, v));
        a += v;
    }
    out
}

fn staff_items(notes: &[&Note], end: u64) -> Vec<Item> {
    let mut chords: BTreeMap<u64, (Vec<i32>, u64)> = BTreeMap::new();
    for n in notes {
        let c = chords.entry(n.on).or_default();
        c.0.push(n.key);
        c.1 = c.1.max(n.off);
    }
    let starts: Vec<u64> = chords.keys().copied().collect();
    let mut out = Vec::new();
    let rests = |out: &mut Vec<Item>, a: u64, b: u64| {
        for (at, len) in pieces(a, b, true) {
            out.push(Item { at, len, keys: Vec::new(), accidentals: Vec::new(), tie_in: false, tie_out: false });
        }
    };
    let mut cursor = 0;
    for (i, (&on, (keys, off))) in chords.iter().enumerate() {
        if on >= end {
            break;
        }
        rests(&mut out, cursor, on);
        let stop = (*off).min(starts.get(i + 1).copied().unwrap_or(end)).min(end).max(on + 1);
        let mut keys = keys.clone();
        keys.sort_unstable();
        keys.dedup();
        let parts = pieces(on, stop, false);
        for (k, &(at, len)) in parts.iter().enumerate() {
            out.push(Item { at, len, keys: keys.clone(), accidentals: Vec::new(), tie_in: k > 0, tie_out: k + 1 < parts.len() });
        }
        cursor = stop;
    }
    rests(&mut out, cursor, end);
    // An accidental lasts until the bar line; a tied note carries its own.
    let mut state: HashMap<i32, bool> = HashMap::new();
    let mut bar = u64::MAX;
    for it in &mut out {
        if it.at / STEPS_PER_BAR != bar {
            bar = it.at / STEPS_PER_BAR;
            state.clear();
        }
        it.accidentals = it
            .keys
            .iter()
            .map(|&k| {
                let (pos, sharp) = place(k);
                if it.tie_in {
                    return None;
                }
                let was = state.insert(pos, sharp).unwrap_or(false);
                match (sharp, was) {
                    (true, false) => Some(Accidental::Sharp),
                    (false, true) => Some(Accidental::Natural),
                    _ => None,
                }
            })
            .collect();
    }
    out
}

/// Beam groups: consecutive flagged notes inside one beat.
fn beam_groups(items: &[Item]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut current: Vec<usize> = Vec::new();
    for (i, it) in items.iter().enumerate() {
        let flagged = !it.keys.is_empty() && it.len < 4;
        let joins = current.last().is_some_and(|&p| {
            let prev = &items[p];
            prev.at + prev.len == it.at && prev.at / 4 == it.at / 4
        });
        if flagged && joins {
            current.push(i);
            continue;
        }
        if current.len() > 1 {
            groups.push(std::mem::take(&mut current));
        }
        current.clear();
        if flagged {
            current.push(i);
        }
    }
    if current.len() > 1 {
        groups.push(current);
    }
    groups
}

/// Written shape of a value: (notehead, beams or flags, dotted).
fn shape(len: u64) -> (&'static str, usize, bool) {
    match len {
        16 => ("Hw", 0, false),
        12 => ("Hh", 0, true),
        8 => ("Hh", 0, false),
        6 => ("Hb", 0, true),
        4 => ("Hb", 0, false),
        3 => ("Hb", 1, true),
        2 => ("Hb", 1, false),
        _ => ("Hb", 2, false),
    }
}

#[derive(Clone, Copy)]
struct Staff {
    bottom: f64,
    base: i32,
}
impl Staff {
    fn y(self, pos: i32) -> f64 {
        self.bottom + f64::from(pos - self.base) * SP / 2.
    }
    fn middle(self) -> i32 {
        self.base + 4
    }
    fn stem_up(self, low: i32, high: i32) -> bool {
        high - self.middle() < self.middle() - low
    }
}

fn n(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

struct Canvas(String);
impl Canvas {
    fn glyph(&mut self, name: &str, x: f64, y: f64, sx: f64, sy: f64) {
        let _ = writeln!(self.0, "q {} 0 0 {} {} {} cm /{name} Do Q", n(sx), n(sy), n(x), n(y));
    }
    /// A glyph placed by its left edge, with font y = 0 at `y`.
    fn put(&mut self, name: &str, left: f64, y: f64) {
        let x0 = bounds(name).0;
        self.glyph(name, left - x0 * S, y, S, S);
    }
    fn line(&mut self, w: f64, x1: f64, y1: f64, x2: f64, y2: f64) {
        let _ = writeln!(self.0, "{} w {} {} m {} {} l S", n(w), n(x1), n(y1), n(x2), n(y2));
    }
    fn rect(&mut self, x: f64, y: f64, w: f64, h: f64) {
        let _ = writeln!(self.0, "{} {} {} {} re f", n(x), n(y), n(w), n(h));
    }
    fn dot(&mut self, x: f64, y: f64) {
        let (r, k) = (0.75, 0.75 * 0.5523);
        let _ = writeln!(
            self.0,
            "{} {} m {} {} {} {} {} {} c {} {} {} {} {} {} c {} {} {} {} {} {} c {} {} {} {} {} {} c f",
            n(x + r), n(y),
            n(x + r), n(y + k), n(x + k), n(y + r), n(x), n(y + r),
            n(x - k), n(y + r), n(x - r), n(y + k), n(x - r), n(y),
            n(x - r), n(y - k), n(x - k), n(y - r), n(x), n(y - r),
            n(x + k), n(y - r), n(x + r), n(y - k), n(x + r), n(y)
        );
    }
    /// A tie from x1 to x2 at height y, curving up (d = 1) or down (d = -1).
    fn tie(&mut self, x1: f64, x2: f64, y: f64, d: f64) {
        let w = x2 - x1;
        if w < 2. {
            return;
        }
        let h = (0.14 * w).clamp(2.2, 5.5);
        let t = 1.;
        let _ = writeln!(
            self.0,
            "{} {} m {} {} {} {} {} {} c {} {} {} {} {} {} c f",
            n(x1), n(y),
            n(x1 + 0.25 * w), n(y + d * h), n(x2 - 0.25 * w), n(y + d * h), n(x2), n(y),
            n(x2 - 0.25 * w), n(y + d * (h - t)), n(x1 + 0.25 * w), n(y + d * (h - t)), n(x1), n(y)
        );
    }
    fn text(&mut self, font: &str, size: f64, x: f64, y: f64, text: &str) {
        let _ = writeln!(self.0, "BT /{font} {} Tf {} {} Td ({}) Tj ET", n(size), n(x), n(y), super::pdf_text(text));
    }
}

fn system_of(at: u64) -> u64 {
    at / (STEPS_PER_BAR * BARS_PER_SYSTEM)
}

/// Where the noteheads of a chord go: positions low to high, each with its
/// horizontal offset (seconds sit on the other side of the stem).
fn heads(item: &Item, up: bool) -> Vec<(i32, f64, Option<Accidental>)> {
    let hw = width(shape(item.len).0);
    let mut hs: Vec<(i32, f64, Option<Accidental>)> = item.keys.iter().zip(&item.accidentals).map(|(&k, &a)| (place(k).0, 0., a)).collect();
    hs.sort_by_key(|h| h.0);
    if up {
        for i in 1..hs.len() {
            if hs[i].0 - hs[i - 1].0 <= 1 && hs[i - 1].1 == 0. {
                hs[i].1 = hw - 0.6;
            }
        }
    } else {
        for i in (0..hs.len().saturating_sub(1)).rev() {
            if hs[i + 1].0 - hs[i].0 <= 1 && hs[i + 1].1 == 0. {
                hs[i].1 = -(hw - 0.6);
            }
        }
    }
    hs
}

/// Column of each accidental, top down, so that close ones do not collide.
fn accidental_columns(hs: &[(i32, f64, Option<Accidental>)]) -> Vec<(i32, Accidental, usize)> {
    let mut columns: Vec<i32> = Vec::new();
    let mut out = Vec::new();
    for &(pos, _, acc) in hs.iter().rev() {
        let Some(acc) = acc else { continue };
        let col = columns.iter().position(|&last| last - pos >= 6).unwrap_or(columns.len());
        if col == columns.len() {
            columns.push(pos);
        } else {
            columns[col] = pos;
        }
        out.push((pos, acc, col));
    }
    out
}

const ACCIDENTAL_W: f64 = 5.8;

fn natural_stem(st: Staff, item: &Item) -> bool {
    let ps = item.keys.iter().map(|&k| place(k).0);
    st.stem_up(ps.clone().min().unwrap_or(0), ps.max().unwrap_or(0))
}

/// Room a symbol needs before and after its notehead's left edge.
fn extents(st: Staff, item: &Item, beamed: bool) -> (f64, f64) {
    if item.keys.is_empty() {
        return if item.len == 16 { (0., 0.) } else { (0., width(rest_glyph(item.len).0)) };
    }
    let (head, flags, dotted) = shape(item.len);
    let hs = heads(item, natural_stem(st, item));
    let cols = accidental_columns(&hs).iter().map(|a| a.2 + 1).max().unwrap_or(0);
    let left_heads = -hs.iter().map(|h| h.1).fold(0., f64::min);
    let left = left_heads + if cols > 0 { 2.5 + cols as f64 * ACCIDENTAL_W } else { 0. };
    let right = hs.iter().map(|h| h.1).fold(0., f64::max)
        + width(head)
        + if dotted { 4.5 } else { 0. }
        + if flags > 0 && !beamed && natural_stem(st, item) { 5.5 } else { 0. };
    (left, right)
}

/// Horizontal places of one system, shared by both staves: every onset gets
/// the room its symbols need, and the rest of the line is shared out by
/// duration, so long notes take more space than short ones.
struct Layout {
    x: HashMap<u64, f64>,
    /// Left boundary and bar line of each bar.
    bars: Vec<(f64, f64)>,
    edge: f64,
}

fn layout(columns: &BTreeMap<u64, (f64, f64)>, end_at: u64, width_avail: f64) -> Layout {
    let cols: Vec<(u64, f64, f64)> = columns.iter().map(|(&at, &(l, r))| (at, l, r)).collect();
    let start = NOTES_X + 5. + cols.first().map(|c| c.1).unwrap_or(0.);
    let avail = NOTES_X + width_avail - start;
    let mut mins = Vec::with_capacity(cols.len());
    let mut ideals = Vec::with_capacity(cols.len());
    for (i, &(at, _, right)) in cols.iter().enumerate() {
        let (next_at, next_left) = cols.get(i + 1).map(|c| (c.0, c.1)).unwrap_or((end_at, 0.));
        let barline = next_at % STEPS_PER_BAR == 0;
        let pad = if barline { 8. } else { 0. };
        mins.push(right + 3. + pad + next_left);
        ideals.push(7.5 * (1. + 0.9 * (next_at.saturating_sub(at).max(1) as f64).log2()) + pad);
    }
    let mut fixed = vec![false; cols.len()];
    let mut k = 1.;
    for _ in 0..cols.len() + 1 {
        let fixed_sum: f64 = mins.iter().zip(&fixed).filter(|p| *p.1).map(|p| p.0).sum();
        let free: f64 = ideals.iter().zip(&fixed).filter(|p| !*p.1).map(|p| p.0).sum();
        k = if free > 0. { ((avail - fixed_sum) / free).max(0.) } else { 0. };
        let mut changed = false;
        for i in 0..cols.len() {
            if !fixed[i] && ideals[i] * k < mins[i] {
                fixed[i] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut adv: Vec<f64> = (0..cols.len()).map(|i| if fixed[i] { mins[i] } else { ideals[i] * k }).collect();
    let total: f64 = adv.iter().sum();
    if total > avail && total > 0. {
        adv.iter_mut().for_each(|a| *a *= avail / total);
    }
    let mut x = HashMap::new();
    let mut bars = Vec::new();
    let mut cur = start;
    let mut bar_left = NOTES_X;
    for (i, &(at, _, _)) in cols.iter().enumerate() {
        x.insert(at, cur);
        cur += adv[i];
        if let Some(&(next_at, next_left, _)) = cols.get(i + 1) {
            if next_at % STEPS_PER_BAR == 0 {
                let line = cur - next_left - 6.;
                bars.push((bar_left, line));
                bar_left = line;
            }
        }
    }
    bars.push((bar_left, cur));
    Layout { x, bars, edge: cur }
}

/// Draw a chord's heads, ledgers, accidentals and dots, and its stem from
/// the heads to `tip` (flags too when it is not beamed). Returns where a
/// tie leaving it starts.
fn chord(c: &mut Canvas, st: Staff, item: &Item, x: f64, up: bool, tip: f64, beamed: bool) -> f64 {
    let (head, flags, dotted) = shape(item.len);
    let hw = width(head);
    let hs = heads(item, up);
    let (_, y0, _, y1) = bounds(head);
    let center = (y0 + y1) / 2.;
    for &(pos, dx, _) in &hs {
        c.put(head, x + dx, st.y(pos) - center * S);
        let mut ledgers = Vec::new();
        let mut l = st.base - 2;
        while l >= pos {
            ledgers.push(l);
            l -= 2;
        }
        let mut l = st.base + 10;
        while l <= pos {
            ledgers.push(l);
            l += 2;
        }
        for l in ledgers {
            c.line(0.8, x + dx - 2., st.y(l), x + dx + hw + 2., st.y(l));
        }
    }
    let left_heads = hs.iter().map(|h| h.1).fold(0., f64::min);
    for (pos, acc, col) in accidental_columns(&hs) {
        let name = if acc == Accidental::Sharp { "Sh" } else { "Na" };
        let (_, a0, _, a1) = bounds(name);
        let left = x + left_heads - 1.2 - (col as f64 + 1.) * ACCIDENTAL_W;
        c.put(name, left, st.y(pos) - (a0 + a1) / 2. * S + 0.4);
    }
    let right = x + hs.iter().map(|h| h.1).fold(0., f64::max) + hw;
    if dotted {
        for &(pos, _, _) in &hs {
            let on_line = (pos - st.base).rem_euclid(2) == 0;
            c.dot(right + 2.2, st.y(pos) + if on_line { SP / 2. } else { 0. });
        }
    }
    if head != "Hw" {
        let stem_x = stem_x(x, item, up);
        let start = if up { st.y(hs[0].0) + 0.6 } else { st.y(hs[hs.len() - 1].0) - 0.6 };
        c.line(0.7, stem_x, start, stem_x, tip);
        if !beamed && flags > 0 {
            let name = if flags == 1 { "F8" } else { "F16" };
            let top = bounds(name).3;
            if up {
                c.glyph(name, stem_x - 0.35, tip - top * S, S, S);
            } else {
                c.glyph(name, stem_x - 0.35, tip + top * S, S, -S);
            }
        }
    }
    right + if dotted { 4.5 } else { 0.8 }
}

fn stem_x(x: f64, item: &Item, up: bool) -> f64 {
    if up {
        x + width(shape(item.len).0) - 0.35
    } else {
        x + 0.35
    }
}

/// Natural end of a stem: three and a half spaces from the far notehead.
fn natural_tip(st: Staff, item: &Item, up: bool) -> f64 {
    let ps = item.keys.iter().map(|&k| place(k).0);
    let extra = if shape(item.len).1 == 2 { SP * 0.5 } else { 0. };
    if up {
        st.y(ps.max().unwrap_or(0)) + STEM + extra
    } else {
        st.y(ps.min().unwrap_or(0)) - STEM - extra
    }
}

fn rest_glyph(len: u64) -> (&'static str, f64) {
    match len {
        16 => ("Rw", 232.),
        8 => ("Rh", 256.),
        4 => ("Rq", 0.),
        2 => ("R8", 0.),
        _ => ("R16", 0.),
    }
}

fn rest(c: &mut Canvas, st: Staff, item: &Item, x: f64, bar: (f64, f64)) {
    let (name, shift) = rest_glyph(item.len);
    let x = if item.len == 16 { (bar.0 + bar.1) / 2. - width(name) / 2. } else { x };
    c.put(name, x, st.bottom - LINE1 * S + shift * S);
}

fn staff_lines(c: &mut Canvas, st: Staff, end: f64) {
    for l in 0..5 {
        let y = st.bottom + f64::from(l) * SP;
        c.line(0.5, LEFT, y, end, y);
    }
}

/// Draw one staff of one system; ties into the next system run to the margin.
fn draw_staff(c: &mut Canvas, st: Staff, items: &[Item], range: std::ops::Range<usize>, groups: &[Vec<usize>], lay: &Layout) {
    let first_bar = items.get(range.start).map(|it| it.at / STEPS_PER_BAR).unwrap_or(0);
    let x_of = |i: usize| lay.x.get(&items[i].at).copied().unwrap_or(NOTES_X);
    // Beams follow the melody with at most one space of slope, and no stem
    // gets shorter than its natural length.
    let mut beamed: HashMap<usize, (bool, f64)> = HashMap::new();
    let mut beams: Vec<(Vec<usize>, bool, f64, f64)> = Vec::new();
    for g in groups.iter().filter(|g| range.contains(&g[0])) {
        let low = g.iter().flat_map(|&i| items[i].keys.iter().map(|&k| place(k).0)).min().unwrap_or(0);
        let high = g.iter().flat_map(|&i| items[i].keys.iter().map(|&k| place(k).0)).max().unwrap_or(0);
        let up = st.stem_up(low, high);
        let xs: Vec<f64> = g.iter().map(|&i| stem_x(x_of(i), &items[i], up)).collect();
        let tips: Vec<f64> = g.iter().map(|&i| natural_tip(st, &items[i], up)).collect();
        let (x1, x2) = (xs[0], xs[xs.len() - 1]);
        let rise = (tips[tips.len() - 1] - tips[0]).clamp(-SP, SP);
        let slope = if x2 > x1 { rise / (x2 - x1) } else { 0. };
        let line = |x: f64| tips[0] + slope * (x - x1);
        let shift = xs.iter().zip(&tips).map(|(&x, &t)| t - line(x));
        let offset = if up { shift.fold(f64::MIN, f64::max) } else { shift.fold(f64::MAX, f64::min) };
        for (k, &i) in g.iter().enumerate() {
            beamed.insert(i, (up, line(xs[k]) + offset));
        }
        beams.push((g.clone(), up, slope, tips[0] + offset - slope * x1));
    }
    let mut tie_starts: Vec<(usize, f64, bool)> = Vec::new();
    for i in range.clone() {
        let it = &items[i];
        let x = x_of(i);
        if it.keys.is_empty() {
            let bar = (it.at / STEPS_PER_BAR - first_bar) as usize;
            rest(c, st, it, x, lay.bars.get(bar).copied().unwrap_or((NOTES_X, lay.edge)));
            continue;
        }
        let (up, tip, is_beamed) = match beamed.get(&i) {
            Some(&(up, tip)) => (up, tip, true),
            None => {
                let up = natural_stem(st, it);
                (up, natural_tip(st, it, up), false)
            }
        };
        let from = chord(c, st, it, x, up, tip, is_beamed);
        if it.tie_in && i == range.start {
            tie_arcs(c, st, it, up, NOTES_X - 4., x - 1.);
        }
        if it.tie_out {
            tie_starts.push((i, from, up));
        }
    }
    for (i, from, up) in tie_starts {
        let to = match items.get(i + 1) {
            Some(next) if system_of(next.at) == system_of(items[i].at) => x_of(i + 1) - 1.,
            _ => lay.edge + 3.,
        };
        tie_arcs(c, st, &items[i], up, from, to);
    }
    let thick = SP * 0.5;
    for (g, up, slope, at0) in beams {
        let y_at = |x: f64| at0 + slope * x;
        // The beam hangs from the stem tips toward the noteheads.
        let toward = if up { -1. } else { 1. };
        let bar = |c: &mut Canvas, xa: f64, xb: f64, level: f64| {
            let d = toward * level * SP * 0.8;
            let (ya, yb) = (y_at(xa) + d, y_at(xb) + d);
            let t = toward * thick;
            let _ = writeln!(
                c.0,
                "{} {} m {} {} l {} {} l {} {} l h f",
                n(xa - 0.35), n(ya), n(xb + 0.35), n(yb), n(xb + 0.35), n(yb + t), n(xa - 0.35), n(ya + t)
            );
        };
        let xs: Vec<f64> = g.iter().map(|&i| stem_x(x_of(i), &items[i], up)).collect();
        bar(c, xs[0], xs[xs.len() - 1], 0.);
        for k in 0..g.len() {
            if items[g[k]].len != 1 {
                continue;
            }
            if g.get(k + 1).is_some_and(|&j| items[j].len == 1) {
                bar(c, xs[k], xs[k + 1], 1.);
            } else if k == 0 || items[g[k - 1]].len != 1 {
                let w = 5.;
                if k + 1 == g.len() {
                    bar(c, xs[k] - w, xs[k], 1.);
                } else {
                    bar(c, xs[k], xs[k] + w, 1.);
                }
            }
        }
    }
}

fn tie_arcs(c: &mut Canvas, st: Staff, it: &Item, up: bool, from: f64, to: f64) {
    let mut ps: Vec<i32> = it.keys.iter().map(|&k| place(k).0).collect();
    ps.sort_unstable();
    for (k, &p) in ps.iter().enumerate() {
        let d = if ps.len() > 1 && k == ps.len() - 1 {
            1.
        } else if ps.len() > 1 && k == 0 {
            -1.
        } else if up {
            -1.
        } else {
            1.
        };
        c.tie(from, to, st.y(p) + d * SP * 0.55, d);
    }
}

/// Octaves a staff is written lower (positive) or higher (negative) in one
/// system, so that very high or very low passages need few ledger lines;
/// the score marks them 8va, 15ma, 8vb or 15mb.
fn ottava(items: &[Item], range: std::ops::Range<usize>, base: i32, treble: bool) -> i32 {
    let ps: Vec<i32> = items[range].iter().flat_map(|it| it.keys.iter().map(|&k| place(k).0)).collect();
    let (Some(&lo), Some(&hi)) = (ps.iter().min(), ps.iter().max()) else { return 0 };
    let mut k = 0;
    if treble {
        while k < 2 && hi - (base + 7 * k) >= 13 && lo - (base + 7 * (k + 1)) >= -7 {
            k += 1;
        }
    } else {
        while k > -2 && (base + 7 * k) - lo >= 5 && hi - (base + 7 * (k - 1)) <= 15 {
            k -= 1;
        }
    }
    k
}

fn ottava_mark(c: &mut Canvas, k: i32, from: f64, to: f64, y: f64) {
    let label = match k {
        1 => "8va",
        2 => "15ma",
        -1 => "8vb",
        _ => "15mb",
    };
    c.text("I", 9., from, y - 3., label);
    let start = from + 5.2 * label.len() as f64;
    let hook = if k > 0 { -4. } else { 4. };
    let _ = writeln!(c.0, "[2.2 2] 0 d 0.6 w {} {} m {} {} l {} {} l S [] 0 d", n(start), n(y), n(to), n(y), n(to), n(y + hook));
}

/// The PDF file of the score.
pub(super) fn pdf(title: &str, bpm: u32, notes: &[Note], duration: u64) -> Vec<u8> {
    let bars = duration.div_ceil(STEPS_PER_BAR).max(1);
    let end = bars * STEPS_PER_BAR;
    let systems = bars.div_ceil(BARS_PER_SYSTEM);
    let pages = systems.div_ceil(SYSTEMS_PER_PAGE);
    let treble_notes: Vec<&Note> = notes.iter().filter(|n| n.key >= 60).collect();
    let bass_notes: Vec<&Note> = notes.iter().filter(|n| n.key < 60).collect();
    let treble = staff_items(&treble_notes, end);
    let bass = staff_items(&bass_notes, end);
    let (treble_groups, bass_groups) = (beam_groups(&treble), beam_groups(&bass));

    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        String::new(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>".to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Oblique /Encoding /WinAnsiEncoding >>".to_string(),
    ];
    let mut xobjects = String::new();
    for (name, (path, (x0, y0, x1, y1))) in GLYPHS {
        objects.push(format!(
            "<< /Type /XObject /Subtype /Form /BBox [{x0} {y0} {x1} {y1}] /Length {} >>\nstream\n{path}\nendstream",
            path.len() + 1
        ));
        let _ = write!(xobjects, "/{name} {} 0 R ", objects.len());
    }
    let resources = format!("<< /Font << /F 3 0 R /B 4 0 R /I 5 0 R >> /XObject << {xobjects}>> >>");
    let heading: String = title.chars().take(52).collect();
    let mut kids = Vec::new();
    for p in 0..pages {
        let mut c = Canvas(String::new());
        c.0.push_str("0.06 0.17 0.32 rg\n");
        c.text("B", 17., LEFT - 10., 800., &heading);
        c.0.push_str("0.3 g\n");
        c.text("F", 10., LEFT - 10., 781., &format!("SPC Deck    /    Piano    /    4/4    /    {bpm} BPM"));
        c.text("F", 10., 498., 781., &trf!("Hoja {} de {pages}", p + 1, pages));
        c.0.push_str("0.14 0.39 0.67 rg\n");
        c.rect(LEFT - 10., 768., RIGHT - LEFT + 10., 1.6);
        c.0.push_str("0 g 0 G\n");
        for row in 0..SYSTEMS_PER_PAGE {
            let s = p * SYSTEMS_PER_PAGE + row;
            if s >= systems {
                break;
            }
            let range = |items: &[Item]| items.partition_point(|it| system_of(it.at) < s)..items.partition_point(|it| system_of(it.at) <= s);
            let (up_k, down_k) = (ottava(&treble, range(&treble), 37, true), ottava(&bass, range(&bass), 25, false));
            let top = Staff { bottom: FIRST_TREBLE - row as f64 * SYSTEM_H, base: 37 + 7 * up_k };
            let low = Staff { bottom: top.bottom - STAFF_H - GAP, base: 25 + 7 * down_k };
            // Highest and lowest written notes, to keep marks clear of them.
            let reach = |st: Staff, items: &[Item], high: bool| {
                items[range(items)]
                    .iter()
                    .filter(|it| !it.keys.is_empty())
                    .flat_map(|it| {
                        let up = natural_stem(st, it);
                        let stem = (shape(it.len).0 != "Hw" && up == high).then(|| natural_tip(st, it, up) + if high { 3. } else { -3. });
                        it.keys.iter().map(move |&k| st.y(place(k).0)).chain(stem)
                    })
                    .fold(
                    if high { st.bottom + STAFF_H } else { st.bottom },
                    if high { f64::max } else { f64::min },
                )
            };
            let above = reach(top, &treble, true).max(top.bottom + STAFF_H + SP) + 9.;
            let below = reach(low, &bass, false).min(low.bottom - SP) - 9.;
            let first_bar = s * BARS_PER_SYSTEM;
            let bars_here = (bars - first_bar).min(BARS_PER_SYSTEM);
            let mut columns: BTreeMap<u64, (f64, f64)> = BTreeMap::new();
            let mut ranges = Vec::new();
            for (st, items, groups) in [(top, &treble, &treble_groups), (low, &bass, &bass_groups)] {
                let a = items.partition_point(|it| system_of(it.at) < s);
                let b = items.partition_point(|it| system_of(it.at) <= s);
                for i in a..b {
                    let (l, r) = extents(st, &items[i], groups.iter().any(|g| g.contains(&i)));
                    let col = columns.entry(items[i].at).or_insert((0., 0.));
                    *col = (col.0.max(l), col.1.max(r));
                }
                ranges.push(a..b);
            }
            let lay = layout(&columns, (first_bar + bars_here) * STEPS_PER_BAR, bars_here as f64 * BAR_W);
            let edge = lay.edge;
            staff_lines(&mut c, top, edge);
            staff_lines(&mut c, low, edge);
            c.line(0.9, LEFT, low.bottom, LEFT, top.bottom + STAFF_H);
            let brace_h = top.bottom + STAFF_H - low.bottom;
            c.glyph("Br", LEFT - 10.5 - 50. * 0.055, low.bottom, 0.055, brace_h / 1000.);
            c.put("Gc", LEFT + 4., top.bottom - LINE1 * S);
            c.put("Fc", LEFT + 4., low.bottom - LINE1 * S);
            if s == 0 {
                for st in [top, low] {
                    c.text("B", 13.5, 68., st.bottom + 2.0 * SP + 0.7, "4");
                    c.text("B", 13.5, 68., st.bottom + 0.7, "4");
                }
                let q = 0.85 * S;
                let y = above + if up_k != 0 { 13. } else { 4. };
                c.glyph("Qn", LEFT + 4. - 51. * q, y - 1., q, q);
                c.text("F", 9., LEFT + 12., y, &format!("= {bpm}"));
            } else {
                c.0.push_str("0.35 g\n");
                c.text("F", 8., LEFT + 1., top.bottom + STAFF_H + 9., &(first_bar + 1).to_string());
                c.0.push_str("0 g\n");
            }
            for b in 1..=bars_here {
                let x = lay.bars.get(b as usize - 1).map(|bar| bar.1).unwrap_or(edge);
                let last = first_bar + b == bars;
                if last {
                    c.line(0.7, x - 4.5, low.bottom, x - 4.5, top.bottom + STAFF_H);
                    c.rect(x - 2.8, low.bottom, 2.8, top.bottom + STAFF_H - low.bottom);
                } else {
                    c.line(0.8, x, low.bottom, x, top.bottom + STAFF_H);
                }
            }
            for (st, items, groups, range) in [(top, &treble, &treble_groups, &ranges[0]), (low, &bass, &bass_groups, &ranges[1])] {
                draw_staff(&mut c, st, items, range.clone(), groups, &lay);
            }
            if up_k != 0 {
                ottava_mark(&mut c, up_k, NOTES_X, edge - 2., above);
            }
            if down_k != 0 {
                ottava_mark(&mut c, down_k, NOTES_X, edge - 2., below);
            }
        }
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources {resources} /Contents {} 0 R >>", objects.len() + 2));
        kids.push(format!("{} 0 R", objects.len()));
        objects.push(format!("<< /Length {} >>\nstream\n{}endstream", c.0.len(), c.0));
    }
    objects[1] = format!("<< /Type /Pages /Count {pages} /Kids [{}] >>", kids.join(" "));
    let mut out = "%PDF-1.4\n".to_string();
    let mut xref = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for (i, obj) in objects.iter().enumerate() {
        let _ = writeln!(xref, "{:010} 00000 n ", out.len());
        let _ = writeln!(out, "{} 0 obj\n{obj}\nendobj", i + 1);
    }
    let start = out.len();
    let _ = write!(out, "{xref}trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n", objects.len() + 1);
    out.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn values_never_cross_the_bar_and_rests_keep_the_beat() {
        assert_eq!(pieces(0, 16, false), [(0, 16)]);
        assert_eq!(pieces(14, 20, false), [(14, 2), (16, 4)]);
        assert_eq!(pieces(4, 16, false), [(4, 12)]);
        assert_eq!(pieces(1, 8, true), [(1, 1), (2, 2), (4, 4)]);
        assert_eq!(place(60), (35, false));
        assert_eq!(place(61), (35, true));
        assert_eq!(place(64), (37, false));
    }
    #[test]
    fn accidentals_last_until_the_bar_line() {
        let ns = [
            Note { on: 0, off: 2, key: 61, voice: 0 },
            Note { on: 2, off: 4, key: 61, voice: 0 },
            Note { on: 4, off: 6, key: 60, voice: 0 },
            Note { on: 16, off: 18, key: 61, voice: 0 },
        ];
        let refs: Vec<&Note> = ns.iter().collect();
        let items = staff_items(&refs, 32);
        let acc: Vec<_> = items.iter().filter(|i| !i.keys.is_empty()).map(|i| i.accidentals[0]).collect();
        assert_eq!(acc, [Some(Accidental::Sharp), None, Some(Accidental::Natural), Some(Accidental::Sharp)]);
        assert_eq!(beam_groups(&items), [vec![0, 1]]);
        // A high passage is written an octave lower, unless that sends its low notes too far down.
        let high: Vec<Note> = [84, 88, 91].iter().enumerate().map(|(i, &key)| Note { on: i as u64 * 4, off: i as u64 * 4 + 4, key, voice: 0 }).collect();
        let refs: Vec<&Note> = high.iter().collect();
        let items = staff_items(&refs, 16);
        assert_eq!(ottava(&items, 0..items.len(), 37, true), 1);
        let wide: Vec<Note> = [60, 91].iter().map(|&key| Note { on: 0, off: 4, key, voice: 0 }).collect();
        let refs: Vec<&Note> = wide.iter().collect();
        let items = staff_items(&refs, 16);
        assert_eq!(ottava(&items, 0..items.len(), 37, true), 0);
    }
}
