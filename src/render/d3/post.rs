use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::ecs::prelude::*;

use super::shader::{MATERIAL_FLOATS, ParamField, ParamSpec, pack_params, reflect_params};

pub const FULLSCREEN_VERTEX: &str = r#"
#version 450
layout(location = 0) out vec2 v_uv;
void main() {
    vec2 p = vec2(float((gl_VertexIndex << 1) & 2), float(gl_VertexIndex & 2));
    gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
    v_uv = vec2(p.x, 1.0 - p.y);
}
"#;

pub const PASSTHROUGH_FRAGMENT: &str = r#"
#version 450
layout(set = 0, binding = 0) uniform texture2D scene_tex;
layout(set = 0, binding = 1) uniform sampler scene_samp;
layout(location = 0) in vec2 v_uv;
layout(location = 0) out vec4 frag_out;
void main() {
    frag_out = texture(sampler2D(scene_tex, scene_samp), v_uv);
}
"#;

const POST_PRELUDE: &str = r#"#version 450
layout(set = 0, binding = 0) uniform texture2D scene_tex;
layout(set = 0, binding = 1) uniform sampler scene_samp;
layout(set = 0, binding = 2) uniform Globals { vec4 res_time; vec4 cam; } globals;
layout(set = 0, binding = 3) uniform texture2D depth_tex;
layout(location = 0) in vec2 v_uv;
layout(location = 0) out vec4 frag_out;
#define scene sampler2D(scene_tex, scene_samp)
#define u_resolution (globals.res_time.xy)
#define u_texel (1.0 / globals.res_time.xy)
#define u_time (globals.res_time.z)
#define u_near (globals.cam.x)
#define u_far (globals.cam.y)
float depth_raw(vec2 uv) {
    return texture(sampler2D(depth_tex, scene_samp), uv).r;
}
float depth_linear(vec2 uv) {
    return depth_raw(uv);
}
"#;

const POST_MAIN: &str = r#"
void main() {
    frag_out = post(v_uv);
}
"#;

pub const FXAA: &str = "engine/fxaa";

const FXAA_SOURCE: &str = r#"
const float LEAST = 0.0312;
const float PART = 0.125;
const float REACH = 8.0;

float brightness(vec3 c) {
    return sqrt(dot(clamp(c, 0.0, 1.0), vec3(0.299, 0.587, 0.114)));
}

float at(vec2 uv) {
    return brightness(textureLod(scene, uv, 0.0).rgb);
}

vec4 post(vec2 uv) {
    vec4 here = textureLod(scene, uv, 0.0);
    float m = brightness(here.rgb);
    float nw = at(uv + vec2(-1.0, -1.0) * u_texel);
    float ne = at(uv + vec2(1.0, -1.0) * u_texel);
    float sw = at(uv + vec2(-1.0, 1.0) * u_texel);
    float se = at(uv + vec2(1.0, 1.0) * u_texel);
    float low = min(m, min(min(nw, ne), min(sw, se)));
    float high = max(m, max(max(nw, ne), max(sw, se)));
    if (high - low < max(LEAST, high * PART)) {
        return here;
    }
    vec2 way = vec2((sw + se) - (nw + ne), (nw + sw) - (ne + se));
    float softer = max((nw + ne + sw + se) * 0.03125, 0.0078125);
    float scale = 1.0 / (min(abs(way.x), abs(way.y)) + softer);
    way = clamp(way * scale, -REACH, REACH) * u_texel;
    vec3 near = 0.5 * (textureLod(scene, uv - way / 6.0, 0.0).rgb
        + textureLod(scene, uv + way / 6.0, 0.0).rgb);
    vec3 far = 0.5 * near + 0.25 * (textureLod(scene, uv - way * 0.5, 0.0).rgb
        + textureLod(scene, uv + way * 0.5, 0.0).rgb);
    float b = brightness(far);
    return vec4(b < low || b > high ? near : far, here.a);
}
"#;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PostResolution {
    #[default]
    Scene,
    Output,
}

const RESOLUTION_PRAGMA: &str = "#pragma resolution";

fn split_resolution(source: &str) -> (String, Option<PostResolution>) {
    let mut found = None;
    let mut kept = String::with_capacity(source.len());
    for line in source.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(RESOLUTION_PRAGMA) {
            let value = rest
                .trim()
                .trim_start_matches('(')
                .trim_end_matches(')')
                .trim();
            match value {
                "scene" => found = Some(PostResolution::Scene),
                "output" => found = Some(PostResolution::Output),
                other => log::error!("post shader: unknown resolution `{other}`"),
            }
            kept.push('\n');
            continue;
        }
        kept.push_str(line);
        kept.push('\n');
    }
    (kept, found)
}

pub fn output_split(resolutions: impl IntoIterator<Item = PostResolution>) -> usize {
    let mut count = 0;
    for r in resolutions {
        if r == PostResolution::Output {
            return count;
        }
        count += 1;
    }
    count
}

struct PostEntry {
    fragment: String,
    params: Vec<ParamField>,
    path: String,
    mtime: Option<std::time::SystemTime>,
    resolution: PostResolution,
}

fn post_mtime(path: &str) -> Option<std::time::SystemTime> {
    crate::assets::modified(path)
}

#[derive(Resource, Default)]
pub struct PostRegistry {
    entries: Vec<PostEntry>,
    by_name: HashMap<String, u32>,
}

impl PostRegistry {
    pub fn resolve(&mut self, path: &str) -> Option<u32> {
        if let Some(&handle) = self.by_name.get(path) {
            return Some(handle);
        }
        let source = match path {
            FXAA => Ok(FXAA_SOURCE.to_string()),
            _ => crate::assets::read_to_string(path),
        };
        let source = match source {
            Ok(s) => s,
            Err(e) => {
                log::error!("post shader `{path}`: {e}");
                return None;
            }
        };
        let (source, resolution) = split_resolution(&source);
        let fragment = format!("{POST_PRELUDE}\n{source}{POST_MAIN}");
        let params = reflect_params(&fragment);
        let handle = self.entries.len() as u32;
        self.entries.push(PostEntry {
            fragment,
            params,
            mtime: post_mtime(path),
            path: path.to_string(),
            resolution: resolution.unwrap_or_default(),
        });
        self.by_name.insert(path.to_string(), handle);
        Some(handle)
    }

    pub fn reload_changed(&mut self) -> Vec<usize> {
        let mut changed = Vec::new();
        for (i, entry) in self.entries.iter_mut().enumerate() {
            let mtime = post_mtime(&entry.path);
            if mtime == entry.mtime {
                continue;
            }
            entry.mtime = mtime;
            if let Ok(source) = crate::assets::read_to_string(&entry.path) {
                let (source, resolution) = split_resolution(&source);
                if let Some(resolution) = resolution {
                    entry.resolution = resolution;
                }
                let fragment = format!("{POST_PRELUDE}\n{source}{POST_MAIN}");
                entry.params = reflect_params(&fragment);
                entry.fragment = fragment;
                changed.push(i);
            }
        }
        changed
    }

    pub fn pack(
        &self,
        handle: u32,
        values: &BTreeMap<String, ParamSpec>,
    ) -> [f32; MATERIAL_FLOATS] {
        match self.entries.get(handle as usize) {
            Some(entry) => pack_params(&entry.params, [0.0; MATERIAL_FLOATS], values),
            None => [0.0; MATERIAL_FLOATS],
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn fragment_source(&self, handle: usize) -> &str {
        &self.entries[handle].fragment
    }

    pub fn has_params(&self, handle: usize) -> bool {
        !self.entries[handle].params.is_empty()
    }

    pub fn resolution(&self, handle: u32) -> PostResolution {
        self.entries
            .get(handle as usize)
            .map(|e| e.resolution)
            .unwrap_or_default()
    }

    pub fn set_resolution(&mut self, handle: u32, resolution: PostResolution) {
        if let Some(entry) = self.entries.get_mut(handle as usize) {
            entry.resolution = resolution;
        }
    }
}

#[derive(Clone, Copy)]
pub struct PostPass {
    pub shader: u32,
    pub params: [f32; MATERIAL_FLOATS],
}

#[derive(Resource, Default)]
pub struct PostChain {
    pub passes: Arc<[PostPass]>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::naga;

    fn validate(src: &str, stage: naga::ShaderStage) {
        let opts = naga::front::glsl::Options::from(stage);
        let m = naga::front::glsl::Frontend::default()
            .parse(&opts, src)
            .unwrap_or_else(|e| panic!("parse: {e:?}"));
        let mut v = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        );
        v.validate(&m).unwrap_or_else(|e| panic!("validate: {e:?}"));
    }

    #[test]
    fn post_snippet_is_wrapped_and_compiles() {
        validate(FULLSCREEN_VERTEX, naga::ShaderStage::Vertex);
        let user = "layout(set = 1, binding = 0) uniform Material { float amount; } mat;\n\
                    vec4 post(vec2 uv) { return texture(scene, uv) * mat.amount + u_time + u_texel.x; }";
        let fragment = format!("{POST_PRELUDE}\n{user}{POST_MAIN}");
        let fields = reflect_params(&fragment);
        assert_eq!(fields.len(), 1);
        validate(&fragment, naga::ShaderStage::Fragment);
    }

    #[test]
    fn the_fxaa_pass_needs_no_file_and_compiles() {
        let mut registry = PostRegistry::default();
        let pass = registry.resolve(FXAA).unwrap();
        validate(
            registry.fragment_source(pass as usize),
            naga::ShaderStage::Fragment,
        );
        assert!(registry.reload_changed().is_empty());
    }

    #[test]
    fn resolution_pragma_is_read_and_stripped() {
        let src = "#pragma resolution(output)\nvec4 post(vec2 uv) { return texture(scene, uv); }\n";
        let (kept, found) = split_resolution(src);
        assert_eq!(found, Some(PostResolution::Output));
        assert!(!kept.contains("pragma"));
        assert_eq!(kept.lines().count(), src.lines().count());
        validate(
            &format!("{POST_PRELUDE}\n{kept}{POST_MAIN}"),
            naga::ShaderStage::Fragment,
        );
        let (_, found) = split_resolution("  #pragma resolution scene\n");
        assert_eq!(found, Some(PostResolution::Scene));
        let (kept, found) = split_resolution("vec4 post(vec2 uv) { return vec4(0.0); }\n");
        assert_eq!(found, None);
        assert!(kept.contains("post"));
    }

    #[test]
    fn chain_splits_at_the_first_output_pass() {
        use PostResolution::{Output, Scene};
        assert_eq!(output_split([]), 0);
        assert_eq!(output_split([Scene, Scene]), 2);
        assert_eq!(output_split([Scene, Output, Scene]), 1);
        assert_eq!(output_split([Output, Scene]), 0);
    }

    #[test]
    fn resolution_defaults_to_scene_and_can_be_set() {
        let mut reg = PostRegistry::default();
        reg.entries.push(PostEntry {
            fragment: String::new(),
            params: Vec::new(),
            path: "x".into(),
            mtime: None,
            resolution: PostResolution::default(),
        });
        assert_eq!(reg.resolution(0), PostResolution::Scene);
        reg.set_resolution(0, PostResolution::Output);
        assert_eq!(reg.resolution(0), PostResolution::Output);
        assert_eq!(reg.resolution(9), PostResolution::Scene);
    }
}
