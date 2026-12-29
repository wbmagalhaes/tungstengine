use std::cell::RefCell;
use std::collections::HashMap;

use smallvec::SmallVec;

use crate::ecs::prelude::*;
use crate::particles::{ParticleEffect, Particles};
use crate::sprites::SharedSprites;
use std::hash::{BuildHasherDefault, Hash, Hasher};

use super::animation::{Anim, Presence, apply_anim, bbox_center};
use super::drag::DRAG_THRESHOLD;
use super::focus::{self, Focusable, NavInput, NavOpts};
use super::font;
use super::input::{EditInput, next_word, prev_word};
use super::layout::{Dir, Layout};
use super::rect::Rect;
use super::sprite::{ClipRound, DrawRect, RoundGradient, RoundShape, SpriteDraw};
use super::style::{ComputedStyle, Styled, Transition, fit_corners};
use super::theme::Theme;
use super::widget::{Backdrop, Button, Response, Text, Widget};
use crate::animation::Ease;
use crate::color::Color;
use crate::input::Pointer;
use crate::sprites::SpriteArg;

pub const FIELD_PAD: f32 = 10.0;
const ROUND_BLEED: f32 = 1.0;
const SCROLL_STEP: f32 = 60.0;
const SCROLL_GRAB: f32 = 10.0;

#[derive(Clone, Copy, Default)]
struct ScrollState {
    offset: (f32, f32),
    drag: Option<bool>,
    grab: Option<Grab>,
}

#[derive(Clone, Copy)]
struct Grab {
    from: (f32, f32),
    offset: (f32, f32),
    moving: bool,
}
const PLACEHOLDER_ALPHA: f32 = 0.45;
pub(crate) const HOVER_TRANSITION: Transition =
    Transition::new(0.12, Ease::OutCubic).exit(0.22, Ease::InOutQuad);

#[derive(Clone, Copy)]
struct Moving {
    value: f32,
    from: f32,
    target: f32,
    elapsed: f32,
}
const SHAPE_ONLY_BORDER: f32 = f32::MIN_POSITIVE;

type IdMap<V> = HashMap<u64, V, BuildHasherDefault<IdHasher>>;

#[derive(Default)]
pub struct IdHasher(u64);

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = self.0.rotate_left(8) ^ b as u64;
        }
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = n;
    }
}

const MULTI_CLICK_SECS: f32 = 0.35;

fn byte_at(s: &str, chars: usize) -> usize {
    s.char_indices().nth(chars).map_or(s.len(), |(b, _)| b)
}

fn word_at(s: &str, at: usize) -> (usize, usize) {
    let chars: Vec<char> = s.chars().collect();
    if chars.is_empty() {
        return (0, 0);
    }
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let pivot = at.min(chars.len() - 1);
    let kind = word(chars[pivot]);
    let mut a = pivot;
    while a > 0 && word(chars[a - 1]) == kind {
        a -= 1;
    }
    let mut b = pivot + 1;
    while b < chars.len() && word(chars[b]) == kind {
        b += 1;
    }
    (a, b)
}

#[derive(Default, Clone, Copy)]
pub struct FieldResponse {
    pub changed: bool,
    pub submitted: bool,
    pub entered: bool,
    pub focused: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LineIcon {
    Minus,
    Plus,
    Cross,
    Check,
    ChevronDown,
    ChevronUp,
    Play,
    Pause,
    Stop,
    StepBack,
    StepForward,
    PlayOnce,
    Loop,
}

#[derive(Clone, Copy)]
pub struct FieldLook<'a> {
    pub px: f32,
    pub radii: [f32; 4],
    pub placeholder: Option<&'a str>,
    pub nav: NavOpts,
}

#[derive(Clone, Debug)]
pub struct TextRec {
    pub text: String,
    pub rect: Rect,
    pub alpha: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lettering {
    pub font: font::Font,
    pub px: f32,
    pub color: Color,
    pub slant: f32,
    pub turn: f32,
    pub spread: f32,
}

#[derive(Default)]
pub struct UI {
    pub pixel_perfect: bool,
    sprites: SharedSprites,
    scope: u64,
    repeated_labels: std::collections::HashSet<u64>,
    pub record_texts: bool,
    pub record_hits: bool,
    pub hits: Vec<(u64, Rect)>,
    pub particles: Particles,
    pub draws: Vec<DrawRect>,
    pub texts: Vec<TextRec>,
    pub width: f32,
    pub height: f32,
    pub cursor: (f32, f32),
    pub clicked: bool,
    pub pressed: bool,
    down: bool,
    press_owner: Option<u64>,
    press_pick: Option<(u64, f32)>,
    press_seen: bool,
    right: bool,
    wheel: f32,
    scroll_views: IdMap<ScrollState>,
    repeats: IdMap<(f32, f32)>,
    states: IdMap<Box<dyn std::any::Any>>,
    pub theme: Theme,
    holds: IdMap<(f32, bool)>,
    focus: Option<u64>,
    keyboard_used: bool,
    edit: EditInput,
    caret: usize,
    sel_anchor: usize,
    clipboard_out: Option<String>,
    caret_phase: f32,
    carets: IdMap<(usize, usize)>,
    drag_field: Option<u64>,
    focus_text: String,
    last_click: Option<(u64, f32, u32)>,
    dt: f32,
    elapsed: f32,
    time: f32,
    anims: IdMap<f32>,
    transitions: IdMap<Moving>,
    pulses: IdMap<(u64, f32)>,
    anims_seen: std::collections::HashSet<u64>,
    hovers: IdMap<bool>,
    tween_seq: u64,
    id_counts: IdMap<u32>,
    presence: IdMap<Presence>,
    presence_stack: Vec<(u64, usize, Anim, [f32; 4])>,
    pub pointer_used: bool,
    block_z: f32,
    capture_z: f32,
    clip_stack: Vec<Rect>,
    clip_rounds: Vec<Option<ClipRound>>,
    nav: NavInput,
    nav_focus: Option<u64>,
    nav_mode: bool,
    nav_first: bool,
    focusables: Vec<Focusable>,
    nav_floor: f32,
    nav_floor_prev: f32,
    last_cursor: (f32, f32),
    pointer_moved: bool,
    pointer_focused: bool,
    nav_resolved: bool,
    wrap_cache: RefCell<WrapCache>,
    wrap_scratch: Vec<(usize, usize)>,
}

#[derive(Default)]
struct WrapCache {
    entries: SmallVec<[WrapEntry; WRAP_CACHE_CAP]>,
    clock: u64,
}

struct WrapEntry {
    key: u64,
    used: u64,
    lines: Vec<(usize, usize)>,
}

const WRAP_CACHE_CAP: usize = 8;

#[derive(Resource, Clone, Copy, Default)]
pub struct PixelPerfect(pub bool);

impl UI {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_edit(&mut self, edit: EditInput) {
        self.keyboard_used = false;
        self.edit = edit;
    }

    pub fn keyboard_used(&self) -> bool {
        self.keyboard_used
    }

    pub fn focused_id(&self) -> Option<u64> {
        self.focus
    }

    pub fn set_focus(&mut self, focus: Option<u64>) {
        self.focus = focus;
    }

    pub fn caret_sel(&self) -> (usize, usize) {
        (self.caret, self.sel_anchor)
    }

    pub fn set_caret_sel(&mut self, caret: usize, anchor: usize) {
        self.caret = caret;
        self.sel_anchor = anchor;
    }

    pub fn edit_input(&self) -> EditInput {
        self.edit.clone()
    }

    pub fn mark_keyboard(&mut self) {
        self.keyboard_used = true;
    }

    pub fn set_clipboard_out(&mut self, text: String) {
        self.clipboard_out = Some(text);
    }

    pub fn reset_blink(&mut self) {
        self.caret_phase = self.time;
    }

    pub fn caret_on(&self) -> bool {
        (self.time - self.caret_phase).rem_euclid(1.0) < 0.5
    }

    pub fn take_clipboard(&mut self) -> Option<String> {
        self.clipboard_out.take()
    }

    pub fn focus(&mut self, id: impl Hash) {
        self.focus = Some(key_hash(id));
        self.caret = usize::MAX;
        self.sel_anchor = usize::MAX;
    }

    pub fn is_focused(&self, id: impl Hash) -> bool {
        self.focus == Some(key_hash(id))
    }

    pub fn set_nav(&mut self, nav: NavInput) {
        if self.focus.is_some() {
            return;
        }
        self.nav.merge(nav);
        if nav.moves() {
            self.nav_mode = true;
        }
    }

    pub fn nav(&self) -> NavInput {
        self.nav
    }

    pub fn take_nav(&mut self) -> NavInput {
        std::mem::take(&mut self.nav)
    }

    pub fn restore_nav(&mut self, nav: NavInput) {
        self.nav = nav;
    }

    pub fn freeze_nav(&mut self) {
        self.nav = NavInput::default();
        self.pointer_moved = false;
    }

    pub fn nav_mode(&self) -> bool {
        self.nav_mode
    }

    pub fn nav_focused_id(&self) -> Option<u64> {
        self.nav_focus
    }

    pub fn nav_focus(&mut self, id: impl Hash) {
        self.nav_focus = Some(self.scoped(key_hash(id)));
    }

    pub fn focus_first(&mut self) {
        self.nav_first = true;
    }

    pub fn nav_modal(&mut self, z: f32) {
        self.nav_floor = self.nav_floor.max(z);
    }

    pub fn take_confirm(&mut self) -> bool {
        std::mem::take(&mut self.nav.confirm)
    }

    pub fn take_nav_x(&mut self) -> i32 {
        let step = i32::from(self.nav.right) - i32::from(self.nav.left);
        self.nav.left = false;
        self.nav.right = false;
        step
    }

    pub fn take_nav_y(&mut self) -> i32 {
        let step = i32::from(self.nav.down) - i32::from(self.nav.up);
        self.nav.up = false;
        self.nav.down = false;
        step
    }

    fn pointer_hits(&self, rect: Rect) -> bool {
        let blocker = self.capture_z.max(self.block_z);
        let visible = self
            .clip_stack
            .last()
            .is_none_or(|c| c.contains(self.cursor));
        rect.contains(self.cursor) && rect.z >= blocker && visible
    }

    pub fn focusable(&mut self, id: impl Hash, rect: Rect, opts: NavOpts) -> bool {
        let id = self.scoped(key_hash(id));
        self.focusable_hashed(id, rect, opts)
    }

    pub fn focusable_hashed(&mut self, id: u64, rect: Rect, opts: NavOpts) -> bool {
        if !opts.can_focus || self.clip_stack.last().is_some_and(|c| !c.overlaps(rect)) {
            return false;
        }
        self.focusables.push(Focusable { id, rect, opts });
        let hit = self.pointer_hits(rect);
        if hit && self.pointer_moved {
            self.nav_focus = Some(id);
            self.pointer_focused = true;
        }
        let in_scope = rect.z >= self.nav_floor_prev.max(self.nav_floor);
        self.nav_focus == Some(id) && in_scope && (self.nav_mode || hit)
    }

    fn resolve_nav(&mut self) {
        self.nav_resolved = true;
        if self.pointer_moved && (self.down || self.clicked) && !self.pointer_focused {
            self.nav_focus = None;
        }
        let floor = self.nav_floor;
        let mut pool: Vec<Focusable> = Vec::with_capacity(self.focusables.len());
        for f in &self.focusables {
            if f.rect.z >= floor && !pool.iter().any(|seen| seen.id == f.id) {
                pool.push(*f);
            }
        }
        focus::order_pool(&mut pool);
        if self
            .nav_focus
            .is_some_and(|f| !pool.iter().any(|p| p.id == f))
        {
            self.nav_focus = None;
        }
        let first = std::mem::take(&mut self.nav_first) && self.nav_mode;
        if first {
            self.nav_focus = focus::start(&pool);
        } else if self.nav_focus.is_none() {
            if self.nav_mode {
                self.nav_focus = focus::resolve(&pool, None, self.nav);
            }
        } else if self.nav.moves()
            && let Some(next) = focus::resolve(&pool, self.nav_focus, self.nav)
        {
            self.nav_focus = Some(next);
        }
    }

    pub fn backdrop(&mut self) {
        self.add(Backdrop::new());
    }

    pub fn text(&mut self, x: f32, y: f32, s: &str) {
        self.add(Text::new(x, y, s))
    }

    pub fn text_in(&mut self, r: Rect, s: &str) {
        self.add(Text::centered(r, s))
    }

    pub fn button(&mut self, r: Rect, label: &str) -> Response {
        self.add(Button::new(r, label))
    }

    pub fn begin(&mut self, w: f32, h: f32, dt: f32, cursor: Pointer) {
        self.draws.clear();
        self.texts.clear();
        self.hits.clear();
        self.width = w;
        self.height = h;
        self.dt = dt;
        self.elapsed += dt;
        self.time += dt;
        self.tween_seq = 0;
        let seen = std::mem::take(&mut self.anims_seen);
        self.anims.retain(|id, _| seen.contains(id));
        self.transitions.retain(|id, _| seen.contains(id));
        self.states.retain(|id, _| seen.contains(id));
        self.id_counts.clear();
        self.clip_stack.clear();
        self.clip_rounds.clear();
        self.pointer_used = false;
        self.capture_z = self.block_z;
        self.block_z = 0.0;
        if !self.nav_resolved {
            self.resolve_nav();
        }
        self.nav_resolved = false;
        self.focusables.clear();
        self.nav_floor_prev = self.nav_floor;
        self.nav_floor = f32::NEG_INFINITY;
        self.nav = NavInput::default();
        self.pointer_focused = false;
        self.pointer_moved = cursor.pos != self.last_cursor || cursor.pressed || cursor.released;
        self.last_cursor = cursor.pos;
        if self.pointer_moved {
            self.nav_mode = false;
        }

        self.cursor = cursor.pos;
        self.clicked = cursor.released;
        self.pressed = cursor.held;
        self.down = cursor.pressed;
        let pick = self.press_pick.take();
        if cursor.pressed {
            self.press_owner = None;
            self.press_seen = true;
        } else if let Some((id, _)) = pick {
            self.press_owner = Some(id);
        }
        if !cursor.held && !cursor.released {
            self.press_owner = None;
            self.press_seen = false;
        }
        self.right = cursor.right;
        self.wheel = cursor.wheel;
        self.particles.advance(dt);
        self.draw_particles();
    }

    fn fit(&self, sprite: SpriteDraw, r: Rect) -> Rect {
        if self.pixel_perfect {
            sprite.pixel_rect(r)
        } else {
            r
        }
    }

    pub fn set_sprites(&mut self, sprites: SharedSprites) {
        self.sprites = sprites;
    }

    pub fn art(&self, sprite: impl SpriteArg) -> SpriteDraw {
        sprite.resolve(&self.sprites.borrow())
    }

    pub fn elapsed(&self) -> f32 {
        self.elapsed
    }

    pub fn dt(&self) -> f32 {
        self.dt
    }

    pub fn burst(&mut self, effect: &ParticleEffect, (x, y): (f32, f32), z: f32) {
        let draw = effect.sprite.resolve(&self.sprites.borrow());
        self.particles.burst(effect, draw, glam::Vec2::new(x, y), z);
    }

    fn draw_particles(&mut self) {
        let clip = [0.0, 0.0, f32::INFINITY, f32::INFINITY];
        for p in self.particles.iter() {
            let corners = p.corners();
            let quad = corners.map(|c| c.to_array());
            let min = corners.into_iter().fold(glam::Vec2::MAX, glam::Vec2::min);
            let max = corners.into_iter().fold(glam::Vec2::MIN, glam::Vec2::max);
            let mut color = p.color;
            color.a = p.current_alpha();
            self.draws.push(DrawRect {
                min: min.to_array(),
                max: max.to_array(),
                uv_min: p.draw.uv_min,
                uv_max: p.draw.uv_max,
                color: color.to_array(),
                z: p.z,
                tex: p.draw.tex,
                clip,
                quad: Some(quad),
                uvs: None,
                silhouette: false,
                clip_round: self.clip_round(),
                round: None,
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn field_input(
        &mut self,
        key: u64,
        rect: Rect,
        value: &mut String,
        (radii, multiline, nav): ([f32; 4], bool, NavOpts),
        hit: impl Fn(&Self, &str) -> usize,
        vertical: impl Fn(&Self, &str, usize, i32) -> usize,
    ) -> (FieldResponse, bool, usize, usize) {
        let hover = self.pointer_over(rect);
        let nav_focused = self.focusable_hashed(key, rect, nav);
        let editing_before = self.focus == Some(key);
        let edit = self.edit.clone();
        let len = value.chars().count();
        let (mut caret, mut anchor) = self.carets.get(&key).copied().unwrap_or((len, len));
        caret = caret.min(len);
        anchor = anchor.min(len);
        let mut blurred = false;
        if self.down {
            if hover {
                let at = hit(self, value);
                let count = match self.last_click {
                    Some((k, t, n)) if k == key && self.time - t < MULTI_CLICK_SECS => n + 1,
                    _ => 1,
                };
                self.last_click = Some((key, self.time, count));
                let extend = edit.shift && self.focus == Some(key);
                if self.focus != Some(key) {
                    self.focus_text = value.clone();
                }
                self.focus = Some(key);
                match (count - 1) % 3 {
                    0 => {
                        caret = at;
                        if !extend {
                            anchor = at;
                        }
                        self.drag_field = Some(key);
                    }
                    1 => (anchor, caret) = word_at(value, at),
                    _ => (anchor, caret) = (0, len),
                }
            } else if self.focus == Some(key) {
                self.focus = None;
                blurred = *value != self.focus_text;
            }
        } else if self.pressed && self.drag_field == Some(key) {
            caret = hit(self, value);
        }
        if !self.pressed && self.drag_field == Some(key) {
            self.drag_field = None;
        }
        let focused = self.focus == Some(key);
        if focused {
            self.mark_keyboard();
        }
        let mut out = FieldResponse {
            submitted: blurred,
            ..Default::default()
        };
        if focused {
            let range = |c: usize, a: usize| (c.min(a), c.max(a));
            if edit.select_all {
                (anchor, caret) = (0, len);
            }
            if (edit.copy || edit.cut) && caret != anchor {
                let (a, b) = range(caret, anchor);
                let text = value[byte_at(value, a)..byte_at(value, b)].to_string();
                self.clipboard_out = Some(text);
            }
            let mut insert = edit.typed.clone();
            if let Some(text) = &edit.paste {
                if multiline {
                    insert.push_str(&text.replace('\r', ""));
                } else {
                    insert.push_str(&text.replace(['\r', '\n'], " "));
                }
            }
            if multiline && edit.enter {
                insert.push('\n');
            }
            let erase = edit.cut || edit.backspace || edit.delete || !insert.is_empty();
            if erase && caret != anchor {
                let (a, b) = range(caret, anchor);
                value.replace_range(byte_at(value, a)..byte_at(value, b), "");
                (caret, anchor) = (a, a);
                out.changed = true;
            } else if edit.backspace && caret > 0 {
                value.replace_range(byte_at(value, caret - 1)..byte_at(value, caret), "");
                caret -= 1;
                anchor = caret;
                out.changed = true;
            } else if edit.delete && caret < value.chars().count() {
                value.replace_range(byte_at(value, caret)..byte_at(value, caret + 1), "");
                anchor = caret;
                out.changed = true;
            }
            if !insert.is_empty() {
                value.insert_str(byte_at(value, caret), &insert);
                caret += insert.chars().count();
                anchor = caret;
                out.changed = true;
            }
            let len = value.chars().count();
            let collapse = caret != anchor && !edit.shift;
            let moved = if edit.ctrl && (edit.left || edit.right) {
                let chars: Vec<char> = value.chars().collect();
                Some(if edit.left {
                    prev_word(&chars, caret)
                } else {
                    next_word(&chars, caret)
                })
            } else if edit.left {
                Some(if collapse {
                    caret.min(anchor)
                } else {
                    caret.saturating_sub(1)
                })
            } else if edit.right {
                Some(if collapse {
                    caret.max(anchor)
                } else {
                    (caret + 1).min(len)
                })
            } else if edit.up {
                Some(vertical(self, value, caret, -1))
            } else if edit.down {
                Some(vertical(self, value, caret, 1))
            } else if edit.home {
                Some(vertical(self, value, caret, i32::MIN))
            } else if edit.end {
                Some(vertical(self, value, caret, i32::MAX))
            } else {
                None
            };
            if let Some(c) = moved {
                caret = c;
                if !edit.shift {
                    anchor = c;
                }
            }
            if edit.enter && !multiline {
                out.submitted = true;
                out.entered = true;
                self.focus = None;
            }
        }
        if nav_focused && !editing_before && self.focus.is_none() && self.take_confirm() {
            self.focus_text = value.clone();
            self.focus = Some(key);
            let end = value.chars().count();
            (caret, anchor) = (end, end);
        }
        self.carets.insert(key, (caret, anchor));
        self.field_corners(rect, focused || nav_focused, radii);
        out.focused = focused;
        (out, focused, caret, anchor)
    }

    fn selection(&mut self, x: f32, y: f32, px: f32, text: &str, span: (usize, usize), z: f32) {
        let (from, to) = span;
        if from >= to {
            return;
        }
        let x0 = self.text_width(px, &text[..byte_at(text, from)]);
        let x1 = self.text_width(px, &text[..byte_at(text, to)]);
        self.fill(
            Rect::new(x + x0, y, (x1 - x0).max(2.0), px * 1.15).with_z(z),
            self.theme.accent.with_alpha(0.35),
        );
    }

    fn nearest_char(&self, px: f32, text: &str, x: f32) -> usize {
        let mut best = (0, x.abs());
        for (n, (b, c)) in text.char_indices().enumerate() {
            let w = self.text_width(px, &text[..b + c.len_utf8()]);
            let d = (w - x).abs();
            if d < best.1 {
                best = (n + 1, d);
            }
        }
        best.0
    }

    fn wrapped_spans(&self, px: f32, text: &str, width: f32) -> Vec<(usize, String)> {
        let mut spans = Vec::new();
        let mut base = 0;
        for paragraph in text.split('\n') {
            let lines = self.wrap_text(px, paragraph, width);
            if lines.is_empty() {
                spans.push((base, String::new()));
            }
            let mut off = base;
            for line in lines {
                let length = line.chars().count();
                spans.push((off, line));
                off += length + 1;
            }
            base += paragraph.chars().count() + 1;
        }
        spans
    }

    fn caret(&mut self, x: f32, y: f32, px: f32, z: f32) {
        if (self.time * 2.0).fract() < 0.5 {
            self.fill(Rect::new(x, y, 2.0, px).with_z(z), self.theme.button_fg);
        }
    }

    pub fn text_field(&mut self, id: impl Hash, rect: Rect, value: &mut String) -> FieldResponse {
        let look = FieldLook {
            px: (rect.h * 0.55).min(15.0),
            radii: [self.theme.border_radius; 4],
            placeholder: None,
            nav: NavOpts::default(),
        };
        self.field_line(key_hash(id), rect, value, look)
    }

    pub fn field_line(
        &mut self,
        key: u64,
        rect: Rect,
        value: &mut String,
        look: FieldLook,
    ) -> FieldResponse {
        let px = look.px;
        let shift_of = |ui: &Self, value: &str, caret: usize| {
            let cx = ui.text_width(px, &value[..byte_at(value, caret)]);
            (cx - (rect.w - FIELD_PAD * 2.0)).max(0.0)
        };
        let prev = self.carets.get(&key).map_or(usize::MAX, |c| c.0);
        let (out, focused, caret, anchor) = self.field_input(
            key,
            rect,
            value,
            (look.radii, false, look.nav),
            |ui, v| {
                let shift = shift_of(ui, v, prev.min(v.chars().count()));
                ui.nearest_char(px, v, ui.cursor.0 - rect.x - FIELD_PAD + shift)
            },
            |_, v, c, dir| match dir {
                i32::MIN => 0,
                i32::MAX => v.chars().count(),
                _ => c,
            },
        );
        let ty = rect.y + (rect.h - px) / 2.0;
        self.push_clip(rect);
        let cx = self.text_width(px, &value[..byte_at(value, caret)]);
        let shift = shift_of(self, value, caret);
        let ink = self.theme.label;
        if let Some(hint) = look.placeholder.filter(|_| value.is_empty()) {
            let faded = ink.with_alpha(PLACEHOLDER_ALPHA);
            self.glyphs(rect.x + FIELD_PAD, ty, px, hint, faded, rect.z + 0.002);
        }
        self.glyphs(
            rect.x + FIELD_PAD - shift,
            ty,
            px,
            value,
            ink,
            rect.z + 0.002,
        );
        if focused {
            let (from, to) = (caret.min(anchor), caret.max(anchor));
            self.selection(
                rect.x + FIELD_PAD - shift,
                ty,
                px,
                value,
                (from, to),
                rect.z + 0.0015,
            );
            self.caret(rect.x + FIELD_PAD - shift + cx, ty, px, rect.z + 0.003);
        }
        self.pop_clip();
        out
    }

    pub fn wrap_text(&self, px: f32, text: &str, width: f32) -> Vec<String> {
        let mut lines = vec![String::new()];
        for word in text.split(' ') {
            let line = lines.last_mut().expect("lines starts non-empty");
            let candidate = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            if line.is_empty() || self.text_width(px, &candidate) <= width {
                *line = candidate;
            } else {
                lines.push(word.to_string());
            }
        }
        lines
    }

    pub fn text_area(&mut self, id: impl Hash, rect: Rect, value: &mut String) -> FieldResponse {
        let look = FieldLook {
            px: 14.0,
            radii: [self.theme.border_radius; 4],
            placeholder: None,
            nav: NavOpts::default(),
        };
        self.field_area(key_hash(id), rect, value, look, false)
    }

    pub fn field_area(
        &mut self,
        key: u64,
        rect: Rect,
        value: &mut String,
        look: FieldLook,
        multiline: bool,
    ) -> FieldResponse {
        let px = look.px;
        let line_h = px * 1.35;
        let width = rect.w - FIELD_PAD * 2.0;
        let visible = ((rect.h - 8.0) / line_h).floor().max(1.0) as usize;
        let line_of = |spans: &[(usize, String)], caret: usize| {
            spans
                .iter()
                .rposition(|(start, _)| *start <= caret)
                .unwrap_or(0)
        };
        let first_of = |spans: &[(usize, String)], caret: usize| {
            let line = line_of(spans, caret);
            let tail = spans.len().saturating_sub(visible);
            tail.min(line).max((line + 1).saturating_sub(visible))
        };
        let prev = self.carets.get(&key).map_or(usize::MAX, |c| c.0);
        let (out, focused, caret, anchor) = self.field_input(
            key,
            rect,
            value,
            (look.radii, multiline, look.nav),
            |ui, v| {
                let spans = ui.wrapped_spans(px, v, width);
                let first = first_of(&spans, prev.min(v.chars().count()));
                let row = ((ui.cursor.1 - rect.y - 4.0) / line_h).floor().max(0.0) as usize;
                let (start, line) = &spans[(first + row).min(spans.len() - 1)];
                start + ui.nearest_char(px, line, ui.cursor.0 - rect.x - FIELD_PAD)
            },
            |ui, v, c, dir| {
                let spans = ui.wrapped_spans(px, v, width);
                let line = line_of(&spans, c);
                let (start, text) = &spans[line];
                let len = text.chars().count();
                match dir {
                    i32::MIN => *start,
                    i32::MAX => start + len,
                    _ => {
                        let target = line as i32 + dir;
                        if target < 0 || target as usize >= spans.len() {
                            return c;
                        }
                        let x = ui.text_width(px, &text[..byte_at(text, (c - start).min(len))]);
                        let (s2, t2) = &spans[target as usize];
                        s2 + ui.nearest_char(px, t2, x)
                    }
                }
            },
        );
        let spans = self.wrapped_spans(px, value, width);
        let first = first_of(&spans, caret);
        self.push_clip(rect);
        if let Some(hint) = look.placeholder.filter(|_| value.is_empty()) {
            let faded = self.theme.label.with_alpha(PLACEHOLDER_ALPHA);
            self.glyphs(
                rect.x + FIELD_PAD,
                rect.y + 4.0,
                px,
                hint,
                faded,
                rect.z + 0.002,
            );
        }
        for (n, (_, line)) in spans.iter().skip(first).take(visible).enumerate() {
            let y = rect.y + 4.0 + n as f32 * line_h;
            let ink = self.theme.label;
            self.glyphs(rect.x + FIELD_PAD, y, px, line, ink, rect.z + 0.002);
        }
        if focused {
            let (from, to) = (caret.min(anchor), caret.max(anchor));
            for (n, (start, text)) in spans.iter().enumerate().skip(first).take(visible) {
                let end = start + text.chars().count();
                let (a, b) = (from.max(*start), to.min(end));
                if a < b {
                    let y = rect.y + 4.0 + (n - first) as f32 * line_h;
                    self.selection(
                        rect.x + FIELD_PAD,
                        y,
                        px,
                        text,
                        (a - start, b - start),
                        rect.z + 0.0015,
                    );
                }
            }
            let line = line_of(&spans, caret);
            let (start, text) = &spans[line];
            let col = (caret - start).min(text.chars().count());
            let x = rect.x + FIELD_PAD + self.text_width(px, &text[..byte_at(text, col)]);
            let n = (line - first) as f32;
            self.caret(x, rect.y + 4.0 + n * line_h, px, rect.z + 0.003);
        }
        self.pop_clip();
        out
    }

    pub fn has_focus(&self) -> bool {
        self.focus.is_some()
    }

    pub fn hold_progress(&mut self, id: impl Hash, rect: Rect, secs: f32) -> (f32, bool) {
        let key = key_hash(id);
        let fresh = !self.holds.contains_key(&key) && self.press_seen;
        if !self.pressed || !rect.contains(self.cursor) || (fresh && !self.down) {
            self.holds.remove(&key);
            return (0.0, false);
        }
        let (held, done) = self.holds.get(&key).copied().unwrap_or((0.0, false));
        if done {
            return (0.0, false);
        }
        let held = held + self.dt;
        let fire = held >= secs;
        self.holds
            .insert(key, (if fire { 0.0 } else { held }, fire));
        ((held / secs).min(1.0), fire)
    }

    pub fn hold_repeat(&mut self, id: impl Hash, rect: Rect, delay: f32, interval: f32) -> bool {
        let key = key_hash(id);
        let fresh = !self.repeats.contains_key(&key) && self.press_seen;
        if !(self.pressed && rect.contains(self.cursor)) || (fresh && !self.down) {
            self.repeats.remove(&key);
            return false;
        }
        let (held, next) = self.repeats.get(&key).copied().unwrap_or((0.0, delay));
        let held = held + self.dt;
        let fire = held >= next;
        let next = if fire { next + interval } else { next };
        self.repeats.insert(key, (held, next));
        fire
    }

    pub fn grab_scroll(&mut self, id: u64, view: Rect, (horizontal, vertical): (bool, bool)) {
        let mut state = self.scroll_views.get(&id).copied().unwrap_or_default();
        let bar = SCROLL_GRAB;
        let inner = Rect {
            w: view.w - if vertical { bar } else { 0.0 },
            h: view.h - if horizontal { bar } else { 0.0 },
            ..view
        };
        let covered = view.z < self.capture_z.max(self.block_z);
        if self.down && !covered && inner.contains(self.cursor) {
            state.grab = Some(Grab {
                from: self.cursor,
                offset: state.offset,
                moving: false,
            });
        }
        if let Some(grab) = &mut state.grab {
            let (x, y) = (self.cursor.0 - grab.from.0, self.cursor.1 - grab.from.1);
            let far = |on: bool, by: f32| on && by.abs() > DRAG_THRESHOLD;
            if !grab.moving && (far(horizontal, x) || far(vertical, y)) {
                *grab = Grab {
                    from: self.cursor,
                    offset: state.offset,
                    moving: true,
                };
                self.press_owner = Some(id);
            } else if grab.moving {
                state.offset = (grab.offset.0 - x, grab.offset.1 - y);
                self.clicked = false;
            }
        }
        if !self.pressed {
            state.grab = None;
        }
        self.scroll_views.insert(id, state);
    }

    pub fn scroll_view(
        &mut self,
        id: u64,
        view: Rect,
        content: (f32, f32),
        (horizontal, vertical): (bool, bool),
    ) -> (f32, f32) {
        let mut state = self.scroll_views.get(&id).copied().unwrap_or_default();
        let max = (
            if horizontal {
                (content.0 - view.w).max(0.0)
            } else {
                0.0
            },
            if vertical {
                (content.1 - view.h).max(0.0)
            } else {
                0.0
            },
        );
        if view.contains(self.cursor) && self.wheel != 0.0 {
            let sideways = !vertical || (horizontal && self.edit.shift);
            let step = self.wheel * SCROLL_STEP;
            if sideways {
                state.offset.0 -= step;
            } else {
                state.offset.1 -= step;
            }
        }
        let bar_x = Rect::new(view.x, view.y + view.h - SCROLL_GRAB, view.w, SCROLL_GRAB);
        let bar_y = Rect::new(view.x + view.w - SCROLL_GRAB, view.y, SCROLL_GRAB, view.h);
        if self.down {
            if max.1 > 0.0 && bar_y.with_z(view.z + 0.1).contains(self.cursor) {
                state.drag = Some(false);
            } else if max.0 > 0.0 && bar_x.with_z(view.z + 0.1).contains(self.cursor) {
                state.drag = Some(true);
            }
        }
        match state.drag {
            Some(true) => {
                state.offset.0 = (self.cursor.0 - view.x) / view.w.max(1.0) * max.0;
            }
            Some(false) => {
                state.offset.1 = (self.cursor.1 - view.y) / view.h.max(1.0) * max.1;
            }
            None => {}
        }
        if !self.pressed {
            state.drag = None;
        }
        state.offset = (
            state.offset.0.clamp(0.0, max.0),
            state.offset.1.clamp(0.0, max.1),
        );
        self.scroll_views.insert(id, state);
        state.offset
    }

    pub fn scroll_offset(&self, id: impl std::hash::Hash) -> (f32, f32) {
        self.scroll_views
            .get(&key_hash(id))
            .map(|s| s.offset)
            .unwrap_or_default()
    }

    pub fn set_scroll_offset(&mut self, id: impl std::hash::Hash, offset: (f32, f32)) {
        let key = key_hash(id);
        let mut state = self.scroll_views.get(&key).copied().unwrap_or_default();
        state.offset = offset;
        self.scroll_views.insert(key, state);
    }

    pub fn time(&self) -> f32 {
        self.time
    }

    pub fn block_pointer(&mut self, rect: Rect) {
        if rect.x <= 0.0 && rect.y <= 0.0 && rect.w >= self.width && rect.h >= self.height {
            self.nav_modal(rect.z);
        }
        if rect.contains(self.cursor) {
            self.pointer_used = true;
            self.block_z = self.block_z.max(rect.z);
        }
    }

    fn current_clip(&self) -> [f32; 4] {
        match self.clip_stack.last() {
            Some(r) => [r.x, r.y, r.w, r.h],
            None => [0.0, 0.0, f32::INFINITY, f32::INFINITY],
        }
    }

    pub fn push_clip(&mut self, rect: Rect) {
        let r = match self.clip_stack.last() {
            Some(p) => p.intersect(rect),
            None => rect,
        };
        self.clip_stack.push(r);
        self.clip_rounds.push(self.clip_round());
    }

    pub fn push_clip_round(&mut self, rect: Rect, radius: f32) {
        self.push_clip_corners(rect, [radius; 4]);
    }

    pub fn push_clip_corners(&mut self, rect: Rect, radii: [f32; 4]) {
        self.push_clip(rect);
        if let Some(top) = self.clip_rounds.last_mut() {
            *top = Some(ClipRound {
                center: [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0],
                half: [rect.w / 2.0, rect.h / 2.0],
                radii: fit_corners(radii, rect.w, rect.h),
            });
        }
    }

    pub fn pop_clip(&mut self) {
        self.clip_stack.pop();
        self.clip_rounds.pop();
    }

    fn clip_round(&self) -> Option<ClipRound> {
        self.clip_rounds.last().copied().flatten()
    }

    pub fn clip<R>(&mut self, rect: Rect, body: impl FnOnce(&mut Self) -> R) -> R {
        self.push_clip(rect);
        let out = body(self);
        self.pop_clip();
        out
    }

    pub fn pointer_used(&self) -> bool {
        self.pointer_used
    }

    fn next_auto_key(&mut self) -> u64 {
        self.tween_seq += 1;
        self.tween_seq.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1
    }

    fn anim_range(&mut self, start: usize, anim: Anim, key: Option<u64>, ancestor: [f32; 4]) {
        let id = key.unwrap_or_else(|| self.next_auto_key());
        let dt = self.dt;
        let st = self
            .presence
            .entry(id)
            .or_insert_with(|| Presence::new(anim, key.is_some()));
        st.present = true;
        st.anim = anim;
        st.ancestor = ancestor;
        st.retarget(1.0);
        st.tween.tick(dt);
        if st.exitable {
            st.draws.clear();
            st.draws.extend_from_slice(&self.draws[start..]);
        }
        if !st.tween.finished() {
            let frame = st.frame();
            let center = if st.exitable {
                st.snapshot_center()
            } else {
                bbox_center(&self.draws[start..])
            };
            apply_anim(&mut self.draws[start..], frame, center, ancestor);
        }
    }

    pub fn pointer_over(&mut self, rect: Rect) -> bool {
        let blocker = self.capture_z.max(self.block_z);
        let visible = self
            .clip_stack
            .last()
            .is_none_or(|c| c.contains(self.cursor));
        let over = rect.contains(self.cursor) && rect.z >= blocker && visible;
        if over {
            self.pointer_used = true;
            self.block_z = self.block_z.max(rect.z);
        }
        over
    }

    pub fn center_x(&self, r: Rect) -> Rect {
        r.center_x(self.width)
    }

    pub fn center_y(&self, r: Rect) -> Rect {
        r.center_y(self.height)
    }

    pub fn center(&self, r: Rect) -> Rect {
        r.center(self.width, self.height)
    }

    pub fn vertical(&self, area: Rect, gap: f32) -> Layout {
        Layout::new(Dir::Vertical, area, gap)
    }

    pub fn horizontal(&self, area: Rect, gap: f32) -> Layout {
        Layout::new(Dir::Horizontal, area, gap)
    }

    pub fn state_mut<T: Default + 'static>(&mut self, id: impl Hash) -> &mut T {
        let id = key_hash(id);
        self.anims_seen.insert(id);
        let slot = self
            .states
            .entry(id)
            .or_insert_with(|| Box::new(T::default()));
        if !slot.is::<T>() {
            *slot = Box::new(T::default());
        }
        slot.downcast_mut::<T>()
            .expect("widget state type mismatch")
    }

    pub fn anim(&mut self, id: u64, target: f32) -> f32 {
        let dt = self.dt;
        self.anims_seen.insert(id);
        let cur = self.anims.entry(id).or_insert(target);
        let k = 1.0 - (-14.0 * dt).exp();
        *cur += (target - *cur) * k;
        *cur
    }

    pub fn smooth_rect(&mut self, id: impl Hash, target: Rect) -> Rect {
        let id = key_hash(id);
        Rect::new(
            self.anim(id ^ 0x11, target.x),
            self.anim(id ^ 0x22, target.y),
            self.anim(id ^ 0x33, target.w),
            self.anim(id ^ 0x44, target.h),
        )
        .with_z(target.z)
    }

    pub fn hover_edges(&mut self, id: u64, hovered: bool) -> (bool, bool) {
        let prev = self.hovers.insert(id, hovered).unwrap_or(false);
        (hovered && !prev, !hovered && prev)
    }

    pub fn text_width(&self, px: f32, s: &str) -> f32 {
        self.text_width_font(font::Font::Sans, px, s)
    }

    pub fn text_width_font(&self, f: font::Font, px: f32, s: &str) -> f32 {
        font::text_width(f, px, s)
    }

    pub fn wrap(&self, f: font::Font, px: f32, text: &str, max_w: f32) -> Vec<(usize, usize)> {
        self.with_wrap(f, px, text, max_w, |lines| lines.to_vec())
    }

    pub fn wrap_into(
        &self,
        f: font::Font,
        px: f32,
        text: &str,
        max_w: f32,
        out: &mut Vec<(usize, usize)>,
    ) {
        self.with_wrap(f, px, text, max_w, |lines| {
            out.clear();
            out.extend_from_slice(lines);
        });
    }

    pub fn take_wrap_scratch(&mut self) -> Vec<(usize, usize)> {
        std::mem::take(&mut self.wrap_scratch)
    }

    pub fn put_wrap_scratch(&mut self, scratch: Vec<(usize, usize)>) {
        self.wrap_scratch = scratch;
    }

    fn with_wrap<R>(
        &self,
        f: font::Font,
        px: f32,
        text: &str,
        max_w: f32,
        use_lines: impl FnOnce(&[(usize, usize)]) -> R,
    ) -> R {
        let key = key_hash((text, f, px.to_bits(), max_w.to_bits()));
        {
            let cache = &mut *self.wrap_cache.borrow_mut();
            if let Some(e) = cache.entries.iter_mut().find(|e| e.key == key) {
                cache.clock += 1;
                e.used = cache.clock;
                return use_lines(&e.lines);
            }
        }
        let lines = self.wrap_compute(f, px, text, max_w);
        let out = use_lines(&lines);
        let cache = &mut *self.wrap_cache.borrow_mut();
        if cache.entries.len() >= WRAP_CACHE_CAP
            && let Some((oldest, _)) = cache.entries.iter().enumerate().min_by_key(|(_, e)| e.used)
        {
            cache.entries.swap_remove(oldest);
        }
        cache.clock += 1;
        let used = cache.clock;
        cache.entries.push(WrapEntry { key, used, lines });
        out
    }

    fn wrap_compute(&self, f: font::Font, px: f32, text: &str, max_w: f32) -> Vec<(usize, usize)> {
        let mut lines = Vec::new();
        for para in text.split('\n') {
            let base = para.as_ptr() as usize - text.as_ptr() as usize;
            let mut start = base;
            let mut end = base;
            let mut line_w = 0.0;
            let mut push = |s: usize, e: usize| lines.push((s, e));
            for word in para.split_inclusive(' ') {
                let woff = word.as_ptr() as usize - text.as_ptr() as usize;
                let w = self.text_width_font(f, px, word);
                if line_w + w > max_w && end > start {
                    push(start, end);
                    start = woff;
                    line_w = 0.0;
                }
                if w > max_w {
                    for (ci, ch) in word.char_indices() {
                        let cw = self.text_width_font(f, px, ch.encode_utf8(&mut [0; 4]));
                        if line_w + cw > max_w && end > start {
                            push(start, end);
                            start = woff + ci;
                            line_w = 0.0;
                        }
                        end = woff + ci + ch.len_utf8();
                        line_w += cw;
                    }
                } else {
                    end = woff + word.len();
                    line_w += w;
                }
            }
            push(start, end);
        }
        lines
    }

    pub fn measure(&self, f: font::Font, px: f32, text: &str, max_w: Option<f32>) -> (f32, f32) {
        let lh = font::line_height(f, px);
        let (w, n) = match max_w {
            Some(mw) => self.with_wrap(f, px, text, mw, |lines| {
                let w = lines
                    .iter()
                    .map(|&(a, b)| self.text_width_font(f, px, &text[a..b]))
                    .fold(0.0, f32::max);
                (w, lines.len())
            }),
            None => {
                let mut w = 0.0;
                let mut n = 0;
                for line in text.split('\n') {
                    w = f32::max(w, self.text_width_font(f, px, line));
                    n += 1;
                }
                (w, n)
            }
        };
        (w, n.max(1) as f32 * lh)
    }

    pub fn fill(&mut self, r: Rect, color: Color) {
        let (uv_min, uv_max) = font::white_uv();
        let clip = self.current_clip();
        self.draws.push(DrawRect {
            min: r.min(),
            max: r.max(),
            uv_min,
            uv_max,
            color: color.to_array(),
            z: r.z,
            tex: 0,
            clip,
            quad: None,
            uvs: None,
            silhouette: false,
            clip_round: self.clip_round(),
            round: None,
        });
    }

    pub fn surface(&mut self, r: Rect, color: Color) {
        self.fill_round(r, color, self.theme.border_radius);
    }

    pub fn transform_since(
        &mut self,
        start: usize,
        pivot: (f32, f32),
        scale: (f32, f32),
        translate: (f32, f32),
        rotate: f32,
    ) {
        if scale == (1.0, 1.0) && translate == (0.0, 0.0) && rotate == 0.0 {
            return;
        }
        let (sin, cos) = rotate.sin_cos();
        let moved = |[x, y]: [f32; 2]| {
            let (dx, dy) = ((x - pivot.0) * scale.0, (y - pivot.1) * scale.1);
            [
                pivot.0 + dx * cos - dy * sin + translate.0,
                pivot.1 + dx * sin + dy * cos + translate.1,
            ]
        };
        for draw in &mut self.draws[start..] {
            let [x0, y0] = draw.min;
            let [x1, y1] = draw.max;
            let corners = draw
                .quad
                .unwrap_or([[x0, y0], [x1, y0], [x0, y1], [x1, y1]]);
            let quad = corners.map(moved);
            draw.quad = Some(quad);
            draw.min = [
                quad.iter().map(|p| p[0]).fold(f32::MAX, f32::min),
                quad.iter().map(|p| p[1]).fold(f32::MAX, f32::min),
            ];
            draw.max = [
                quad.iter().map(|p| p[0]).fold(f32::MIN, f32::max),
                quad.iter().map(|p| p[1]).fold(f32::MIN, f32::max),
            ];
            if let Some(round) = &mut draw.round {
                let smaller = scale.0.min(scale.1);
                round.center = moved(round.center);
                round.half = [round.half[0] * scale.0, round.half[1] * scale.1];
                round.radii = round.radii.map(|r| r * smaller);
                round.border *= smaller;
                round.rotation += rotate;
            }
        }
    }

    pub fn fill_styled(&mut self, r: Rect, color: Color, style: &ComputedStyle) {
        if style.outline_size > 0.0 {
            let spread = style.outline_offset + style.outline_size;
            let ring = Rect::new(
                r.x - spread,
                r.y - spread,
                r.w + spread * 2.0,
                r.h + spread * 2.0,
            )
            .with_z(r.z);
            let radii = style
                .border_radius
                .map(|c| if c > 0.0 { c + spread } else { 0.0 });
            self.fill_corners(
                ring,
                Color::CLEAR,
                radii,
                style.outline_size,
                style.outline_color,
            );
        }
        if style.outline_sweep.a > 0.0 && style.outline_size > 0.0 {
            let phase = (self.elapsed * style.outline_sweep_speed).rem_euclid(1.0);
            let color = style.outline_sweep.to_array();
            let ring = self.draws.last_mut().and_then(|d| d.round.as_mut());
            if let Some(ring) = ring {
                ring.sweep = Some((phase, color));
            }
        }
        let start = self.draws.len();
        let gradient = style.gradient;
        let base = gradient.map_or(color, |g| g.from.with_alpha(g.from.a * style.opacity));
        self.fill_corners(
            r,
            base,
            style.border_radius,
            style.border_size,
            style.border_color,
        );
        if style.backdrop_blur > 0.0 {
            self.force_shape(start, r, base);
            let shape = self.draws.get_mut(start).and_then(|d| d.round.as_mut());
            if let Some(shape) = shape {
                shape.blur = style.backdrop_blur;
            }
        }
        if let Some(g) = gradient {
            let faded = |c: Color| c.with_alpha(c.a * style.opacity).to_array();
            let shape = RoundGradient {
                via: faded(g.middle()),
                to: faded(g.to),
                angle: g.angle,
            };
            self.shape_gradient(start, r, base, shape);
        }
    }

    fn force_shape(&mut self, start: usize, r: Rect, base: Color) {
        if self.draws.get(start).is_none_or(|d| d.round.is_none()) {
            self.draws.truncate(start);
            self.fill_corners(r, base, [0.0; 4], SHAPE_ONLY_BORDER, Color::CLEAR);
        }
    }

    fn shape_gradient(&mut self, start: usize, r: Rect, base: Color, shape: RoundGradient) {
        self.force_shape(start, r, base);
        if let Some(round) = self.draws.get_mut(start).and_then(|d| d.round.as_mut()) {
            round.gradient = Some(shape);
        }
    }

    pub fn since_shown(&mut self, id: impl Hash, seconds: f32) -> f32 {
        let key = key_hash(id);
        let dt = self.dt();
        self.anims_seen.insert(key);
        let progress = self.anims.entry(key).or_insert(0.0);
        *progress = (*progress + dt / seconds.max(f32::EPSILON)).min(1.0);
        *progress
    }

    pub fn pulse(&mut self, id: impl Hash, value: u64, seconds: f32, ease: Ease) -> f32 {
        let key = key_hash(id);
        let dt = self.dt();
        let (seen, age) = self.pulses.entry(key).or_insert((value, seconds));
        if *seen != value {
            *seen = value;
            *age = 0.0;
        }
        *age = (*age + dt).min(seconds);
        ease.apply(*age / seconds.max(f32::EPSILON))
    }

    pub fn transition(&mut self, id: impl Hash, target: f32, transition: Transition) -> f32 {
        let id = key_hash(id);
        let dt = self.dt();
        self.anims_seen.insert(id);
        let state = self.transitions.entry(id).or_insert(Moving {
            value: target,
            from: target,
            target,
            elapsed: 0.0,
        });
        if state.target != target {
            state.from = state.value;
            state.target = target;
            state.elapsed = 0.0;
        }
        let rising = state.target >= state.from;
        let (seconds, ease) = if rising {
            transition.enter
        } else {
            transition.exit
        };
        state.elapsed += dt;
        let progress = if seconds > 0.0 {
            (state.elapsed / seconds).min(1.0)
        } else {
            1.0
        };
        state.value = state.from + (state.target - state.from) * ease.apply(progress);
        state.value
    }

    pub fn icon_line(
        &mut self,
        icon: LineIcon,
        center: (f32, f32),
        size: f32,
        color: Color,
        z: f32,
    ) {
        let (x, y) = center;
        let h = size / 2.0;
        let width = (size * 0.18).max(1.5);
        match icon {
            LineIcon::Minus | LineIcon::Plus => {
                let across = Rect::new(x - h, y - width / 2.0, size, width).with_z(z);
                self.fill_round(across, color, width / 2.0);
                if matches!(icon, LineIcon::Plus) {
                    let down = Rect::new(x - width / 2.0, y - h, width, size).with_z(z);
                    self.fill_round(down, color, width / 2.0);
                }
            }
            LineIcon::Cross => {
                self.line_z((x - h, y - h), (x + h, y + h), color, width, z);
                self.line_z((x - h, y + h), (x + h, y - h), color, width, z);
            }
            LineIcon::Check => {
                let elbow = (x - h * 0.2, y + h * 0.7);
                self.line_z((x - h, y), elbow, color, width, z);
                self.line_z(elbow, (x + h, y - h * 0.7), color, width, z);
            }
            LineIcon::ChevronDown | LineIcon::ChevronUp => {
                let tip = if matches!(icon, LineIcon::ChevronDown) {
                    h / 2.0
                } else {
                    -h / 2.0
                };
                self.line_z((x - h, y - tip), (x, y + tip), color, width, z);
                self.line_z((x + h, y - tip), (x, y + tip), color, width, z);
            }
            LineIcon::Play => {
                self.quad_z(
                    [
                        (x - h * 0.7, y - h),
                        (x + h, y),
                        (x - h * 0.7, y + h),
                        (x - h * 0.7, y + h),
                    ],
                    color,
                    z,
                );
            }
            LineIcon::PlayOnce => {
                let top = y - h;
                let tip = y - h * 0.15;
                self.quad_z(
                    [
                        (x - h * 0.6, top),
                        (x + h * 0.8, (top + tip + h * 0.85) * 0.5),
                        (x - h * 0.6, tip + h * 0.85),
                        (x - h * 0.6, tip + h * 0.85),
                    ],
                    color,
                    z,
                );
                let bar = Rect::new(x - h * 0.8, y + h * 0.75, size * 0.8, width).with_z(z);
                self.fill(bar, color);
            }
            LineIcon::Pause => {
                let bar = size * 0.3;
                for dx in [-h * 0.55, h * 0.55] {
                    let r = Rect::new(x + dx - bar / 2.0, y - h, bar, size).with_z(z);
                    self.fill(r, color);
                }
            }
            LineIcon::Stop => {
                let s = size * 0.8;
                self.fill(Rect::new(x - s / 2.0, y - s / 2.0, s, s).with_z(z), color);
            }
            LineIcon::StepBack | LineIcon::StepForward => {
                let dir = if matches!(icon, LineIcon::StepForward) {
                    1.0
                } else {
                    -1.0
                };
                let base = x - dir * h * 0.7;
                let tip = x + dir * h * 0.5;
                self.quad_z(
                    [(base, y - h), (tip, y), (base, y + h), (base, y + h)],
                    color,
                    z,
                );
                let bar = Rect::new(x + dir * h * 0.6 - width / 2.0, y - h, width, size).with_z(z);
                self.fill(bar, color);
            }
            LineIcon::Loop => {
                let (l, r, t, b) = (x - h, x + h, y - h * 0.6, y + h * 0.6);
                self.line_z((l, t), (r, t), color, width, z);
                self.line_z((r, t), (r, b), color, width, z);
                self.line_z((r, b), (l + h * 0.4, b), color, width, z);
                self.line_z((l, b), (l, t), color, width, z);
                let a = h * 0.45;
                self.quad_z(
                    [
                        (l + h * 0.4, b - a),
                        (l - h * 0.1, b),
                        (l + h * 0.4, b + a),
                        (l + h * 0.4, b + a),
                    ],
                    color,
                    z,
                );
            }
        }
    }

    pub fn field_box(&mut self, r: Rect, focused: bool) {
        self.field_corners(r, focused, [self.theme.border_radius; 4]);
    }

    pub fn field_corners(&mut self, r: Rect, focused: bool, radii: [f32; 4]) {
        let t = self.theme;
        let edge = if focused { t.accent } else { t.panel_border };
        self.fill_corners(r, t.field_bg, radii, 1.0, edge);
    }

    pub fn fill_round(&mut self, r: Rect, color: Color, radius: f32) {
        self.fill_bordered(r, color, radius, 0.0, Color::CLEAR);
    }

    pub fn fill_bordered(&mut self, r: Rect, color: Color, radius: f32, width: f32, border: Color) {
        self.fill_corners(r, color, [radius; 4], width, border);
    }

    pub fn fill_corners(
        &mut self,
        r: Rect,
        color: Color,
        radii: [f32; 4],
        width: f32,
        border: Color,
    ) {
        let radii = fit_corners(radii, r.w, r.h);
        if width <= 0.0 && radii.iter().all(|c| *c <= 0.0) {
            self.fill(r, color);
            return;
        }
        let (uv_min, uv_max) = font::white_uv();
        let clip = self.current_clip();
        let [x0, y0] = r.min();
        let [x1, y1] = r.max();
        self.draws.push(DrawRect {
            min: [x0 - ROUND_BLEED, y0 - ROUND_BLEED],
            max: [x1 + ROUND_BLEED, y1 + ROUND_BLEED],
            uv_min,
            uv_max,
            color: color.to_array(),
            z: r.z,
            tex: 0,
            clip,
            quad: None,
            uvs: None,
            silhouette: false,
            clip_round: self.clip_round(),
            round: Some(RoundShape {
                center: [(x0 + x1) / 2.0, (y0 + y1) / 2.0],
                half: [r.w / 2.0, r.h / 2.0],
                radii,
                rotation: 0.0,
                sweep: None,
                arc: None,
                blur: 0.0,
                gradient: None,
                border: width,
                border_color: border.to_array(),
            }),
        });
    }

    pub fn line(&mut self, a: (f32, f32), b: (f32, f32), color: Color, thickness: f32) {
        self.line_z(a, b, color, thickness, 0.0);
    }

    pub fn line_z(&mut self, a: (f32, f32), b: (f32, f32), color: Color, thickness: f32, z: f32) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1e-4 {
            return;
        }
        let h = thickness * 0.5;
        let (nx, ny) = (-dy / len * h, dx / len * h);
        let (ex, ey) = (dx / len * h, dy / len * h);
        let (ax, ay) = (a.0 - ex, a.1 - ey);
        let (bx, by) = (b.0 + ex, b.1 + ey);
        let quad = [
            [ax + nx, ay + ny],
            [bx + nx, by + ny],
            [ax - nx, ay - ny],
            [bx - nx, by - ny],
        ];
        let (uv_min, uv_max) = font::white_uv();
        let clip = self.current_clip();
        self.draws.push(DrawRect {
            min: [a.0.min(b.0) - h, a.1.min(b.1) - h],
            max: [a.0.max(b.0) + h, a.1.max(b.1) + h],
            uv_min,
            uv_max,
            color: color.to_array(),
            z,
            tex: 0,
            clip,
            quad: Some(quad),
            uvs: None,
            silhouette: false,
            clip_round: self.clip_round(),
            round: None,
        });
    }

    pub fn line_smooth(&mut self, a: (f32, f32), b: (f32, f32), color: Color, thickness: f32) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let center = [(a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0];
        let half = [(dx.hypot(dy) + thickness) / 2.0, thickness / 2.0];
        self.smooth(center, half, dy.atan2(dx), color, None);
    }

    pub fn arc(
        &mut self,
        (x, y): (f32, f32),
        radius: f32,
        (from, to): (f32, f32),
        color: Color,
        thickness: f32,
    ) {
        if thickness <= 0.0 {
            return;
        }
        let half = ((to - from).abs() / 2.0).min(std::f32::consts::PI);
        let outer = radius + thickness / 2.0;
        let arc = Some((half, thickness));
        self.smooth([x, y], [outer; 2], (from + to) / 2.0, color, arc);
    }

    pub fn ring(&mut self, center: (f32, f32), radius: f32, color: Color, thickness: f32) {
        self.arc(
            center,
            radius,
            (0.0, std::f32::consts::TAU),
            color,
            thickness,
        );
    }

    fn smooth(
        &mut self,
        center: [f32; 2],
        half: [f32; 2],
        rotation: f32,
        color: Color,
        arc: Option<(f32, f32)>,
    ) {
        if half[1] <= 0.0 || color.a <= 0.0 {
            return;
        }
        let (sin, cos) = rotation.sin_cos();
        let (w, h) = (half[0] + ROUND_BLEED, half[1] + ROUND_BLEED);
        let quad = [(-w, -h), (w, -h), (-w, h), (w, h)]
            .map(|(x, y)| [center[0] + x * cos - y * sin, center[1] + x * sin + y * cos]);
        let reach = [w * cos.abs() + h * sin.abs(), w * sin.abs() + h * cos.abs()];
        let (uv_min, uv_max) = font::white_uv();
        let clip = self.current_clip();
        self.draws.push(DrawRect {
            min: [center[0] - reach[0], center[1] - reach[1]],
            max: [center[0] + reach[0], center[1] + reach[1]],
            uv_min,
            uv_max,
            color: color.to_array(),
            z: 0.0,
            tex: 0,
            clip,
            quad: Some(quad),
            uvs: None,
            silhouette: false,
            clip_round: self.clip_round(),
            round: Some(RoundShape {
                center,
                half,
                radii: [half[1]; 4],
                rotation,
                sweep: None,
                arc: arc.map(|(half, _)| half),
                blur: 0.0,
                gradient: None,
                border: arc.map_or(0.0, |(_, thickness)| thickness),
                border_color: [0.0; 4],
            }),
        });
    }

    pub fn quad(&mut self, pts: [(f32, f32); 4], color: Color) {
        self.quad_z(pts, color, 0.0);
    }

    pub fn quad_z(&mut self, pts: [(f32, f32); 4], color: Color, z: f32) {
        let xs = pts.map(|p| p.0);
        let ys = pts.map(|p| p.1);
        let min = [
            xs.into_iter().fold(f32::INFINITY, f32::min),
            ys.into_iter().fold(f32::INFINITY, f32::min),
        ];
        let max = [
            xs.into_iter().fold(f32::NEG_INFINITY, f32::max),
            ys.into_iter().fold(f32::NEG_INFINITY, f32::max),
        ];
        let (uv_min, uv_max) = font::white_uv();
        let clip = self.current_clip();
        let [a, b, c, d] = pts.map(|p| [p.0, p.1]);
        self.draws.push(DrawRect {
            min,
            max,
            uv_min,
            uv_max,
            color: color.to_array(),
            z,
            tex: 0,
            clip,
            quad: Some([a, b, d, c]),
            uvs: None,
            silhouette: false,
            clip_round: self.clip_round(),
            round: None,
        });
    }

    pub fn sprite_quad(
        &mut self,
        pts: [(f32, f32); 4],
        sprite: impl SpriteArg,
        uv: ([f32; 2], [f32; 2]),
        color: Color,
        z: f32,
    ) {
        let sprite = self.art(sprite);
        let xs = pts.map(|p| p.0);
        let ys = pts.map(|p| p.1);
        let lerp = |t: [f32; 2]| {
            [
                sprite.uv_min[0] + (sprite.uv_max[0] - sprite.uv_min[0]) * t[0],
                sprite.uv_min[1] + (sprite.uv_max[1] - sprite.uv_min[1]) * t[1],
            ]
        };
        let clip = self.current_clip();
        let [a, b, c, d] = pts.map(|p| [p.0, p.1]);
        self.draws.push(DrawRect {
            min: [
                xs.into_iter().fold(f32::INFINITY, f32::min),
                ys.into_iter().fold(f32::INFINITY, f32::min),
            ],
            max: [
                xs.into_iter().fold(f32::NEG_INFINITY, f32::max),
                ys.into_iter().fold(f32::NEG_INFINITY, f32::max),
            ],
            uv_min: lerp(uv.0),
            uv_max: lerp(uv.1),
            color: color.to_array(),
            z,
            tex: sprite.tex,
            clip,
            quad: Some([a, b, d, c]),
            uvs: None,
            silhouette: false,
            clip_round: self.clip_round(),
            round: None,
        });
    }

    pub fn tex_poly(&mut self, pts: &[(f32, f32, f32, f32)], tex: u32, color: Color, z: f32) {
        if pts.len() < 3 {
            return;
        }
        let clip = self.current_clip();
        let (x0, y0, u0, v0) = pts[0];
        for w in pts[1..].windows(2) {
            let ((x1, y1, u1, v1), (x2, y2, u2, v2)) = (w[0], w[1]);
            self.draws.push(DrawRect {
                min: [x0.min(x1).min(x2), y0.min(y1).min(y2)],
                max: [x0.max(x1).max(x2), y0.max(y1).max(y2)],
                uv_min: [0.0, 0.0],
                uv_max: [1.0, 1.0],
                color: color.to_array(),
                z,
                tex,
                clip,
                quad: Some([[x0, y0], [x1, y1], [x2, y2], [x2, y2]]),
                uvs: Some([[u0, v0], [u1, v1], [u2, v2], [u2, v2]]),
                silhouette: false,
                clip_round: self.clip_round(),
                round: None,
            });
        }
    }

    pub fn poly(&mut self, pts: &[(f32, f32)], color: Color, z: f32) {
        let (uv_min, _) = font::white_uv();
        let pts: Vec<_> = pts
            .iter()
            .map(|&(x, y)| (x, y, uv_min[0], uv_min[1]))
            .collect();
        self.tex_poly(&pts, 0, color, z);
    }

    pub fn triangle(&mut self, a: (f32, f32), b: (f32, f32), c: (f32, f32), color: Color) {
        self.quad([a, b, c, c], color);
    }

    pub fn sprite(&mut self, r: Rect, sprite: impl SpriteArg, color: Color) {
        let sprite = self.art(sprite);
        let fitted = self.fit(sprite, r);
        self.sprite_smooth(fitted, sprite, color);
    }

    pub fn silhouette(&mut self, r: Rect, sprite: impl SpriteArg, color: Color) {
        self.sprite(r, sprite, color);
        if let Some(d) = self.draws.last_mut() {
            d.silhouette = true;
        }
    }

    pub fn sprite_smooth(&mut self, r: Rect, sprite: impl SpriteArg, color: Color) {
        let sprite = self.art(sprite);
        let clip = self.current_clip();
        self.draws.push(DrawRect {
            min: r.min(),
            max: r.max(),
            uv_min: sprite.uv_min,
            uv_max: sprite.uv_max,
            color: color.to_array(),
            z: r.z,
            tex: sprite.tex,
            clip,
            quad: None,
            uvs: None,
            silhouette: false,
            clip_round: self.clip_round(),
            round: None,
        });
    }

    pub fn text_outlined(&mut self, r: Rect, text: &str, color: Color, size: f32, z: f32) {
        let o = (size / 12.0).max(2.0);
        let shadow = Color::new(0.07, 0.04, 0.11, color.a);
        for (dx, dy) in [
            (-o, 0.0),
            (o, 0.0),
            (0.0, -o),
            (0.0, o),
            (-o, -o),
            (o, -o),
            (-o, o),
            (o, o),
        ] {
            self.add(
                Text::centered(Rect::new(r.x + dx, r.y + dy, r.w, r.h), text)
                    .fg(shadow)
                    .font_size(size)
                    .z(z),
            );
        }
        self.add(
            Text::centered(r, text)
                .fg(color)
                .font_size(size)
                .z(z + 0.001),
        );
    }

    pub fn cross(&mut self, center: (f32, f32), half: f32, color: Color, thickness: f32, z: f32) {
        let (cx, cy) = center;
        self.line_z(
            (cx - half, cy - half),
            (cx + half, cy + half),
            color,
            thickness,
            z,
        );
        self.line_z(
            (cx - half, cy + half),
            (cx + half, cy - half),
            color,
            thickness,
            z,
        );
    }

    pub fn sprite_rotated(
        &mut self,
        r: Rect,
        sprite: impl SpriteArg,
        color: Color,
        quarter_turns: u8,
    ) {
        let sprite = self.art(sprite);
        let r = self.fit(sprite, r);
        let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let corners = [
            (-r.w / 2.0, -r.h / 2.0),
            (r.w / 2.0, -r.h / 2.0),
            (-r.w / 2.0, r.h / 2.0),
            (r.w / 2.0, r.h / 2.0),
        ];
        let quad = corners.map(|(mut dx, mut dy)| {
            for _ in 0..quarter_turns % 4 {
                (dx, dy) = (-dy, dx);
            }
            [cx + dx, cy + dy]
        });
        let clip = self.current_clip();
        self.draws.push(DrawRect {
            min: r.min(),
            max: r.max(),
            uv_min: sprite.uv_min,
            uv_max: sprite.uv_max,
            color: color.to_array(),
            z: r.z,
            tex: sprite.tex,
            clip,
            quad: Some(quad),
            uvs: None,
            silhouette: false,
            clip_round: self.clip_round(),
            round: None,
        });
    }

    pub fn sprite_pivot(
        &mut self,
        r: Rect,
        sprite: impl SpriteArg,
        color: Color,
        angle: f32,
        pivot: (f32, f32),
    ) {
        let sprite = self.art(sprite);
        let (sin, cos) = angle.sin_cos();
        let quad = [
            (r.x, r.y),
            (r.x + r.w, r.y),
            (r.x, r.y + r.h),
            (r.x + r.w, r.y + r.h),
        ]
        .map(|(x, y)| {
            let (dx, dy) = (x - pivot.0, y - pivot.1);
            [pivot.0 + dx * cos - dy * sin, pivot.1 + dx * sin + dy * cos]
        });
        let min = [
            quad.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min),
            quad.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min),
        ];
        let max = [
            quad.iter().map(|p| p[0]).fold(f32::NEG_INFINITY, f32::max),
            quad.iter().map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max),
        ];
        let clip = self.current_clip();
        self.draws.push(DrawRect {
            min,
            max,
            uv_min: sprite.uv_min,
            uv_max: sprite.uv_max,
            color: color.to_array(),
            z: r.z,
            tex: sprite.tex,
            clip,
            quad: Some(quad),
            uvs: None,
            silhouette: false,
            clip_round: self.clip_round(),
            round: None,
        });
    }

    pub fn fill_pivot(&mut self, r: Rect, color: Color, angle: f32, pivot: (f32, f32)) {
        let (uv_min, uv_max) = font::white_uv();
        self.sprite_pivot(
            r,
            SpriteDraw {
                tex: 0,
                uv_min,
                uv_max,
                px: [0, 0],
            },
            color,
            angle,
            pivot,
        );
    }

    pub fn sprite_outline(&mut self, r: Rect, sprite: impl SpriteArg, color: Color, width: f32) {
        let sprite = self.art(sprite);
        let r = self.fit(sprite, r);
        let c = color.to_array();
        let clip = self.current_clip();
        for k in 0..8 {
            let ang = k as f32 / 8.0 * std::f32::consts::TAU;
            let (dx, dy) = (ang.cos() * width, ang.sin() * width);
            self.draws.push(DrawRect {
                min: [r.x + dx, r.y + dy],
                max: [r.x + r.w + dx, r.y + r.h + dy],
                uv_min: sprite.uv_min,
                uv_max: sprite.uv_max,
                color: c,
                z: r.z,
                tex: sprite.tex,
                clip,
                quad: None,
                uvs: None,
                silhouette: false,
                clip_round: self.clip_round(),
                round: None,
            });
        }
    }

    pub fn glyphs(&mut self, x: f32, y: f32, px: f32, s: &str, color: Color, z: f32) {
        self.glyphs_font(x, y, font::Font::Sans, px, s, color, z);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn glyphs_font(
        &mut self,
        x: f32,
        y: f32,
        f: font::Font,
        px: f32,
        s: &str,
        color: Color,
        z: f32,
    ) {
        let baseline = (y + font::top_to_baseline(f, px)).round();
        let c = color.to_array();
        let clip = self.current_clip();
        if self.record_texts && color.a > 0.05 && !s.trim().is_empty() {
            let w = self.text_width_font(f, px, s);
            let r = Rect::new(x, y, w, px).with_z(z);
            let visible = r.x + r.w > clip[0]
                && r.x < clip[0] + clip[2]
                && r.y + r.h > clip[1]
                && r.y < clip[1] + clip[3];
            if visible {
                self.texts.push(TextRec {
                    text: s.to_string(),
                    rect: r,
                    alpha: color.a,
                });
            }
        }
        let mut pen = x;
        let run = font::glyph_run(f, px);
        let clip_round = self.clip_round();
        for ch in s.chars() {
            let g = run.get(ch);
            if g.visible() {
                let gx = (pen + g.bearing[0]).round();
                let gy = baseline - g.bearing[1];
                self.draws.push(DrawRect {
                    min: [gx, gy],
                    max: [gx + g.size[0], gy + g.size[1]],
                    uv_min: g.uv_min,
                    uv_max: g.uv_max,
                    color: c,
                    z,
                    tex: 0,
                    clip,
                    quad: None,
                    uvs: None,
                    silhouette: false,
                    clip_round,
                    round: None,
                });
            }
            pen += g.advance;
        }
    }

    pub fn lettering(&mut self, (x, baseline): (f32, f32), text: &str, look: Lettering) -> f32 {
        const AROUND: usize = 16;
        let run = font::glyph_run(look.font, look.px);
        let (clip, clip_round) = (self.current_clip(), self.clip_round());
        let stamps = if look.spread > 0.0 { AROUND } else { 1 };
        let (turn_sin, turn_cos) = look.turn.sin_cos();
        let mut pen = 0.0;
        for ch in text.chars() {
            let g = run.get(ch);
            let left = pen + g.bearing[0];
            pen += g.advance;
            if !g.visible() {
                continue;
            }
            let (top, low) = (-g.bearing[1], g.size[1] - g.bearing[1]);
            for stamp in 0..stamps {
                let turn = stamp as f32 / AROUND as f32 * std::f32::consts::TAU;
                let (sin, cos) = turn.sin_cos();
                let (dx, dy) = (cos * look.spread, sin * look.spread);
                let at = |right: f32, y: f32| {
                    let along = left + right - y * look.slant;
                    [
                        x + along * turn_cos - y * turn_sin + dx,
                        baseline + along * turn_sin + y * turn_cos + dy,
                    ]
                };
                let wide = g.size[0];
                let quad = [at(0.0, top), at(wide, top), at(0.0, low), at(wide, low)];
                let corners = quad.map(glam::Vec2::from_array);
                let least = corners
                    .into_iter()
                    .fold(glam::Vec2::INFINITY, glam::Vec2::min);
                let most = corners
                    .into_iter()
                    .fold(glam::Vec2::NEG_INFINITY, glam::Vec2::max);
                self.draws.push(DrawRect {
                    min: least.to_array(),
                    max: most.to_array(),
                    uv_min: g.uv_min,
                    uv_max: g.uv_max,
                    color: look.color.to_array(),
                    z: 0.0,
                    tex: 0,
                    clip,
                    quad: Some(quad),
                    uvs: None,
                    silhouette: false,
                    clip_round,
                    round: None,
                });
            }
        }
        pen
    }

    pub fn add<Out>(&mut self, widget: impl Widget<Out = Out>) -> Out {
        let anim = widget.presence();
        let key = widget.presence_key().map(key_hash);
        let ancestor = self.current_clip();
        let start = self.draws.len();
        let out = widget.render(self);
        if let Some(anim) = anim {
            self.anim_range(start, anim, key, ancestor);
        }
        out
    }

    pub fn presence_begin(&mut self, key: &str, anim: Anim) {
        let ancestor = self.current_clip();
        self.presence_stack
            .push((key_hash(key), self.draws.len(), anim, ancestor));
    }

    pub fn presence_end(&mut self) {
        let Some((key, start, anim, ancestor)) = self.presence_stack.pop() else {
            return;
        };
        let dt = self.dt;
        let st = self
            .presence
            .entry(key)
            .or_insert_with(|| Presence::new(anim, true));
        st.present = true;
        st.anim = anim;
        st.ancestor = ancestor;
        st.retarget(1.0);
        st.tween.tick(dt);
        st.draws.clear();
        st.draws.extend_from_slice(&self.draws[start..]);
        if !st.tween.finished() {
            let frame = st.frame();
            let center = st.snapshot_center();
            apply_anim(&mut self.draws[start..], frame, center, ancestor);
        }
    }

    pub fn finish(&mut self) {
        self.resolve_nav();
        let dt = self.dt;
        let mut replay: Vec<DrawRect> = Vec::new();
        let mut remove: Vec<u64> = Vec::new();
        for (key, st) in self.presence.iter_mut() {
            if st.present {
                st.present = false;
                continue;
            }
            if !st.exitable {
                remove.push(*key);
                continue;
            }
            st.retarget(0.0);
            let t = st.tween.tick(dt);
            if t <= 0.001 {
                remove.push(*key);
                continue;
            }
            let frame = st.frame();
            let center = st.snapshot_center();
            let ancestor = st.ancestor;
            let first = replay.len();
            replay.extend_from_slice(&st.draws);
            apply_anim(&mut replay[first..], frame, center, ancestor);
        }
        for key in remove {
            self.presence.remove(&key);
        }
        self.draws.extend(replay);
    }

    pub fn label(&mut self, x: f32, y: f32, text: &str, color: Color, size: f32, z: f32) {
        self.add(Text::new(x, y, text).fg(color).font_size(size).z(z));
    }

    pub fn icon(&mut self, r: Rect, sprite: impl SpriteArg) {
        let sprite = self.art(sprite);
        self.sprite(r, sprite, Color::WHITE);
    }

    // Two widget-identity models coexist. `widget_id`/`interact`/`Button` derive the id from the
    // label plus a per-label call-order counter - ergonomic (no manual ids) and stable across
    // frames as long as render order is stable. `interact_id`/`Button::id`/`TextInput` take an
    // explicit `impl Hash` instead - use those in dynamic lists where a same-label widget can
    // appear/disappear conditionally and would otherwise shift the counter of later widgets.
    pub fn widget_id(&mut self, label: &str) -> u64 {
        let lh = self.scoped(key_hash(label));
        let n = self.id_counts.entry(lh).or_insert(0);
        let id = key_hash((lh, *n));
        *n += 1;
        let repeated = *n == 2;
        if cfg!(debug_assertions) && repeated && self.repeated_labels.insert(lh) {
            log::warn!("widget `{label}` repeats in one frame; wrap each one in ui.scope(key, ..)");
        }
        id
    }

    fn scoped(&self, id: u64) -> u64 {
        if self.scope == 0 {
            id
        } else {
            key_hash((self.scope, id))
        }
    }

    pub fn scope<R>(&mut self, key: impl Hash, body: impl FnOnce(&mut Self) -> R) -> R {
        let outer = self.scope;
        self.scope = key_hash((outer, key_hash(key))).max(1);
        let out = body(self);
        self.scope = outer;
        out
    }

    pub fn interact(&mut self, rect: Rect, label: &str) -> Response {
        let id = self.widget_id(label);
        self.interact_hashed(rect, id)
    }

    pub fn interact_id(&mut self, rect: Rect, id: impl Hash) -> Response {
        let id = self.scoped(key_hash(id));
        self.interact_hashed(rect, id)
    }

    pub fn interact_curved(&mut self, rect: Rect, id: impl Hash, curve: Transition) -> Response {
        let id = self.scoped(key_hash(id));
        self.interact_with(rect, id, curve, false)
    }

    pub fn interact_hashed(&mut self, rect: Rect, id: u64) -> Response {
        self.interact_with(rect, id, HOVER_TRANSITION, false)
    }

    pub fn interact_nav(&mut self, rect: Rect, id: impl Hash, opts: NavOpts) -> Response {
        let id = self.scoped(key_hash(id));
        self.interact_nav_hashed(rect, id, HOVER_TRANSITION, opts)
    }

    pub fn interact_nav_curved(
        &mut self,
        rect: Rect,
        id: impl Hash,
        curve: Transition,
        opts: NavOpts,
    ) -> Response {
        let id = self.scoped(key_hash(id));
        self.interact_nav_hashed(rect, id, curve, opts)
    }

    pub fn interact_nav_hashed(
        &mut self,
        rect: Rect,
        id: u64,
        curve: Transition,
        opts: NavOpts,
    ) -> Response {
        let focused = self.focusable_hashed(id, rect, opts);
        let mut resp = self.interact_with(rect, id, curve, focused);
        if focused && self.take_confirm() {
            resp.clicked = true;
        }
        resp
    }

    fn interact_with(&mut self, rect: Rect, id: u64, curve: Transition, focused: bool) -> Response {
        if self.record_hits && self.clip_stack.last().is_none_or(|c| c.overlaps(rect)) {
            self.hits.push((id, rect));
        }
        let pointed = self.pointer_over(rect);
        let hover = if self.nav_mode { focused } else { pointed };
        let (entered, exited) = self.hover_edges(id, hover);
        let t = self.transition((id, "hover"), if hover { 1.0 } else { 0.0 }, curve);
        if self.down && pointed && self.press_pick.is_none_or(|(_, z)| rect.z >= z) {
            self.press_pick = Some((id, rect.z));
        }
        let owns = self.press_owner == Some(id) || (self.down && pointed) || !self.press_seen;
        Response {
            hovered: hover,
            clicked: pointed && self.clicked && owns,
            pressed: pointed && self.pressed && owns,
            held: self.pressed && owns,
            hover: t,
            entered,
            exited,
            changed: false,
            rect,
        }
    }

    pub fn fill_aa(&mut self, r: Rect, color: Color) {
        let (x0, y0, x1, y1) = (r.x, r.y, r.x + r.w, r.y + r.h);
        let (ix0, iy0, ix1, iy1) = (x0.ceil(), y0.ceil(), x1.floor(), y1.floor());
        if ix1 > ix0 && iy1 > iy0 {
            self.fill(Rect::new(ix0, iy0, ix1 - ix0, iy1 - iy0).with_z(r.z), color);
        }
        let edge = |cover: f32| color.with_alpha(color.a * cover.clamp(0.0, 1.0));
        let (top, bottom) = (iy0 - y0, y1 - iy1);
        let (left, right) = (ix0 - x0, x1 - ix1);
        let w = (ix1 - ix0).max(0.0);
        let h = (iy1 - iy0).max(0.0);
        if top > 0.0 {
            self.fill(Rect::new(ix0, iy0 - 1.0, w, 1.0).with_z(r.z), edge(top));
        }
        if bottom > 0.0 {
            self.fill(Rect::new(ix0, iy1, w, 1.0).with_z(r.z), edge(bottom));
        }
        if left > 0.0 {
            self.fill(Rect::new(ix0 - 1.0, iy0, 1.0, h).with_z(r.z), edge(left));
        }
        if right > 0.0 {
            self.fill(Rect::new(ix1, iy0, 1.0, h).with_z(r.z), edge(right));
        }
    }

    pub fn corners(&mut self, r: Rect, len: f32, thick: f32, color: Color) {
        let (x0, y0, x1, y1) = (r.x, r.y, r.x + r.w, r.y + r.h);
        for (x, y, dx, dy) in [
            (x0, y0, 1.0, 1.0),
            (x1, y0, -1.0, 1.0),
            (x0, y1, 1.0, -1.0),
            (x1, y1, -1.0, -1.0),
        ] {
            let hx = if dx > 0.0 { x } else { x - len };
            let vy = if dy > 0.0 { y } else { y - len };
            let hy = if dy > 0.0 { y } else { y - thick };
            let vx = if dx > 0.0 { x } else { x - thick };
            self.fill_aa(Rect::new(hx, hy, len, thick).with_z(r.z), color);
            self.fill_aa(
                Rect::new(
                    vx,
                    vy + if dy > 0.0 { thick } else { 0.0 },
                    thick,
                    len - thick,
                )
                .with_z(r.z),
                color,
            );
        }
    }

    pub fn clicked_outside(&self, rect: Rect) -> bool {
        self.clicked && !rect.contains(self.cursor)
    }

    pub fn cursor(&self) -> (f32, f32) {
        self.cursor
    }

    pub fn pointer_edge(&self) -> bool {
        self.down
    }

    pub fn pointer_right(&self) -> bool {
        self.right
    }

    pub fn pointer_down(&self) -> bool {
        self.pressed
    }

    pub fn pointer_pressed(&self) -> bool {
        self.down
    }

    pub fn sprite_button(
        &mut self,
        rect: Rect,
        id: &str,
        sprite: impl SpriteArg,
        tint: Color,
    ) -> Response {
        let sprite = self.art(sprite);
        let resp = self.interact(rect, id);
        let bg = Color::GRAY_900
            .with_alpha(0.85)
            .lerp(Color::SLATE_700, resp.hover());
        self.fill(rect, bg);
        let inner = rect.with_padding(8.0);
        if resp.hover() > 0.01 {
            let outline = Color::WHITE.with_alpha(resp.hover());
            self.sprite_outline(inner, sprite, outline, 3.0);
        }
        self.sprite(inner, sprite, tint);
        resp
    }
}

pub fn key_hash(key: impl Hash) -> u64 {
    let mut h = FxHasher::default();
    key.hash(&mut h);
    h.finish()
}

#[derive(Default)]
struct FxHasher(u64);

impl FxHasher {
    fn mix(&mut self, word: u64) {
        const SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(SEED);
    }
}

impl Hasher for FxHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rest) = bytes.as_chunks::<8>();
        for c in chunks {
            self.mix(u64::from_le_bytes(*c));
        }
        let mut tail = 0u64;
        for (i, &b) in rest.iter().enumerate() {
            tail |= (b as u64) << (i * 8);
        }
        if !rest.is_empty() {
            self.mix(tail);
        }
    }
    fn write_u64(&mut self, n: u64) {
        self.mix(n);
    }
    fn write_usize(&mut self, n: usize) {
        self.mix(n as u64);
    }
}

pub fn clip_half_plane(
    pts: &[(f32, f32, f32, f32)],
    normal: (f32, f32),
    limit: f32,
) -> Vec<(f32, f32, f32, f32)> {
    let side = |p: &(f32, f32, f32, f32)| p.0 * normal.0 + p.1 * normal.1 - limit;
    let mut out = Vec::new();
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        let (da, db) = (side(&a), side(&b));
        if da <= 0.0 {
            out.push(a);
        }
        if (da <= 0.0) != (db <= 0.0) {
            let t = da / (da - db);
            out.push((
                a.0 + (b.0 - a.0) * t,
                a.1 + (b.1 - a.1) * t,
                a.2 + (b.2 - a.2) * t,
                a.3 + (b.3 - a.3) * t,
            ));
        }
    }
    out
}

#[cfg(test)]
mod field_tests {
    use super::*;

    fn frame(
        ui: &mut UI,
        value: &mut String,
        at: (f32, f32),
        press: bool,
        edit: EditInput,
    ) -> FieldResponse {
        ui.begin(
            800.0,
            600.0,
            0.016,
            Pointer {
                pos: at,
                pressed: press,
                held: press,
                released: false,
                right: false,
                wheel: 0.0,
            },
        );
        ui.set_edit(edit);
        let r = ui.text_field("f", Rect::new(10.0, 10.0, 300.0, 28.0), value);
        ui.finish();
        r
    }

    #[test]
    fn line_breaks_start_new_rows_with_right_offsets() {
        let ui = UI::new();
        let spans = ui.wrapped_spans(14.0, "ab\n\ncd\n", 1000.0);
        let starts: Vec<usize> = spans.iter().map(|s| s.0).collect();
        assert_eq!(starts, vec![0, 3, 4, 7]);
        assert_eq!(spans[2].1, "cd");
    }

    #[test]
    fn select_all_copy_and_paste_reach_the_field() {
        let mut ui = UI::new();
        let mut v = String::from("abc");
        frame(&mut ui, &mut v, (20.0, 20.0), true, EditInput::default());
        frame(&mut ui, &mut v, (20.0, 20.0), false, EditInput::default());
        let all = EditInput {
            select_all: true,
            copy: true,
            ..Default::default()
        };
        frame(&mut ui, &mut v, (20.0, 20.0), false, all);
        assert_eq!(ui.take_clipboard().as_deref(), Some("abc"));
        let paste = EditInput {
            paste: Some("xy".to_string()),
            ..Default::default()
        };
        frame(&mut ui, &mut v, (20.0, 20.0), false, paste);
        assert_eq!(v, "xy");
    }

    #[test]
    fn click_then_edit_and_submit() {
        let mut ui = UI::new();
        let mut v = String::from("[[\"anvil\", 2], [\"fusion_forge\", 1]]");
        frame(&mut ui, &mut v, (20.0, 20.0), true, EditInput::default());
        frame(
            &mut ui,
            &mut v,
            (20.0, 20.0),
            false,
            EditInput {
                select_all: true,
                ..Default::default()
            },
        );
        frame(
            &mut ui,
            &mut v,
            (20.0, 20.0),
            false,
            EditInput {
                typed: "[[\"fusion_forge\", 1]]".into(),
                ..Default::default()
            },
        );
        assert_eq!(v, "[[\"fusion_forge\", 1]]");
        frame(
            &mut ui,
            &mut v,
            (20.0, 20.0),
            false,
            EditInput {
                home: true,
                ..Default::default()
            },
        );
        frame(
            &mut ui,
            &mut v,
            (20.0, 20.0),
            false,
            EditInput {
                delete: true,
                ..Default::default()
            },
        );
        assert_eq!(v, "[\"fusion_forge\", 1]]");
        frame(
            &mut ui,
            &mut v,
            (20.0, 20.0),
            false,
            EditInput {
                end: true,
                ..Default::default()
            },
        );
        frame(
            &mut ui,
            &mut v,
            (20.0, 20.0),
            false,
            EditInput {
                backspace: true,
                ..Default::default()
            },
        );
        assert_eq!(v, "[\"fusion_forge\", 1]");
        let r = frame(
            &mut ui,
            &mut v,
            (20.0, 20.0),
            false,
            EditInput {
                enter: true,
                ..Default::default()
            },
        );
        assert!(r.submitted);
    }

    #[test]
    fn blur_submits_only_when_changed() {
        let mut ui = UI::new();
        let mut v = String::from("abc");
        frame(&mut ui, &mut v, (20.0, 20.0), true, EditInput::default());
        frame(&mut ui, &mut v, (20.0, 20.0), false, EditInput::default());
        assert!(!frame(&mut ui, &mut v, (500.0, 500.0), true, EditInput::default()).submitted);
        frame(&mut ui, &mut v, (20.0, 20.0), true, EditInput::default());
        frame(
            &mut ui,
            &mut v,
            (20.0, 20.0),
            false,
            EditInput {
                typed: "d".into(),
                ..Default::default()
            },
        );
        assert!(frame(&mut ui, &mut v, (500.0, 500.0), true, EditInput::default()).submitted);
    }
}

#[cfg(test)]
mod scope_tests {
    use super::*;

    #[test]
    fn a_press_belongs_to_the_widget_it_started_on() {
        let mut ui = UI::new();
        let a = Rect::new(0.0, 0.0, 100.0, 40.0);
        let b = Rect::new(0.0, 60.0, 100.0, 40.0);
        let mut frame = |pos: (f32, f32), pressed: bool, held: bool, released: bool| {
            let pointer = Pointer {
                pos,
                pressed,
                held,
                released,
                ..Default::default()
            };
            ui.begin(800.0, 600.0, 0.016, pointer);
            let ra = ui.interact_id(a, "a");
            let rb = ui.interact_id(b, "b");
            ui.finish();
            (ra, rb)
        };
        frame((50.0, 20.0), true, true, false);
        let (ra, rb) = frame((50.0, 80.0), false, true, false);
        assert!(ra.held && !rb.pressed);
        let (ra, rb) = frame((50.0, 80.0), false, false, true);
        assert!(!rb.clicked && !ra.clicked);
        frame((50.0, 80.0), true, true, false);
        let (_, rb) = frame((50.0, 80.0), false, false, true);
        assert!(rb.clicked);
    }

    #[test]
    fn a_hold_only_counts_when_it_started_inside() {
        let mut ui = UI::new();
        let r = Rect::new(0.0, 0.0, 100.0, 40.0);
        let mut frame = |pos: (f32, f32), pressed: bool| {
            let pointer = Pointer {
                pos,
                pressed,
                held: true,
                ..Default::default()
            };
            ui.begin(800.0, 600.0, 0.5, pointer);
            let out = ui.hold_progress("h", r, 1.0);
            ui.finish();
            out
        };
        frame((300.0, 300.0), true);
        assert_eq!(frame((50.0, 20.0), false).0, 0.0);
        assert_eq!(frame((50.0, 20.0), false).0, 0.0);
    }

    #[test]
    fn widget_state_resets_after_a_frame_without_it() {
        let mut ui = UI::new();
        let idle = Pointer::default();
        ui.begin(800.0, 600.0, 0.016, idle);
        *ui.state_mut::<u32>("menu") = 7;
        ui.finish();
        ui.begin(800.0, 600.0, 0.016, idle);
        assert_eq!(*ui.state_mut::<u32>("menu"), 7);
        ui.finish();
        ui.begin(800.0, 600.0, 0.016, idle);
        ui.finish();
        ui.begin(800.0, 600.0, 0.016, idle);
        assert_eq!(*ui.state_mut::<u32>("menu"), 0);
        ui.finish();
    }

    #[test]
    fn only_pixel_perfect_games_snap_sprites_to_whole_scales() {
        let sprite = SpriteDraw::image(1, [0.0, 0.0], [1.0, 1.0], [16, 16]);
        let rect = Rect::new(0.0, 0.0, 50.0, 50.0);
        let mut ui = UI::new();
        assert_eq!(ui.fit(sprite, rect).w, 50.0);
        ui.pixel_perfect = true;
        assert_eq!(ui.fit(sprite, rect).w, 48.0);
    }

    fn ids(ui: &mut UI, keys: &[u32]) -> Vec<u64> {
        ui.begin(100.0, 100.0, 0.016, Pointer::default());
        keys.iter()
            .map(|k| ui.scope(k, |ui| ui.widget_id("Buy")))
            .collect()
    }

    #[test]
    fn scoped_widgets_keep_their_id_when_a_neighbour_leaves() {
        let mut ui = UI::new();
        let all = ids(&mut ui, &[1, 2, 3]);
        let rest = ids(&mut ui, &[2, 3]);
        assert_eq!(rest, all[1..]);
    }

    #[test]
    fn scopes_nest_and_restore() {
        let mut ui = UI::new();
        ui.begin(100.0, 100.0, 0.016, Pointer::default());
        let plain = ui.widget_id("a");
        let inner = ui.scope(1, |ui| ui.scope(2, |ui| ui.widget_id("a")));
        let other = ui.scope(2, |ui| ui.widget_id("a"));
        assert_ne!(plain, inner);
        assert_ne!(inner, other);
        ui.begin(100.0, 100.0, 0.016, Pointer::default());
        assert_eq!(ui.widget_id("a"), plain);
    }
}

#[cfg(test)]
mod nav_tests {
    use super::*;
    use crate::ui::focus::Navigable;

    fn begin(ui: &mut UI, at: (f32, f32), nav: NavInput) {
        ui.begin(
            800.0,
            600.0,
            0.016,
            Pointer {
                pos: at,
                ..Default::default()
            },
        );
        ui.set_nav(nav);
    }

    fn down() -> NavInput {
        NavInput {
            down: true,
            ..Default::default()
        }
    }

    fn confirm() -> NavInput {
        NavInput {
            confirm: true,
            ..Default::default()
        }
    }

    fn row(ui: &mut UI, n: usize) -> Response {
        let r = Rect::new(10.0, 10.0 + n as f32 * 50.0, 200.0, 40.0);
        ui.add(Button::new(r, "row").id(("row", n)))
    }

    fn rows(ui: &mut UI, count: usize) -> Vec<Response> {
        let out = (0..count).map(|n| row(ui, n)).collect();
        ui.finish();
        out
    }

    fn focused_row(ui: &UI) -> Option<usize> {
        (0..8).find(|n| ui.nav_focused_id() == Some(key_hash(("row", *n))))
    }

    #[test]
    fn arrows_walk_a_column_and_focus_reads_as_hover() {
        let mut ui = UI::new();
        let far = (700.0, 500.0);
        begin(&mut ui, far, NavInput::default());
        rows(&mut ui, 3);
        assert_eq!(focused_row(&ui), None);
        begin(&mut ui, far, down());
        rows(&mut ui, 3);
        assert_eq!(focused_row(&ui), Some(0));
        begin(&mut ui, far, down());
        rows(&mut ui, 3);
        assert_eq!(focused_row(&ui), Some(1));
        begin(&mut ui, far, NavInput::default());
        let out = rows(&mut ui, 3);
        assert!(out[1].hovered() && !out[0].hovered());
    }

    #[test]
    fn confirm_clicks_the_focused_button_only() {
        let mut ui = UI::new();
        let far = (700.0, 500.0);
        begin(&mut ui, far, down());
        rows(&mut ui, 2);
        begin(&mut ui, far, confirm());
        let out = rows(&mut ui, 2);
        assert!(out[0].clicked() && !out[1].clicked());
    }

    #[test]
    fn focus_drops_when_the_widget_disappears() {
        let mut ui = UI::new();
        let far = (700.0, 500.0);
        begin(&mut ui, far, down());
        rows(&mut ui, 1);
        begin(&mut ui, far, NavInput::default());
        ui.finish();
        assert_eq!(ui.nav_focused_id(), None);
    }

    #[test]
    fn moving_the_pointer_moves_focus_and_a_still_pointer_lets_keys_win() {
        let mut ui = UI::new();
        begin(&mut ui, (50.0, 75.0), NavInput::default());
        rows(&mut ui, 3);
        assert_eq!(focused_row(&ui), Some(1));
        begin(&mut ui, (50.0, 75.0), down());
        rows(&mut ui, 3);
        assert_eq!(focused_row(&ui), Some(2));
        begin(&mut ui, (50.0, 75.0), NavInput::default());
        let out = rows(&mut ui, 3);
        assert!(out[2].hovered() && !out[1].hovered());
        begin(&mut ui, (50.0, 25.0), NavInput::default());
        let out = rows(&mut ui, 3);
        assert_eq!(focused_row(&ui), Some(0));
        assert!(out[0].hovered() && !out[2].hovered());
    }

    #[test]
    fn a_full_screen_blocker_scopes_navigation_to_its_layer() {
        let mut ui = UI::new();
        let far = (700.0, 500.0);
        let modal = |ui: &mut UI, nav: NavInput| {
            begin(ui, far, nav);
            let under = row(ui, 0);
            ui.block_pointer(Rect::new(0.0, 0.0, 800.0, 600.0).with_z(10.0));
            let r = Rect::new(300.0, 300.0, 100.0, 40.0).with_z(11.0);
            let over = ui.add(Button::new(r, "ok").id("over"));
            ui.finish();
            (under, over)
        };
        modal(&mut ui, down());
        assert_eq!(ui.nav_focused_id(), Some(key_hash("over")));
        modal(&mut ui, NavInput::default());
        ui.nav_focus(("row", 0));
        let (under, _) = modal(&mut ui, confirm());
        assert!(!under.clicked());
        assert_eq!(ui.nav_focused_id(), Some(key_hash("over")));
    }

    #[test]
    fn start_focus_and_can_focus_pick_where_a_screen_opens() {
        let mut ui = UI::new();
        let far = (700.0, 500.0);
        let screen = |ui: &mut UI, nav: NavInput| {
            begin(ui, far, nav);
            for n in 0..3 {
                let r = Rect::new(10.0, 10.0 + n as f32 * 50.0, 200.0, 40.0);
                ui.add(
                    Button::new(r, "row")
                        .id(("row", n))
                        .can_focus(n != 0)
                        .start_focus(n == 2),
                );
            }
            ui.finish();
        };
        screen(&mut ui, down());
        assert_eq!(focused_row(&ui), Some(2));
        screen(
            &mut ui,
            NavInput {
                up: true,
                ..Default::default()
            },
        );
        assert_eq!(focused_row(&ui), Some(1));
        screen(
            &mut ui,
            NavInput {
                up: true,
                ..Default::default()
            },
        );
        assert_eq!(focused_row(&ui), Some(1));
    }

    #[test]
    fn nav_order_puts_a_widget_last_for_tab() {
        let mut ui = UI::new();
        let far = (700.0, 500.0);
        let tab = NavInput {
            next: true,
            ..Default::default()
        };
        let screen = |ui: &mut UI, nav: NavInput| {
            begin(ui, far, nav);
            for n in 0..3 {
                let r = Rect::new(10.0, 10.0 + n as f32 * 50.0, 200.0, 40.0);
                let order = if n == 0 { 1 } else { 0 };
                ui.add(Button::new(r, "row").id(("row", n)).nav_order(order));
            }
            ui.finish();
        };
        screen(&mut ui, tab);
        assert_eq!(focused_row(&ui), Some(1));
        screen(&mut ui, tab);
        assert_eq!(focused_row(&ui), Some(2));
        screen(&mut ui, tab);
        assert_eq!(focused_row(&ui), Some(0));
    }

    #[test]
    fn focus_first_only_applies_after_keys() {
        let mut ui = UI::new();
        begin(&mut ui, (50.0, 75.0), NavInput::default());
        rows(&mut ui, 3);
        begin(&mut ui, (50.0, 75.0), NavInput::default());
        ui.focus_first();
        rows(&mut ui, 3);
        assert_eq!(focused_row(&ui), Some(1));
        begin(&mut ui, (50.0, 75.0), down());
        rows(&mut ui, 3);
        begin(&mut ui, (50.0, 75.0), NavInput::default());
        ui.focus_first();
        rows(&mut ui, 3);
        assert_eq!(focused_row(&ui), Some(0));
    }

    #[test]
    fn confirm_enters_a_text_field_and_typing_stays_inside() {
        let mut ui = UI::new();
        let mut value = String::from("ab");
        let far = (700.0, 500.0);
        let field = |ui: &mut UI, value: &mut String, nav: NavInput, edit: EditInput| {
            begin(ui, far, nav);
            ui.set_edit(edit);
            let r = Rect::new(10.0, 10.0, 200.0, 30.0);
            let out = ui.text_field("f", r, value);
            ui.finish();
            out
        };
        field(&mut ui, &mut value, down(), EditInput::default());
        let enter = EditInput {
            enter: true,
            ..Default::default()
        };
        assert!(!field(&mut ui, &mut value, confirm(), enter.clone()).submitted);
        assert!(ui.has_focus());
        let typed = EditInput {
            typed: " c".into(),
            down: true,
            ..Default::default()
        };
        field(&mut ui, &mut value, down(), typed);
        assert_eq!(value, "ab c");
        assert!(field(&mut ui, &mut value, NavInput::default(), enter).submitted);
        assert!(!ui.has_focus());
    }

    fn focus_then<R>(ui: &mut UI, nav: NavInput, mut draw: impl FnMut(&mut UI) -> R) -> R {
        let far = (790.0, 590.0);
        begin(ui, far, down());
        draw(ui);
        ui.finish();
        begin(ui, far, nav);
        let out = draw(ui);
        ui.finish();
        out
    }

    #[test]
    fn focused_slider_and_stepper_step_with_left_and_right() {
        use crate::ui::widget::{Slider, Stepper};
        let mut ui = UI::new();
        let mut v = 0.5;
        let right = NavInput {
            right: true,
            ..Default::default()
        };
        let r = Rect::new(10.0, 10.0, 200.0, 30.0);
        focus_then(&mut ui, right, |ui| {
            ui.add(Slider::new(&mut v, r, "s").step(0.1)).changed()
        });
        assert!((v - 0.6).abs() < 1e-4);
        let mut ui = UI::new();
        let mut w = 0.5;
        let left = NavInput {
            left: true,
            ..Default::default()
        };
        focus_then(&mut ui, left, |ui| {
            ui.add(Stepper::new(&mut w, 10, r).id("st")).changed()
        });
        assert!((w - 0.4).abs() < 1e-4);
    }

    #[test]
    fn confirm_toggles_checkbox_switch_and_picks_a_radio_row() {
        use crate::ui::widget::{Checkbox, RadioGroup, Switch};
        let mut ui = UI::new();
        let mut on = false;
        focus_then(&mut ui, confirm(), |ui| {
            ui.add(Checkbox::new(&mut on, "c").at(10.0, 10.0))
        });
        assert!(on);
        let mut ui = UI::new();
        let mut lit = false;
        focus_then(&mut ui, confirm(), |ui| {
            ui.add(Switch::new(&mut lit, "s").at(10.0, 10.0))
        });
        assert!(lit);
        let mut ui = UI::new();
        let mut pick = 1;
        let area = Rect::new(10.0, 10.0, 200.0, 30.0);
        let opts = ["a", "b", "c"];
        focus_then(&mut ui, confirm(), |ui| {
            ui.add(RadioGroup::new(area, &opts, &mut pick, "r"))
        });
        assert_eq!(pick, 0);
    }

    #[test]
    fn focused_tabs_move_the_selection_with_arrows() {
        use crate::ui::widget::Tabs;
        let mut ui = UI::new();
        let labels = ["a", "b", "c"];
        let bar = Rect::new(10.0, 10.0, 300.0, 30.0);
        let right = NavInput {
            right: true,
            ..Default::default()
        };
        let picked = focus_then(&mut ui, right, |ui| {
            ui.add(Tabs::new(bar, &labels).width(100.0).selected(1).id("t"))
        });
        assert_eq!(picked, Some(2));
    }
}

#[cfg(test)]
mod smooth_tests {
    use super::*;
    use crate::input::Pointer;

    #[test]
    fn smooth_strokes_cover_their_ends_and_skip_nothing_to_draw() {
        let mut ui = UI::new();
        ui.begin(800.0, 600.0, 0.016, Pointer::default());
        let before = ui.draws.len();
        ui.line_smooth((10.0, 20.0), (10.0, 60.0), Color::WHITE, 4.0);
        ui.arc((100.0, 100.0), 30.0, (0.0, 1.0), Color::WHITE, 6.0);
        ui.ring((100.0, 100.0), 30.0, Color::WHITE, 0.0);
        let drawn = &ui.draws[before..];
        assert_eq!(drawn.len(), 2);
        assert!(drawn[0].min[1] <= 18.0 && drawn[0].max[1] >= 62.0);
        assert!(drawn[0].max[0] - drawn[0].min[0] < 7.0);
        let round = drawn[1].round.unwrap();
        assert_eq!((round.arc, round.rotation), (Some(0.5), 0.5));
        assert_eq!((round.half, round.border), ([33.0; 2], 6.0));
    }

    #[test]
    fn lettering_leans_over_its_baseline_and_spreads_around_it() {
        let mut ui = UI::new();
        let look = Lettering {
            font: font::Font::Bold,
            px: 40.0,
            color: Color::WHITE,
            slant: 0.2,
            turn: 0.0,
            spread: 0.0,
        };
        let before = ui.draws.len();
        let wide = ui.lettering((50.0, 100.0), "8", look);
        assert_eq!(wide, ui.text_width_font(font::Font::Bold, 40.0, "8"));
        assert_eq!(ui.draws.len(), before + 1);
        let quad = ui.draws[before].quad.unwrap();
        let lean = (quad[2][1] - quad[0][1]) * 0.2;
        assert!((quad[0][0] - quad[2][0] - lean).abs() < 0.001);
        ui.lettering(
            (50.0, 100.0),
            "8",
            Lettering {
                spread: 4.0,
                ..look
            },
        );
        let around = &ui.draws[before + 1..];
        let top = around.iter().map(|d| d.min[1]).fold(f32::MAX, f32::min);
        assert!((quad[0][1] - top - 4.0).abs() < 0.001);
        let turn = std::f32::consts::FRAC_PI_2;
        let first = ui.draws.len();
        ui.lettering((50.0, 100.0), "8", Lettering { turn, ..look });
        let turned = ui.draws[first].quad.unwrap();
        for (flat, turned) in quad.iter().zip(turned) {
            let (right, down) = (flat[0] - 50.0, flat[1] - 100.0);
            assert!((turned[0] - 50.0 + down).abs() < 0.001);
            assert!((turned[1] - 100.0 - right).abs() < 0.001);
        }
    }
}
