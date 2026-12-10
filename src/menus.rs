use crate::audio::Volume;
use crate::color::Color;
use crate::ecs::prelude::*;
use crate::input::{Binding, Input, InputWorld};
use crate::localization::Localization;
use crate::settings::{MOUSE_SENSITIVITY_MAX, MOUSE_SENSITIVITY_MIN};
use crate::sprites::Sprites;
use crate::ui::{
    Button, ButtonGroup, Checkbox, DropState, Dropdown, Icon, IconButton, NavOpts, Navigable, Rect,
    Slider, Styled, Tabs, Text, UI, Z_TOOLTIP,
};

const BUTTON_W: f32 = 300.0;
const BUTTON_H: f32 = 50.0;
const ROW_H: f32 = 40.0;
const TOGGLE_H: f32 = 40.0;
const SLIDER_H: f32 = 90.0;
const VOLUME_STEP: f32 = 0.01;
const VOLUME_COARSE: f32 = 0.05;
const SENSITIVITY_STEP: f32 = 0.1;
const SENSITIVITY_COARSE: f32 = 0.5;
const CHECKBOX_GAP: f32 = 16.0;
const MENU_W: f32 = 460.0;

pub const FPS_LIMITS: [Option<u32>; 6] =
    [Some(30), Some(60), Some(120), Some(144), Some(240), None];

#[derive(Clone, Copy, PartialEq, Default)]
enum Page {
    #[default]
    Main,
    Settings,
    Controls,
}

#[derive(Clone, Debug)]
pub struct MenuStyle {
    pub z: f32,
    pub card: Color,
    pub border: Color,
    pub title: Color,
}

impl Default for MenuStyle {
    fn default() -> Self {
        MenuStyle {
            z: Z_TOOLTIP + 1.0,
            card: Color::GRAY_900,
            border: Color::GRAY_500,
            title: Color::AMBER_200,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct MenuToggle {
    pub label: String,
    pub on: bool,
}

#[derive(Resource, Default)]
pub struct GameMenu {
    pub style: MenuStyle,
    pub bindings_key: String,
    pub settings_key: String,
    pub toggles: Vec<MenuToggle>,
    pub extras: Vec<String>,
    pub vsync: Option<bool>,
    pub mouse_sensitivity: Option<f32>,
    pub fps_limit: Option<Option<u32>>,
    open: bool,
    standalone: bool,
    page: Page,
    capturing: Option<String>,
    toggled: bool,
}

#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct MenuOutcome {
    pub settings_changed: bool,
    pub fullscreen_toggled: bool,
    pub toggles_changed: bool,
    pub vsync_toggled: bool,
    pub sensitivity_changed: bool,
    pub fps_limit_changed: bool,
    pub quit: bool,
    pub extra: Option<usize>,
}

impl GameMenu {
    pub fn new(bindings_key: &str, settings_key: &str, style: MenuStyle) -> Self {
        GameMenu {
            style,
            bindings_key: bindings_key.to_string(),
            settings_key: settings_key.to_string(),
            ..Default::default()
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn close(&mut self) {
        self.open = false;
        self.standalone = false;
        self.capturing = None;
    }

    pub fn open_settings(&mut self) {
        self.open = true;
        self.standalone = true;
        self.page = Page::Settings;
    }

    pub fn toggle(&mut self) {
        self.toggled = true;
        self.step_back();
    }

    fn step_back(&mut self) {
        if self.capturing.take().is_some() {
            return;
        }
        match (self.open, self.page) {
            (false, _) => {
                self.open = true;
                self.page = Page::Main;
            }
            (true, Page::Main) => self.open = false,
            (true, _) if self.standalone => self.close(),
            (true, _) => self.page = Page::Main,
        }
    }
}

pub fn install_locale(loc: &mut Localization) {
    if let Err(e) = loc.load_str("en-US", include_str!("../assets/locale/en.toml")) {
        log::error!("menus locale: {e}");
    }
}

fn draw_flag(ui: &mut UI, area: Rect, locale: &str) {
    let name = format!("flag-{locale}");
    ui.sprite(area, name.as_str(), Color::WHITE);
}

pub fn language_tabs(world: &mut World, ui: &mut UI, rect: Rect, width: f32) -> bool {
    let Ok(loc) = world.resource_mut::<Localization>() else {
        return false;
    };
    let locales: Vec<String> = loc.locales().iter().map(|l| l.to_string()).collect();
    let names: Vec<String> = locales.iter().map(|l| loc.language_name(l)).collect();
    let labels: Vec<&str> = names.iter().map(String::as_str).collect();
    let current = locales.iter().position(|l| l == loc.locale()).unwrap_or(0);
    let flag = |ui: &mut UI, area: Rect, index: usize| draw_flag(ui, area, &locales[index]);
    let tabs = Tabs::new(rect, &labels)
        .width(width)
        .selected(current)
        .leading(&flag)
        .id("language");
    let Some(pick) = ui.add(tabs) else {
        return false;
    };
    loc.set_locale(&locales[pick]);
    true
}

pub fn language_button(world: &mut World, ui: &mut UI, rect: Rect, locale: &str) -> bool {
    let flag = world
        .resource::<Sprites>()
        .ok()
        .and_then(|s| s.find(format!("flag-{locale}").as_str()));
    let Ok(loc) = world.resource_mut::<Localization>() else {
        return false;
    };
    let id = ("language-button", locale);
    let clicked = match flag {
        Some(sprite) => ui
            .add(IconButton::new(rect, Icon::Sprite(sprite), id))
            .clicked(),
        None => ui.add(Button::new(rect, locale).id(id).z(rect.z)).clicked(),
    };
    if clicked {
        loc.set_locale(locale);
    }
    clicked
}

pub fn language_dropdown(
    world: &mut World,
    ui: &mut UI,
    rect: Rect,
    state: &mut DropState,
) -> bool {
    let Ok(loc) = world.resource_mut::<Localization>() else {
        return false;
    };
    let locales: Vec<String> = loc.locales().iter().map(|l| l.to_string()).collect();
    let names: Vec<String> = locales.iter().map(|l| loc.language_name(l)).collect();
    let labels: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut selected = loc.language_name(loc.locale());
    let flag = |ui: &mut UI, area: Rect, name: &str| {
        if let Some(i) = names.iter().position(|n| n == name) {
            draw_flag(ui, area, &locales[i]);
        }
    };
    let dropdown = Dropdown::new(rect, &labels, &mut selected, state, "language-dropdown");
    let changed = ui.add(dropdown.leading(&flag));
    if let Some(i) = names
        .iter()
        .position(|n| *n == selected)
        .filter(|_| changed)
    {
        loc.set_locale(&locales[i]);
    }
    changed
}

pub fn binding_label(binding: Binding) -> String {
    match binding {
        Binding::Key(k) => {
            let name = format!("{k:?}");
            name.strip_prefix("Key").unwrap_or(&name).to_string()
        }
        Binding::Mouse(b) => format!("Mouse {b:?}"),
        Binding::Pad(b) => format!("Pad {b:?}"),
        Binding::PadAxis(a, d) => format!("Pad {a:?} {d:?}"),
    }
}

pub fn fps_limit_index(limit: Option<u32>) -> usize {
    let last = FPS_LIMITS.len() - 1;
    limit.map_or(last, |fps| {
        FPS_LIMITS
            .iter()
            .position(|c| c.is_some_and(|c| c >= fps))
            .unwrap_or(last)
    })
}

fn slider_row(
    ui: &mut UI,
    card: Rect,
    y: f32,
    (name, value_text): (&str, &str),
    value: &mut f32,
    (id, nav): ((&str, usize), NavOpts),
    ((min, max), step, coarse): ((f32, f32), f32, f32),
) -> bool {
    let (t, z) = (ui.theme, card.z + 0.01);
    ui.label(card.x + 40.0, y, name, t.label, 18.0, z);
    let tw = ui.text_width(18.0, value_text);
    ui.label(card.x + card.w - 40.0 - tw, y, value_text, t.value, 18.0, z);
    let row = Rect::new(card.x + 40.0, y + 32.0, card.w - 80.0, 40.0).with_z(z);
    let slider = Slider::new(value, row, id)
        .range(min, max)
        .step(step)
        .keys(step, coarse)
        .nav(nav);
    ui.add(slider).changed()
}

fn menu_button(ui: &mut UI, r: Rect, label: &str, id: &str, nav: NavOpts) -> bool {
    let b = Button::new(r, label).id((id, label)).z(r.z).nav(nav);
    ui.add(b).clicked()
}

fn last() -> NavOpts {
    NavOpts::default().nav_order(1)
}

fn first() -> NavOpts {
    NavOpts::default().start_focus(true)
}

fn tr(world: &World, key: &str) -> String {
    world
        .resource::<Localization>()
        .map_or_else(|_| key.to_string(), |l| l.t(key))
}

fn action_label(world: &World, name: &str) -> String {
    let key = format!("action.{name}");
    world
        .resource::<Localization>()
        .ok()
        .filter(|l| l.has(&key))
        .map_or_else(|| name.to_string(), |l| l.t(&key))
}

pub fn draw(
    world: &mut World,
    ui: &mut UI,
    volume: &mut Volume,
    fullscreen: &mut bool,
) -> MenuOutcome {
    let mut out = MenuOutcome::default();
    let Ok(menu) = world.resource::<GameMenu>() else {
        return out;
    };
    if !menu.open {
        return out;
    }
    let capturing = menu.capturing.is_some();
    let back = ui.nav().back && !menu.toggled && !capturing;
    if capturing {
        ui.freeze_nav();
    }
    let (page, style) = (menu.page, menu.style.clone());
    let extras = menu.extras.clone();
    let mut toggles = menu.toggles.clone();
    let mut vsync = menu.vsync;
    let mut sensitivity = menu.mouse_sensitivity;
    let mut fps_limit = menu.fps_limit.filter(|_| cfg!(not(target_arch = "wasm32")));
    let z = style.z;
    let names: Vec<String> = world.input().actions.names().map(str::to_string).collect();
    let fullscreen_label = tr(world, "menus.fullscreen");
    let vsync_label = tr(world, "menus.vsync");
    let check_size = ui.theme.font_size * 0.95;
    let widths = |labels: &mut dyn Iterator<Item = &String>, side: usize| {
        labels
            .enumerate()
            .filter(|(i, _)| i % 2 == side)
            .map(|(_, label)| ui.text_width(check_size, label) + 34.0)
            .fold(0.0, f32::max)
    };
    let side = |side: usize| {
        let display = [Some(&fullscreen_label), vsync.map(|_| &vsync_label)];
        let display = widths(&mut display.into_iter().flatten(), side);
        display.max(widths(&mut toggles.iter().map(|t| &t.label), side))
    };
    let column = (side(0) + CHECKBOX_GAP).max((MENU_W - 80.0) / 2.0);
    let settings_w = MENU_W.max(80.0 + column + side(1));
    let display = 1 + usize::from(vsync.is_some());
    let rows = |n: usize| n.div_ceil(2) as f32 * TOGGLE_H;
    let (w, h) = match page {
        Page::Main => (MENU_W, 396.0 + menu.extras.len() as f32 * 66.0),
        Page::Settings => (
            settings_w,
            410.0 - TOGGLE_H
                + rows(display)
                + rows(toggles.len())
                + f32::from(u8::from(fps_limit.is_some())) * SLIDER_H
                + f32::from(u8::from(sensitivity.is_some())) * SLIDER_H,
        ),
        Page::Controls => (520.0, 230.0 + names.len() as f32 * ROW_H),
    };

    let full = Rect::new(0.0, 0.0, ui.width, ui.height).with_z(z);
    ui.block_pointer(full);
    ui.fill(full, Color::BLACK.with_alpha(0.6));
    let card = Rect::new((ui.width - w) / 2.0, (ui.height - h) / 2.0, w, h).with_z(z + 0.01);
    ui.fill(
        card.with_padding(-3.0).inner().with_z(z + 0.009),
        style.border,
    );
    ui.fill(card, style.card);
    let title = tr(
        world,
        match page {
            Page::Main => "menus.pause",
            Page::Settings => "menus.settings",
            Page::Controls => "menus.controls",
        },
    );
    ui.add(
        Text::centered(Rect::new(card.x, card.y + 22.0, card.w, 32.0), &title)
            .fg(style.title)
            .font_size(28.0)
            .z(z + 0.02),
    );

    let bx = card.x + (card.w - BUTTON_W) / 2.0;
    let slot = |y: f32| Rect::new(bx, y, BUTTON_W, BUTTON_H).with_z(z + 0.02);
    let mut next = None;
    let mut close = false;
    match page {
        Page::Main => {
            let mut y = card.y + 84.0;
            let resume = tr(world, "menus.resume");
            if menu_button(ui, slot(y), &resume, "menu-resume", first()) {
                close = true;
            }
            y += 66.0;
            let settings = tr(world, "menus.settings");
            if menu_button(ui, slot(y), &settings, "menu-settings", NavOpts::default()) {
                next = Some(Page::Settings);
            }
            y += 66.0;
            let controls = tr(world, "menus.controls");
            if menu_button(ui, slot(y), &controls, "menu-controls", NavOpts::default()) {
                next = Some(Page::Controls);
            }
            for (i, key) in extras.iter().enumerate() {
                y += 66.0;
                let id = format!("menu-extra-{i}");
                if menu_button(ui, slot(y), &tr(world, key), &id, NavOpts::default()) {
                    out.extra = Some(i);
                }
            }
            y += 66.0;
            if cfg!(not(target_arch = "wasm32"))
                && menu_button(ui, slot(y), &tr(world, "menus.quit"), "menu-quit", last())
            {
                out.quit = true;
            }
        }
        Page::Settings => {
            let labels = [tr(world, "menus.sfx"), tr(world, "menus.bgm")];
            for (k, name) in labels.iter().enumerate() {
                let y = card.y + 90.0 + k as f32 * SLIDER_H;
                let value = if k == 0 {
                    &mut volume.sfx
                } else {
                    &mut volume.bgm
                };
                let pct = format!("{:.0}%", *value * 100.0);
                let nav = if k == 0 { first() } else { NavOpts::default() };
                let steps = ((0.0, 1.0), VOLUME_STEP, VOLUME_COARSE);
                let id = (("menu-volume", k), nav);
                out.settings_changed |= slider_row(ui, card, y, (name, &pct), value, id, steps);
            }
            let mut y = card.y + 272.0;
            if let Some(s) = sensitivity.as_mut() {
                let name = tr(world, "menus.mouse_sensitivity");
                let shown = format!("{s:.1}x");
                let mut value = *s;
                let row = card.y + 90.0 + 2.0 * SLIDER_H;
                if slider_row(
                    ui,
                    card,
                    row,
                    (&name, &shown),
                    &mut value,
                    (("menu-sensitivity", 0), NavOpts::default()),
                    (
                        (MOUSE_SENSITIVITY_MIN, MOUSE_SENSITIVITY_MAX),
                        SENSITIVITY_STEP,
                        SENSITIVITY_COARSE,
                    ),
                ) {
                    *s = value;
                    out.sensitivity_changed = true;
                }
                y += SLIDER_H;
            }
            let cell = |i: usize| {
                let x = card.x + 40.0 + (i % 2) as f32 * column;
                (x, (i / 2) as f32 * TOGGLE_H)
            };
            out.fullscreen_toggled = ui
                .add(
                    Checkbox::new(fullscreen, &fullscreen_label)
                        .at(card.x + 40.0, y)
                        .z(z + 0.02),
                )
                .changed();
            if let Some(on) = vsync.as_mut() {
                let (x, dy) = cell(1);
                out.vsync_toggled = ui
                    .add(Checkbox::new(on, &vsync_label).at(x, y + dy).z(z + 0.02))
                    .changed();
            }
            y += rows(display);
            if let Some(limit) = fps_limit.as_mut() {
                let name = tr(world, "menus.fps_limit");
                let unlimited = tr(world, "menus.unlimited");
                let choices: Vec<String> = FPS_LIMITS
                    .iter()
                    .map(|c| c.map_or_else(|| unlimited.clone(), |f| f.to_string()))
                    .collect();
                let options: Vec<&str> = choices.iter().map(String::as_str).collect();
                let mut index = fps_limit_index(*limit);
                let (t, row_z) = (ui.theme, z + 0.02);
                ui.label(card.x + 40.0, y, &name, t.label, 18.0, row_z);
                let row = Rect::new(card.x + 40.0, y + 32.0, card.w - 80.0, 40.0).with_z(row_z);
                if ui.add(ButtonGroup::new(
                    row,
                    &options,
                    &mut index,
                    "menu-fps-limit",
                )) {
                    *limit = FPS_LIMITS[index];
                    out.fps_limit_changed = true;
                }
                y += SLIDER_H;
            }
            for (i, toggle) in toggles.iter_mut().enumerate() {
                let (x, dy) = cell(i);
                out.toggles_changed |= ui
                    .add(
                        Checkbox::new(&mut toggle.on, &toggle.label)
                            .at(x, y + dy)
                            .z(z + 0.02),
                    )
                    .changed();
            }
            let back = tr(world, "menus.back");
            if menu_button(ui, slot(card.y + card.h - 74.0), &back, "menu-back", last()) {
                next = Some(Page::Main);
            }
        }
        Page::Controls => controls(world, ui, card, &names, z, &mut next),
    }

    if let Ok(m) = world.resource_mut::<GameMenu>() {
        m.toggled = false;
        if out.toggles_changed {
            m.toggles = toggles;
        }
        if out.vsync_toggled {
            m.vsync = vsync;
        }
        if out.sensitivity_changed {
            m.mouse_sensitivity = sensitivity;
        }
        if out.fps_limit_changed {
            m.fps_limit = fps_limit;
        }
        if let Some(p) = next {
            if m.standalone && p == Page::Main {
                m.close();
            } else {
                m.page = p;
                m.capturing = None;
            }
        }
        if close {
            m.close();
        } else if back && next.is_none() {
            m.step_back();
        }
    }
    out
}

fn controls(
    world: &mut World,
    ui: &mut UI,
    card: Rect,
    names: &[String],
    z: f32,
    next: &mut Option<Page>,
) {
    capture(world);
    let t = ui.theme;
    let capturing = world
        .resource::<GameMenu>()
        .ok()
        .and_then(|m| m.capturing.clone());
    let waiting = tr(world, "menus.press_key");
    let mut clicked = None;
    for (i, name) in names.iter().enumerate() {
        let y = card.y + 76.0 + i as f32 * ROW_H;
        let label = action_label(world, name);
        ui.label(card.x + 40.0, y + 8.0, &label, t.label, 18.0, z + 0.02);
        let bound = world
            .input()
            .actions
            .bindings(name)
            .iter()
            .map(|b| crate::input::binding_name(*b, world.resource::<Localization>().ok()))
            .collect::<Vec<_>>()
            .join(" / ");
        let text = if capturing.as_deref() == Some(name) {
            &waiting
        } else {
            &bound
        };
        let r = Rect::new(card.x + card.w - 260.0, y, 220.0, ROW_H - 6.0).with_z(z + 0.02);
        let locked = world.input().actions.is_locked(name);
        let nav = if i == 0 { first() } else { NavOpts::default() }.can_focus(!locked);
        if menu_button(ui, r, text, &format!("menu-bind-{i}"), nav) && !locked {
            clicked = Some(name.clone());
        }
    }
    let foot = card.y + card.h - 136.0;
    let bx = card.x + (card.w - BUTTON_W) / 2.0;
    let reset = tr(world, "menus.reset");
    let reset_rect = Rect::new(bx, foot, BUTTON_W, BUTTON_H).with_z(z + 0.02);
    if menu_button(ui, reset_rect, &reset, "menu-reset", NavOpts::default()) {
        world.input_mut().actions.reset_unlocked();
        persist(world);
    }
    let back = tr(world, "menus.back");
    let back_rect = Rect::new(bx, foot + 66.0, BUTTON_W, BUTTON_H).with_z(z + 0.02);
    if menu_button(ui, back_rect, &back, "menu-back", last()) {
        *next = Some(Page::Main);
    }
    if let (Some(name), Ok(m)) = (clicked, world.resource_mut::<GameMenu>()) {
        m.capturing = Some(name);
    }
}

fn capture(world: &mut World) {
    let Some(name) = world
        .resource::<GameMenu>()
        .ok()
        .and_then(|m| m.capturing.clone())
    else {
        return;
    };
    let Some(binding) = world
        .resource::<Input>()
        .ok()
        .and_then(Input::capture_binding)
    else {
        return;
    };
    let cancel = world.input().actions.nav.back.contains(&binding);
    if !cancel && let Err(e) = world.input_mut().actions.try_rebind(&name, &[binding]) {
        log::warn!("bindings: {name} {e:?}");
    }
    if let Ok(m) = world.resource_mut::<GameMenu>() {
        m.capturing = None;
    }
    persist(world);
}

fn persist(world: &World) {
    let Ok(m) = world.resource::<GameMenu>() else {
        return;
    };
    if !m.bindings_key.is_empty()
        && let Err(e) = world.input().actions.save(&m.bindings_key)
    {
        log::error!("bindings: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::NavInput;
    use winit::keyboard::KeyCode;

    #[test]
    fn toggle_opens_then_backs_out_of_subpages() {
        let mut m = GameMenu::default();
        m.toggle();
        assert!(m.is_open());
        m.page = Page::Controls;
        m.toggle();
        assert!(m.is_open() && m.page == Page::Main);
        m.toggle();
        assert!(!m.is_open());
    }

    #[test]
    fn toggle_while_capturing_only_cancels_capture() {
        let mut m = GameMenu::default();
        m.toggle();
        m.capturing = Some("jump".into());
        m.toggle();
        assert!(m.is_open() && m.capturing.is_none());
    }

    #[test]
    fn fps_limit_index_matches_every_choice() {
        for (i, limit) in FPS_LIMITS.into_iter().enumerate() {
            assert_eq!(fps_limit_index(limit), i);
        }
    }

    #[test]
    fn fps_limit_off_the_list_snaps_up() {
        assert_eq!(FPS_LIMITS[fps_limit_index(Some(20))], Some(30));
        assert_eq!(FPS_LIMITS[fps_limit_index(Some(75))], Some(120));
        assert_eq!(FPS_LIMITS[fps_limit_index(Some(1000))], None);
    }

    fn menu_frame(world: &mut World, ui: &mut UI, volume: &mut Volume, nav: NavInput) {
        ui.begin(1280.0, 720.0, 0.016, crate::input::Pointer::default());
        ui.set_nav(nav);
        draw(world, ui, volume, &mut false);
        ui.finish();
    }

    #[test]
    fn pad_and_keys_walk_the_menu_adjust_a_slider_and_back_out() {
        let mut world = World::new();
        world.insert_resource(Input::default());
        let mut menu = GameMenu::default();
        menu.toggle();
        world.insert_resource(menu);
        let mut ui = UI::new();
        let mut volume = Volume {
            sfx: 0.5,
            bgm: 0.5,
            ..Volume::default()
        };
        let nav = |f: fn(&mut NavInput)| {
            let mut n = NavInput::default();
            f(&mut n);
            n
        };
        menu_frame(&mut world, &mut ui, &mut volume, nav(|n| n.down = true));
        menu_frame(&mut world, &mut ui, &mut volume, nav(|n| n.down = true));
        menu_frame(&mut world, &mut ui, &mut volume, nav(|n| n.confirm = true));
        let page = |w: &World| w.resource::<GameMenu>().unwrap().page;
        assert!(page(&world) == Page::Settings);
        menu_frame(&mut world, &mut ui, &mut volume, NavInput::default());
        menu_frame(&mut world, &mut ui, &mut volume, nav(|n| n.right = true));
        assert!((volume.sfx - 0.51).abs() < 1e-4);
        menu_frame(&mut world, &mut ui, &mut volume, nav(|n| n.down = true));
        menu_frame(&mut world, &mut ui, &mut volume, nav(|n| n.left = true));
        assert!((volume.bgm - 0.49).abs() < 1e-4);
        menu_frame(&mut world, &mut ui, &mut volume, nav(|n| n.back = true));
        assert!(page(&world) == Page::Main);
        menu_frame(&mut world, &mut ui, &mut volume, nav(|n| n.back = true));
        assert!(!world.resource::<GameMenu>().unwrap().is_open());
    }

    #[test]
    fn sensitivity_steps_by_a_tenth_from_one() {
        let mut world = World::new();
        world.insert_resource(Input::default());
        let mut menu = GameMenu {
            mouse_sensitivity: Some(1.0),
            ..Default::default()
        };
        menu.open_settings();
        world.insert_resource(menu);
        let mut ui = UI::new();
        let mut volume = Volume::default();
        let go = |f: fn(&mut NavInput)| {
            let mut n = NavInput::default();
            f(&mut n);
            n
        };
        menu_frame(&mut world, &mut ui, &mut volume, go(|n| n.down = true));
        menu_frame(&mut world, &mut ui, &mut volume, go(|n| n.down = true));
        menu_frame(&mut world, &mut ui, &mut volume, go(|n| n.down = true));
        menu_frame(&mut world, &mut ui, &mut volume, go(|n| n.right = true));
        let sensitivity = |w: &World| w.resource::<GameMenu>().unwrap().mouse_sensitivity;
        assert_eq!(sensitivity(&world), Some(1.1));
        menu_frame(&mut world, &mut ui, &mut volume, go(|n| n.left = true));
        assert_eq!(sensitivity(&world), Some(1.0));
    }

    #[test]
    fn binding_labels_are_readable() {
        assert_eq!(binding_label(Binding::Key(KeyCode::KeyW)), "W");
        assert_eq!(binding_label(Binding::Key(KeyCode::Space)), "Space");
    }
}
