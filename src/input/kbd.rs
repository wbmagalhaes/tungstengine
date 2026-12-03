use super::{AxisDir, PadAxis, PadButton};
use winit::keyboard::KeyCode;

use super::Input;
use crate::ui::{EditInput, NavInput};

const REPEAT_DELAY: f32 = 0.2;
const REPEAT_INTERVAL: f32 = 0.025;
const NAV_DELAY: f32 = 0.35;
const NAV_INTERVAL: f32 = 0.1;

const NAV_DIRS: [(KeyCode, PadButton, PadAxis, AxisDir); 4] = [
    (
        KeyCode::ArrowUp,
        PadButton::DpadUp,
        PadAxis::LeftY,
        AxisDir::Positive,
    ),
    (
        KeyCode::ArrowDown,
        PadButton::DpadDown,
        PadAxis::LeftY,
        AxisDir::Negative,
    ),
    (
        KeyCode::ArrowLeft,
        PadButton::DpadLeft,
        PadAxis::LeftX,
        AxisDir::Negative,
    ),
    (
        KeyCode::ArrowRight,
        PadButton::DpadRight,
        PadAxis::LeftX,
        AxisDir::Positive,
    ),
];

fn crossed(before: f32, now: f32) -> bool {
    if before < NAV_DELAY {
        return now >= NAV_DELAY;
    }
    let step = |t: f32| ((t - NAV_DELAY) / NAV_INTERVAL).floor();
    step(now) > step(before)
}

impl Input {
    pub fn set_key(&mut self, key: KeyCode, pressed: bool) {
        if pressed {
            if self.keys_down.insert(key) {
                self.keys_pressed.insert(key);
                self.keys_struck.insert(key);
                self.key_held_time.insert(key, 0.0);
            }
        } else if self.keys_down.remove(&key) {
            self.keys_released.insert(key);
            self.key_held_time.remove(&key);
        }
    }

    pub fn tick(&mut self, dt: f32) {
        for (key, t) in self.key_held_time.iter_mut() {
            let before = *t;
            *t += dt;
            let fired = if before < REPEAT_DELAY {
                *t >= REPEAT_DELAY
            } else {
                let prev = ((before - REPEAT_DELAY) / REPEAT_INTERVAL).floor();
                let now = ((*t - REPEAT_DELAY) / REPEAT_INTERVAL).floor();
                now > prev
            };
            if fired {
                self.keys_pressed.insert(*key);
            }
        }
        for (i, (key, button, axis, dir)) in NAV_DIRS.into_iter().enumerate() {
            let held =
                self.key_held(key) || self.pad_held(button) || self.pad_tilted(axis, dir);
            let (time, fire) = match (held, self.nav_held[i]) {
                (false, _) => (None, false),
                (true, None) => (Some(0.0), false),
                (true, Some(t)) => (Some(t + dt), crossed(t, t + dt)),
            };
            self.nav_held[i] = time;
            self.nav_repeat[i] = fire;
        }
    }

    pub fn nav_input(&self) -> NavInput {
        let dir = |i: usize| {
            let (key, button, axis, way) = NAV_DIRS[i];
            self.nav_repeat[i]
                || self.key_struck(key)
                || self.pad_pressed(button)
                || self.pad_flicked(axis, way)
        };
        let shift = self.key_held(KeyCode::ShiftLeft) || self.key_held(KeyCode::ShiftRight);
        let tab = self.key_struck(KeyCode::Tab);
        NavInput {
            up: dir(0),
            down: dir(1),
            left: dir(2),
            right: dir(3),
            next: (tab && !shift) || self.pad_pressed(PadButton::RightBumper),
            prev: (tab && shift) || self.pad_pressed(PadButton::LeftBumper),
            confirm: self.confirm_struck(),
            back: self.key_struck(KeyCode::Escape) || self.pad_pressed(PadButton::East),
        }
    }

    fn ctrl(&self) -> bool {
        self.key_held(KeyCode::ControlLeft) || self.key_held(KeyCode::ControlRight)
    }

    pub fn edit_input(&self) -> EditInput {
        let ctrl = self.ctrl();
        EditInput {
            typed: if ctrl {
                String::new()
            } else {
                self.typed.clone()
            },
            backspace: self.key_pressed(KeyCode::Backspace),
            delete: self.key_pressed(KeyCode::Delete),
            enter: self.key_pressed(KeyCode::Enter) || self.pad_pressed(PadButton::South),
            escape: self.key_pressed(KeyCode::Escape),
            left: self.key_pressed(KeyCode::ArrowLeft),
            right: self.key_pressed(KeyCode::ArrowRight),
            up: self.key_pressed(KeyCode::ArrowUp)
                || self.pad_pressed(PadButton::DpadUp)
                || self.pad_flicked(PadAxis::LeftY, AxisDir::Positive),
            down: self.key_pressed(KeyCode::ArrowDown)
                || self.pad_pressed(PadButton::DpadDown)
                || self.pad_flicked(PadAxis::LeftY, AxisDir::Negative),
            home: self.key_pressed(KeyCode::Home),
            end: self.key_pressed(KeyCode::End),
            shift: self.key_held(KeyCode::ShiftLeft) || self.key_held(KeyCode::ShiftRight),
            ctrl,
            select_all: ctrl && self.key_pressed(KeyCode::KeyA),
            copy: ctrl && self.key_pressed(KeyCode::KeyC),
            cut: ctrl && self.key_pressed(KeyCode::KeyX),
            paste: (ctrl && self.key_pressed(KeyCode::KeyV))
                .then(crate::clipboard::get)
                .flatten(),
        }
    }

    pub fn push_text(&mut self, text: &str) {
        for c in text.chars() {
            if !c.is_control() {
                self.typed.push(c);
            }
        }
    }

    pub fn key_held(&self, key: KeyCode) -> bool {
        self.keys_down.contains(&key)
    }

    pub fn key_pressed(&self, key: KeyCode) -> bool {
        self.keys_pressed.contains(&key)
    }

    pub fn key_struck(&self, key: KeyCode) -> bool {
        self.keys_struck.contains(&key)
    }

    pub fn confirm_struck(&self) -> bool {
        [KeyCode::Space, KeyCode::Enter, KeyCode::NumpadEnter]
            .into_iter()
            .any(|k| self.key_struck(k))
            || self.pad_pressed(PadButton::South)
    }

    pub fn consume_key(&mut self, key: KeyCode) {
        self.keys_pressed.remove(&key);
        self.keys_struck.remove(&key);
    }

    pub fn key_released(&self, key: KeyCode) -> bool {
        self.keys_released.contains(&key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_input_carries_typed_text_and_held_keys() {
        let mut input = Input::default();
        input.push_text("ab");
        input.set_key(KeyCode::Backspace, true);
        let edit = input.edit_input();
        assert_eq!(edit.typed, "ab");
        assert!(edit.backspace && !edit.ctrl);
        input.set_key(KeyCode::ControlLeft, true);
        assert_eq!(input.edit_input().typed, "");
    }

    #[test]
    fn holding_confirm_strikes_once_while_repeats_keep_pressing() {
        let mut input = Input::default();
        input.set_key(KeyCode::Space, true);
        assert!(input.confirm_struck());
        let mut struck = 0;
        let mut pressed = 0;
        for _ in 0..60 {
            input.end_frame();
            input.tick(1.0 / 60.0);
            struck += input.confirm_struck() as u32;
            pressed += input.key_pressed(KeyCode::Space) as u32;
        }
        assert_eq!(struck, 0);
        assert!(pressed > 0);
    }

    #[test]
    fn nav_arrows_strike_then_repeat_slower_than_typing() {
        let mut input = Input::default();
        input.set_key(KeyCode::ArrowDown, true);
        assert!(input.nav_input().down);
        let mut fired = 0;
        for _ in 0..60 {
            input.end_frame();
            input.tick(1.0 / 60.0);
            fired += input.nav_input().down as u32;
        }
        assert!((5..=8).contains(&fired), "{fired}");
        input.set_key(KeyCode::ArrowDown, false);
        input.end_frame();
        input.tick(1.0 / 60.0);
        assert!(!input.nav_input().down);
    }

    #[test]
    fn nav_reads_the_pad_and_confirm_never_repeats() {
        let mut input = Input::default();
        input.pad_connected(0);
        input.set_pad_button(0, PadButton::DpadRight, true);
        input.set_pad_button(0, PadButton::South, true);
        let nav = input.nav_input();
        assert!(nav.right && nav.confirm && !nav.left);
        input.end_frame();
        input.tick(0.1);
        let nav = input.nav_input();
        assert!(!nav.right && !nav.confirm);
        input.set_pad_axis(0, PadAxis::LeftY, 0.9);
        assert!(input.nav_input().up);
        input.set_key(KeyCode::Tab, true);
        input.set_key(KeyCode::ShiftLeft, true);
        assert!(input.nav_input().prev);
    }
}
