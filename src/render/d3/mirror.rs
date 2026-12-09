use glam::{Mat4, Vec3, Vec4};

use crate::ecs::prelude::*;

use super::view::{CameraView, RenderItem, Vertex};

#[derive(Resource, Clone, Copy, Debug)]
pub struct MirrorSettings {
    pub range: f32,
    pub enabled: bool,
    pub max_passes: usize,
}

pub const MAX_MIRRORS: usize = 4;

impl Default for MirrorSettings {
    fn default() -> Self {
        MirrorSettings {
            range: 8.0,
            enabled: true,
            max_passes: MAX_MIRRORS,
        }
    }
}

pub struct MirrorView {
    pub camera: CameraView,
    pub plane: Vec4,
    pub items: Vec<RenderItem>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pane {
    pub center: Vec3,
    pub normal: Vec3,
    pub axes: [Vec3; 2],
}

impl Pane {
    pub fn from_mesh(verts: &[Vertex], model: Mat4) -> Option<Pane> {
        let first = verts.first()?;
        let (lo, hi) = verts.iter().fold(
            (Vec3::from(first.position), Vec3::from(first.position)),
            |(lo, hi), v| {
                let p = Vec3::from(v.position);
                (lo.min(p), hi.max(p))
            },
        );
        let size = hi - lo;
        let unit = |i: usize| Vec3::AXES[i];
        let extent = |i: usize| model.transform_vector3(unit(i) * size[i]).length();
        let thin = (0..3).min_by(|&a, &b| extent(a).total_cmp(&extent(b)))?;
        let others = [(thin + 1) % 3, (thin + 2) % 3];
        let normal = model.transform_vector3(unit(thin)).normalize_or_zero();
        if normal == Vec3::ZERO {
            return None;
        }
        Some(Pane {
            center: model.transform_point3((lo + hi) * 0.5),
            normal,
            axes: others.map(|i| model.transform_vector3(unit(i) * size[i] * 0.5)),
        })
    }

    pub fn facing(self, eye: Vec3) -> Option<Pane> {
        let side = self.normal.dot(eye - self.center);
        if side.abs() < 0.01 {
            return None;
        }
        Some(Pane {
            normal: self.normal * side.signum(),
            ..self
        })
    }

    pub fn plane(&self) -> Vec4 {
        self.normal.extend(-self.normal.dot(self.center))
    }

    pub fn distance(&self, eye: Vec3) -> f32 {
        let d = eye - self.center;
        let mut p = self.center;
        for axis in self.axes {
            let len = axis.length();
            if len > 0.0 {
                let dir = axis / len;
                p += dir * d.dot(dir).clamp(-len, len);
            }
        }
        eye.distance(p)
    }

    pub fn radius(&self) -> f32 {
        (self.axes[0] + self.axes[1]).length()
    }
}

pub fn same_plane(a: Vec4, b: Vec4) -> bool {
    a.truncate().dot(b.truncate()) > 0.999 && (a.w - b.w).abs() < 0.05
}

pub fn group_planes(panes: impl IntoIterator<Item = Pane>, eye: Vec3, range: f32) -> Vec<Vec4> {
    let mut groups: Vec<(Vec4, f32)> = Vec::new();
    for pane in panes.into_iter().filter_map(|p| p.facing(eye)) {
        let dist = pane.distance(eye);
        if dist > range {
            continue;
        }
        let plane = pane.plane();
        match groups.iter_mut().find(|(p, _)| same_plane(*p, plane)) {
            Some(g) => g.1 = g.1.min(dist),
            None => groups.push((plane, dist)),
        }
    }
    groups.sort_by(|a, b| a.1.total_cmp(&b.1));
    groups.into_iter().map(|(p, _)| p).collect()
}

pub fn reflection(plane: Vec4) -> Mat4 {
    let n = plane.truncate();
    let d = plane.w;
    Mat4::from_cols(
        (Vec3::X - 2.0 * n.x * n).extend(0.0),
        (Vec3::Y - 2.0 * n.y * n).extend(0.0),
        (Vec3::Z - 2.0 * n.z * n).extend(0.0),
        (-2.0 * d * n).extend(1.0),
    )
}

pub fn reflected_camera(camera: Mat4, plane: Vec4) -> Mat4 {
    reflection(plane) * camera * Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0))
}

pub fn oblique_projection(proj: Mat4, camera: Mat4, plane: Vec4) -> Mat4 {
    let clip = camera.transpose() * plane;
    let q = proj.inverse() * Vec4::new(clip.x.signum(), clip.y.signum(), 1.0, 1.0);
    let dot = clip.dot(q);
    if dot.abs() < 1e-6 {
        return proj;
    }
    let row = clip / dot;
    let mut rows = proj.transpose();
    rows.z_axis = row;
    rows.transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall_pane() -> Pane {
        Pane {
            center: Vec3::new(0.0, 1.5, 0.0),
            normal: Vec3::Z,
            axes: [Vec3::X, Vec3::Y * 0.5],
        }
    }

    #[test]
    fn reflected_camera_sits_behind_the_mirror_and_looks_back() {
        let plane = wall_pane().plane();
        let eye = Vec3::new(0.5, 1.6, 3.0);
        let cam = Mat4::from_translation(eye);
        let r = reflected_camera(cam, plane);
        let pos = r.w_axis.truncate();
        assert!(pos.abs_diff_eq(Vec3::new(0.5, 1.6, -3.0), 1e-5));
        let forward = -r.z_axis.truncate();
        assert!(forward.abs_diff_eq(Vec3::Z, 1e-5));
        assert!((r.determinant() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn coplanar_panes_share_a_plane_and_the_nearest_comes_first() {
        let eye = Vec3::new(0.0, 1.5, 3.0);
        let a = wall_pane();
        let b = Pane {
            center: Vec3::new(2.5, 1.5, 0.0),
            ..a
        };
        let side = Pane {
            center: Vec3::new(1.5, 1.5, 3.0),
            normal: Vec3::X,
            axes: [Vec3::Z, Vec3::Y * 0.5],
        };
        let far = Pane {
            center: Vec3::new(0.0, 1.5, 40.0),
            ..a
        };
        let planes = group_planes([a, b, side, far], eye, 10.0);
        assert_eq!(planes.len(), 2);
        assert!(same_plane(planes[0], side.facing(eye).unwrap().plane()));
        assert!(same_plane(planes[1], a.plane()));
    }

    #[test]
    fn reflection_mirrors_points_across_the_plane() {
        let m = reflection(Vec4::new(0.0, 0.0, 1.0, 2.0));
        let p = m.transform_point3(Vec3::new(1.0, 2.0, 1.0));
        assert!(p.abs_diff_eq(Vec3::new(1.0, 2.0, -5.0), 1e-5));
    }

    #[test]
    fn oblique_projection_clips_what_is_behind_the_mirror() {
        let plane = wall_pane().plane();
        let cam = reflected_camera(Mat4::from_translation(Vec3::new(0.0, 1.5, 3.0)), plane);
        let proj = glam::camera::rh::proj::directx::perspective(1.2, 1.5, 0.1, 50.0);
        let vp = oblique_projection(proj, cam, plane) * cam.inverse();
        let depth = |p: Vec3| {
            let c = vp * p.extend(1.0);
            c.z / c.w
        };
        assert!((0.0..=1.0).contains(&depth(Vec3::new(0.0, 1.5, 2.0))));
        assert!((0.0..=1.0).contains(&depth(Vec3::new(0.3, 1.2, 6.0))));
        assert!(depth(Vec3::new(0.0, 1.5, -0.5)) < 0.0);
        assert!(depth(Vec3::new(0.0, 1.5, 3.0)) < depth(Vec3::new(0.0, 1.5, 6.0)));
    }

    #[test]
    fn pane_comes_from_the_thinnest_axis_of_the_mesh() {
        let v = |x: f32, y: f32, z: f32| Vertex {
            position: [x, y, z],
            normal: [0.0, 1.0, 0.0],
            color: [1.0; 4],
            uv: [0.0; 2],
        };
        let verts = [v(-1.0, -0.003, 0.0), v(1.0, 0.003, 2.0)];
        let model = Mat4::from_translation(Vec3::new(5.0, 0.0, 0.0));
        let pane = Pane::from_mesh(&verts, model).unwrap();
        assert!(pane.center.abs_diff_eq(Vec3::new(5.0, 0.0, 1.0), 1e-5));
        assert!(pane.normal.abs_diff_eq(Vec3::Y, 1e-5));
        let front = pane.facing(Vec3::new(5.0, -3.0, 1.0)).unwrap();
        assert!(front.normal.abs_diff_eq(-Vec3::Y, 1e-5));
        assert!((front.distance(Vec3::new(5.0, -3.0, 1.0)) - 3.0).abs() < 1e-5);
        assert!((front.distance(Vec3::new(8.0, -3.0, 1.0)) - 13f32.sqrt()).abs() < 1e-4);
    }
}
