use crate::color::Color;
use crate::ecs::prelude::*;
use crate::render::RenderCounts;
use crate::ui::{Font, Rect, Styled, Text, UI};

pub const HISTORY: usize = 240;
pub const MAX_PHASES: usize = 8;
const WINDOW: f32 = 0.5;
const GOOD_MS: f32 = 1000.0 / 55.0;
const OK_MS: f32 = 1000.0 / 30.0;

pub type PerfLine = fn(&World) -> String;

#[derive(Resource, Clone, Copy, Default, Debug)]
pub struct FrameSample {
    phases: [(&'static str, f32); MAX_PHASES],
    len: usize,
    pub work: f32,
    pub counts: Option<RenderCounts>,
}

impl FrameSample {
    pub fn phase(mut self, name: &'static str, ms: f32) -> Self {
        if self.len < MAX_PHASES {
            self.phases[self.len] = (name, ms);
            self.len += 1;
        }
        self
    }

    pub fn phases(&self) -> &[(&'static str, f32)] {
        &self.phases[..self.len]
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PerfStyle {
    pub size: f32,
    pub small: f32,
    pub line: f32,
    pub small_line: f32,
    pub pad: f32,
    pub z: f32,
    pub graph_height: f32,
    pub graph_ms: f32,
    pub good: Color,
    pub ok: Color,
    pub bad: Color,
    pub text: Color,
    pub dim: Color,
    pub highlight: Color,
    pub background: Color,
}

impl Default for PerfStyle {
    fn default() -> Self {
        PerfStyle {
            size: 16.0,
            small: 12.0,
            line: 20.0,
            small_line: 15.0,
            pad: 12.0,
            z: 1000.0,
            graph_height: 40.0,
            graph_ms: 1000.0 / 30.0,
            good: Color::rgb(120, 230, 170),
            ok: Color::rgb(240, 200, 90),
            bad: Color::rgb(240, 80, 70),
            text: Color::rgb(210, 215, 210),
            dim: Color::rgb(210, 215, 210).with_alpha(0.55),
            highlight: Color::WHITE,
            background: Color::BLACK.with_alpha(0.55),
        }
    }
}

impl PerfStyle {
    fn budget(&self, ms: f32) -> Color {
        if ms <= GOOD_MS {
            self.good
        } else if ms <= OK_MS {
            self.ok
        } else {
            self.bad
        }
    }
}

struct Panel {
    title: String,
    title_color: Color,
    phases: Vec<f32>,
    cells: Vec<String>,
    dominant: usize,
    stats: Vec<String>,
}

#[derive(Resource)]
pub struct PerfOverlay {
    pub visible: bool,
    pub style: PerfStyle,
    pub hint: Option<String>,
    lines: Vec<PerfLine>,
    fps: f32,
    worst_ms: f32,
    frames: u32,
    elapsed: f32,
    worst: f32,
    worst_sample: FrameSample,
    shown_sample: FrameSample,
    dirty: bool,
    history: [f32; HISTORY],
    head: usize,
    panel: Option<Panel>,
}

impl Default for PerfOverlay {
    fn default() -> Self {
        PerfOverlay {
            visible: false,
            style: PerfStyle::default(),
            hint: None,
            lines: Vec::new(),
            fps: 0.0,
            worst_ms: 0.0,
            frames: 0,
            elapsed: 0.0,
            worst: 0.0,
            worst_sample: FrameSample::default(),
            shown_sample: FrameSample::default(),
            dirty: true,
            history: [0.0; HISTORY],
            head: 0,
            panel: None,
        }
    }
}

impl PerfOverlay {
    pub fn toggle(&mut self) {
        self.set_visible(!self.visible);
    }

    pub fn set_visible(&mut self, visible: bool) {
        if self.visible != visible {
            self.visible = visible;
            self.dirty = true;
        }
    }

    pub fn line(&mut self, line: PerfLine) -> &mut Self {
        self.lines.push(line);
        self.dirty = true;
        self
    }

    pub fn fps(&self) -> f32 {
        self.fps
    }

    pub fn worst_ms(&self) -> f32 {
        self.worst_ms
    }

    pub fn text(&self) -> impl Iterator<Item = &str> {
        self.panel.iter().flat_map(|p| {
            std::iter::once(p.title.as_str())
                .chain(p.cells.iter().map(String::as_str))
                .chain(p.stats.iter().map(String::as_str))
        })
    }

    pub fn history(&self) -> impl Iterator<Item = f32> + '_ {
        (0..HISTORY).map(move |i| self.history[(self.head + i) % HISTORY])
    }

    fn advance(&mut self, dt: f32, sample: FrameSample) -> bool {
        self.frames += 1;
        self.elapsed += dt;
        if dt > self.worst {
            self.worst = dt;
            self.worst_sample = sample;
        }
        if self.visible {
            self.history[self.head] = dt * 1000.0;
            self.head = (self.head + 1) % HISTORY;
        }
        let window = self.elapsed >= WINDOW;
        if window {
            self.fps = self.frames as f32 / self.elapsed;
            self.worst_ms = self.worst * 1000.0;
            self.shown_sample = self.worst_sample;
            self.frames = 0;
            self.elapsed = 0.0;
            self.worst = 0.0;
        }
        let rebuild = self.visible && (window || self.dirty || self.panel.is_none());
        if rebuild {
            self.dirty = false;
        }
        rebuild
    }

    fn build(&self, world: &World) -> Panel {
        let total = world.query::<(&Transform,)>().count();
        let statics = world.query::<(&Transform, &Static)>().count();
        let (fps, worst_ms, sample) = (self.fps, self.worst_ms, self.shown_sample);
        let named: Vec<(&str, f32)> = sample
            .phases()
            .iter()
            .copied()
            .chain(std::iter::once((
                "outside",
                (worst_ms - sample.work).max(0.0),
            )))
            .collect();
        let phases: Vec<f32> = named.iter().map(|(_, ms)| *ms).collect();
        let dominant = (0..phases.len())
            .max_by(|&a, &b| phases[a].total_cmp(&phases[b]))
            .unwrap_or(0);
        let title_color = if fps >= 55.0 {
            self.style.good
        } else if fps >= 30.0 {
            self.style.ok
        } else {
            self.style.bad
        };
        let mut stats = Vec::new();
        if let Some(c) = sample.counts {
            stats.push(format!("{} draw calls", c.draw_calls));
            stats.push(format!("{} instances", c.instances));
            stats.push(format!("{}k triangles", c.triangles / 1000));
        }
        stats.extend(self.lines.iter().map(|line| line(world)));
        stats.push(format!("{statics} static entities"));
        stats.push(format!("{} dynamic entities", total - statics));
        Panel {
            title: format!("{fps:.0} FPS  worst {worst_ms:.1} ms"),
            title_color,
            cells: named
                .iter()
                .map(|(name, ms)| format!("{name:<8}{ms:>5.1}"))
                .collect(),
            phases,
            dominant,
            stats,
        }
    }
}

pub fn install(world: &mut World) {
    if world.resource::<PerfOverlay>().is_err() {
        world.insert_resource(PerfOverlay::default());
    }
}

pub fn sample(world: &mut World, dt: f32) {
    let sample = world.resource::<FrameSample>().copied().unwrap_or_default();
    let Ok(p) = world.resource_mut::<PerfOverlay>() else {
        return;
    };
    if !p.advance(dt, sample) {
        return;
    }
    let Ok(p) = world.resource::<PerfOverlay>() else {
        return;
    };
    let panel = p.build(world);
    if let Ok(p) = world.resource_mut::<PerfOverlay>() {
        p.panel = Some(panel);
    }
}

fn plate(p: &PerfOverlay, panel: &Panel, ui: &UI) -> Rect {
    let s = &p.style;
    let rows = panel.cells.len().div_ceil(2);
    let grid_w = ui.text_width_font(Font::Mono, s.small, &"0".repeat(29));
    let width = panel
        .stats
        .iter()
        .chain(std::iter::once(&panel.title))
        .chain(p.hint.as_ref())
        .map(|t| ui.text_width(s.size, t))
        .fold(grid_w.max(HISTORY as f32), f32::max);
    let height = s.line
        + 10.0
        + rows as f32 * s.small_line
        + 6.0
        + s.graph_height
        + 8.0
        + panel.stats.len() as f32 * s.line
        + if p.hint.is_some() {
            s.small_line + 4.0
        } else {
            0.0
        };
    Rect::new(s.pad - 8.0, s.pad - 6.0, width + 16.0, height + 10.0).with_z(s.z)
}

pub fn area(world: &World, ui: &UI) -> Option<Rect> {
    let p = world.resource::<PerfOverlay>().ok()?;
    let panel = p.panel.as_ref().filter(|_| p.visible)?;
    Some(plate(p, panel, ui))
}

pub fn draw(world: &World, ui: &mut UI) {
    let Ok(p) = world.resource::<PerfOverlay>() else {
        return;
    };
    let Some(panel) = p.panel.as_ref().filter(|_| p.visible) else {
        return;
    };
    let s = &p.style;
    let rows = panel.cells.len().div_ceil(2);
    let cell_w = ui.text_width_font(Font::Mono, s.small, &"0".repeat(16));
    let plate = plate(p, panel, ui);
    let width = plate.w - 16.0;
    let x = s.pad;
    let mut y = s.pad;
    ui.fill(plate, s.background);
    let text_z = s.z + 0.02;
    ui.label(x, y, &panel.title, panel.title_color, s.size, text_z);
    y += s.line;

    let total: f32 = panel.phases.iter().sum();
    if total > 0.0 {
        let mut bx = x;
        for (i, ms) in panel.phases.iter().enumerate() {
            let w = ms / total * width;
            let color = if i == panel.dominant {
                s.ok
            } else if i % 2 == 0 {
                s.dim
            } else {
                s.dim.with_alpha(s.dim.a * 0.5)
            };
            ui.fill(Rect::new(bx, y + 1.0, w, 4.0).with_z(s.z + 0.01), color);
            bx += w;
        }
    }
    y += 10.0;

    for (i, cell) in panel.cells.iter().enumerate() {
        let (col, row) = (i / rows, i % rows);
        let color = if i == panel.dominant { s.ok } else { s.dim };
        ui.add(
            Text::new(x + col as f32 * cell_w, y + row as f32 * s.small_line, cell)
                .font(Font::Mono)
                .font_size(s.small)
                .fg(color)
                .z(text_z),
        );
    }
    y += rows as f32 * s.small_line + 6.0;

    draw_graph(p, ui, Rect::new(x, y, width, s.graph_height));
    y += s.graph_height + 8.0;

    for (i, text) in panel.stats.iter().enumerate() {
        ui.label(x, y + i as f32 * s.line, text, s.text, s.size, text_z);
    }
    if let Some(hint) = &p.hint {
        let y = y + panel.stats.len() as f32 * s.line + 4.0;
        ui.label(x, y, hint, s.dim, s.small, text_z);
    }
}

fn draw_graph(p: &PerfOverlay, ui: &mut UI, area: Rect) {
    let s = &p.style;
    let z = s.z + 0.01;
    ui.fill(area.with_z(z), Color::BLACK.with_alpha(0.35));
    let scale = area.h / s.graph_ms;
    let bar_w = area.w / HISTORY as f32;
    let worst = (0..HISTORY)
        .max_by(|&a, &b| p.history[a].total_cmp(&p.history[b]))
        .unwrap_or(0);
    for i in 0..HISTORY {
        let slot = (p.head + i) % HISTORY;
        let ms = p.history[slot];
        if ms <= 0.0 {
            continue;
        }
        let h = (ms * scale).min(area.h);
        let color = if slot == worst {
            s.highlight
        } else {
            s.budget(ms)
        };
        ui.fill(
            Rect::new(area.x + i as f32 * bar_w, area.y + area.h - h, bar_w, h).with_z(z + 0.005),
            color,
        );
    }
    for ms in [1000.0 / 60.0, 1000.0 / 30.0] {
        if ms <= s.graph_ms {
            let ly = area.y + area.h - ms * scale;
            ui.fill(
                Rect::new(area.x, ly, area.w, 1.0).with_z(z + 0.008),
                s.text.with_alpha(0.3),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static CALLS: AtomicUsize = AtomicUsize::new(0);

    fn counted(_: &World) -> String {
        CALLS.fetch_add(1, Ordering::SeqCst);
        "7 active particles".to_string()
    }

    fn world() -> World {
        let mut world = World::new();
        install(&mut world);
        world
            .resource_mut::<PerfOverlay>()
            .unwrap()
            .set_visible(true);
        world
    }

    #[test]
    fn a_game_that_installs_nothing_starts_hidden() {
        let mut world = World::new();
        install(&mut world);
        assert!(!world.resource::<PerfOverlay>().unwrap().visible);
    }

    fn overlay(world: &World) -> &PerfOverlay {
        world.resource::<PerfOverlay>().unwrap()
    }

    #[test]
    fn the_window_reports_fps_and_the_worst_frame() {
        let mut world = world();
        for _ in 0..24 {
            sample(&mut world, 0.02);
        }
        sample(&mut world, 0.05);
        let p = overlay(&world);
        assert!((p.worst_ms() - 50.0).abs() < 0.01);
        assert!((p.fps() - 25.0 / 0.53).abs() < 0.01);
        assert!(p.text().any(|t| t == "47 FPS  worst 50.0 ms"));
    }

    #[test]
    fn the_worst_frame_keeps_its_phases_and_render_counts() {
        let mut world = world();
        let mut frame = FrameSample::default()
            .phase("tick", 0.5)
            .phase("acquire", 9.5);
        frame.work = 10.0;
        frame.counts = Some(RenderCounts {
            draw_calls: 50,
            instances: 156,
            triangles: 47_500,
        });
        world.insert_resource(frame);
        sample(&mut world, 0.6);
        let p = overlay(&world);
        let panel = p.panel.as_ref().unwrap();
        assert_eq!(panel.cells[panel.dominant], "outside 590.0");
        assert!(p.text().any(|t| t == "acquire   9.5"));
        assert!(p.text().any(|t| t == "50 draw calls"));
        assert!(p.text().any(|t| t == "47k triangles"));
    }

    #[test]
    fn without_render_counts_the_count_lines_are_left_out() {
        let mut world = world();
        sample(&mut world, 0.6);
        assert!(!overlay(&world).text().any(|t| t.ends_with("draw calls")));
        assert!(overlay(&world).text().any(|t| t == "0 static entities"));
    }

    #[test]
    fn lines_rebuild_only_on_window_end_or_toggle_and_show_the_extension_line() {
        let mut world = world();
        world.resource_mut::<PerfOverlay>().unwrap().line(counted);
        let before = CALLS.load(Ordering::SeqCst);
        sample(&mut world, 0.1);
        assert_eq!(CALLS.load(Ordering::SeqCst), before + 1);
        assert!(overlay(&world).text().any(|t| t == "7 active particles"));
        sample(&mut world, 0.1);
        sample(&mut world, 0.1);
        assert_eq!(CALLS.load(Ordering::SeqCst), before + 1);
        sample(&mut world, 0.25);
        assert_eq!(CALLS.load(Ordering::SeqCst), before + 2);
        world.resource_mut::<PerfOverlay>().unwrap().toggle();
        sample(&mut world, 0.6);
        assert_eq!(CALLS.load(Ordering::SeqCst), before + 2);
        world.resource_mut::<PerfOverlay>().unwrap().toggle();
        sample(&mut world, 0.01);
        assert_eq!(CALLS.load(Ordering::SeqCst), before + 3);
    }

    #[test]
    fn history_records_frames_only_while_visible() {
        let mut world = world();
        sample(&mut world, 0.02);
        world
            .resource_mut::<PerfOverlay>()
            .unwrap()
            .set_visible(false);
        sample(&mut world, 0.03);
        let history: Vec<f32> = overlay(&world).history().collect();
        assert_eq!(history.len(), HISTORY);
        assert_eq!(history.iter().filter(|ms| **ms > 0.0).count(), 1);
        assert!((history[HISTORY - 1] - 20.0).abs() < 0.01);
    }
}
