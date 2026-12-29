use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use fontdue::FontSettings;

pub const ATLAS_W: usize = 2048;
pub const ATLAS_MAX_H: usize = 2048;
pub const ATLAS_CHANNELS: usize = 2;
const METRIC_PX: f32 = 32.0;
const SDF_PX: f32 = 40.0;
const SDF_SPREAD: usize = 6;
const SDF_OVERSAMPLE: usize = 2;
const SPRITE_PX: usize = 256;
pub const SPRITE_COUNT: usize = 6;
const CAPSULE_RADIUS: f32 = 1.0 / 3.0;
const DENSE: usize = 0x2070;
const BLANK: u16 = 0;
const FALLBACK: u16 = 1;
const SYMBOLS: &str = "▸✓↺\u{FFFD}";
const FALLBACK_CHARS: [char; 2] = ['\u{FFFD}', '?'];

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
pub enum Font {
    #[default]
    Sans,
    Mono,
    Bold,
    Italic,
    BoldItalic,
}

const FONTS: [Font; 5] = [
    Font::Sans,
    Font::Mono,
    Font::Bold,
    Font::Italic,
    Font::BoldItalic,
];

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Glyph {
    pub uv_min: [f32; 2],
    pub uv_max: [f32; 2],
    pub size: [f32; 2],
    pub bearing: [f32; 2],
    pub advance: f32,
}

impl Glyph {
    pub fn visible(&self) -> bool {
        self.size[0] > 0.0 && self.size[1] > 0.0
    }

    fn scaled(&self, px: f32) -> Glyph {
        Glyph {
            uv_min: self.uv_min,
            uv_max: self.uv_max,
            size: [self.size[0] * px, self.size[1] * px],
            bearing: [self.bearing[0] * px, self.bearing[1] * px],
            advance: self.advance * px,
        }
    }
}

struct Metrics {
    ascent: f32,
    cap: f32,
    line: f32,
}

struct Face {
    metrics: Metrics,
    glyphs: Vec<Glyph>,
    dense: Vec<u16>,
    sparse: Vec<(char, u16)>,
}

impl Face {
    fn index(&self, ch: char) -> u16 {
        let code = ch as usize;
        if code < DENSE {
            return self.dense[code];
        }
        match self.sparse.binary_search_by_key(&ch, |&(c, _)| c) {
            Ok(i) => self.sparse[i].1,
            Err(_) => FALLBACK,
        }
    }

    fn glyph(&self, ch: char) -> &Glyph {
        &self.glyphs[self.index(ch) as usize]
    }
}

struct FontData {
    faces: [Face; 5],
    sprites: Vec<([f32; 2], [f32; 2])>,
    pixels: Vec<u8>,
    height: usize,
}

fn shape_alpha(shape: usize, u: f32, v: f32) -> f32 {
    let p = glam::Vec2::new(u * 2.0 - 1.0, v * 2.0 - 1.0);
    let a = match shape {
        0 => 1.0,
        1 => (1.0 - p.length()) / 0.04,
        2 => {
            let t = (p.y + 0.72) / 1.34;
            let inside = p.y <= 0.62 && p.y >= -0.72 && p.x.abs() <= (1.0 - t) * 0.9;
            if inside { 1.0 } else { 0.0 }
        }
        3 => {
            let (x, y) = (p.x.abs(), p.y.abs());
            if x <= 0.86 && y <= 1.0 && y <= -1.732 * x + 1.72 {
                1.0
            } else {
                0.0
            }
        }
        4 => {
            let reach = 1.0 - CAPSULE_RADIUS;
            let spine = glam::Vec2::new(p.x.clamp(-reach, reach), 0.0);
            (CAPSULE_RADIUS - (p - spine).length()) / 0.04
        }
        5 => {
            let falloff = (1.0 - p.length()).max(0.0);
            falloff * falloff
        }
        _ => 0.0,
    };
    a.clamp(0.0, 1.0)
}

#[derive(Clone, Default, Debug)]
pub struct Fonts {
    pub sans: Option<String>,
    pub mono: Option<String>,
    pub bold: Option<String>,
    pub italic: Option<String>,
    pub bold_italic: Option<String>,
    pub extra_chars: String,
}

static CONFIG: OnceLock<Fonts> = OnceLock::new();
static DATA: OnceLock<FontData> = OnceLock::new();
static UNSEEN: AtomicBool = AtomicBool::new(false);

pub fn configure_fonts(fonts: Fonts) {
    if DATA.get().is_some() {
        log::warn!("configure_fonts called after the atlas was already built; ignored");
        return;
    }
    let _ = CONFIG.set(fonts);
}

const SANS_DEFAULT: &[u8] = include_bytes!("../../assets/fonts/DejaVuSans.ttf");
const MONO_DEFAULT: &[u8] = include_bytes!("../../assets/fonts/JetBrainsMono-Regular.ttf");
const BOLD: &[u8] = include_bytes!("../../assets/fonts/DejaVuSans-Bold.ttf");
const ITALIC: &[u8] = include_bytes!("../../assets/fonts/DejaVuSans-Oblique.ttf");
const BOLD_ITALIC: &[u8] = include_bytes!("../../assets/fonts/DejaVuSans-BoldOblique.ttf");

fn parse(bytes: &[u8]) -> Result<fontdue::Font, &'static str> {
    fontdue::Font::from_bytes(bytes, FontSettings::default())
}

fn custom(path: Option<&String>) -> Option<fontdue::Font> {
    let path = path.filter(|p| !p.is_empty())?;
    let font = crate::assets::read(path)
        .map_err(|e| e.to_string())
        .and_then(|bytes| parse(&bytes).map_err(str::to_string));
    font.map_err(|e| log::warn!("font `{path}` failed to load ({e}); using embedded default"))
        .ok()
}

fn data() -> &'static FontData {
    DATA.get_or_init(build)
}

fn charset(extra: &str) -> Vec<char> {
    let mut chars: Vec<char> = (0x20..=0x7E)
        .chain(0xA0..=0xFF)
        .chain(0x2000..=0x206F)
        .filter_map(char::from_u32)
        .chain(SYMBOLS.chars())
        .chain(extra.chars())
        .filter(|ch| !ch.is_control())
        .collect();
    chars.sort_unstable();
    chars.dedup();
    chars
}

fn line_metrics(font: &fontdue::Font) -> Metrics {
    let lm = font.horizontal_line_metrics(METRIC_PX).unwrap();
    let cap = ('0'..='9')
        .chain('A'..='Z')
        .chain('a'..='z')
        .map(|ch| {
            let m = font.metrics(ch, METRIC_PX);
            (m.ymin + m.height as i32) as f32
        })
        .fold(0.0f32, f32::max);
    Metrics {
        ascent: lm.ascent / METRIC_PX,
        cap: cap / METRIC_PX,
        line: lm.new_line_size / METRIC_PX,
    }
}

struct Raster {
    ch: char,
    w: usize,
    h: usize,
    sdf: Vec<u8>,
    bearing: [f32; 2],
    advance: f32,
}

type Source = (Option<fontdue::Font>, &'static [u8]);

struct Baked {
    metrics: Metrics,
    blank_advance: f32,
    rasters: Vec<Raster>,
}

const INF: f64 = 1e20;

fn edt_1d(f: &[f64], d: &mut [f64], v: &mut [usize], z: &mut [f64]) {
    let parabola = |q: usize, r: usize| {
        let (qf, rf) = (q as f64, r as f64);
        ((f[q] + qf * qf) - (f[r] + rf * rf)) / (2.0 * qf - 2.0 * rf)
    };
    let mut k = 0;
    v[0] = 0;
    z[0] = -INF;
    z[1] = INF;
    for q in 1..f.len() {
        let mut s = parabola(q, v[k]);
        while s <= z[k] {
            k -= 1;
            s = parabola(q, v[k]);
        }
        k += 1;
        v[k] = q;
        z[k] = s;
        z[k + 1] = INF;
    }
    k = 0;
    for (q, out) in d.iter_mut().enumerate() {
        let qf = q as f64;
        while z[k + 1] < qf {
            k += 1;
        }
        let r = v[k] as f64;
        *out = (qf - r) * (qf - r) + f[v[k]];
    }
}

fn edt(grid: &mut [f64], w: usize, h: usize) {
    let n = w.max(h);
    let mut f = vec![0.0; n];
    let mut d = vec![0.0; n];
    let mut v = vec![0usize; n];
    let mut z = vec![0.0; n + 1];
    for x in 0..w {
        for y in 0..h {
            f[y] = grid[y * w + x];
        }
        edt_1d(&f[..h], &mut d[..h], &mut v, &mut z);
        for y in 0..h {
            grid[y * w + x] = d[y];
        }
    }
    for y in 0..h {
        f[..w].copy_from_slice(&grid[y * w..(y + 1) * w]);
        edt_1d(&f[..w], &mut d[..w], &mut v, &mut z);
        grid[y * w..(y + 1) * w].copy_from_slice(&d[..w]);
    }
}

fn rasterize(font: &fontdue::Font, ch: char) -> Raster {
    let k = SDF_OVERSAMPLE;
    let hi_px = SDF_PX * k as f32;
    let (m, coverage) = font.rasterize(ch, hi_px);
    let advance = m.advance_width / hi_px;
    if m.width == 0 || m.height == 0 {
        return Raster {
            ch,
            w: 0,
            h: 0,
            sdf: Vec::new(),
            bearing: [0.0; 2],
            advance,
        };
    }
    let w = m.width.div_ceil(k) + SDF_SPREAD * 2;
    let h = m.height.div_ceil(k) + SDF_SPREAD * 2;
    let (hw, hh) = (w * k, h * k);
    let pad = SDF_SPREAD * k;
    let mut outer = vec![INF; hw * hh];
    let mut inner = vec![0.0; hw * hh];
    for gy in 0..m.height {
        for gx in 0..m.width {
            let a = coverage[gy * m.width + gx] as f64 / 255.0;
            let i = (gy + pad) * hw + gx + pad;
            if a >= 1.0 {
                outer[i] = 0.0;
                inner[i] = INF;
            } else if a > 0.0 {
                let d = 0.5 - a;
                outer[i] = if d > 0.0 { d * d } else { 0.0 };
                inner[i] = if d < 0.0 { d * d } else { 0.0 };
            }
        }
    }
    edt(&mut outer, hw, hh);
    edt(&mut inner, hw, hh);
    let range = (SDF_SPREAD * 2) as f64;
    let samples = (k * k) as f64;
    let mut sdf = vec![0u8; w * h];
    for oy in 0..h {
        for ox in 0..w {
            let mut acc = 0.0;
            for sy in 0..k {
                for sx in 0..k {
                    let i = (oy * k + sy) * hw + ox * k + sx;
                    acc += outer[i].sqrt() - inner[i].sqrt();
                }
            }
            let dist = acc / samples / k as f64;
            sdf[oy * w + ox] = ((0.5 - dist / range).clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    Raster {
        ch,
        w,
        h,
        sdf,
        bearing: [
            (m.xmin as f32 / k as f32 - SDF_SPREAD as f32) / SDF_PX,
            ((m.ymin + m.height as i32) as f32 / k as f32 + SDF_SPREAD as f32) / SDF_PX,
        ],
        advance,
    }
}

fn bake((custom, default): &Source, chars: &[char]) -> Baked {
    let default = parse(default).expect("embedded font");
    let main = custom.as_ref().unwrap_or(&default);
    let rasters = chars
        .iter()
        .filter_map(|&ch| {
            let font = [main, &default].into_iter().find(|f| f.has_glyph(ch))?;
            Some(rasterize(font, ch))
        })
        .collect();
    Baked {
        metrics: line_metrics(main),
        blank_advance: main.metrics(' ', SDF_PX).advance_width / SDF_PX,
        rasters,
    }
}

struct Packer {
    pixels: Vec<u8>,
    pen_x: usize,
    pen_y: usize,
    row_h: usize,
}

impl Packer {
    fn place(&mut self, w: usize, h: usize) -> Option<(usize, usize)> {
        if self.pen_x + w + 1 > ATLAS_W {
            self.pen_x = 0;
            self.pen_y += self.row_h + 1;
            self.row_h = 0;
        }
        if self.pen_y + h + 1 > ATLAS_MAX_H {
            return None;
        }
        let at = (self.pen_x, self.pen_y);
        self.pen_x += w + 1;
        self.row_h = self.row_h.max(h);
        Some(at)
    }

    fn put(&mut self, x: usize, y: usize, channel: usize, value: u8) {
        self.pixels[(y * ATLAS_W + x) * ATLAS_CHANNELS + channel] = value;
    }
}

fn bake_sprites(packer: &mut Packer) -> Vec<[usize; 2]> {
    for y in 0..2 {
        for x in 0..2 {
            packer.put(x, y, 1, 255);
        }
    }
    packer.pen_x = 4;
    packer.row_h = 2;
    let mut sprites = Vec::with_capacity(SPRITE_COUNT);
    for shape in 0..SPRITE_COUNT {
        let (px, py) = packer
            .place(SPRITE_PX, SPRITE_PX)
            .expect("sprite fits atlas");
        for gy in 0..SPRITE_PX {
            for gx in 0..SPRITE_PX {
                let mut acc = 0.0;
                for sy in 0..2 {
                    for sx in 0..2 {
                        let u = (gx as f32 + 0.25 + sx as f32 * 0.5) / SPRITE_PX as f32;
                        let v = (gy as f32 + 0.25 + sy as f32 * 0.5) / SPRITE_PX as f32;
                        acc += shape_alpha(shape, u, v);
                    }
                }
                packer.put(px + gx, py + gy, 1, (acc / 4.0 * 255.0) as u8);
            }
        }
        sprites.push([px, py]);
    }
    packer.pen_x = 0;
    packer.pen_y += packer.row_h + 1;
    packer.row_h = 0;
    sprites
}

#[cfg(not(target_arch = "wasm32"))]
fn bake_all(sources: &[Source], chars: &[char]) -> Vec<Baked> {
    std::thread::scope(|s| {
        let jobs: Vec<_> = sources
            .iter()
            .map(|source| s.spawn(|| bake(source, chars)))
            .collect();
        jobs.into_iter()
            .map(|j| j.join().expect("font bake thread"))
            .collect()
    })
}

#[cfg(target_arch = "wasm32")]
fn bake_all(sources: &[Source], chars: &[char]) -> Vec<Baked> {
    sources.iter().map(|source| bake(source, chars)).collect()
}

fn build() -> FontData {
    let started = web_time::Instant::now();
    let fonts = CONFIG.get_or_init(Fonts::default);
    let chars = charset(&fonts.extra_chars);
    let sources = [
        (custom(fonts.sans.as_ref()), SANS_DEFAULT),
        (custom(fonts.mono.as_ref()), MONO_DEFAULT),
        (custom(fonts.bold.as_ref()), BOLD),
        (custom(fonts.italic.as_ref()), ITALIC),
        (custom(fonts.bold_italic.as_ref()), BOLD_ITALIC),
    ];
    let baked = bake_all(&sources, &chars);

    let mut packer = Packer {
        pixels: vec![0u8; ATLAS_W * ATLAS_MAX_H * ATLAS_CHANNELS],
        pen_x: 0,
        pen_y: 0,
        row_h: 0,
    };
    let sprite_at = bake_sprites(&mut packer);

    let mut order: Vec<(usize, usize)> = baked
        .iter()
        .enumerate()
        .flat_map(|(f, b)| (0..b.rasters.len()).map(move |r| (f, r)))
        .filter(|&(f, r)| baked[f].rasters[r].w > 0)
        .collect();
    order.sort_by_key(|&(f, r)| std::cmp::Reverse(baked[f].rasters[r].h));
    let mut placed: Vec<Vec<Option<[usize; 2]>>> =
        baked.iter().map(|b| vec![None; b.rasters.len()]).collect();
    let mut dropped = 0;
    for (f, r) in order {
        let ras = &baked[f].rasters[r];
        let Some((x, y)) = packer.place(ras.w, ras.h) else {
            dropped += 1;
            continue;
        };
        for gy in 0..ras.h {
            for gx in 0..ras.w {
                packer.put(x + gx, y + gy, 0, ras.sdf[gy * ras.w + gx]);
            }
        }
        placed[f][r] = Some([x, y]);
    }
    if dropped > 0 {
        log::warn!("glyph atlas full; {dropped} glyphs fall back to the replacement glyph");
    }

    let height = (packer.pen_y + packer.row_h + 1)
        .next_multiple_of(4)
        .min(ATLAS_MAX_H);
    packer.pixels.truncate(ATLAS_W * height * ATLAS_CHANNELS);
    let uv = |x: usize, y: usize| [x as f32 / ATLAS_W as f32, y as f32 / height as f32];

    let lookups: Vec<Vec<(char, Glyph)>> = baked
        .iter()
        .zip(&placed)
        .map(|(b, p)| {
            b.rasters
                .iter()
                .zip(p)
                .filter_map(|(ras, at)| match at {
                    Some([x, y]) => Some((
                        ras.ch,
                        Glyph {
                            uv_min: uv(*x, *y),
                            uv_max: uv(x + ras.w, y + ras.h),
                            size: [ras.w as f32 / SDF_PX, ras.h as f32 / SDF_PX],
                            bearing: ras.bearing,
                            advance: ras.advance,
                        },
                    )),
                    None if ras.w == 0 => Some((
                        ras.ch,
                        Glyph {
                            advance: ras.advance,
                            ..Glyph::default()
                        },
                    )),
                    None => None,
                })
                .collect()
        })
        .collect();

    let mut faces = Vec::with_capacity(FONTS.len());
    for (b, own) in baked.into_iter().zip(&lookups) {
        faces.push(face_table(
            b.metrics,
            b.blank_advance,
            own,
            &lookups[0],
            &chars,
        ));
    }
    let Ok(faces) = <[Face; 5]>::try_from(faces) else {
        unreachable!()
    };

    log::info!(
        "glyph atlas baked: {} chars x {} faces, {}x{} ({} KiB) in {:.0} ms",
        chars.len(),
        FONTS.len(),
        ATLAS_W,
        height,
        packer.pixels.len() / 1024,
        started.elapsed().as_secs_f64() * 1000.0
    );

    FontData {
        faces,
        sprites: sprite_at
            .into_iter()
            .map(|[x, y]| (uv(x, y), uv(x + SPRITE_PX, y + SPRITE_PX)))
            .collect(),
        pixels: packer.pixels,
        height,
    }
}

fn find(table: &[(char, Glyph)], ch: char) -> Option<Glyph> {
    table
        .binary_search_by_key(&ch, |&(c, _)| c)
        .ok()
        .map(|i| table[i].1)
}

fn face_table(
    metrics: Metrics,
    blank_advance: f32,
    own: &[(char, Glyph)],
    sans: &[(char, Glyph)],
    chars: &[char],
) -> Face {
    let blank = Glyph {
        advance: blank_advance,
        ..Glyph::default()
    };
    let fallback = FALLBACK_CHARS
        .iter()
        .find_map(|&ch| find(own, ch).or_else(|| find(sans, ch)))
        .unwrap_or(blank);
    let mut glyphs = vec![blank, fallback];
    let mut dense = vec![FALLBACK; DENSE];
    for (code, slot) in dense.iter_mut().enumerate() {
        if char::from_u32(code as u32).is_none_or(char::is_control) {
            *slot = BLANK;
        }
    }
    let mut sparse = Vec::new();
    for &ch in chars {
        let Some(g) = find(own, ch).or_else(|| find(sans, ch)) else {
            continue;
        };
        let index = glyphs.len() as u16;
        glyphs.push(g);
        if (ch as usize) < DENSE {
            dense[ch as usize] = index;
        } else {
            sparse.push((ch, index));
        }
    }
    Face {
        metrics,
        glyphs,
        dense,
        sparse,
    }
}

fn face(font: Font) -> &'static Face {
    &data().faces[font as usize]
}

#[derive(Clone, Copy)]
pub struct GlyphRun {
    face: &'static Face,
    px: f32,
}

impl GlyphRun {
    pub fn get(&self, ch: char) -> Glyph {
        self.face.glyph(ch).scaled(self.px)
    }
}

pub fn glyph_run(font: Font, px: f32) -> GlyphRun {
    GlyphRun {
        face: face(font),
        px,
    }
}

pub fn advance(font: Font, px: f32, ch: char) -> f32 {
    face(font).glyph(ch).advance * px
}

pub fn text_width(font: Font, px: f32, s: &str) -> f32 {
    let face = face(font);
    s.chars().map(|ch| face.glyph(ch).advance).sum::<f32>() * px
}

pub fn atlas_pixels() -> &'static [u8] {
    &data().pixels
}

pub fn atlas_size() -> (usize, usize) {
    (ATLAS_W, data().height)
}

// Distance (in pixels at the given size) from the layout top to the baseline. Uses the
// Sans leading above the cap line for every font, so different fonts share the
// same visual top instead of drifting by their metric ascent.
pub fn top_to_baseline(font: Font, px: f32) -> f32 {
    let sans = &face(Font::Sans).metrics;
    ((sans.ascent - sans.cap) + face(font).metrics.cap) * px
}

pub fn cap_height(font: Font, px: f32) -> f32 {
    face(font).metrics.cap * px
}

pub fn line_height(font: Font, px: f32) -> f32 {
    face(font).metrics.line * px
}

#[cfg(all(
    feature = "multiplayer",
    any(feature = "2d", feature = "3d"),
    not(target_arch = "wasm32")
))]
pub(crate) fn never_draw() {
    UNSEEN.store(true, Ordering::Relaxed);
}

pub fn sprite_uv(i: usize) -> ([f32; 2], [f32; 2]) {
    if UNSEEN.load(Ordering::Relaxed) {
        return Default::default();
    }
    data().sprites.get(i).copied().unwrap_or_else(white_uv)
}

pub fn white_uv() -> ([f32; 2], [f32; 2]) {
    let u = 1.0 / ATLAS_W as f32;
    let v = 1.0 / data().height as f32;
    ([u, v], [u, v])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    #[test]
    fn a_custom_font_is_used_and_borrows_what_it_lacks() {
        let chars = ['i', '\u{2713}'];
        let mono = parse(MONO_DEFAULT).unwrap();
        let wide = mono.metrics('i', SDF_PX).advance_width / SDF_PX;
        let plain = bake(&(None, BOLD), &chars);
        let mixed = bake(&(Some(mono), BOLD), &chars);
        assert!((mixed.rasters[0].advance - wide).abs() < 0.02);
        assert!((plain.rasters[0].advance - wide).abs() > 0.1);
        assert_eq!(mixed.rasters.len(), 2);
        assert!(custom(Some(&"no/such/font.ttf".to_string())).is_none());
    }

    struct Counting;

    thread_local! {
        static ALLOCS: Cell<usize> = const { Cell::new(0) };
    }

    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let _ = ALLOCS.try_with(|n| n.set(n.get() + 1));
            unsafe { System.alloc(layout) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { System.dealloc(ptr, layout) }
        }
    }

    #[global_allocator]
    static COUNTING: Counting = Counting;

    fn allocs() -> usize {
        ALLOCS.with(Cell::get)
    }

    fn glyph(font: Font, ch: char, px: f32) -> Glyph {
        glyph_run(font, px).get(ch)
    }

    fn texel(uv: [f32; 2]) -> (usize, usize) {
        let (w, h) = atlas_size();
        (
            (uv[0] * w as f32).round() as usize,
            (uv[1] * h as f32).round() as usize,
        )
    }

    #[test]
    fn capsule_is_a_rounded_horizontal_bar() {
        assert_eq!(shape_alpha(4, 0.5, 0.5), 1.0);
        assert_eq!(shape_alpha(4, 0.05, 0.5), 1.0);
        assert_eq!(shape_alpha(4, 0.5, 0.05), 0.0);
        assert_eq!(shape_alpha(4, 0.01, 0.35), 0.0);
    }

    #[test]
    fn scales_to_requested_size() {
        let small = glyph(Font::Sans, 'H', 14.0);
        let big = glyph(Font::Sans, 'H', 28.0);
        let pad = 2.0 * SDF_SPREAD as f32 / SDF_PX;
        let ink = small.size[1] - pad * 14.0;
        assert!((8.0..=14.0).contains(&ink), "{ink}");
        assert!((big.size[1] - small.size[1] * 2.0).abs() < 0.01);
        assert_eq!(small.uv_min, big.uv_min);
    }

    #[test]
    fn faces_have_their_own_glyphs() {
        assert_eq!(glyph(Font::Mono, 'q', 15.0), glyph(Font::Mono, 'q', 15.0));
        assert_ne!(
            glyph(Font::Mono, 'q', 15.0).uv_min,
            glyph(Font::Sans, 'q', 15.0).uv_min
        );
    }

    #[test]
    fn covers_symbols_beyond_ascii() {
        let fallback = glyph(Font::Sans, '\u{4E2D}', 14.0);
        for ch in ['▸', '✓', '↺', 'ç', '…', '\u{2030}'] {
            let g = glyph(Font::Sans, ch, 14.0);
            assert!(g.visible(), "{ch}");
            assert_ne!(g.uv_min, fallback.uv_min, "{ch}");
        }
    }

    #[test]
    fn every_baked_char_resolves_in_every_face() {
        let (_, height) = atlas_size();
        for font in FONTS {
            let f = face(font);
            for ch in charset("") {
                assert_ne!(f.index(ch), BLANK, "{font:?} {ch:?}");
                if (' '..='~').contains(&ch) || ('\u{A1}'..='\u{FF}').contains(&ch) {
                    assert!(f.index(ch) > FALLBACK, "{font:?} {ch:?}");
                }
                let g = f.glyph(ch);
                if !g.visible() {
                    continue;
                }
                let (x0, y0) = texel(g.uv_min);
                let (x1, y1) = texel(g.uv_max);
                assert!(x1 > x0 && y1 > y0 && x1 <= ATLAS_W && y1 <= height);
                let inked = (y0..y1)
                    .flat_map(|y| (x0..x1).map(move |x| (x, y)))
                    .any(|(x, y)| atlas_pixels()[(y * ATLAS_W + x) * ATLAS_CHANNELS] > 128);
                assert!(inked || ch.is_whitespace(), "{font:?} {ch:?} has no ink");
            }
        }
    }

    #[test]
    fn missing_chars_use_the_fixed_fallback() {
        let a = glyph(Font::Sans, '\u{4E2D}', 14.0);
        let b = glyph(Font::Sans, '\u{1F600}', 14.0);
        assert!(a.visible());
        assert_eq!(a, b);
        assert!(!glyph(Font::Sans, '\n', 14.0).visible());
        assert!(advance(Font::Sans, 14.0, '\t') > 0.0);
    }

    #[test]
    fn lookups_do_not_allocate_or_mutate() {
        let text: Vec<char> = "The quick brown fox ▸✓↺ çãé … 中文 😀\n".chars().collect();
        let pixels = atlas_pixels();
        let (ptr, len) = (pixels.as_ptr(), pixels.len());
        let checksum: u64 = pixels.iter().map(|&b| b as u64).sum();
        let glyph_counts: Vec<usize> = FONTS.iter().map(|&f| face(f).glyphs.len()).collect();
        let before = allocs();
        let mut acc = 0.0;
        for &font in &FONTS {
            let run = glyph_run(font, 17.3);
            for &ch in &text {
                acc += run.get(ch).size[0] + advance(font, 9.7, ch);
            }
        }
        acc += glyph_run(Font::Sans, 300.0).get('\u{10FFFF}').advance;
        assert_eq!(allocs(), before);
        assert!(acc > 0.0);
        assert_eq!((ptr, len), (atlas_pixels().as_ptr(), atlas_pixels().len()));
        assert_eq!(
            checksum,
            atlas_pixels().iter().map(|&b| b as u64).sum::<u64>()
        );
        assert_eq!(
            glyph_counts,
            FONTS
                .iter()
                .map(|&f| face(f).glyphs.len())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn advance_scales_with_size() {
        let a = advance(Font::Sans, 10.0, 'M');
        let b = advance(Font::Sans, 20.0, 'M');
        assert!((b - a * 2.0).abs() < 0.01);
        assert_eq!(a, glyph(Font::Sans, 'M', 10.0).advance);
    }
}
