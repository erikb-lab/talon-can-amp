//! The window, in the style of Material 3 Expressive. Everything is painted here; no web page.
use crate::can::State;
use crate::engine::*;
use crate::platform::{self, Picked};
use crate::tune::{BANDS, HIGH, LOW, MOST_DB};
use eframe::egui::{epaint::{Mesh, text::VariationCoords}, text::{LayoutJob, TextWrapping}, *};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

struct Palette {
    surface: Color32,
    container: Color32,
    high: Color32,
    on: Color32,
    dim: Color32,
    primary: Color32,
    on_primary: Color32,
    hero: Color32,
    on_hero: Color32,
    second: Color32,
    on_second: Color32,
    third: Color32,
    on_third: Color32,
    error: Color32,
    on_error: Color32,
}
const fn c(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
const LIGHT: Palette = Palette {
    surface: c(0xfbfaea), container: c(0xeeedda), high: c(0xe3e2cd), on: c(0x1a1c12), dim: c(0x4b4e3b),
    primary: c(0x4a6300), on_primary: c(0xffffff), hero: c(0xc8f135), on_hero: c(0x1b2600),
    second: c(0xdcd5ff), on_second: c(0x1f1452), third: c(0xff8a5c), on_third: c(0x3a0f00), error: c(0xffdad4), on_error: c(0x410600),
};
const DARK: Palette = Palette {
    surface: c(0x12140a), container: c(0x1e2114), high: c(0x2b2f1e), on: c(0xe6e5d2), dim: c(0xc2c4ab),
    primary: c(0xc8f135), on_primary: c(0x202c00), hero: c(0x394d00), on_hero: c(0xdcff6b),
    second: c(0x453a78), on_second: c(0xe6dfff), third: c(0xff8a5c), on_third: c(0x3a0f00), error: c(0x7d1206), on_error: c(0xffdad4),
};

fn heavy(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("heavy".into()))
}
fn body(size: f32) -> FontId {
    FontId::proportional(size)
}

/// Moves like something with weight: fast, a little too far, and back.
fn spring(ctx: &Context, id: Id, target: f32) -> f32 {
    let dt = ctx.input(|i| i.stable_dt).min(0.05);
    let (mut x, mut v): (f32, f32) = ctx.data(|d| d.get_temp(id)).unwrap_or((target, 0.0));
    for _ in 0..4 {
        v += (420.0 * (target - x) - 26.0 * v) * dt / 4.0;
        x += v * dt / 4.0;
    }
    if (target - x).abs() + v.abs() * 0.02 < (target.abs() * 0.002).max(0.002) {
        (x, v) = (target, 0.0);
    } else {
        ctx.request_repaint();
    }
    ctx.data_mut(|d| d.insert_temp(id, (x, v)));
    x
}

fn galley(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32, rows: usize) -> Arc<Galley> {
    let size = font.size;
    let mut job = LayoutJob::default();
    let format = TextFormat { font_id: font, color, extra_letter_spacing: if size > 28.0 { -size * 0.025 } else { 0.0 }, line_height: Some(size * if size > 28.0 { 1.0 } else { 1.3 }), ..Default::default() };
    job.append(text, 0.0, format);
    job.wrap = TextWrapping { max_width: width, max_rows: rows, break_anywhere: false, overflow_character: Some('…') };
    ui.painter().layout_job(job)
}

/// One line, placed by its box. Returns the width.
fn line(ui: &Ui, at: Pos2, align: Align2, text: &str, font: FontId, color: Color32, width: f32) -> f32 {
    let g = galley(ui, text, font, color, width.max(1.0), 1);
    let r = align.anchor_size(at, g.size());
    let w = g.size().x;
    ui.painter().galley(r.min, g, color);
    w
}

#[derive(Clone, Copy, PartialEq)]
enum Icon {
    Play,
    Pause,
    Stop,
    Prev,
    Next,
    Close,
    Plus,
    Note,
    Screen,
    Wave,
}

fn icon(p: &Painter, which: Icon, at: Pos2, size: f32, color: Color32) {
    let k = size / 24.0;
    let q = |x: f32, y: f32| at + vec2(x - 12.0, y - 12.0) * k;
    let bar = |x0: f32, y0: f32, x1: f32, y1: f32, r: f32| p.rect_filled(Rect::from_min_max(q(x0, y0), q(x1, y1)), (r * k).round() as u8, color);
    let round = |points: Vec<Pos2>, w: f32| {
        // A filled shape with soft corners: the shape plus a thick outline.
        p.add(Shape::convex_polygon(points.clone(), color, Stroke::NONE));
        p.add(Shape::closed_line(points.clone(), Stroke::new(w * k, color)));
        for c in points {
            p.circle_filled(c, w * k / 2.0, color);
        }
    };
    let pen = Stroke::new(3.0 * k, color);
    match which {
        Icon::Play => round(vec![q(8.5, 5.0), q(19.0, 12.0), q(8.5, 19.0)], 3.0),
        Icon::Pause => {
            bar(5.0, 3.5, 10.0, 20.5, 1.8);
            bar(14.0, 3.5, 19.0, 20.5, 1.8);
        }
        Icon::Stop => {
            bar(5.0, 5.0, 19.0, 19.0, 2.5);
        }
        Icon::Prev => {
            bar(5.0, 5.0, 8.0, 19.0, 1.0);
            round(vec![q(19.0, 6.5), q(19.0, 17.5), q(11.0, 12.0)], 2.0);
        }
        Icon::Next => {
            bar(16.0, 5.0, 19.0, 19.0, 1.0);
            round(vec![q(5.0, 6.5), q(13.0, 12.0), q(5.0, 17.5)], 2.0);
        }
        Icon::Close => {
            p.line_segment([q(6.5, 6.5), q(17.5, 17.5)], pen);
            p.line_segment([q(17.5, 6.5), q(6.5, 17.5)], pen);
        }
        Icon::Plus => {
            bar(10.4, 4.0, 13.6, 20.0, 1.6);
            bar(4.0, 10.4, 20.0, 13.6, 1.6);
        }
        Icon::Note => {
            p.circle_filled(q(10.0, 17.0), 4.0 * k, color);
            bar(12.0, 3.0, 14.0, 17.0, 0.0);
            bar(12.0, 3.0, 19.0, 7.0, 0.5);
        }
        Icon::Screen => {
            bar(2.0, 4.0, 22.0, 17.0, 1.5);
            bar(8.0, 18.0, 16.0, 20.5, 1.0);
        }
        Icon::Wave => {
            let points = (0..=24).map(|i| q(2.0 + i as f32 * 20.0 / 24.0, 12.0 - 6.0 * (i as f32 * 0.52).sin())).collect();
            p.add(Shape::line(points, pen));
        }
    }
}

/// Any shape around a middle, also with dents, with soft edges.
fn blob(p: &Painter, at: Pos2, radius: impl Fn(f32) -> f32, color: Color32) {
    const N: u32 = 180;
    let feather = 1.0 / p.pixels_per_point();
    let mut m = Mesh::default();
    m.colored_vertex(at, color);
    for i in 0..N {
        let a = i as f32 / N as f32 * std::f32::consts::TAU;
        let (dir, r) = (Vec2::angled(a), radius(a));
        m.colored_vertex(at + dir * (r - feather / 2.0), color);
        m.colored_vertex(at + dir * (r + feather / 2.0), Color32::TRANSPARENT);
    }
    for i in 0..N {
        let (a, b) = (1 + 2 * i, 1 + 2 * ((i + 1) % N));
        m.add_triangle(0, a, b);
        m.add_triangle(a, a + 1, b);
        m.add_triangle(b, a + 1, b + 1);
    }
    p.add(m);
}

fn clock(s: f64) -> String {
    format!("{}:{:02}", s as u64 / 60, s as u64 % 60)
}
fn watts(w: f32) -> String {
    match w {
        w if w >= 10.0 => format!("{w:.0} W"),
        w if w >= 1.0 => format!("{} W", (w * 10.0).round() / 10.0),
        w => format!("{} W", (w * 100.0).round() / 100.0),
    }
}
/// Equal steps of a slider are equal ratios: that is how loudness is heard.
fn to_part(v: f32, (low, high): (f32, f32)) -> f32 {
    ((v / low).ln() / (high / low).ln()).clamp(0.0, 1.0)
}
fn from_part(p: f32, (low, high): (f32, f32)) -> f32 {
    low * (high / low).powf(p)
}

#[derive(Clone, Copy, PartialEq)]
enum View {
    Files,
    Pc,
    Tone,
}

struct App {
    engine: Engine,
    demo: bool,
    view: View,
    tuning: bool, // the side shows the tuning instead of the list
    tone: f32,
    adding: Arc<AtomicUsize>,
    seek: Option<f32>, // while the position is dragged
    shape: [f32; 2],   // how much cookie, how much square
    spin: f32,
    phase: f32,
    level: f32,
}

pub fn run(engine: Engine, demo: bool, files: Vec<PathBuf>, options: eframe::NativeOptions) -> eframe::Result {
    let window = ViewportBuilder::default().with_title("Talon Amp").with_app_id("talon-amp").with_inner_size([1180.0, 800.0]).with_min_inner_size([340.0, 480.0]);
    let options = eframe::NativeOptions { viewport: window, ..options };
    eframe::run_native(
        "talon-amp",
        options,
        Box::new(move |cc| {
            let mut fonts = FontDefinitions::default();
            for (name, weight) in [("medium", 560.0), ("heavy", 800.0)] {
                let mut data = FontData::from_static(include_bytes!("../assets/UbuntuSans.ttf"));
                data.tweak.coords = VariationCoords::new([(b"wght", weight)]);
                fonts.font_data.insert(name.into(), Arc::new(data));
                let family = if name == "heavy" { FontFamily::Name("heavy".into()) } else { FontFamily::Proportional };
                let others = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
                let list = fonts.families.entry(family).or_default();
                if list.is_empty() {
                    *list = others.into_iter().filter(|f| f != "medium").collect();
                }
                list.insert(0, name.into());
            }
            cc.egui_ctx.set_fonts(fonts);
            let app = App { engine, demo, view: View::Files, tuning: false, tone: 200.0, adding: Default::default(), seek: None, shape: [0.0; 2], spin: 0.0, phase: 0.0, level: 0.0 };
            app.add(files, &cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
}

impl App {
    fn add(&self, files: Vec<PathBuf>, ctx: &Context) {
        let add = self.adder(ctx);
        std::thread::spawn(move || add(files.into_iter().map(|f| (f, None)).collect()));
    }

    fn pick(&self, ctx: &Context) {
        platform::pick(self.adder(ctx));
    }

    fn adder(&self, ctx: &Context) -> impl FnOnce(Picked) + Send + 'static {
        let (engine, adding, ctx) = (self.engine.clone(), self.adding.clone(), ctx.clone());
        move |files| {
            adding.fetch_add(files.len(), Relaxed);
            for (f, name) in files {
                ctx.request_repaint();
                if let Err(e) = engine.add(&f, name.as_deref()) {
                    engine.complain(e);
                }
                adding.fetch_sub(1, Relaxed);
            }
            ctx.request_repaint();
        }
    }

    fn mine(&self, s: &Shared) -> bool {
        matches!(s.mode, Mode::Playing | Mode::Paused)
            && matches!((self.view, s.what), (View::Files, Some(What::Song(_))) | (View::Pc, Some(What::Live)) | (View::Tone, Some(What::Tone(_))))
    }

    fn go(&self, s: &Shared) {
        let on = s.mode == Mode::Playing && self.mine(s);
        match self.view {
            View::Files if on => self.engine.pause(),
            _ if on => self.engine.stop(),
            View::Pc => platform::go_live(&self.engine),
            View::Tone => self.engine.play(What::Tone(self.tone), 0.0),
            View::Files => match (s.mode, s.track()) {
                (Mode::Paused, Some(t)) => self.engine.play(What::Song(t.id), s.pos),
                _ => {
                    if let Some(t) = s.tracks.first() {
                        self.engine.play(What::Song(t.id), 0.0);
                    }
                }
            },
        }
    }

    fn hop(&self, s: &Shared, by: i32) {
        let Some(now) = s.track() else { return };
        let i = s.tracks.iter().position(|t| t.id == now.id).unwrap() as i32;
        let to = if by < 0 && (s.pos > 3.0 || i == 0) { i } else { i + by };
        if let Some(t) = s.tracks.get(to as usize) {
            self.engine.play(What::Song(t.id), 0.0);
        }
    }
}

/// A button: its place, colours and corners. The corners change like a spring.
struct Button<'a> {
    id: Id,
    rect: Rect,
    fill: Color32,
    ink: Color32,
    radius: f32,
    label: &'a str,
    icon: Option<Icon>,
    size: f32,
    enabled: bool,
}

impl Button<'_> {
    fn show(self, ui: &mut Ui) -> bool {
        let r = ui.interact(self.rect, self.id, if self.enabled { Sense::click() } else { Sense::hover() });
        r.widget_info(|| WidgetInfo::labeled(Role::Button, self.enabled, self.label));
        let down = r.is_pointer_button_down_on();
        let radius = spring(ui.ctx(), self.id.with("r"), if down { 10.0 } else { self.radius }).clamp(4.0, self.rect.height() / 2.0);
        let fade = if self.enabled { 1.0 } else { 0.4 };
        let fill = if r.hovered() && self.enabled { self.fill.lerp_to_gamma(self.ink, 0.1) } else { self.fill };
        let p = ui.painter();
        p.rect_filled(self.rect, radius as u8, fill.gamma_multiply(fade));
        if r.has_focus() {
            p.rect_stroke(self.rect.expand(3.0), radius as u8 + 3, Stroke::new(3.0, self.ink), StrokeKind::Outside);
        }
        let ink = self.ink.gamma_multiply(fade);
        let g = galley(ui, if self.icon.is_some() && self.size == 0.0 { "" } else { self.label }, heavy(self.size.max(1.0)), ink, self.rect.width() - 12.0, 1);
        let wide = if self.icon.is_some() && self.size > 0.0 { 32.0 } else { 0.0 };
        let left = self.rect.center().x - (g.size().x + wide) / 2.0;
        if let Some(i) = self.icon {
            let at = if self.size > 0.0 { pos2(left + 12.0, self.rect.center().y) } else { self.rect.center() };
            icon(ui.painter(), i, at, 24.0, ink);
        }
        ui.painter().galley(pos2(left + wide, self.rect.center().y - g.size().y / 2.0), g, ink);
        if r.hovered() && self.enabled {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        r.clicked()
    }
}

/// Buttons side by side, of which one is chosen and grows. Returns the one clicked.
fn choice(ui: &mut Ui, name: &str, at: Pos2, height: f32, size: f32, room: f32, items: &[(&str, Option<Icon>, bool)], (fill, ink): (Color32, Color32), (on, on_ink): (Color32, Color32), enabled: bool) -> (Option<usize>, f32) {
    let wide: Vec<f32> = items
        .iter()
        .enumerate()
        .map(|(i, (label, icon, chosen))| {
            let w = galley(ui, label, heavy(size), ink, 400.0, 1).size().x + if icon.is_some() { 32.0 } else { 0.0 } + size * 1.7;
            w + spring(ui.ctx(), Id::unique((name, i, "w")), if *chosen { size * 0.8 } else { 0.0 })
        })
        .collect();
    let total = wide.iter().sum::<f32>() + 4.0 * (items.len() - 1) as f32;
    let k = (room / total).min(1.0);
    let (mut x, mut hit) = (at.x, None);
    for (i, (label, icon, chosen)) in items.iter().enumerate() {
        let rect = Rect::from_min_size(pos2(x, at.y), vec2(wide[i] * k - if k < 1.0 { 2.0 } else { 0.0 }, height));
        let icon = icon.filter(|_| k > 0.95);
        let b = Button { id: Id::unique((name, i)), rect, fill: if *chosen { on } else { fill }, ink: if *chosen { on_ink } else { ink }, radius: if *chosen { height / 2.0 } else { 12.0 }, label, icon, size: size * k.max(0.75), enabled };
        if b.show(ui) {
            hit = Some(i);
        }
        x += wide[i] * k + 4.0;
    }
    (hit, x - at.x)
}

/// While a finger drags: the value it started from, plus how far the finger went. So a stray touch,
/// or one meant for scrolling, does not make the volume jump. None with a mouse.
fn finger(ui: &Ui, r: &Response, value: f32, moved: f32) -> Option<f32> {
    let id = r.id.with("finger");
    if r.drag_started() && ui.input(|i| i.any_touches()) {
        ui.data_mut(|d| d.insert_temp(id, value));
    }
    let from: f32 = ui.data(|d| d.get_temp(id))?;
    let now = from + if r.dragged() { moved } else { 0.0 };
    ui.data_mut(|d| {
        if r.dragged() {
            d.insert_temp(id, now);
        } else {
            d.remove_temp::<f32>(id);
        }
    });
    Some(now)
}

/// The thick slider with a thin handle. Returns the new place while it is moved, and whether it was let go.
fn slider(ui: &mut Ui, id: Id, rect: Rect, part: f32, clean: f32, ink: Color32, warn: Color32, label: &str, text: &str) -> (Option<f32>, bool) {
    let mut r = ui.interact(rect, id, Sense::click_and_drag());
    let mut new = None;
    let touch = ui.input(|i| i.any_touches()) || cfg!(target_os = "android");
    if let Some(v) = finger(ui, &r, part, r.drag_delta().x / rect.width()) {
        new = Some(v.clamp(0.0, 1.0));
    } else if let Some(p) = r.interact_pointer_pos().filter(|_| !touch && (r.dragged() || r.clicked() || r.is_pointer_button_down_on())) {
        new = Some(((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0));
    }
    let mut done = r.drag_stopped() || r.clicked();
    if r.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { horizontal_arrows: true, ..Default::default() }));
        let step = ui.input(|i| i.num_presses(Key::ArrowRight) as f32 - i.num_presses(Key::ArrowLeft) as f32) * 0.02;
        if step != 0.0 {
            (new, done) = (Some((part + step).clamp(0.0, 1.0)), true);
        }
    }
    r = r.on_hover_cursor(CursorIcon::PointingHand);
    let shown = new.unwrap_or(part);
    r.widget_info(|| WidgetInfo::slider(true, shown as f64, format!("{label}, {text}")));
    let x = rect.left() + rect.width() * shown;
    let gap = spring(ui.ctx(), id.with("gap"), if r.is_pointer_button_down_on() { 7.0 } else { 10.0 });
    let (inner, big, small) = (rect.shrink2(vec2(0.0, rect.height() * 0.1)), (rect.height() * 0.3).min(26.0) as u8, 6u8);
    let p = ui.painter();
    if x - gap > rect.left() + 2.0 {
        p.rect_filled(Rect::from_min_max(inner.min, pos2(x - gap, inner.bottom())), CornerRadius { nw: big, sw: big, ne: small, se: small }, ink);
    }
    let off = Rect::from_min_max(pos2(x + gap, inner.top()), inner.max);
    if off.width() > 2.0 {
        p.rect_filled(off, CornerRadius { nw: small, sw: small, ne: big, se: big }, ink.gamma_multiply(0.18));
        // Hatched where this supply cannot follow without distortion.
        let from = (rect.left() + rect.width() * clean).max(off.left());
        if clean < 1.0 && off.right() - from > 4.0 {
            let clip = p.with_clip_rect(Rect::from_min_max(pos2(from, off.top()), pos2(off.right() - 4.0, off.bottom())));
            let mut a = from - off.height();
            while a < off.right() {
                clip.line_segment([pos2(a, off.bottom()), pos2(a + off.height(), off.top())], Stroke::new(3.5, warn.gamma_multiply(0.6)));
                a += 14.0;
            }
        }
    }
    p.rect_filled(Rect::from_center_size(pos2(x, rect.center().y), vec2(5.0, rect.height())), 2, ink);
    if r.has_focus() {
        p.rect_stroke(rect.expand(3.0), big + 3, Stroke::new(3.0, ink), StrokeKind::Outside);
    }
    (new, done)
}

impl eframe::App for App {
    fn clear_color(&self, _: &Visuals) -> [f32; 4] {
        DARK.surface.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let c = if ctx.theme() == Theme::Dark { &DARK } else { &LIGHT };
        let mut s = {
            let mut live = self.engine.lock();
            let level = live.level();
            self.level += (level - self.level) * 0.35;
            live.clone()
        };
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| p.exists()).collect());
        if !dropped.is_empty() {
            self.view = View::Files;
            self.add(dropped, &ctx);
        }
        let nothing_focused = ctx.memory(|m| m.focused().is_none());
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.engine.stop();
        }
        if nothing_focused && ctx.input(|i| i.key_pressed(Key::Space)) && s.talon().is_some() {
            self.go(&s);
        }

        let all = ui.max_rect();
        ui.painter().rect_filled(all, 0, c.surface);
        // Clear of the clock, the camera and the gesture bar
        let [l, t, r, b] = platform::covered().map(|v| v / ctx.pixels_per_point());
        let all = Rect::from_min_max(all.min + vec2(l, t), all.max - vec2(r, b));
        let ui = &mut ui.new_child(UiBuilder::new().max_rect(all));
        let wide = all.width() >= 900.0 && all.height() >= 600.0;
        if wide {
            let r = all.shrink(20.0);
            let head = self.header(ui, c, &mut s, r);
            let r = r.with_min_y(head + 16.0);
            let side = ((r.width() - 16.0) / 2.75).max(300.0);
            let left = r.with_max_x(r.right() - side - 16.0);
            let vol = (r.height() * 0.36).clamp(218.0, 262.0);
            self.hero(ui, c, &s, left.with_max_y(left.bottom() - vol - 16.0));
            self.volume(ui, c, &s, left.with_min_y(left.bottom() - vol));
            self.side(ui, c, &s, r.with_min_x(r.right() - side));
        } else {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let r = Rect::from_min_size(ui.max_rect().min + vec2(12.0, 12.0), vec2(all.width() - 24.0, 0.0));
                let mut y = self.header(ui, c, &mut s, r);
                for (part, h) in [(0, 590.0), (1, 330.0), (2, if self.tuning { 640.0 } else { 460.0 })] {
                    let card = Rect::from_min_size(pos2(r.left(), y + 12.0), vec2(r.width(), h));
                    match part {
                        0 => self.hero(ui, c, &s, card),
                        1 => self.volume(ui, c, &s, card),
                        _ => self.side(ui, c, &s, card),
                    }
                    y = card.bottom();
                }
                ui.allocate_rect(Rect::from_min_max(ui.max_rect().min, pos2(r.right(), y + 12.0)), Sense::hover());
            });
        }

        if let Some((text, _)) = s.error.as_ref().filter(|e| e.1.elapsed() < Duration::from_secs(7)) {
            let p = ctx.layer_painter(LayerId::new(Order::Foreground, Id::unique("snack")));
            let g = galley(ui, text, heavy(17.0), c.on_error, (all.width() - 80.0).min(560.0), 4);
            let r = Rect::from_center_size(pos2(all.center().x, all.bottom() - 34.0 - g.size().y / 2.0), g.size() + vec2(52.0, 34.0));
            p.rect_filled(r, 28, c.error);
            p.galley(r.min + vec2(26.0, 17.0), g, c.on_error);
        }
        // Smooth while there is something to see, else nearly free.
        if s.mode == Mode::Playing {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(150));
        }
    }
}

impl App {
    /// Returns where it ends.
    fn header(&mut self, ui: &mut Ui, c: &Palette, s: &mut Shared, r: Rect) -> f32 {
        const H: f32 = 44.0;
        let (narrow, mid) = (r.width() < 860.0, r.top() + H / 2.0);
        let t = s.talon();
        line(ui, pos2(r.left(), mid), Align2::LEFT_CENTER, "Talon Amp", heavy(30.0), c.on, 200.0);

        // Chips from the right, the state first
        let (state, bad) = match (s.mode, t) {
            (Mode::Updating(None), _) => ("Switch the amp off and on".into(), false),
            (Mode::Updating(Some(p)), _) => (format!("Updating {:.0} %", p * 100.0), false),
            (_, None) if s.outdated() => ("Amp needs an update".into(), true),
            (_, None) => ("Amp not answering".into(), true),
            (_, Some(t)) => match t.state {
                State::Off => ("Ready".to_string(), false),
                State::On => ("Playing".into(), false),
                State::Checking => ("Checking speaker".into(), false),
                State::Tripped => ("Too much current".into(), true),
                State::BadSupply => ("Voltage too high".into(), true),
                State::Hot => ("Too hot, cooling down".into(), true),
                State::LowBattery => ("Battery low, stopped".into(), true),
            },
        };
        let mut chips = vec![(state, if bad { (c.error, c.on_error) } else { (c.primary, c.on_primary) })];
        if let Some(t) = t {
            let red = (c.error, c.on_error);
            let plain = (c.high, c.on);
            chips.push((format!("{:.1} V", t.volts()), if t.volts() <= 9.5 { red } else { plain }));
            chips.push((if t.temp > 70 { format!("{} °C, turning down", t.temp) } else { format!("{} °C", t.temp) }, if t.temp > 70 { red } else { plain }));
            if t.gaps > 0 && s.mode == Mode::Playing {
                chips.push((format!("{} gaps", t.gaps), plain));
            }
        }
        if self.demo {
            chips.push(("Demo, no sound".into(), (c.high, c.on)));
        }
        let mut x = r.right();
        let mut y = r.top();
        if narrow {
            y += H + 8.0;
        }
        for (text, (fill, ink)) in chips {
            let g = galley(ui, &text, heavy(15.0), ink, 300.0, 1);
            let b = Rect::from_min_max(pos2(x - g.size().x - 34.0, y), pos2(x, y + H));
            ui.painter().rect_filled(b, (H / 2.0) as u8, fill);
            ui.painter().galley(b.center() - g.size() / 2.0, g, ink);
            x = b.left() - 8.0;
        }
        if t.is_none() && !matches!(s.mode, Mode::Updating(_)) {
            let b = Button { id: Id::unique("update"), rect: Rect::from_min_max(pos2(x - 126.0, y), pos2(x, y + H)), fill: if s.outdated() { c.third } else { c.high }, ink: if s.outdated() { c.on_third } else { c.on }, radius: H / 2.0, label: if s.outdated() { "Update amp" } else { "Install amp" }, icon: None, size: 15.0, enabled: true };
            if b.show(ui) {
                self.engine.update();
            }
        } else if s.mode == Mode::Updating(None) {
            let b = Button { id: Id::unique("cancel"), rect: Rect::from_min_max(pos2(x - 90.0, y), pos2(x, y + H)), fill: c.high, ink: c.on, radius: H / 2.0, label: "Cancel", icon: None, size: 15.0, enabled: true };
            if b.show(ui) {
                self.engine.stop();
            }
        }

        let short = r.width() < 405.0;
        let left = if short { r.right() - 162.0 } else if narrow { r.right() - 238.0 } else { r.left() + 176.0 };
        let w = if short { 0.0 } else { line(ui, pos2(left, mid), Align2::LEFT_CENTER, "Up to", heavy(15.0), c.dim, 60.0) };
        let items = [("10", 10.0), ("15", 15.0), ("18", 18.0)].map(|(name, k)| (name, None, s.khz == k));
        let (hit, w2) = choice(ui, "khz", pos2(left + w + 8.0, r.top() + 2.0), H - 4.0, 15.0, 170.0, &items, (c.high, c.on), (c.third, c.on_third), s.size != Size::Sub);
        if !short {
            line(ui, pos2(left + w + w2 + 10.0, mid), Align2::LEFT_CENTER, "kHz", heavy(15.0), c.dim, 60.0);
        }
        if let Some(i) = hit {
            self.engine.set_khz([10.0, 15.0, 18.0][i]);
        }
        y + H
    }

    fn hero(&mut self, ui: &mut Ui, c: &Palette, s: &Shared, r: Rect) {
        ui.painter().rect_filled(r, 48, c.hero);
        let i = r.shrink2(vec2((r.width() * 0.05).clamp(20.0, 40.0), 26.0));
        let soft = c.hero.lerp_to_gamma(c.on_hero, 0.13);
        let items = [("Files", Some(Icon::Note), self.view == View::Files), (platform::LIVE, Some(Icon::Screen), self.view == View::Pc), ("Tone", Some(Icon::Wave), self.view == View::Tone)];
        if let (Some(n), _) = choice(ui, "view", i.min, 52.0, 16.0, i.width(), &items, (soft, c.on_hero), (c.on_hero, c.hero), true) {
            self.view = [View::Files, View::Pc, View::Tone][n];
        }

        let track = s.track().cloned();
        let on = s.mode == Mode::Playing && self.mine(s);
        let (title, note) = match self.view {
            View::Pc => (if on { platform::LIVE_ON.to_string() } else { "Send it any sound".into() }, platform::live_note(self.demo)),
            View::Tone => (match s.what { Some(What::Tone(hz)) if on => format!("{hz} Hz"), _ => "Test tone".into() }, "Five seconds, at the volume below".into()),
            View::Files => match track.as_ref().or(s.tracks.first()) {
                Some(t) => (t.title.clone(), if !t.artist.is_empty() { t.artist.clone() } else if s.mode == Mode::Paused { "Paused".into() } else if track.is_some() { "Now playing".into() } else { "Ready".into() }),
                None => ("Play something loud".into(), "Add music to start".into()),
            },
        };

        // The play button
        let low = 56.0 + 60.0; // seek and row
        let stage = Rect::from_min_max(pos2(i.left(), i.top() + 60.0), pos2(i.right(), i.bottom() - low));
        let tall = i.width() < 520.0;
        let d = if tall { (stage.height() * 0.5).min(200.0) } else { stage.height().min(stage.width() * 0.36).min(300.0) } - 8.0;
        let mid = if tall { pos2(stage.center().x, stage.top() + d / 2.0 + 4.0) } else { pos2(stage.right() - d / 2.0 - 4.0, stage.center().y) };
        let busy = matches!(s.mode, Mode::Checking | Mode::Updating(_));
        let ready = s.talon().is_some() && !busy && (self.view != View::Files || !s.tracks.is_empty()) && (self.view != View::Pc || self.engine.has_output());
        let b = ui.interact(Rect::from_center_size(mid, Vec2::splat(d)), Id::unique("play"), if ready { Sense::click() } else { Sense::hover() });
        b.widget_info(|| WidgetInfo::labeled(Role::Button, ready, if on { "Pause" } else { "Play" }));
        if b.clicked() {
            self.go(s);
        }
        let dt = ui.input(|i| i.stable_dt).min(0.05);
        let still = ui.style().animation_time == 0.0;
        self.shape = [spring(ui.ctx(), Id::unique("cookie"), on as u8 as f32), spring(ui.ctx(), Id::unique("square"), b.is_pointer_button_down_on() as u8 as f32)];
        if on && !still {
            self.spin += dt * 0.35;
            self.phase += dt * 5.0;
        }
        let ([cookie, square], spin, loud) = (self.shape, self.spin, if still { 0.0 } else { self.level });
        let fade = if ready { 1.0 } else { 0.45 };
        let radius = move |a: f32| {
            let k = 0.93 + 0.07 * (9.0 * (a - spin)).cos();
            let q = 0.94 / (a.cos().abs().powf(4.5) + a.sin().abs().powf(4.5)).powf(1.0 / 4.5);
            let shape = 1.0 + (k - 1.0) * cookie;
            d / 2.0 * (shape + (q - shape) * square) * (0.94 + 0.09 * loud)
        };
        blob(ui.painter(), mid, radius, c.hero.lerp_to_gamma(c.third, fade));
        if b.has_focus() {
            ui.painter().circle_stroke(mid, d / 2.0 + 6.0, Stroke::new(3.0, c.on_hero));
        }
        let glyph = if !on { Icon::Play } else if self.view == View::Files { Icon::Pause } else { Icon::Stop };
        icon(ui.painter(), glyph, mid, d * 0.36, c.hero.lerp_to_gamma(c.on_third, fade));
        if b.hovered() && ready {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        // Words
        let words = if tall { Rect::from_min_max(pos2(stage.left(), mid.y + d / 2.0 + 14.0), stage.max) } else { stage.with_max_x(mid.x - d / 2.0 - 32.0) };
        let tones = self.view == View::Tone;
        let room = words.height() - if tones { 100.0 } else { 40.0 };
        let mut size = if self.view == View::Pc { 54.0 } else { 84.0f32 }.min(words.width() / 5.2).max(26.0);
        let mut g = galley(ui, &title, heavy(size), c.on_hero, words.width(), 3);
        // Smaller until it fits without being cut.
        while (g.size().y > room || g.elided) && size > 24.0 {
            size -= 4.0;
            g = galley(ui, &title, heavy(size), c.on_hero, words.width(), 3);
        }
        let sub = galley(ui, &note, body(19.0), c.on_hero.gamma_multiply(0.85), words.width(), 3);
        let h = g.size().y + 12.0 + sub.size().y + if tones { 66.0 } else { 0.0 };
        let mut y = if tall { words.top() } else { words.center().y - h / 2.0 };
        ui.painter().galley(pos2(words.left(), y), g.clone(), c.on_hero);
        y += g.size().y + 12.0;
        ui.painter().galley(pos2(words.left(), y), sub.clone(), c.on_hero);
        y += sub.size().y + 16.0;
        if tones {
            let list: [f32; 4] = match s.size {
                Size::Sub => [25.0, 40.0, 60.0, 100.0],
                Size::Full => [25.0, 100.0, 1000.0, 10000.0],
                _ => [100.0, 200.0, 440.0, 1000.0],
            };
            if !list.contains(&self.tone) {
                self.tone = list[1];
            }
            let names = list.map(|hz| if hz >= 1000.0 { format!("{} kHz", hz / 1000.0) } else { format!("{hz} Hz") });
            let items: Vec<_> = names.iter().zip(list).map(|(n, hz)| (n.as_str(), None, hz == self.tone)).collect();
            if let (Some(n), _) = choice(ui, "tones", pos2(words.left(), y), 50.0, 16.0, words.width(), &items, (soft, c.on_hero), (c.on_hero, c.hero), true) {
                self.tone = list[n];
            }
        }

        // The wavy line
        let bar = Rect::from_min_max(pos2(i.left(), i.bottom() - low + 4.0), pos2(i.right(), i.bottom() - 60.0));
        let song = track.as_ref().filter(|t| self.view == View::Files && t.dur > 0.0);
        let seek = ui.interact(bar, Id::unique("seek"), if song.is_some() { Sense::click_and_drag() } else { Sense::hover() });
        let mut part = song.map_or(0.0, |t| (s.pos / t.dur) as f32).clamp(0.0, 1.0);
        if let (Some(t), Some(p)) = (song, seek.interact_pointer_pos()) {
            let to = ((p.x - bar.left()) / bar.width()).clamp(0.0, 1.0);
            self.seek = Some(to);
            if seek.drag_stopped() || seek.clicked() {
                self.engine.play(What::Song(t.id), to as f64 * t.dur);
                self.seek = None;
            }
        } else {
            self.seek = None;
        }
        part = self.seek.unwrap_or(part);
        if self.view != View::Files && on {
            part = 1.0;
        }
        let calm = spring(ui.ctx(), Id::unique("wave"), if on { 1.0 } else { 0.0 });
        let (x, mid_y) = (bar.left() + 5.0 + (bar.width() - 10.0) * part, bar.center().y);
        let high = calm * (4.0 + 13.0 * loud);
        let p = ui.painter();
        if x + 14.0 < bar.right() {
            let from = if part > 0.0 { x + 14.0 } else { bar.left() + 5.0 };
            p.line_segment([pos2(from, mid_y), pos2(bar.right() - 5.0, mid_y)], Stroke::new(9.0, soft));
            p.circle_filled(pos2(from, mid_y), 4.5, soft);
            p.circle_filled(pos2(bar.right() - 5.0, mid_y), 4.5, soft);
        }
        if part > 0.0 {
            let n = ((x - bar.left()) / 3.0) as usize + 2;
            let points: Vec<Pos2> = (0..n)
                .map(|k| {
                    let px = bar.left() + 5.0 + (x - bar.left() - 5.0) * k as f32 / (n - 1) as f32;
                    let ends = ((px - bar.left() - 5.0) / 24.0).min((x - px) / 24.0).clamp(0.0, 1.0);
                    pos2(px, mid_y + high * ends * (px * 0.125 - self.phase).sin())
                })
                .collect();
            p.circle_filled(points[0], 4.5, c.on_hero);
            p.add(Shape::line(points, Stroke::new(9.0, c.on_hero)));
            if song.is_some() {
                p.rect_filled(Rect::from_center_size(pos2(x, mid_y), vec2(6.0, 40.0)), 3, c.on_hero);
            } else {
                p.circle_filled(pos2(x, mid_y), 4.5, c.on_hero);
            }
        }

        // The row below
        let cy = i.bottom() - 26.0;
        if let Some(t) = song {
            let at = self.seek.map_or(s.pos, |k| k as f64 * t.dur);
            line(ui, pos2(i.left(), cy), Align2::LEFT_CENTER, &clock(at), heavy(18.0), c.on_hero, 90.0);
            line(ui, pos2(i.right(), cy), Align2::RIGHT_CENTER, &clock(t.dur), heavy(18.0), c.on_hero, 90.0);
        }
        let last = track.as_ref().is_none_or(|t| s.tracks.last().is_some_and(|l| l.id == t.id));
        for (n, (which, label, enabled)) in [(Icon::Prev, "Previous", song.is_some()), (Icon::Stop, "Stop", s.mode != Mode::Idle), (Icon::Next, "Next", song.is_some() && !last)].into_iter().enumerate() {
            let rect = Rect::from_center_size(pos2(i.center().x + (n as f32 - 1.0) * 76.0, cy), vec2(66.0, 52.0));
            if (Button { id: Id::unique(label), rect, fill: soft, ink: c.on_hero, radius: 26.0, label, icon: Some(which), size: 0.0, enabled }).show(ui) {
                match which {
                    Icon::Prev => self.hop(s, -1),
                    Icon::Next => self.hop(s, 1),
                    _ => self.engine.stop(),
                }
            }
        }
    }

    fn volume(&mut self, ui: &mut Ui, c: &Palette, s: &Shared, r: Rect) {
        ui.painter().rect_filled(r, 44, c.second);
        let i = r.shrink2(vec2(30.0f32.min(r.width() * 0.06), 20.0));
        let span = (MIN_WATTS, s.size.watts());
        let clean = s.clean().filter(|w| *w < span.1);
        let w = line(ui, pos2(i.left(), i.top() + 30.0), Align2::LEFT_CENTER, &watts(s.watts), heavy(62.0), c.on_second, 260.0);
        let mut hint = match s.size {
            Size::Full => "Deep bass included. ".to_string(),
            Size::Sub => {
                let t = s.tuning();
                format!("{}Only {:.0} to {:.0} Hz. ", if s.speaker == Speaker::Unknown { "Not checked, assuming 2 Ω. " } else { "" }, t.low, t.high)
            }
            _ => String::new(),
        };
        if let Some(w) = clean {
            hint += &if s.watts > w { format!("Distorts above {} on this supply", watts(w)) } else { format!("Clean up to {} on this supply", watts(w)) };
        }
        let g = galley(ui, &hint, heavy(15.0), c.on_second, i.width() - w - 24.0, 2);
        ui.painter().galley(pos2(i.right() - g.size().x, i.top() + 30.0 - g.size().y / 2.0), g, c.on_second);

        let bottom = 46.0;
        let two = i.width() < 520.0; // the check in a row of its own
        let foot = if two { 2.0 * bottom + 10.0 } else { bottom };
        let bar = Rect::from_min_max(pos2(i.left(), i.top() + 68.0), pos2(i.right(), i.bottom() - foot - 12.0));
        if let (Some(p), _) = slider(ui, Id::unique("volume"), bar, to_part(s.watts, span), clean.map_or(1.0, |w| to_part(w, span)), c.on_second, c.third, "Volume", &watts(s.watts)) {
            self.engine.set_watts(from_part(p, span));
        }

        let label = match s.speaker {
            _ if s.mode == Mode::Checking => "Checking…".to_string(),
            Speaker::Ohms(r) if r < 9.95 => format!("About {r:.1} Ω"),
            Speaker::Ohms(r) => format!("About {r:.0} Ω"),
            Speaker::None => "No speaker found".into(),
            Speaker::Unknown => "Check speaker".into(),
        };
        let cw = if two { i.width() } else { galley(ui, &label, heavy(15.0), c.on_third, 200.0, 1).size().x + 34.0 };
        let y = i.bottom() - foot;
        let soft = c.second.lerp_to_gamma(c.on_second, 0.13);
        let names = if i.width() > 640.0 { ["Small, 5 W", "Medium, 20 W", "Big, 60 W", "Full range", "Sub"] } else { ["Small", "Medium", "Big", "Full", "Sub"] };
        let items: Vec<_> = Size::ALL.iter().zip(names).map(|(z, n)| (n, None, *z == s.size)).collect();
        if let (Some(n), _) = choice(ui, "size", pos2(i.left(), y), bottom, 15.0, if two { i.width() } else { i.width() - cw - 16.0 }, &items, (soft, c.on_second), (c.on_second, c.second), true) {
            self.engine.set_size(Size::ALL[n]);
        }
        let enabled = s.mode == Mode::Checking || s.talon().is_some() && matches!(s.mode, Mode::Idle | Mode::Paused);
        let b = Button { id: Id::unique("check"), rect: Rect::from_min_max(pos2(i.right() - cw, i.bottom() - bottom), i.max), fill: c.third, ink: c.on_third, radius: bottom / 2.0, label: &label, icon: None, size: 15.0, enabled };
        if b.show(ui) {
            if s.mode == Mode::Checking { self.engine.stop() } else { self.engine.check() }
        }
    }

    fn side(&mut self, ui: &mut Ui, c: &Palette, s: &Shared, r: Rect) {
        ui.painter().rect_filled(r, 44, c.container);
        let i = r.shrink(18.0);
        let items = [("Up next", None, !self.tuning), ("Tuning", None, self.tuning)];
        if let (Some(n), _) = choice(ui, "side", i.min, 46.0, 18.0, i.width(), &items, (c.high, c.on), (c.on, c.container), true) {
            self.tuning = n == 1;
        }
        if self.tuning {
            let card = i.with_min_y(i.bottom() - 100.0);
            self.battery(ui, c, s, card);
            self.tune(ui, c, s, Rect::from_min_max(pos2(i.left(), i.top() + 58.0), pos2(i.right(), card.top() - 12.0)));
            return;
        }

        let add = i.with_min_y(i.bottom() - 66.0);
        let n = self.adding.load(Relaxed);
        let label = if n > 0 { format!("Adding {n}") } else { "Add music".into() };
        if (Button { id: Id::unique("add"), rect: add, fill: c.primary, ink: c.on_primary, radius: 33.0, label: &label, icon: Some(Icon::Plus), size: 20.0, enabled: true }).show(ui) {
            self.pick(ui.ctx());
        }

        let card = Rect::from_min_max(pos2(i.left(), add.top() - 112.0), pos2(i.right(), add.top() - 12.0));
        self.battery(ui, c, s, card);

        let list = Rect::from_min_max(pos2(i.left(), i.top() + 58.0), pos2(i.right(), card.top() - 12.0));
        if s.tracks.is_empty() {
            line(ui, list.center(), Align2::CENTER_CENTER, "Nothing here yet", body(18.0), c.dim, list.width());
            return;
        }
        let now = s.track().map(|t| t.id);
        let mut inner = ui.new_child(UiBuilder::new().max_rect(list));
        ScrollArea::vertical().id_salt("list").auto_shrink(false).show_rows(&mut inner, 60.0, s.tracks.len(), |ui, rows| {
            ui.spacing_mut().item_spacing.y = 4.0;
            for n in rows {
                let t = &s.tracks[n];
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
                let playing = now == Some(t.id);
                let (fill, ink) = if playing { (c.primary, c.on_primary) } else { (c.high, c.on) };
                let id = Id::unique(("track", t.id));
                let close = rect.with_min_x(rect.right() - 48.0);
                let b = ui.interact(rect.with_max_x(close.left()), id, Sense::click());
                b.widget_info(|| WidgetInfo::labeled(Role::Button, true, &t.title));
                let radius = spring(ui.ctx(), id.with("r"), if playing { 30.0 } else { 12.0 }).clamp(4.0, 30.0) as u8;
                let p = ui.painter();
                p.rect_filled(rect, radius, if b.hovered() { fill.lerp_to_gamma(ink, 0.08) } else { fill });
                if b.has_focus() {
                    p.rect_stroke(rect.shrink(1.5), radius, Stroke::new(3.0, ink), StrokeKind::Inside);
                }
                let room = rect.width() - 74.0;
                let more = if t.artist.is_empty() { clock(t.dur) } else { format!("{}  ·  {}", t.artist, clock(t.dur)) };
                line(ui, rect.min + vec2(20.0, 20.0), Align2::LEFT_CENTER, &t.title, heavy(17.0), ink, room);
                line(ui, rect.min + vec2(20.0, 41.0), Align2::LEFT_CENTER, &more, body(14.0), ink.gamma_multiply(0.85), room);
                if b.clicked() {
                    self.view = View::Files;
                    self.engine.play(What::Song(t.id), 0.0);
                }
                let x = ui.interact(close, id.with("x"), Sense::click());
                x.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Remove {}", t.title)));
                icon(ui.painter(), Icon::Close, close.center(), 22.0, ink.gamma_multiply(if x.hovered() || x.has_focus() { 1.0 } else { 0.7 }));
                if x.clicked() {
                    self.engine.remove(t.id);
                }
                if b.hovered() || x.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
            }
        });
    }

    fn battery(&mut self, ui: &mut Ui, c: &Palette, s: &Shared, card: Rect) {
        ui.painter().rect_filled(card, 28, c.high);
        let k = card.shrink2(vec2(20.0, 12.0));
        let y = k.top() + 15.0;
        let w = line(ui, pos2(k.left(), y), Align2::LEFT_CENTER, "Battery limit", heavy(17.0), c.on, 160.0);
        let v = line(ui, pos2(k.right(), y), Align2::RIGHT_CENTER, &format!("{} A", s.amps), heavy(25.0), c.on, 100.0);
        if let Some(t) = s.talon().filter(|t| t.state == State::On) {
            let room = k.width() - w - v - 20.0;
            if t.amps > s.amps * 0.97 {
                line(ui, pos2(k.left() + w + 10.0, y), Align2::LEFT_CENTER, "holding back", heavy(14.0), c.third, room);
            } else {
                line(ui, pos2(k.left() + w + 10.0, y), Align2::LEFT_CENTER, &format!("{:.1} A, {:.0} W", t.amps, t.amps * t.volts()), body(14.0), c.dim, room);
            }
        }
        let (new, done) = slider(ui, Id::unique("amps"), k.with_min_y(k.bottom() - 40.0), to_part(s.amps, AMPS), 1.0, c.primary, c.third, "Most current from the battery", &format!("{} amps", s.amps));
        if let Some(p) = new {
            let a = from_part(p, AMPS);
            self.engine.set_amps(if a >= 10.0 { a.round() } else { (a * 2.0).round() / 2.0 });
        }
        if done {
            self.engine.save();
        }
    }

    /// Ten bands over the curve they make, the cuts and the loudness.
    fn tune(&mut self, ui: &mut Ui, c: &Palette, s: &Shared, r: Rect) {
        let mut t = s.tuning();
        let mut done = false;
        const PRESETS: [(&str, [f32; 10]); 4] = [
            ("Flat", [0.0; 10]),
            ("Bass", [5.0, 6.0, 4.0, 1.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
            ("V shape", [5.0, 5.0, 3.0, 0.0, -2.0, -2.0, 0.0, 2.5, 4.0, 4.0]),
            ("Voice", [-6.0, -4.0, 0.0, 2.0, 3.0, 3.0, 2.0, 1.0, 0.0, -2.0]),
        ];
        let items = PRESETS.map(|(n, b)| (n, None, b == t.bands));
        if let (Some(n), _) = choice(ui, "preset", r.min, 38.0, 15.0, r.width(), &items, (c.high, c.on), (c.third, c.on_third), true) {
            (t.bands, done) = (PRESETS[n].1, true);
        }

        // The curve, with a handle for each band
        let sliders = 3.0 * 54.0;
        let area = Rect::from_min_max(pos2(r.left(), r.top() + 48.0), pos2(r.right(), r.bottom() - 40.0 - sliders - 10.0));
        ui.painter().rect_filled(area, 24, c.high);
        let plot = Rect::from_min_max(area.min + vec2(8.0, 8.0), area.max - vec2(8.0, 26.0));
        let step = plot.width() / 10.0;
        let y = |db: f32| plot.center().y - (db / 15.0).clamp(-1.0, 1.0) * plot.height() / 2.0;
        let n = (plot.width() / 3.0) as usize;
        let xs: Vec<f32> = (0..=n).map(|k| plot.left() + plot.width() * k as f32 / n as f32).collect();
        let curve = t.curve(xs.iter().map(|x| (BANDS[0] * 2f32.powf((x - plot.left()) / step - 0.5)).min(HIGH.1)));
        let p = ui.painter();
        p.line_segment([pos2(plot.left(), y(0.0)), pos2(plot.right(), y(0.0))], Stroke::new(1.5, c.dim.gamma_multiply(0.4)));
        let mut under = Mesh::default();
        for (k, (x, db)) in xs.iter().zip(&curve).enumerate() {
            under.colored_vertex(pos2(*x, y(*db)), c.primary.gamma_multiply(0.35));
            under.colored_vertex(pos2(*x, plot.bottom()), c.primary.gamma_multiply(0.05));
            if k > 0 {
                let k = 2 * k as u32;
                under.add_triangle(k - 2, k - 1, k);
                under.add_triangle(k - 1, k, k + 1);
            }
        }
        p.add(under);
        p.add(Shape::line(xs.iter().zip(&curve).map(|(x, db)| pos2(*x, y(*db))).collect(), Stroke::new(3.5, c.primary)));
        for i in 0..10 {
            let column = Rect::from_min_size(pos2(plot.left() + step * i as f32, plot.top()), vec2(step, area.bottom() - plot.top()));
            let id = Id::unique(("band", i));
            let b = ui.interact(column, id, Sense::click_and_drag()).on_hover_cursor(CursorIcon::ResizeVertical);
            let name = if BANDS[i] >= 1000.0 { format!("{}k", BANDS[i] / 1000.0) } else { format!("{}", BANDS[i] as u32) };
            if b.double_clicked() {
                (t.bands[i], done) = (0.0, true);
            } else if let Some(db) = finger(ui, &b, t.bands[i], -b.drag_delta().y / (plot.height() / 2.0) * 15.0).or_else(|| {
                let at = b.interact_pointer_pos().filter(|_| b.dragged() && !cfg!(target_os = "android"))?;
                Some((plot.center().y - at.y) / (plot.height() / 2.0) * 15.0)
            }) {
                t.bands[i] = ((db * 2.0).round() / 2.0).clamp(-MOST_DB, MOST_DB);
            }
            if b.has_focus() {
                ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { vertical_arrows: true, ..Default::default() }));
                let step = ui.input(|k| k.num_presses(Key::ArrowUp) as f32 - k.num_presses(Key::ArrowDown) as f32) * 0.5;
                if step != 0.0 {
                    (t.bands[i], done) = ((t.bands[i] + step).clamp(-MOST_DB, MOST_DB), true);
                }
            }
            done |= b.drag_stopped();
            b.widget_info(|| WidgetInfo::slider(true, t.bands[i] as f64, format!("{name} Hz, {} dB", t.bands[i])));
            let (x, active) = (column.center().x, b.is_pointer_button_down_on() || b.dragged() || b.has_focus());
            let p = ui.painter();
            let grow = spring(ui.ctx(), id.with("grow"), if active { 1.0 } else if b.hovered() { 0.5 } else { 0.0 });
            let knob = Rect::from_center_size(pos2(x, y(t.bands[i])), vec2(12.0 + 6.0 * grow, 26.0 + 4.0 * grow));
            p.rect_filled(knob, (knob.width() / 2.0) as u8, c.on);
            let (text, ink) = if active || b.hovered() { (format!("{:+}", t.bands[i]), c.on) } else { (name, c.dim) };
            line(ui, pos2(x, area.bottom() - 14.0), Align2::CENTER_CENTER, &text, heavy(12.5), ink, step + 8.0);
        }

        // The sliders
        let hz = |v: f32| if v >= 1000.0 { format!("{:.1} kHz", v / 1000.0) } else { format!("{v:.0} Hz") };
        let mut top = area.bottom() + 10.0;
        for (n, name) in ["Low cut, protects the cone", "High cut", "Loudness"].into_iter().enumerate() {
            let (part, text) = match n {
                0 => (to_part(t.low, LOW), hz(t.low)),
                1 => (to_part(t.high, HIGH), if t.high >= HIGH.1 { "Off".into() } else { hz(t.high) }),
                _ => (t.punch / MOST_DB, if t.punch == 0.0 { "Normal".into() } else { format!("+{} dB", t.punch) }),
            };
            let w = line(ui, pos2(r.right() - 6.0, top + 9.0), Align2::RIGHT_CENTER, &text, heavy(16.0), c.on, 120.0);
            line(ui, pos2(r.left() + 6.0, top + 9.0), Align2::LEFT_CENTER, name, heavy(15.0), c.dim, r.width() - w - 24.0);
            let bar = Rect::from_min_size(pos2(r.left(), top + 21.0), vec2(r.width(), 26.0));
            let (new, end) = slider(ui, Id::unique(("cut", n)), bar, part, 1.0, c.primary, c.third, name, &text);
            if let Some(p) = new {
                let round = |v: f32| if v < 1000.0 { v.round() } else { (v / 100.0).round() * 100.0 };
                match n {
                    0 => t.low = round(from_part(p, LOW)),
                    1 => t.high = if p > 0.985 { HIGH.1 } else { round(from_part(p, HIGH)) },
                    _ => t.punch = (p * MOST_DB * 2.0).round() / 2.0,
                }
            }
            done |= end;
            top += 54.0;
        }

        let names = ["Small", "Medium", "Big", "Full range", "Sub"];
        let foot = Rect::from_min_max(pos2(r.left(), r.bottom() - 34.0), r.max);
        line(ui, pos2(foot.left() + 6.0, foot.center().y), Align2::LEFT_CENTER, &format!("Saved for {}", names[s.size as usize]), body(15.0), c.dim, foot.width() - 110.0);
        let b = Button { id: Id::unique("reset"), rect: foot.with_min_x(foot.right() - 84.0), fill: c.high, ink: c.on, radius: 17.0, label: "Reset", icon: None, size: 14.0, enabled: t != s.size.tuning() };
        if b.show(ui) {
            (t, done) = (s.size.tuning(), true);
        }
        if t != s.tuning() {
            self.engine.set_tuning(t);
        }
        if done {
            self.engine.save();
        }
    }
}
