use glam::Vec3;

use tungstengine::scene::{GameObjDef, SceneFile, component_type};

fn number(v: &toml::Value) -> Option<f64> {
    v.as_float().or_else(|| v.as_integer().map(|i| i as f64))
}

fn triple(t: &toml::Table, key: &str) -> Option<[f64; 3]> {
    let a = t.get(key)?.as_array()?;
    match a.as_slice() {
        [x, y, z] => Some([number(x)?, number(y)?, number(z)?]),
        _ => None,
    }
}

fn transform_table(def: &GameObjDef) -> Option<&toml::Table> {
    def.components
        .iter()
        .find(|c| component_type(c) == Some("transform"))
        .and_then(|c| c.as_table())
}

fn round4(v: f32) -> f64 {
    let r = (v as f64 * 1e4).round() / 1e4;
    if r == 0.0 { 0.0 } else { r }
}

fn floats(v: Vec3) -> toml::Value {
    toml::Value::Array(
        v.to_array()
            .iter()
            .map(|&x| toml::Value::Float(round4(x)))
            .collect(),
    )
}

pub fn apply_pose(def: &mut GameObjDef, pos: Vec3, rot: Vec3, scale: Vec3) {
    let slot = def
        .components
        .iter_mut()
        .find(|c| component_type(c) == Some("transform"));
    let table = match slot {
        Some(toml::Value::Table(t)) => t,
        _ => {
            let mut t = toml::Table::new();
            t.insert("type".into(), toml::Value::String("transform".into()));
            def.components.insert(0, toml::Value::Table(t));
            match &mut def.components[0] {
                toml::Value::Table(t) => t,
                _ => return,
            }
        }
    };
    table.insert("position".into(), floats(pos));
    if rot != Vec3::ZERO || table.contains_key("rotation") {
        table.insert("rotation".into(), floats(rot));
        table.remove("look_at");
    }
    if scale != Vec3::ONE {
        table.insert("scale".into(), floats(scale));
    } else {
        table.remove("scale");
    }
}

fn fmt_pos(v: f64) -> String {
    let r = (v * 1e4).round() / 1e4;
    let r = if r == 0.0 { 0.0 } else { r };
    format!("{r:.4}")
}

fn fmt_rot(v: f64) -> String {
    let r = (v * 1e4).round() / 1e4;
    let r = if r == 0.0 { 0.0 } else { r };
    format!("{r:?}")
}

fn compact(obj: &GameObjDef, table: &str) -> Option<String> {
    if !obj.key.is_empty()
        || obj.name.is_some()
        || !obj.children.is_empty()
        || !obj.removed.is_empty()
        || !obj.removed_children.is_empty()
        || obj.prefab_child.is_some()
        || obj.components.len() != 1
    {
        return None;
    }
    let from = obj.from?;
    let t = transform_table(obj)?;
    if t.keys()
        .any(|k| !matches!(k.as_str(), "type" | "position" | "rotation" | "scale"))
    {
        return None;
    }
    let p = triple(t, "position")?;
    let mut out = format!(
        "[[{table}]]\nid = \"{}\"\nfrom = \"{from}\"\n\n[[{table}.component]]\ntype = \"transform\"\nposition = [{}, {}, {}]\n",
        obj.id,
        fmt_pos(p[0]),
        fmt_pos(p[1]),
        fmt_pos(p[2]),
    );
    if t.contains_key("rotation") {
        let r = triple(t, "rotation")?;
        out.push_str(&format!(
            "rotation = [{}, {}, {}]\n",
            fmt_rot(r[0]),
            fmt_rot(r[1]),
            fmt_rot(r[2])
        ));
    }
    if t.contains_key("scale") {
        let s = triple(t, "scale")?;
        out.push_str(&format!(
            "scale = [{}, {}, {}]\n",
            fmt_pos(s[0]),
            fmt_pos(s[1]),
            fmt_pos(s[2])
        ));
    }
    Some(out)
}

fn group(obj: &GameObjDef) -> Option<String> {
    if obj.from.is_some()
        || obj.children.is_empty()
        || !obj.components.is_empty()
        || !obj.removed.is_empty()
        || !obj.removed_children.is_empty()
        || obj.prefab_child.is_some()
    {
        return None;
    }
    let mut out = format!("[[object]]\nid = \"{}\"\n", obj.id);
    if !obj.key.is_empty() {
        out.push_str(&format!("key = {}\n", toml::Value::String(obj.key.clone())));
    }
    if let Some(name) = &obj.name {
        out.push_str(&format!("name = {}\n", toml::Value::String(name.clone())));
    }
    for child in &obj.children {
        out.push('\n');
        out.push_str(&compact(child, "object.child")?);
    }
    Some(out)
}

fn verbose(obj: &GameObjDef) -> String {
    let mut table = toml::Table::new();
    match toml::Value::try_from(vec![obj.clone()]) {
        Ok(v) => {
            table.insert("object".into(), v);
        }
        Err(e) => log::error!("scene format: {e}"),
    }
    toml::to_string(&table).unwrap_or_default()
}

pub fn format_scene(scene: &SceneFile) -> String {
    let mut blocks = Vec::new();
    if !scene.header.is_empty() {
        blocks.push(toml::to_string(&scene.header).unwrap_or_default());
    }
    for obj in &scene.objects {
        blocks.push(
            compact(obj, "object")
                .or_else(|| group(obj))
                .unwrap_or_else(|| verbose(obj)),
        );
    }
    blocks.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "[[object]]
id = \"34a75bc7-f0ef-50a6-8917-41586eb57284\"
from = \"25f3868d-b903-5273-b8a8-cea9e3cb2aad\"

[[object.component]]
type = \"transform\"
position = [0.0000, 0.0080, 19.8000]
rotation = [0.0, 0.0, 0.0]

[[object]]
id = \"a04d4649-5d6b-5073-98d5-7b6831e8718c\"
from = \"6654eb2e-635f-52e5-a3a3-9b04765d210b\"

[[object.component]]
type = \"transform\"
position = [-5.0000, 0.0000, 8.0100]
rotation = [0.0, 92.1, -90.0]
";

    pub fn parse(text: &str) -> SceneFile {
        let mut header: toml::Table = toml::from_str(text).unwrap();
        let objects = header
            .remove("object")
            .map(|v| v.try_into().unwrap())
            .unwrap_or_default();
        SceneFile { header, objects }
    }

    #[test]
    fn round_trip_keeps_layout() {
        assert_eq!(format_scene(&parse(SAMPLE)), SAMPLE);
    }

    const NESTED: &str = "[[object]]
id = \"1a407f6f-a0c1-445a-b4a4-d1bce7b4a267\"
key = \"arrival.dock\"
name = \"Dock\"

[[object.child]]
id = \"34a75bc7-f0ef-50a6-8917-41586eb57284\"
from = \"25f3868d-b903-5273-b8a8-cea9e3cb2aad\"

[[object.child.component]]
type = \"transform\"
position = [0.0000, 0.0080, 19.8000]
rotation = [0.0, 0.0, 0.0]

[[object.child]]
id = \"a04d4649-5d6b-5073-98d5-7b6831e8718c\"
from = \"6654eb2e-635f-52e5-a3a3-9b04765d210b\"

[[object.child.component]]
type = \"transform\"
position = [-5.0000, 0.0000, 8.0100]
";

    #[test]
    fn round_trip_keeps_nested_layout() {
        assert_eq!(format_scene(&parse(NESTED)), NESTED);
    }

    #[test]
    fn apply_pose_rounds_and_keeps_rotation() {
        let mut scene = parse(SAMPLE);
        apply_pose(
            &mut scene.objects[0],
            Vec3::new(1.23456, -0.00001, 2.0),
            Vec3::ZERO,
            Vec3::ONE,
        );
        let text = format_scene(&scene);
        assert!(text.contains("position = [1.2346, 0.0000, 2.0000]\nrotation = [0.0, 0.0, 0.0]"));
    }
}
