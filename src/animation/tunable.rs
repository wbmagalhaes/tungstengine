use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use super::Curve;
use super::curve::clean;
use crate::ecs::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Param {
    pub value: f32,
    pub min: f32,
    pub max: f32,
}

pub const PREVIEW_KEY: &str = "preview";

#[derive(Clone, Debug, PartialEq)]
pub struct DurationRef {
    pub tunable: Option<String>,
    pub key: String,
    pub scale: f32,
    pub inverse: bool,
}

impl DurationRef {
    pub fn seconds(&self, value: f32) -> f32 {
        if self.inverse {
            self.scale / value.max(1e-4)
        } else {
            value * self.scale
        }
    }

    pub fn value_for(&self, seconds: f32) -> f32 {
        if self.inverse {
            self.scale / seconds.max(1e-4)
        } else {
            seconds / self.scale.max(1e-6)
        }
    }

    pub fn owner<'a>(&'a self, own: &'a str) -> &'a str {
        self.tunable.as_deref().unwrap_or(own)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub channel: String,
    pub curve: String,
    pub scale: f32,
    pub param: Option<String>,
    pub invert: bool,
}

impl Binding {
    pub fn new(curve: &str, channel: &str) -> Self {
        Binding {
            channel: channel.to_string(),
            curve: curve.to_string(),
            scale: 1.0,
            param: None,
            invert: false,
        }
    }

    pub fn times(mut self, param: &str) -> Self {
        self.param = Some(param.to_string());
        self
    }

    pub fn scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    pub fn inverted(mut self) -> Self {
        self.invert = true;
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tunable {
    pub name: String,
    pub category: String,
    pub label: String,
    pub note: Option<String>,
    pub curves: Vec<(String, Curve)>,
    pub params: Vec<(String, Param)>,
    pub duration: Option<DurationRef>,
    pub actions: Vec<String>,
    pub bindings: Vec<Binding>,
    pub preview: Option<String>,
    pub data: toml::Table,
}

impl Tunable {
    pub fn new(name: &str, category: &str, label: &str) -> Self {
        Tunable {
            name: name.to_string(),
            category: category.to_string(),
            label: label.to_string(),
            note: None,
            curves: Vec::new(),
            params: Vec::new(),
            duration: None,
            actions: Vec::new(),
            bindings: Vec::new(),
            preview: None,
            data: toml::Table::new(),
        }
    }

    pub fn note(mut self, note: &str) -> Self {
        self.note = Some(note.to_string());
        self
    }

    pub fn curve(mut self, key: &str) -> Self {
        self.curves.push((key.to_string(), Curve::default()));
        self
    }

    pub fn param(mut self, key: &str, min: f32, max: f32) -> Self {
        let value = 0.0f32.clamp(min, max);
        self.params
            .push((key.to_string(), Param { value, min, max }));
        self
    }

    pub fn duration(self, key: &str, min: f32, max: f32) -> Self {
        self.duration_scaled(key, min, max, 1.0)
    }

    pub fn duration_scaled(mut self, key: &str, min: f32, max: f32, scale: f32) -> Self {
        self.duration = Some(DurationRef {
            tunable: None,
            key: key.to_string(),
            scale,
            inverse: false,
        });
        self.param(key, min, max)
    }

    pub fn duration_rate(mut self, key: &str, min: f32, max: f32) -> Self {
        self.duration = Some(DurationRef {
            tunable: None,
            key: key.to_string(),
            scale: 1.0,
            inverse: true,
        });
        self.param(key, min, max)
    }

    pub fn duration_from(mut self, tunable: &str, key: &str, scale: f32) -> Self {
        self.duration = Some(DurationRef {
            tunable: Some(tunable.to_string()),
            key: key.to_string(),
            scale,
            inverse: false,
        });
        self
    }

    pub fn duration_key(&self) -> Option<&str> {
        self.duration
            .as_ref()
            .filter(|d| d.tunable.is_none())
            .map(|d| d.key.as_str())
    }

    pub fn action(mut self, label: &str) -> Self {
        self.actions.push(label.to_string());
        self
    }

    pub fn bind(mut self, binding: Binding) -> Self {
        self.bindings.push(binding);
        self
    }

    pub fn preview(mut self, target: &str) -> Self {
        self.preview = Some(target.to_string());
        self
    }

    pub fn preview_target(&self) -> Option<String> {
        self.data
            .get(PREVIEW_KEY)
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .or_else(|| self.preview.clone())
    }

    pub fn set_preview_target(&mut self, target: &str) {
        self.data
            .insert(PREVIEW_KEY.into(), toml::Value::String(target.to_string()));
    }

    pub fn sample(&self, binding: &Binding, t: f32) -> f32 {
        let c = self
            .get_curve(&binding.curve)
            .map_or(t, |c| c.eval(t.clamp(0.0, 1.0)));
        let c = if binding.invert { 1.0 - c } else { c };
        let k = binding
            .param
            .as_deref()
            .and_then(|p| self.get(p))
            .unwrap_or(1.0);
        c * binding.scale * k
    }

    pub fn get(&self, key: &str) -> Option<f32> {
        self.params
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, p)| p.value)
    }

    pub fn get_curve(&self, key: &str) -> Option<Curve> {
        self.curves.iter().find(|(k, _)| k == key).map(|(_, c)| *c)
    }

    pub fn preview_seconds(&self) -> f32 {
        self.duration
            .as_ref()
            .filter(|d| d.tunable.is_none())
            .and_then(|d| self.get(&d.key).map(|v| d.seconds(v)))
            .unwrap_or(1.0)
            .max(0.05)
    }

    fn saved(&self) -> Saved {
        Saved {
            curves: self.curves.iter().cloned().collect(),
            params: self
                .params
                .iter()
                .map(|(k, p)| (k.clone(), clean(p.value)))
                .collect(),
            data: self.data.clone(),
        }
    }

    fn missing(&self, saved: &Saved) -> Vec<String> {
        let curves = self
            .curves
            .iter()
            .filter(|(k, _)| !saved.curves.contains_key(k))
            .map(|(k, _)| k.clone());
        let params = self
            .params
            .iter()
            .filter(|(k, _)| !saved.params.contains_key(k))
            .map(|(k, _)| k.clone());
        curves.chain(params).collect()
    }

    fn apply(&mut self, saved: &Saved) {
        self.data = saved.data.clone();
        for (k, c) in &mut self.curves {
            if let Some(s) = saved.curves.get(k) {
                *c = *s;
            }
        }
        for (k, p) in &mut self.params {
            if let Some(v) = saved.params.get(k) {
                p.value = *v as f32;
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    params: BTreeMap<String, f64>,
    #[serde(default)]
    curves: BTreeMap<String, Curve>,
    #[serde(default, flatten)]
    data: toml::Table,
}

#[derive(Resource, Default)]
pub struct Tunables {
    dir: String,
    entries: Vec<Tunable>,
    defaults: Vec<Tunable>,
    saved: BTreeMap<String, Saved>,
    paths: BTreeMap<String, PathBuf>,
    stamp: Option<SystemTime>,
    primed: bool,
    version: u64,
}

pub fn slug(category: &str) -> String {
    category
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' => 'a',
            'é' | 'ê' => 'e',
            'í' => 'i',
            'ó' | 'ô' | 'õ' => 'o',
            'ú' => 'u',
            'ç' => 'c',
            c if c.is_ascii_alphanumeric() => c.to_ascii_lowercase(),
            _ => '_',
        })
        .collect()
}

impl Tunables {
    pub fn new(dir: &str) -> Self {
        let mut t = Tunables {
            dir: dir.to_string(),
            ..Default::default()
        };
        t.load();
        t
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn dir(&self) -> &str {
        &self.dir
    }

    pub fn touch(&mut self) {
        self.version += 1;
    }

    pub fn saved_names(&self, prefix: &str) -> Vec<String> {
        self.saved
            .keys()
            .filter(|k| k.starts_with(prefix))
            .cloned()
            .collect()
    }

    pub fn has_entry(&self, name: &str) -> bool {
        self.find(name)
            .zip(self.saved.get(name))
            .is_some_and(|(t, s)| t.missing(s).is_empty())
    }

    pub fn define(&mut self, tunable: Tunable) {
        let mut live = tunable;
        match self.saved.get(&live.name) {
            Some(s) => {
                let missing = live.missing(s);
                if !missing.is_empty() {
                    log::warn!(
                        "animation {}: missing {missing:?} in {}",
                        live.name,
                        self.dir
                    );
                }
                live.apply(s);
            }
            None => log::warn!("animation {}: no entry in {}", live.name, self.dir),
        }
        self.defaults.retain(|t| t.name != live.name);
        self.defaults.push(live.clone());
        match self.entries.iter_mut().find(|t| t.name == live.name) {
            Some(slot) => *slot = live,
            None => self.entries.push(live),
        }
        self.version += 1;
    }

    pub fn entries(&self) -> &[Tunable] {
        &self.entries
    }

    pub fn categories(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for t in &self.entries {
            if !out.contains(&t.category) {
                out.push(t.category.clone());
            }
        }
        out
    }

    pub fn find(&self, name: &str) -> Option<&Tunable> {
        self.entries.iter().find(|t| t.name == name)
    }

    pub fn find_mut(&mut self, name: &str) -> Option<&mut Tunable> {
        self.version += 1;
        self.entries.iter_mut().find(|t| t.name == name)
    }

    pub fn param(&self, name: &str, key: &str) -> Option<f32> {
        self.find(name).and_then(|t| t.get(key))
    }

    pub fn seconds(&self, name: &str) -> Option<f32> {
        let d = self.find(name)?.duration.clone()?;
        let v = self.param(d.owner(name), &d.key)?;
        Some(d.seconds(v).max(0.05))
    }

    pub fn duration_range(&self, name: &str) -> Option<(f32, f32)> {
        let d = self.find(name)?.duration.clone()?;
        let p = self
            .find(d.owner(name))?
            .params
            .iter()
            .find(|(k, _)| *k == d.key)?
            .1;
        let (a, b) = (d.seconds(p.min), d.seconds(p.max));
        Some((a.min(b), a.max(b)))
    }

    pub fn set_seconds(&mut self, name: &str, seconds: f32) -> Option<String> {
        let d = self.find(name)?.duration.clone()?;
        let owner = d.owner(name).to_string();
        let value = d.value_for(seconds);
        let t = self.find_mut(&owner)?;
        let (_, p) = t.params.iter_mut().find(|(k, _)| *k == d.key)?;
        p.value = value.clamp(p.min, p.max);
        Some(owner)
    }

    pub fn curve(&self, name: &str, key: &str) -> Option<Curve> {
        self.find(name).and_then(|t| t.get_curve(key))
    }

    pub fn eval(&self, name: &str, key: &str, t: f32) -> Option<f32> {
        self.curve(name, key).map(|c| c.eval(t))
    }

    pub fn is_default(&self, name: &str) -> bool {
        self.find(name) == self.defaults.iter().find(|t| t.name == name)
    }

    pub fn is_saved(&self, name: &str) -> bool {
        let Some(t) = self.find(name) else {
            return true;
        };
        match self.saved.get(name) {
            Some(s) => {
                let mut copy = t.clone();
                copy.apply(s);
                copy == *t
                    && t.curves.iter().all(|(k, _)| s.curves.contains_key(k))
                    && t.params.iter().all(|(k, _)| s.params.contains_key(k))
            }
            None => self.is_default(name),
        }
    }

    pub fn reset(&mut self, name: &str) {
        let Some(d) = self.defaults.iter().find(|t| t.name == name).cloned() else {
            return;
        };
        if let Some(slot) = self.entries.iter_mut().find(|t| t.name == name) {
            *slot = d;
        }
        self.version += 1;
    }

    pub fn revert(&mut self, name: &str) {
        self.reset(name);
        if let Some(s) = self.saved.get(name).cloned()
            && let Some(slot) = self.entries.iter_mut().find(|t| t.name == name)
        {
            slot.apply(&s);
        }
    }

    pub fn path_for(&self, name: &str) -> PathBuf {
        if let Some(p) = self.paths.get(name) {
            return p.clone();
        }
        let category = self
            .find(name)
            .map(|t| slug(&t.category))
            .unwrap_or_default();
        Path::new(&self.dir)
            .join(category)
            .join(format!("{name}.toml"))
    }

    fn files(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = crate::assets::read_dir_all(&self.dir)
            .unwrap_or_default()
            .into_iter()
            .filter(|p| p.extension().is_some_and(|e| e == "toml"))
            .collect();
        files.sort();
        files
    }

    fn stamp_now(&self) -> Option<SystemTime> {
        let mut latest = crate::assets::modified(&self.dir);
        for p in self.files() {
            if let Some(m) = crate::assets::modified(&p) {
                latest = Some(latest.map_or(m, |l| l.max(m)));
            }
        }
        latest
    }

    pub fn load(&mut self) {
        self.saved.clear();
        self.paths.clear();
        for path in self.files() {
            let Some(name) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_string)
            else {
                continue;
            };
            let parsed = crate::assets::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|t| toml::from_str::<Saved>(&t).map_err(|e| e.to_string()));
            match parsed {
                Ok(s) => {
                    if let Some(old) = self.paths.get(&name) {
                        log::warn!(
                            "animation `{name}`: {} duplicates {}",
                            path.display(),
                            old.display()
                        );
                    }
                    self.saved.insert(name.clone(), s);
                    self.paths.insert(name, path);
                }
                Err(e) => log::error!("animation {}: {e}", path.display()),
            }
        }
        let defaults = self.defaults.clone();
        self.entries = defaults
            .into_iter()
            .map(|mut t| {
                if let Some(s) = self.saved.get(&t.name) {
                    t.apply(s);
                }
                t
            })
            .collect();
        self.stamp = self.stamp_now();
        self.version += 1;
    }

    pub fn save(&mut self, name: &str) -> Result<PathBuf, String> {
        let saved = self
            .find(name)
            .map(Tunable::saved)
            .ok_or_else(|| format!("unknown animation `{name}`"))?;
        let path = self.path_for(name);
        let text = toml::to_string(&saved).map_err(|e| e.to_string())?;
        write(&path, &text)?;
        self.saved.insert(name.to_string(), saved);
        self.paths.insert(name.to_string(), path.clone());
        self.stamp = self.stamp_now();
        Ok(path)
    }

    fn changed_on_disk(&mut self) -> bool {
        let now = self.stamp_now();
        let primed = self.primed;
        self.primed = true;
        if !primed {
            self.stamp = now;
            return false;
        }
        now != self.stamp
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, text).map_err(|e| e.to_string())
}

#[cfg(target_arch = "wasm32")]
fn write(_path: &Path, _text: &str) -> Result<(), String> {
    Err("saving is not available on the web".to_string())
}

pub fn tunables_hot_reload(world: &mut World) -> SysResult {
    let Ok(t) = world.resource_mut::<Tunables>() else {
        return Ok(());
    };
    if t.changed_on_disk() {
        log::debug!("hot-reload animations");
        t.load();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::Ease;

    fn scratch(tag: &str) -> String {
        let dir = std::env::temp_dir().join(format!("tunables-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.to_string_lossy().to_string()
    }

    #[test]
    fn saved_values_load_and_survive_reload() {
        let dir = scratch("save");
        let def = || {
            Tunable::new("a", "Shader", "A")
                .curve("c")
                .param("x", 0.0, 2.0)
        };
        let mut t = Tunables::new(&dir);
        t.define(def());
        assert!(!t.has_entry("a"));
        if let Some(e) = t.find_mut("a") {
            e.params[0].1.value = 1.5;
            e.curves[0].1 = Curve::Ease(Ease::OutCubic);
            e.data.insert("extra".into(), toml::Value::Integer(3));
        }
        let path = t.save("a").unwrap();
        assert!(path.ends_with("shader/a.toml"), "{}", path.display());
        assert!(t.is_saved("a"));
        let mut again = Tunables::new(&dir);
        again.define(def());
        assert!(again.has_entry("a"));
        assert_eq!(again.param("a", "x"), Some(1.5));
        assert_eq!(again.curve("a", "c"), Some(Curve::Ease(Ease::OutCubic)));
        assert_eq!(
            again.find("a").unwrap().data.get("extra"),
            Some(&toml::Value::Integer(3))
        );
        assert_eq!(again.saved_names("a"), vec!["a".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
