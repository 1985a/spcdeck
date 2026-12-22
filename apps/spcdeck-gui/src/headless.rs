//! Exercise the actual egui panels without an X server. DECK_SHOTS selects
//! an optional directory for software-rasterized regression captures.
use super::app::{DeckApp, Tab};
use eframe::egui::{
    self,
    epaint::{ImageData, Primitive},
    *,
};
use std::collections::HashMap;
type Textures = HashMap<TextureId, ColorImage>;

fn raster(ctx: &Context, out: FullOutput, textures: &Textures, w: u32, h: u32) -> image::RgbImage {
    let mut img = image::RgbImage::new(w, h);
    for clipped in ctx.tessellate(out.shapes, out.pixels_per_point) {
        let Primitive::Mesh(m) = clipped.primitive else { continue };
        let Some(tex) = textures.get(&m.texture_id) else { continue };
        for idx in m.indices.chunks_exact(3) {
            let [a, b, c] = [idx[0], idx[1], idx[2]].map(|i| m.vertices[i as usize]);
            let area = Rect::from_points(&[a.pos, b.pos, c.pos]).intersect(clipped.clip_rect);
            let ab = b.pos - a.pos;
            let ac = c.pos - a.pos;
            let det = ab.x * ac.y - ab.y * ac.x;
            if det.abs() < 1e-6 {
                continue;
            }
            for y in area.top().floor() as u32..(area.bottom().ceil() as u32).min(h) {
                for x in area.left().floor() as u32..(area.right().ceil() as u32).min(w) {
                    let q = pos2(x as f32 + 0.5, y as f32 + 0.5) - a.pos;
                    let u = (q.x * ac.y - q.y * ac.x) / det;
                    let v = (q.y * ab.x - q.x * ab.y) / det;
                    if u < 0. || v < 0. || u + v > 1. {
                        continue;
                    }
                    let uv = a.uv + (b.uv - a.uv) * u + (c.uv - a.uv) * v;
                    let [tx, ty] = tex.size;
                    let sample = tex.pixels[(uv.x * tx as f32) as usize % tx + tx * ((uv.y * ty as f32) as usize % ty)];
                    let tint =
                        |i: usize| (a.color[i] as f32 * (1. - u - v) + b.color[i] as f32 * u + c.color[i] as f32 * v) * sample[i] as f32 / 255.;
                    let p = img.get_pixel_mut(x, y);
                    for k in 0..3 {
                        p[k] = (p[k] as f32 * (1. - tint(3) / 255.) + tint(k)) as u8;
                    }
                }
            }
        }
    }
    img
}

#[test]
fn render_views() {
    let ctx = egui::Context::default();
    let mut app = DeckApp::create(&ctx, vec![], false, Some("keys:3:test".into()));
    ctx.all_styles_mut(|s| s.animation_time = 0.001);
    app.engine.acquire();
    app.engine.seek_to(32000 * 3);
    while app.engine.analyzing {
        app.engine.tick();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    app.engine.release();
    let mut textures = Textures::new();
    for (w, h) in [(1440, 940), (1024, 680)] {
        for (i, tab) in [
            Tab::Keys,
            Tab::Roll,
            Tab::Mixer,
            Tab::Learn,
            Tab::Registers,
            Tab::Editor,
            Tab::Editor,
            Tab::Registers,
            Tab::Registers,
            Tab::Learn,
            Tab::Learn,
            Tab::Editor,
        ]
        .into_iter()
        .enumerate()
        {
            let mut name = format!("{tab:?}");
            app.tab = tab;
            if i == 3 {
                app.practice.pc_keys = false;
                app.practice.history.open = false;
            }
            if i == 9 {
                name = "Practice".into();
                app.practice.practice.set_mode(spcdeck_engine::practice::PracticeMode::Rhythm);
                app.practice.pc_keys = true;
                app.practice.hands = 3;
                app.practice.pc_base = 48;
            }
            if i == 10 {
                name = "History".into();
                app.practice.practice.stats.hits = if w == 1024 { 9 } else { 8 };
                app.practice.practice.stats.wrong = if w == 1024 { 1 } else { 2 };
                app.practice.practice.stats.best_streak = 4;
                app.record_practice();
                app.practice.history.open = true;
            }
            if i == 7 {
                name = "RAM-PC".into();
                app.engine.acquire();
                let pc = app.engine.vis().cpu.pc;
                app.engine.release();
                app.work.memory.jump_pc(pc);
            }
            if i == 8 {
                app.work.memory.back();
                app.work.memory.registers = true;
            }
            if i == 4 {
                app.work.memory.registers = false;
                name = "RAM".into();
            }
            if let Some(ed) = app.editor.as_mut() {
                ed.inspector = None;
                ed.midi_preview = None;
                if i == 11 {
                    name = "Midi".into();
                    let bytes = spcdeck_engine::spc_tools::midi::export_midi(&ed.analysis, &ed.base.spc.tags, &Default::default());
                    ed.prepare_midi(&bytes, "Ejercicio.mid".into()).unwrap();
                }
                if i == 6 {
                    name = "Inspector".into();
                    ed.inspector = Some(crate::inspector::Inspector::new(ed, 0));
                }
            }
            for frame in 0..3 {
                let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w as f32, h as f32))), ..Default::default() };
                let mut out = ctx.run_ui(input, |ui| app.draw(ui));
                assert!(!out.shapes.is_empty());
                for (id, changes) in out.textures_delta.set.drain() {
                    for d in changes {
                        let ImageData::Color(img) = d.image;
                        if let Some([x, y]) = d.pos {
                            let old = textures.get_mut(&id).unwrap();
                            for (i, row) in img.pixels.chunks(img.width()).enumerate() {
                                let j = (i + y) * old.width() + x;
                                old.pixels[j..j + row.len()].copy_from_slice(row);
                            }
                        } else {
                            textures.insert(id, (*img).clone());
                        }
                    }
                }
                if frame == 2 {
                    if let Ok(dir) = std::env::var("DECK_SHOTS") {
                        raster(&ctx, out, &textures, w, h).save(format!("{dir}/{name}-{w}.png")).unwrap();
                    }
                }
            }
        }
    }
}
