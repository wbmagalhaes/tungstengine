use serde::{Deserialize, Serialize};
use winit::keyboard::KeyCode;

use super::{AxisDir, Binding, Input, PadAxis, PadButton};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct NavBindings {
    pub up: Vec<Binding>,
    pub down: Vec<Binding>,
    pub left: Vec<Binding>,
    pub right: Vec<Binding>,
    pub next: Vec<Binding>,
    pub prev: Vec<Binding>,
    pub confirm: Vec<Binding>,
    pub back: Vec<Binding>,
}

impl Default for NavBindings {
    fn default() -> Self {
        let dir = |key, button, axis, way| {
            vec![
                Binding::Key(key),
                Binding::Pad(button),
                Binding::PadAxis(axis, way),
            ]
        };
        NavBindings {
            up: dir(
                KeyCode::ArrowUp,
                PadButton::DpadUp,
                PadAxis::LeftY,
                AxisDir::Positive,
            ),
            down: dir(
                KeyCode::ArrowDown,
                PadButton::DpadDown,
                PadAxis::LeftY,
                AxisDir::Negative,
            ),
            left: dir(
                KeyCode::ArrowLeft,
                PadButton::DpadLeft,
                PadAxis::LeftX,
                AxisDir::Negative,
            ),
            right: dir(
                KeyCode::ArrowRight,
                PadButton::DpadRight,
                PadAxis::LeftX,
                AxisDir::Positive,
            ),
            next: vec![
                Binding::Key(KeyCode::Tab),
                Binding::Pad(PadButton::RightBumper),
            ],
            prev: vec![Binding::Pad(PadButton::LeftBumper)],
            confirm: vec![
                Binding::Key(KeyCode::Space),
                Binding::Key(KeyCode::Enter),
                Binding::Key(KeyCode::NumpadEnter),
                Binding::Pad(PadButton::South),
            ],
            back: vec![Binding::Key(KeyCode::Escape), Binding::Pad(PadButton::East)],
        }
    }
}

impl NavBindings {
    pub fn dirs(&self) -> [&[Binding]; 4] {
        [&self.up, &self.down, &self.left, &self.right]
    }

    pub fn all(&self) -> impl Iterator<Item = &Binding> {
        [
            &self.up,
            &self.down,
            &self.left,
            &self.right,
            &self.next,
            &self.prev,
            &self.confirm,
            &self.back,
        ]
        .into_iter()
        .flatten()
    }
}

impl Input {
    pub fn binding_struck(&self, binding: Binding) -> bool {
        match binding {
            Binding::Key(k) => self.key_struck(k),
            Binding::Mouse(b) => self.mouse_pressed(b),
            Binding::Pad(b) => self.pad_pressed(b),
            Binding::PadAxis(axis, dir) => self.pad_flicked(axis, dir),
        }
    }

    pub fn any_struck(&self, bindings: &[Binding]) -> bool {
        bindings.iter().any(|b| self.binding_struck(*b))
    }

    pub fn any_down(&self, bindings: &[Binding]) -> bool {
        bindings.iter().any(|b| self.binding_down(*b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nav_overrides_load_from_the_bindings_file_and_fall_back_to_defaults() {
        let mut input = Input::default();
        let text = "[actions]\n\n[nav]\nconfirm = [{ key = \"KeyF\" }]\n";
        input.actions.apply_toml(text).unwrap();
        assert_eq!(input.actions.nav.confirm, vec![Binding::Key(KeyCode::KeyF)]);
        assert_eq!(input.actions.nav.back, NavBindings::default().back);
        input.set_key(KeyCode::KeyF, true);
        assert!(input.nav_input().confirm);
        let mut space = Input::default();
        space.actions.apply_toml(text).unwrap();
        space.set_key(KeyCode::Space, true);
        assert!(!space.nav_input().confirm);
        let saved = input.actions.to_toml().unwrap();
        let mut again = Input::default();
        again.actions.apply_toml(&saved).unwrap();
        assert_eq!(again.actions.nav, input.actions.nav);
        let mut plain = Input::default();
        plain.actions.apply_toml("[actions]\n").unwrap();
        assert_eq!(plain.actions.nav, NavBindings::default());
    }
}
