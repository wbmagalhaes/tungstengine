use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::audio::Volume;
use crate::storage;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct GameSettings {
    pub sfx: f32,
    pub bgm: f32,
    pub fullscreen: bool,
    pub vsync: bool,
    pub mouse_sensitivity: f32,
    pub effects: BTreeMap<String, bool>,
}

pub const MOUSE_SENSITIVITY_MIN: f32 = 0.1;
pub const MOUSE_SENSITIVITY_MAX: f32 = 4.0;

impl Default for GameSettings {
    fn default() -> Self {
        GameSettings {
            sfx: 1.0,
            bgm: 1.0,
            fullscreen: true,
            vsync: true,
            mouse_sensitivity: 1.0,
            effects: BTreeMap::new(),
        }
    }
}

impl GameSettings {
    pub fn new(volume: Volume, fullscreen: bool) -> Self {
        GameSettings {
            sfx: volume.sfx,
            bgm: volume.bgm,
            fullscreen,
            ..GameSettings::default()
        }
    }

    pub fn vsync(mut self, vsync: bool) -> Self {
        self.vsync = vsync;
        self
    }

    pub fn mouse_sensitivity(mut self, sensitivity: f32) -> Self {
        self.mouse_sensitivity = clamp_sensitivity(sensitivity);
        self
    }

    pub fn effects(mut self, effects: BTreeMap<String, bool>) -> Self {
        self.effects = effects;
        self
    }

    pub fn volume(&self) -> Volume {
        Volume {
            sfx: self.sfx,
            bgm: self.bgm,
        }
    }

    pub fn parse(text: &str) -> GameSettings {
        let mut s: GameSettings = toml::from_str(text).unwrap_or_default();
        s.sfx = s.sfx.clamp(0.0, 1.0);
        s.bgm = s.bgm.clamp(0.0, 1.0);
        s.mouse_sensitivity = clamp_sensitivity(s.mouse_sensitivity);
        s
    }

    pub fn load(key: &str) -> GameSettings {
        storage::read(key).map_or_else(GameSettings::default, |t| GameSettings::parse(&t))
    }

    pub fn save(&self, key: &str) -> Result<(), String> {
        let text = toml::to_string(self).map_err(|e| e.to_string())?;
        storage::write(key, &text)
    }
}

pub fn clamp_sensitivity(sensitivity: f32) -> f32 {
    if sensitivity.is_finite() {
        sensitivity.clamp(MOUSE_SENSITIVITY_MIN, MOUSE_SENSITIVITY_MAX)
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_partial_files_and_clamps() {
        let s = GameSettings::parse("sfx = 2.0\nfullscreen = false\n");
        assert_eq!(s.sfx, 1.0);
        assert_eq!(s.bgm, 1.0);
        assert!(!s.fullscreen);
    }

    #[test]
    fn reads_integer_volumes_from_older_files() {
        let s = GameSettings::parse("sfx = 0\nbgm = 0\nfullscreen = false\n");
        assert_eq!((s.sfx, s.bgm, s.fullscreen), (0.0, 0.0, false));
    }

    #[test]
    fn effects_round_trip_by_key() {
        let mut on = BTreeMap::new();
        on.insert("scanlines".to_string(), false);
        let s = GameSettings::default().effects(on.clone());
        let text = toml::to_string(&s).unwrap();
        assert_eq!(GameSettings::parse(&text).effects, on);
    }

    #[test]
    fn broken_file_falls_back_to_defaults() {
        assert_eq!(GameSettings::parse("not toml ="), GameSettings::default());
    }

    #[test]
    fn vsync_and_sensitivity_round_trip() {
        let s = GameSettings::default().vsync(false).mouse_sensitivity(2.5);
        let text = toml::to_string(&s).unwrap();
        let back = GameSettings::parse(&text);
        assert!(!back.vsync);
        assert_eq!(back.mouse_sensitivity, 2.5);
        assert_eq!(back, s);
    }

    #[test]
    fn clamps_mouse_sensitivity() {
        assert_eq!(
            GameSettings::parse("mouse_sensitivity = 10.0\n").mouse_sensitivity,
            MOUSE_SENSITIVITY_MAX
        );
        assert_eq!(
            GameSettings::parse("mouse_sensitivity = 0.0\n").mouse_sensitivity,
            MOUSE_SENSITIVITY_MIN
        );
        assert_eq!(
            GameSettings::parse("mouse_sensitivity = -3\n").mouse_sensitivity,
            MOUSE_SENSITIVITY_MIN
        );
        assert_eq!(
            GameSettings::default()
                .mouse_sensitivity(f32::NAN)
                .mouse_sensitivity,
            1.0
        );
    }

    #[test]
    fn older_files_get_default_vsync_and_sensitivity() {
        let s = GameSettings::parse("sfx = 0.5\nbgm = 0.5\nfullscreen = false\n");
        assert!(s.vsync);
        assert_eq!(s.mouse_sensitivity, 1.0);
        assert_eq!(s.sfx, 0.5);
    }
}
