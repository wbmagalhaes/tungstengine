use std::collections::HashMap;

use crate::math::Vec3;

use super::Vertex;

#[derive(Default)]
struct Cell {
    index: u32,
    count: f32,
    position: Vec3,
    normal: Vec3,
    color: [f32; 4],
    uv: [f32; 2],
}

pub fn simplify(verts: &[Vertex], indices: &[u32], cell: f32) -> (Vec<Vertex>, Vec<u32>) {
    let mut cells: HashMap<[i32; 3], Cell> = HashMap::new();
    let mut homes = Vec::with_capacity(verts.len());
    for v in verts {
        let key = v.position.map(|x| (x / cell).round() as i32);
        let next = cells.len() as u32;
        let home = cells.entry(key).or_insert_with(|| Cell {
            index: next,
            ..Default::default()
        });
        home.count += 1.0;
        home.position += Vec3::from_array(v.position);
        home.normal += Vec3::from_array(v.normal);
        home.color = std::array::from_fn(|i| home.color[i] + v.color[i]);
        home.uv = std::array::from_fn(|i| home.uv[i] + v.uv[i]);
        homes.push(home.index);
    }
    let mut merged: Vec<Cell> = cells.into_values().collect();
    merged.sort_by_key(|cell| cell.index);
    let merged = merged.into_iter().map(|cell| Vertex {
        position: (cell.position / cell.count).to_array(),
        normal: cell.normal.normalize_or(Vec3::Y).to_array(),
        color: cell.color.map(|x| x / cell.count),
        uv: cell.uv.map(|x| x / cell.count),
    });
    let mut seen = std::collections::HashSet::new();
    let faces = indices.as_chunks::<3>().0.iter().filter_map(|face| {
        let [a, b, c] = face.map(|i| homes[i as usize]);
        let least = a.min(b).min(c);
        let turned = match least {
            _ if least == a => [a, b, c],
            _ if least == b => [b, c, a],
            _ => [c, a, b],
        };
        (a != b && b != c && a != c && seen.insert(turned)).then_some(turned)
    });
    (merged.collect(), faces.flatten().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dense_sheet_becomes_a_few_faces_of_the_same_size() {
        let side = 41u32;
        let verts: Vec<Vertex> = (0..side * side)
            .map(|i| Vertex {
                position: [(i % side) as f32 * 0.1, 0.0, (i / side) as f32 * 0.1],
                normal: [0.0, 1.0, 0.0],
                color: [1.0; 4],
                uv: [0.0; 2],
            })
            .collect();
        let quads = (0..(side - 1) * (side - 1)).map(|i| i / (side - 1) * side + i % (side - 1));
        let indices: Vec<u32> = quads
            .flat_map(|a| [a, a + side, a + 1, a + 1, a + side, a + side + 1])
            .collect();
        let (few, faces) = simplify(&verts, &indices, 1.0);
        assert!(faces.len() * 20 < indices.len(), "{}", faces.len());
        assert!(faces.iter().all(|i| (*i as usize) < few.len()));
        let far = few.iter().map(|v| v.position[0]).fold(0.0, f32::max);
        assert!((3.5..=4.0).contains(&far), "{far}");
    }
}
