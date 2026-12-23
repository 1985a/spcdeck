//! SPC700 memory inspector. PC is an address inside the same 64 KiB of RAM.
use spcdeck_i18n::{tr, trf};
use crate::{app::DeckApp, theme::*, widgets::chip};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, RichText, Sense};
use spcdeck_engine::{Engine, VisState};

const ROW: f32 = 22.;
const ROWS: usize = 65536 / 16;

#[derive(Default, Clone, Copy, Debug, PartialEq)]
struct Position {
    selected: u16,
    scroll: f32,
}

#[derive(Default)]
pub struct MemoryView {
    position: Position,
    bookmark: Option<Position>,
    reposition: bool,
    pub(crate) registers: bool,
}
impl MemoryView {
    fn go(&mut self, address: u16) {
        self.registers = false;
        self.position = Position { selected: address, scroll: (address / 16) as f32 * ROW };
        self.reposition = true;
    }
    pub(crate) fn jump_pc(&mut self, pc: u16) {
        // Preserve the pre-jump position even when sampling PC multiple times.
        self.bookmark.get_or_insert(self.position);
        self.go(pc);
    }
    pub(crate) fn back(&mut self) {
        if let Some(pos) = self.bookmark.take() {
            self.position = pos;
            self.registers = false;
            self.reposition = true;
        }
    }
    fn controls(&mut self, ui: &mut egui::Ui, pc: u16, accent: Color32) {
        ui.horizontal_wrapped(|ui| {
            if chip(ui, !self.registers, tr("\u{f1c0}  RAM del SPC"), accent) {
                self.registers = false;
            }
            if chip(ui, self.registers, tr("\u{f2db}  Registros"), accent) {
                self.registers = true;
            }
            ui.separator();
            if ui.button(tr("\u{f05b}  Ir a PC")).on_hover_text(tr("Saltar a la dirección actual del contador de programa del SPC700")).clicked() {
                self.jump_pc(pc);
            }
            let label =
                self.bookmark.map_or_else(|| tr("\u{f060}  Volver a RAM").to_owned(), |old| trf!("\u{f060}  Volver a RAM · 0x{}", format!("{:04X}", old.selected)));
            let enabled = self.bookmark.is_some();
            let back =
                egui::Button::new(RichText::new(label).strong().color(if enabled { BG } else { MUTED })).fill(if enabled { GREEN } else { CARD });
            if ui.add_enabled(enabled, back).on_hover_text(tr("Recuperar la dirección y el desplazamiento anteriores al primer salto a PC")).clicked() {
                self.back();
            }
        });
    }

    fn ram(&mut self, ui: &mut egui::Ui, engine: &Engine, pc: u16, accent: Color32) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(tr("Dirección hex.")).color(MUTED));
            let mut address = self.position.selected;
            if ui
                .add(egui::DragValue::new(&mut address).hexadecimal(4, false, true).speed(16))
                .on_hover_text(tr("Escribe una dirección de 0000 a FFFF"))
                .changed()
            {
                self.go(address);
            }
            if ui.button(tr("\u{f015}  Inicio")).on_hover_text(tr("Primera dirección de RAM · 0000")).clicked() {
                self.go(0);
            }
            if ui.button("\u{f077}").on_hover_text(tr("Retroceder 256 bytes")).clicked() {
                self.go(address.saturating_sub(256));
            }
            if ui.button("\u{f078}").on_hover_text(tr("Avanzar 256 bytes")).clicked() {
                self.go(address.saturating_add(256));
            }
            ui.separator();
            ui.label(RichText::new(format!("PC  0x{pc:04X}")).monospace().color(YELLOW))
                .on_hover_text(tr("Contador de programa en vivo. El salto fija una dirección, sin seguir los cambios de PC."));
            ui.weak(tr("64 KiB"));
        });
        ui.add_space(4.);
        let width = (ui.available_width() - 18.).max(384.);
        let ascii = width >= 734.;
        let margin = 62.;
        let cell = (width - margin - if ascii { 151. } else { 0. }) / 16.;
        let font = FontId::monospace(if cell < 23. { 11. } else { 13. });
        let (head, _) = ui.allocate_exact_size(vec2(width, ROW), Sense::hover());
        let text = |p: &egui::Painter, x: f32, y: f32, value: String, color: Color32| {
            p.text(pos2(x, y), Align2::CENTER_CENTER, value, font.clone(), color);
        };
        text(ui.painter(), head.left() + 27., head.center().y, "RAM".into(), MUTED);
        for col in 0..16 {
            text(ui.painter(), head.left() + margin + (col as f32 + 0.5) * cell, head.center().y, format!("{col:02X}"), MUTED);
        }
        if ascii {
            text(ui.painter(), head.right() - 72., head.center().y, "ASCII".into(), MUTED);
        }
        let mut scroll = egui::ScrollArea::vertical().id_salt("spc-ram").auto_shrink([false, false]);
        let out = ui
            .scope(|ui| {
                ui.spacing_mut().item_spacing.y = 0.;
                if std::mem::take(&mut self.reposition) {
                    // A jump must not inherit the previous scroll speed or bounce past FFFF.
                    egui::scroll_area::State::default().store(ui.ctx(), ui.make_persistent_id("spc-ram"));
                    let last = (ROWS as f32 * ROW - ui.available_height()).max(0.);
                    scroll = scroll.vertical_scroll_offset(self.position.scroll.min(last));
                }
                scroll.show_rows(ui, ROW, ROWS, |ui, rows| {
                    // Release the player lock before painting the visible rows.
                    let from = rows.start * 16;
                    let Some(bytes) = engine.with_player(|p| p.apu().ram[from..rows.end * 16].to_vec()) else {
                        ui.weak(tr("Abre una pista para ver su RAM."));
                        return;
                    };
                    for (row, data) in rows.zip(bytes.as_chunks::<16>().0) {
                        let addr = row * 16;
                        let (r, resp) = ui.allocate_exact_size(vec2(width, ROW), Sense::click());
                        let p = ui.painter();
                        let in_row = self.position.selected as usize / 16 == row;
                        p.rect_filled(
                            r,
                            2.,
                            if in_row {
                                dim(accent, 0.22)
                            } else if row % 2 == 0 {
                                PANEL
                            } else {
                                BG
                            },
                        );
                        text(p, r.left() + 27., r.center().y, format!("{addr:04X}"), if in_row { accent } else { MUTED });
                        let mut chars = String::new();
                        for (col, &b) in data.iter().enumerate() {
                            let index = (addr + col) as u16;
                            let center = pos2(r.left() + margin + (col as f32 + 0.5) * cell, r.center().y);
                            let rect = egui::Rect::from_center_size(center, vec2(cell - 2., ROW - 2.));
                            let hover = resp.hover_pos().is_some_and(|pt| rect.contains(pt));
                            if hover {
                                if resp.clicked() {
                                    self.position.selected = index;
                                }
                                resp.clone().on_hover_text(trf!("0x{index}    {b} hex    {b2} dec    {b3} bin", index = format!("{:04X}", index), b = format!("{:02X}", b), b2 = b, b3 = format!("{:08b}", b)));
                            }
                            let selected = index == self.position.selected;
                            let color = if selected || index == pc || hover {
                                p.rect_filled(
                                    rect,
                                    4.,
                                    if index == pc {
                                        YELLOW
                                    } else if selected {
                                        accent
                                    } else {
                                        MUTED
                                    },
                                );
                                BG
                            } else if b == 0 {
                                MUTED
                            } else {
                                TEXT
                            };
                            text(p, center.x, center.y, format!("{b:02X}"), color);
                            if ascii {
                                chars.push(if b.is_ascii_graphic() { b as char } else { '·' });
                            }
                        }
                        if ascii {
                            text(p, r.right() - 72., r.center().y, chars, MUTED);
                        }
                    }
                })
            })
            .inner;
        let offset = out.state.clamped_offset().y;
        let top = (self.position.selected / 16) as f32 * ROW;
        if offset != self.position.scroll && (top + ROW <= offset || top >= offset + out.inner_rect.height()) {
            self.position.selected = ((offset / ROW).floor() as u16).min(4095) * 16;
        }
        self.position.scroll = offset;
    }
}

impl DeckApp {
    pub fn lab(&mut self, ui: &mut egui::Ui, vis: &VisState) {
        let accent = self.accent();
        let memory = &mut self.work.memory;
        memory.controls(ui, vis.cpu.pc, accent);
        ui.add_space(5.);
        if memory.registers {
            egui::ScrollArea::both().id_salt("spc-registers").show(ui, |ui| crate::views::registers(ui, vis));
        } else {
            memory.ram(ui, &self.engine, vis.cpu.pc, accent);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pc_and_back_buttons_work_with_the_mouse() {
        let ctx = egui::Context::default();
        let mut engine = Engine::new(false);
        engine.load_unlisted(
            std::sync::Arc::new(spcdeck_engine::Song { display_name: "Demo".into(), path: None, spc: spcdeck_engine::spc_core::demo::demo_spc() }),
            0,
            true,
        );
        let mut m = MemoryView::default();
        m.go(0x36ba);
        m.position.scroll -= 44.;
        let old = m.position;
        let frame = |m: &mut MemoryView, events| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(760., 420.)));
            ctx.run_ui(egui::RawInput { events, screen_rect, ..Default::default() }, |ui| {
                m.controls(ui, 0xffff, Color32::BLUE);
                if !m.registers {
                    m.ram(ui, &engine, 0xffff, Color32::BLUE);
                }
            })
        };
        let click = |m: &mut MemoryView, name: &str| {
            let mut out = frame(m, vec![]);
            out.textures_delta.clear();
            let pos = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text().contains(name) => Some(t.pos + t.galley.size() / 2.),
                    _ => None,
                })
                .expect("Visible control");
            for pressed in [true, false] {
                let events = vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() },
                ];
                frame(m, events).textures_delta.clear();
            }
        };
        click(&mut m, "Ir a PC");
        assert_eq!(m.position.selected, 0xffff);
        assert!(m.position.scroll > 89000.);
        click(&mut m, "Registros");
        assert!(m.registers);
        click(&mut m, "Volver a RAM");
        assert!(!m.registers);
        assert_eq!(m.position, old);
        click(&mut m, "Inicio");
        assert_eq!(m.position, Position::default());
        assert!(m.bookmark.is_none());
    }
    #[test]
    fn repeated_pc_jumps_restore_exact_ram_position() {
        let mut m = MemoryView::default();
        m.go(0x125a);
        m.position.scroll = 6031.25;
        let old = m.position;
        m.registers = true;
        m.jump_pc(0xffff);
        assert!(!m.registers);
        assert_eq!(m.position.selected, 0xffff);
        m.jump_pc(0x42);
        m.go(0);
        m.back();
        assert_eq!(m.position, old);
        assert!(m.bookmark.is_none() && m.reposition);
        m.back();
        assert_eq!(m.position, old);
    }
}
