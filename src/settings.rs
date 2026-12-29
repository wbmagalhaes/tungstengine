use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};

use crate::audio::Volume;
use crate::storage;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    Low,
    Medium,
    #[default]
    #[serde(other)]
    High,
}

impl Quality {
    pub const ALL: [Quality; 3] = [Quality::Low, Quality::Medium, Quality::High];

    pub fn key(self) -> &'static str {
        match self {
            Quality::Low => "low",
            Quality::Medium => "medium",
            Quality::High => "high",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct GameSettings {
    pub master: f32,
    pub sfx: f32,
    pub bgm: f32,
    pub ui: f32,
    pub voice: f32,
    pub mute_background: bool,
    pub fullscreen: bool,
    pub vsync: bool,
    #[serde(deserialize_with = "lenient_fps_limit")]
    pub fps_limit: Option<u32>,
    pub mouse_sensitivity: f32,
    pub fov: f32,
    pub quality: Quality,
    pub auto_resolution: bool,
    pub effects: BTreeMap<String, bool>,
}

pub const MOUSE_SENSITIVITY_MIN: f32 = 0.1;
pub const MOUSE_SENSITIVITY_MAX: f32 = 4.0;
pub const FOV_DEFAULT: f32 = 70.0;
pub const FOV_MIN: f32 = 50.0;
pub const FOV_MAX: f32 = 110.0;
pub const FPS_LIMIT_MIN: u32 = 20;
pub const FPS_LIMIT_MAX: u32 = 1000;

impl Default for GameSettings {
    fn default() -> Self {
        GameSettings {
            master: 1.0,
            sfx: 1.0,
            bgm: 1.0,
            ui: 1.0,
            voice: 1.0,
            mute_background: false,
            fullscreen: true,
            vsync: true,
            fps_limit: None,
            mouse_sensitivity: 1.0,
            fov: FOV_DEFAULT,
            quality: Quality::default(),
            auto_resolution: true,
            effects: BTreeMap::new(),
        }
    }
}

impl GameSettings {
    pub fn new(volume: Volume, fullscreen: bool) -> Self {
        GameSettings {
            master: volume.master,
            sfx: volume.sfx,
            bgm: volume.bgm,
            ui: volume.ui,
            voice: volume.voice,
            mute_background: volume.mute_background,
            fullscreen,
            ..GameSettings::default()
        }
    }

    pub fn vsync(mut self, vsync: bool) -> Self {
        self.vsync = vsync;
        self
    }

    pub fn fps_limit(mut self, limit: Option<u32>) -> Self {
        self.fps_limit = clamp_fps_limit(limit.map(i64::from));
        self
    }

    pub fn mouse_sensitivity(mut self, sensitivity: f32) -> Self {
        self.mouse_sensitivity = clamp_sensitivity(sensitivity);
        self
    }

    pub fn fov(mut self, degrees: f32) -> Self {
        self.fov = clamp_fov(degrees);
        self
    }

    pub fn effects(mut self, effects: BTreeMap<String, bool>) -> Self {
        self.effects = effects;
        self
    }

    pub fn volume(&self) -> Volume {
        Volume {
            master: self.master,
            sfx: self.sfx,
            bgm: self.bgm,
            ui: self.ui,
            voice: self.voice,
            mute_background: self.mute_background,
        }
    }

    pub fn parse(text: &str) -> GameSettings {
        let mut s: GameSettings = toml::from_str(text).unwrap_or_default();
        for level in [
            &mut s.master,
            &mut s.sfx,
            &mut s.bgm,
            &mut s.ui,
            &mut s.voice,
        ] {
            *level = clamp_volume(*level);
        }
        s.mouse_sensitivity = clamp_sensitivity(s.mouse_sensitivity);
        s.fov = clamp_fov(s.fov);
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

pub fn clamp_fps_limit(limit: Option<i64>) -> Option<u32> {
    match limit {
        Some(fps) if fps > 0 => {
            Some(fps.clamp(i64::from(FPS_LIMIT_MIN), i64::from(FPS_LIMIT_MAX)) as u32)
        }
        _ => None,
    }
}

fn lenient_fps_limit<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    let fps = match Option::<toml::Value>::deserialize(d)? {
        Some(toml::Value::Integer(fps)) => Some(fps),
        Some(toml::Value::Float(fps)) if fps.is_finite() => Some(fps.round() as i64),
        _ => None,
    };
    Ok(clamp_fps_limit(fps))
}

pub fn clamp_volume(level: f32) -> f32 {
    if level.is_finite() {
        level.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

pub fn clamp_sensitivity(sensitivity: f32) -> f32 {
    if sensitivity.is_finite() {
        sensitivity.clamp(MOUSE_SENSITIVITY_MIN, MOUSE_SENSITIVITY_MAX)
    } else {
        1.0
    }
}

pub fn clamp_fov(degrees: f32) -> f32 {
    if degrees.is_finite() {
        degrees.clamp(FOV_MIN, FOV_MAX)
    } else {
        FOV_DEFAULT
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
    fn quality_round_trips_and_older_or_odd_files_get_the_default() {
        for quality in Quality::ALL {
            let s = GameSettings {
                quality,
                auto_resolution: false,
                ..Default::default()
            };
            assert_eq!(GameSettings::parse(&toml::to_string(&s).unwrap()), s);
        }
        let odd = GameSettings::parse("quality = \"ultra\"\nsfx = 0.5\n");
        assert_eq!((odd.quality, odd.sfx), (Quality::High, 0.5));
        assert!(GameSettings::parse("sfx = 0.5\n").auto_resolution);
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
    fn fov_defaults_and_clamps() {
        assert_eq!(GameSettings::parse("").fov, FOV_DEFAULT);
        assert_eq!(GameSettings::parse("fov = 200.0\n").fov, FOV_MAX);
        assert_eq!(GameSettings::parse("fov = 10.0\n").fov, FOV_MIN);
        assert_eq!(GameSettings::default().fov(f32::NAN).fov, FOV_DEFAULT);
        let back =
            GameSettings::parse(&toml::to_string(&GameSettings::default().fov(90.0)).unwrap());
        assert_eq!(back.fov, 90.0);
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
    fn fps_limit_round_trips() {
        for limit in [Some(30), Some(144), None] {
            let s = GameSettings::default().fps_limit(limit);
            let text = toml::to_string(&s).unwrap();
            let back = GameSettings::parse(&text);
            assert_eq!(back.fps_limit, limit);
            assert_eq!(back, s);
        }
    }

    #[test]
    fn fps_limit_clamps_to_sane_values() {
        let limit = |text: &str| GameSettings::parse(text).fps_limit;
        assert_eq!(limit("fps_limit = 5\n"), Some(FPS_LIMIT_MIN));
        assert_eq!(limit("fps_limit = 100000\n"), Some(FPS_LIMIT_MAX));
        assert_eq!(limit("fps_limit = 0\n"), None);
        assert_eq!(limit("fps_limit = -60\n"), None);
        assert_eq!(limit("fps_limit = 59.6\n"), Some(60));
        assert_eq!(limit("fps_limit = \"fast\"\nsfx = 0.5\n"), None);
        assert_eq!(
            GameSettings::parse("fps_limit = \"x\"\nsfx = 0.5\n").sfx,
            0.5
        );
        assert_eq!(
            GameSettings::default().fps_limit(Some(2)).fps_limit,
            Some(20)
        );
    }

    #[test]
    fn older_files_have_no_fps_limit() {
        let s = GameSettings::parse("sfx = 0.5\nvsync = false\nmouse_sensitivity = 2.0\n");
        assert_eq!(s.fps_limit, None);
        assert!(!s.vsync);
        assert_eq!(s.mouse_sensitivity, 2.0);
    }

    #[test]
    fn older_files_get_default_vsync_and_sensitivity() {
        let s = GameSettings::parse("sfx = 0.5\nbgm = 0.5\nfullscreen = false\n");
        assert!(s.vsync);
        assert_eq!(s.mouse_sensitivity, 1.0);
        assert_eq!(s.sfx, 0.5);
    }

    #[test]
    fn older_files_get_full_master_ui_and_voice() {
        let s = GameSettings::parse("sfx = 0.5\nbgm = 0.25\nfullscreen = false\n");
        assert_eq!((s.master, s.ui, s.voice), (1.0, 1.0, 1.0));
        assert!(!s.mute_background);
        let v = s.volume();
        assert_eq!((v.sfx, v.bgm), (0.5, 0.25));
    }

    #[test]
    fn new_volume_fields_round_trip_and_clamp() {
        let volume = Volume {
            master: 0.8,
            sfx: 0.5,
            bgm: 0.25,
            ui: 0.4,
            voice: 0.6,
            mute_background: true,
        };
        let s = GameSettings::new(volume, false);
        let back = GameSettings::parse(&toml::to_string(&s).unwrap());
        assert_eq!(back.volume(), volume);
        let loud = GameSettings::parse("master = 3.0\nui = -1.0\nvoice = 2\n");
        assert_eq!((loud.master, loud.ui, loud.voice), (1.0, 0.0, 1.0));
    }
}
