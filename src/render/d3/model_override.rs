use glam::{EulerRot, Mat3, Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};

use super::components::{Blend, Faces, Material, Shader};
use super::view::Vertex;
use crate::color::Color;

pub const SHADERS: [&str; 2] = ["unlit", "lit"];
pub const BLENDS: [&str; 3] = ["opaque", "additive", "alpha"];
pub const FACES: [&str; 3] = ["front", "back", "both"];

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
pub struct PartOverride {
    pub slot: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f32; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub faces: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metallic: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emissive: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emissive_strength: Option<f32>,
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
pub struct ModelOverride {
    #[serde(default, rename = "part", skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<PartOverride>,
}

pub fn sidecar_path(model: &str) -> String {
    format!("{model}.toml")
}

fn shader_of(name: &str) -> Option<Shader> {
    match name {
        "unlit" => Some(Shader::UNLIT),
        "lit" => Some(Shader::LIT),
        _ => None,
    }
}

fn blend_of(name: &str) -> Option<Blend> {
    match name {
        "opaque" => Some(Blend::Opaque),
        "additive" => Some(Blend::Additive),
        "alpha" => Some(Blend::Alpha),
        _ => None,
    }
}

fn faces_of(name: &str) -> Option<Faces> {
    match name {
        "front" => Some(Faces::Front),
        "back" => Some(Faces::Back),
        "both" => Some(Faces::Both),
        _ => None,
    }
}

pub fn shader_name(shader: Shader) -> &'static str {
    if shader == Shader::UNLIT {
        "unlit"
    } else {
        "lit"
    }
}

pub fn blend_name(blend: Blend) -> &'static str {
    match blend {
        Blend::Opaque => "opaque",
        Blend::Additive => "additive",
        Blend::Alpha => "alpha",
    }
}

pub fn faces_name(faces: Faces) -> &'static str {
    match faces {
        Faces::Front => "front",
        Faces::Back => "back",
        Faces::Both => "both",
    }
}

impl PartOverride {
    pub fn new(slot: usize, name: &str) -> Self {
        PartOverride {
            slot,
            name: Some(name.to_string()),
            ..Default::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        PartOverride {
            slot: self.slot,
            name: self.name.clone(),
            occurrence: self.occurrence,
            ..Default::default()
        } == *self
    }

    pub fn material(&self, base: Material) -> Material {
        let mut m = base;
        if let Some([r, g, b, a]) = self.color {
            m.color = Color::new(r, g, b, a);
        }
        if let Some(s) = self.shader.as_deref().and_then(shader_of) {
            m.shader = s;
        }
        if let Some(b) = self.blend.as_deref().and_then(blend_of) {
            m.blend = b;
        }
        if let Some(f) = self.faces.as_deref().and_then(faces_of) {
            m.faces = f;
        }
        if let Some(v) = self.metallic {
            m.metallic = v;
        }
        if let Some(v) = self.roughness {
            m.roughness = v;
        }
        if self.emissive.is_some() || self.emissive_strength.is_some() {
            let [r, g, b] = self.emissive.unwrap_or([1.0; 3]);
            let [lr, lg, lb, _] = Color::new(r, g, b, 1.0).to_array();
            let k = self.emissive_strength.unwrap_or(1.0);
            m.emissive = [lr * k, lg * k, lb * k];
        }
        m
    }

    pub fn has_transform(&self) -> bool {
        self.position.is_some() || self.rotation.is_some() || self.scale.is_some()
    }

    pub fn matrix(&self, pivot: Vec3) -> Mat4 {
        let position = Vec3::from_array(self.position.unwrap_or([0.0; 3]));
        let [x, y, z] = self.rotation.unwrap_or([0.0; 3]).map(f32::to_radians);
        let rotation = Quat::from_euler(EulerRot::YXZ, y, x, z);
        let scale = Vec3::from_array(self.scale.unwrap_or([1.0; 3]));
        Mat4::from_translation(position + pivot)
            * Mat4::from_scale_rotation_translation(scale, rotation, Vec3::ZERO)
            * Mat4::from_translation(-pivot)
    }
}

impl ModelOverride {
    pub fn parse(src: &str) -> Option<Self> {
        toml::from_str(src).ok()
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }

    pub fn load(model: &str) -> Option<Self> {
        let src = crate::assets::read_to_string(sidecar_path(model)).ok()?;
        let parsed = Self::parse(&src);
        if parsed.is_none() {
            log::error!("bad model override {}", sidecar_path(model));
        }
        parsed
    }

    pub fn part(&self, slot: usize) -> Option<&PartOverride> {
        self.parts.iter().find(|p| p.slot == slot)
    }

    pub fn part_mut(&mut self, slot: usize, name: &str) -> &mut PartOverride {
        let at = match self.parts.iter().position(|p| p.slot == slot) {
            Some(at) => at,
            None => {
                self.parts.push(PartOverride::new(slot, name));
                self.parts.sort_by_key(|p| p.slot);
                self.parts.iter().position(|p| p.slot == slot).unwrap_or(0)
            }
        };
        &mut self.parts[at]
    }

    pub fn resolve(&self, model: &str, names: &[String]) -> Self {
        let mut parts: Vec<PartOverride> = Vec::new();
        for p in &self.parts {
            let at = match p.name.as_deref().filter(|n| !n.is_empty()) {
                Some(name) => {
                    let hits: Vec<usize> = names
                        .iter()
                        .enumerate()
                        .filter(|(_, n)| *n == name)
                        .map(|(i, _)| i)
                        .collect();
                    let hit = hits.get(p.occurrence.unwrap_or(0)).copied();
                    if hit.is_none() {
                        log::warn!("model override {model}: part '{name}' not found, ignored");
                    }
                    hit
                }
                None => (p.slot < names.len()).then_some(p.slot),
            };
            if let Some(slot) = at
                && !parts.iter().any(|q| q.slot == slot)
            {
                parts.push(PartOverride { slot, ..p.clone() });
            }
        }
        parts.sort_by_key(|p| p.slot);
        ModelOverride { parts }
    }

    pub fn named(&self, names: &[String]) -> Self {
        let parts = self
            .parts
            .iter()
            .map(|p| {
                let name = names.get(p.slot).filter(|n| !n.is_empty());
                let before = name.map_or(0, |n| names[..p.slot].iter().filter(|x| *x == n).count());
                PartOverride {
                    name: name.cloned().or_else(|| p.name.clone()),
                    occurrence: (before > 0).then_some(before),
                    ..p.clone()
                }
            })
            .collect();
        ModelOverride { parts }
    }

    pub fn pruned(&self) -> Self {
        ModelOverride {
            parts: self
                .parts
                .iter()
                .filter(|p| !p.is_empty())
                .cloned()
                .collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.parts.iter().all(PartOverride::is_empty)
    }
}

pub fn pivot_of(verts: &[Vertex]) -> Vec3 {
    if verts.is_empty() {
        return Vec3::ZERO;
    }
    let (lo, hi) = verts.iter().fold(
        (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
        |(lo, hi), v| {
            let p = Vec3::from_array(v.position);
            (lo.min(p), hi.max(p))
        },
    );
    (lo + hi) * 0.5
}

pub fn transform_vertices(verts: &[Vertex], m: Mat4) -> Vec<Vertex> {
    let normal = Mat3::from_mat4(m).inverse().transpose();
    verts
        .iter()
        .map(|v| Vertex {
            position: m.transform_point3(Vec3::from_array(v.position)).to_array(),
            normal: (normal * Vec3::from_array(v.normal))
                .normalize_or_zero()
                .to_array(),
            ..*v
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidecar_round_trips_and_applies() {
        let mut ov = ModelOverride::default();
        {
            let p = ov.part_mut(1, "Body");
            p.color = Some([0.5, 0.25, 1.0, 1.0]);
            p.shader = Some("unlit".into());
            p.blend = Some("additive".into());
            p.faces = Some("both".into());
            p.roughness = Some(0.3);
            p.position = Some([0.0, 1.0, 0.0]);
            p.scale = Some([2.0, 2.0, 2.0]);
        }
        ov.part_mut(0, "Empty");
        let text = ov.pruned().to_toml();
        let back = ModelOverride::parse(&text).unwrap();
        assert_eq!(back, ov.pruned());
        assert_eq!(back.parts.len(), 1);
        assert!(back.part(0).is_none());

        let part = back.part(1).unwrap();
        let m = part.material(Material::LIT);
        assert_eq!(m.color.to_array()[3], 1.0);
        assert_eq!(m.color.g, 0.25);
        assert!(m.shader == Shader::UNLIT);
        assert!(m.blend == Blend::Additive);
        assert!(m.faces == Faces::Both);
        assert_eq!(m.roughness, 0.3);

        let verts = [
            Vertex {
                position: [-1.0, 0.0, 0.0],
                normal: [0.0, 1.0, 0.0],
                color: [1.0; 4],
                uv: [0.0, 0.0],
            },
            Vertex {
                position: [1.0, 0.0, 0.0],
                normal: [0.0, 1.0, 0.0],
                color: [1.0; 4],
                uv: [0.0, 0.0],
            },
        ];
        let pivot = pivot_of(&verts);
        let out = transform_vertices(&verts, part.matrix(pivot));
        assert_eq!(out[0].position, [-2.0, 1.0, 0.0]);
        assert_eq!(out[1].position, [2.0, 1.0, 0.0]);
        assert_eq!(out[0].normal, [0.0, 1.0, 0.0]);
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parts_match_by_name_after_reorder() {
        let mut ov = ModelOverride::default();
        ov.part_mut(0, "Lid").roughness = Some(0.2);
        ov.part_mut(2, "Bolt").metallic = Some(1.0);
        let saved = ov.named(&names(&["Lid", "Bolt", "Bolt"]));
        let text = saved.to_toml();
        let back = ModelOverride::parse(&text).unwrap();
        let moved = back.resolve("m.glb", &names(&["Bolt", "Bolt", "Base", "Lid"]));
        assert_eq!(moved.part(3).and_then(|p| p.roughness), Some(0.2));
        assert_eq!(moved.part(1).and_then(|p| p.metallic), Some(1.0));
        assert!(moved.part(0).is_none());
    }

    #[test]
    fn renamed_part_applies_nothing() {
        let mut ov = ModelOverride::default();
        ov.part_mut(0, "Lid").roughness = Some(0.2);
        let moved = ov.resolve("m.glb", &names(&["Cover", "Body"]));
        assert!(moved.parts.is_empty());
    }

    #[test]
    fn emissive_adds_linear_strength() {
        let p = PartOverride {
            emissive: Some([1.0, 0.0, 0.0]),
            emissive_strength: Some(2.0),
            ..Default::default()
        };
        assert_eq!(p.material(Material::LIT).emissive, [2.0, 0.0, 0.0]);
        assert_eq!(Material::LIT.emissive, [0.0; 3]);
    }

    #[test]
    fn missing_or_empty_sidecar_changes_nothing() {
        let ov = ModelOverride::parse("").unwrap();
        assert!(ov.is_empty());
        assert!(ov.part(0).is_none());
        let m = PartOverride::default().material(Material::LIT);
        assert_eq!(m.color.to_array(), Material::LIT.color.to_array());
        assert_eq!(PartOverride::default().matrix(Vec3::ONE), Mat4::IDENTITY);
    }
}
