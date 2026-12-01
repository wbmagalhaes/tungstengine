use std::collections::HashMap;
use std::path::Path;

use serde::Deserialize;

use crate::ecs::prelude::*;

const DEFAULT_BRIGHTNESS: f32 = -0.3;

#[derive(Clone, Copy, Deserialize)]
pub struct Voice {
    pub pitch: f32,
    #[serde(default = "default_variation")]
    pub variation: f32,
    #[serde(default = "default_tract")]
    pub tract: f32,
    #[serde(default = "default_brightness")]
    pub brightness: f32,
    #[serde(default = "default_roughness")]
    pub roughness: f32,
}

impl Default for Voice {
    fn default() -> Self {
        Voice {
            pitch: 1.0,
            variation: 0.2,
            tract: 1.0,
            brightness: default_brightness(),
            roughness: 0.5,
        }
    }
}

fn default_roughness() -> f32 {
    0.5
}

fn default_tract() -> f32 {
    1.0
}

fn default_brightness() -> f32 {
    DEFAULT_BRIGHTNESS
}

fn default_variation() -> f32 {
    0.2
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortraitSide {
    #[default]
    Left,
    Right,
}

#[derive(Clone, Deserialize)]
pub struct Actor {
    #[serde(skip)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "unknown_default")]
    pub unknown: String,
    pub voice: Voice,
    #[serde(default)]
    pub known: bool,
    #[serde(default = "default_accent")]
    pub accent: [u8; 3],
    #[serde(default)]
    pub portrait: Option<String>,
    #[serde(default)]
    pub portrait_side: PortraitSide,
}

impl Default for Actor {
    fn default() -> Self {
        Actor {
            id: String::new(),
            name: String::new(),
            unknown: unknown_default(),
            voice: Voice::default(),
            known: false,
            accent: default_accent(),
            portrait: None,
            portrait_side: PortraitSide::default(),
        }
    }
}

fn unknown_default() -> String {
    super::UNKNOWN_LABEL.into()
}

fn default_accent() -> [u8; 3] {
    [144, 161, 185]
}

impl Actor {
    pub fn display_name(&self) -> &str {
        if self.known {
            &self.name
        } else {
            &self.unknown
        }
    }
}

#[derive(Resource, Default)]
pub struct Actors {
    map: HashMap<String, Actor>,
}

impl Actors {
    pub fn get(&self, id: &str) -> Option<&Actor> {
        self.map.get(id)
    }

    pub fn reveal(&mut self, id: &str) {
        if let Some(actor) = self.map.get_mut(id) {
            actor.known = true;
        }
    }
}

pub fn parse_actors(text: &str) -> Actors {
    match toml::from_str::<HashMap<String, Actor>>(text) {
        Ok(map) => with_ids(map),
        Err(e) => {
            log::error!("actors: {e}");
            Actors::default()
        }
    }
}

fn with_ids(mut map: HashMap<String, Actor>) -> Actors {
    for (id, actor) in &mut map {
        actor.id = id.clone();
    }
    Actors { map }
}

pub fn load_actors(path: &Path) -> Actors {
    match crate::assets::read_to_string(path).map(|t| toml::from_str::<HashMap<String, Actor>>(&t))
    {
        Ok(Ok(map)) => with_ids(map),
        Ok(Err(e)) => {
            log::error!("actors `{}`: {e}", path.display());
            Actors::default()
        }
        Err(e) => {
            log::error!("actors `{}`: {e}", path.display());
            Actors::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voices_default_to_the_soft_brightness() {
        let voice: Voice = toml::from_str("pitch = 1.0").unwrap();
        assert_eq!(voice.brightness, DEFAULT_BRIGHTNESS);
        assert_eq!(Voice::default().brightness, DEFAULT_BRIGHTNESS);
        let bright: Voice = toml::from_str("pitch = 1.0\nbrightness = 0.0").unwrap();
        assert_eq!(bright.brightness, 0.0);
    }
}
