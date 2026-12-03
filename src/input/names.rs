use winit::event::MouseButton;
use winit::keyboard::KeyCode;

use super::{AxisDir, Binding, PadAxis, PadButton};
use crate::localization::Localization;

pub fn binding_name(binding: Binding, loc: Option<&Localization>) -> String {
    let (key, fallback) = match binding {
        Binding::Key(k) => (format!("input.key.{k:?}"), key_name(k)),
        Binding::Mouse(m) => (format!("input.mouse.{m:?}"), mouse_name(m)),
        Binding::Pad(p) => (format!("input.pad.{p:?}"), pad_name(p).to_string()),
        Binding::PadAxis(a, d) => (
            format!("input.axis.{a:?}{d:?}"),
            axis_name(a, d).to_string(),
        ),
    };
    loc.filter(|l| l.has(&key)).map_or(fallback, |l| l.t(&key))
}

fn key_name(k: KeyCode) -> String {
    let named = match k {
        KeyCode::ShiftLeft => "Left Shift",
        KeyCode::ShiftRight => "Right Shift",
        KeyCode::ControlLeft => "Left Ctrl",
        KeyCode::ControlRight => "Right Ctrl",
        KeyCode::AltLeft => "Left Alt",
        KeyCode::AltRight => "Right Alt",
        KeyCode::SuperLeft => "Left Super",
        KeyCode::SuperRight => "Right Super",
        KeyCode::Escape => "Esc",
        KeyCode::NumpadEnter => "Num Enter",
        KeyCode::ArrowUp => "Up",
        KeyCode::ArrowDown => "Down",
        KeyCode::ArrowLeft => "Left",
        KeyCode::ArrowRight => "Right",
        KeyCode::CapsLock => "Caps Lock",
        KeyCode::PageUp => "Page Up",
        KeyCode::PageDown => "Page Down",
        KeyCode::Equal => "=",
        KeyCode::Minus => "-",
        KeyCode::Comma => ",",
        KeyCode::Period => ".",
        KeyCode::Slash => "/",
        KeyCode::Semicolon => ";",
        KeyCode::Quote => "'",
        KeyCode::BracketLeft => "[",
        KeyCode::BracketRight => "]",
        KeyCode::Backslash => "\\",
        KeyCode::Backquote => "`",
        KeyCode::NumpadAdd => "Num +",
        KeyCode::NumpadSubtract => "Num -",
        KeyCode::NumpadMultiply => "Num *",
        KeyCode::NumpadDivide => "Num /",
        KeyCode::NumpadDecimal => "Num .",
        KeyCode::NumpadComma => "Num ,",
        KeyCode::NumpadEqual => "Num =",
        _ => "",
    };
    if !named.is_empty() {
        return named.to_string();
    }
    let raw = format!("{k:?}");
    for (prefix, shown) in [("Key", ""), ("Digit", ""), ("Numpad", "Num ")] {
        if let Some(rest) = raw.strip_prefix(prefix) {
            return format!("{shown}{rest}");
        }
    }
    raw
}

fn mouse_name(m: MouseButton) -> String {
    match m {
        MouseButton::Left => "Left Mouse".to_string(),
        MouseButton::Right => "Right Mouse".to_string(),
        MouseButton::Middle => "Middle Mouse".to_string(),
        MouseButton::Back => "Mouse 4".to_string(),
        MouseButton::Forward => "Mouse 5".to_string(),
        MouseButton::Other(n) => format!("Mouse {n}"),
    }
}

fn pad_name(p: PadButton) -> &'static str {
    match p {
        PadButton::South => "A",
        PadButton::East => "B",
        PadButton::West => "X",
        PadButton::North => "Y",
        PadButton::LeftBumper => "LB",
        PadButton::RightBumper => "RB",
        PadButton::LeftTrigger => "LT",
        PadButton::RightTrigger => "RT",
        PadButton::Select => "Select",
        PadButton::Start => "Start",
        PadButton::LeftStick => "L3",
        PadButton::RightStick => "R3",
        PadButton::DpadUp => "D-pad Up",
        PadButton::DpadDown => "D-pad Down",
        PadButton::DpadLeft => "D-pad Left",
        PadButton::DpadRight => "D-pad Right",
    }
}

fn axis_name(a: PadAxis, d: AxisDir) -> &'static str {
    match (a, d) {
        (PadAxis::LeftX, AxisDir::Negative) => "Left Stick Left",
        (PadAxis::LeftX, AxisDir::Positive) => "Left Stick Right",
        (PadAxis::LeftY, AxisDir::Positive) => "Left Stick Up",
        (PadAxis::LeftY, AxisDir::Negative) => "Left Stick Down",
        (PadAxis::RightX, AxisDir::Negative) => "Right Stick Left",
        (PadAxis::RightX, AxisDir::Positive) => "Right Stick Right",
        (PadAxis::RightY, AxisDir::Positive) => "Right Stick Up",
        (PadAxis::RightY, AxisDir::Negative) => "Right Stick Down",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbol_keys_are_named_by_their_symbol() {
        let name = |k| binding_name(Binding::Key(k), None);
        assert_eq!(name(KeyCode::Equal), "=");
        assert_eq!(name(KeyCode::Minus), "-");
        assert_eq!(name(KeyCode::Backslash), "\\");
        assert_eq!(name(KeyCode::NumpadAdd), "Num +");
        assert_eq!(name(KeyCode::Digit7), "7");
    }

    #[test]
    fn names_are_readable_and_the_locale_overrides_them() {
        assert_eq!(binding_name(Binding::Key(KeyCode::KeyW), None), "W");
        assert_eq!(binding_name(Binding::Key(KeyCode::Digit3), None), "3");
        assert_eq!(
            binding_name(Binding::Key(KeyCode::ShiftLeft), None),
            "Left Shift"
        );
        assert_eq!(
            binding_name(Binding::Mouse(MouseButton::Left), None),
            "Left Mouse"
        );
        assert_eq!(binding_name(Binding::Pad(PadButton::South), None), "A");
        assert_eq!(
            binding_name(Binding::PadAxis(PadAxis::LeftY, AxisDir::Positive), None),
            "Left Stick Up"
        );
        let mut loc = Localization::new("pt-BR");
        loc.load_str("pt-BR", "[input.key]\nShiftLeft = \"Shift esq.\"\n")
            .unwrap();
        assert_eq!(
            binding_name(Binding::Key(KeyCode::ShiftLeft), Some(&loc)),
            "Shift esq."
        );
        assert_eq!(
            binding_name(Binding::Key(KeyCode::Space), Some(&loc)),
            "Space"
        );
    }
}
