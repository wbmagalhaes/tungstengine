use glam::{Mat4, Vec2};

use crate::color::Color;
use crate::ecs::prelude::*;
use crate::ecs::{Baked, RenderOffset, render_offset};
use crate::particles::Particles;
use crate::ui::DrawRect;

use super::components::{Camera2D, LayerShaders, MainCam, PIXELS_PER_UNIT, SpriteRenderer, View2D};

pub fn propagate_transforms(world: &mut World) {
    if world.count::<GlobalTransform>() < world.count::<Transform>() {
        let fresh: Vec<Entity> = world
            .query::<&Transform>()
            .without::<GlobalTransform>()
            .without::<Parent>()
            .map(|(e, _)| e)
            .collect();
        for e in fresh {
            world.insert(e, GlobalTransform::IDENTITY);
        }
    }
    if world.count::<Baked>() > 0 {
        let loosened: Vec<Entity> = world
            .query::<&Baked>()
            .without::<Static>()
            .map(|(e, _)| e)
            .collect();
        for e in loosened {
            world.remove::<Baked>(e);
        }
    }
    let moving = world
        .query_mut::<(&Transform, &mut GlobalTransform)>()
        .without::<Parent>()
        .without::<Baked>();
    for (_, t, g) in moving {
        g.0 = t.matrix();
    }
    if world.count::<Children>() > 0 {
        propagate_children(world);
    }
    if world.count::<Static>() > world.count::<Baked>() {
        let settled: Vec<Entity> = world
            .query::<(&Static, &Transform)>()
            .without::<Parent>()
            .without::<Baked>()
            .map(|(e, _, _)| e)
            .collect();
        for e in settled {
            world.insert(e, Baked);
        }
    }
}

fn propagate_children(world: &mut World) {
    let mut stack: Vec<(Entity, Mat4)> = Vec::new();
    let roots = world
        .query::<(&Children, &GlobalTransform)>()
        .without::<Parent>()
        .filter(|(e, _, _)| !(world.has::<Static>(*e) && world.has::<Baked>(*e)));
    for (_, children, g) in roots {
        stack.extend(children.0.iter().map(|&c| (c, g.0)));
    }
    while let Some((c, parent)) = stack.pop() {
        let Some(local) = world.get::<Transform>(c).map(|t| t.matrix()) else {
            continue;
        };
        let m = parent * local;
        world.insert(c, GlobalTransform(m));
        if let Some(children) = world.get::<Children>(c) {
            stack.extend(children.0.iter().map(|&k| (k, m)));
        }
    }
}

pub fn update_view(world: &mut World, screen: Vec2) {
    let cam = world
        .query::<(&GlobalTransform, &Camera2D)>()
        .with::<MainCam>()
        .single()
        .map(|(_, g, c)| (g.position().truncate(), c.zoom * PIXELS_PER_UNIT));
    if let Ok(view) = world.resource_mut::<View2D>() {
        if let Some((center, zoom)) = cam {
            view.center = if view.pixel_snap {
                (center * zoom).round() / zoom
            } else {
                center
            };
            view.zoom = zoom;
        }
        view.screen = screen;
    }
}

type DrawKey = (u64, u32);

fn draw_key(layer: i32, y: f32, id: u32) -> DrawKey {
    let bits = y.to_bits();
    let ordered = if bits >> 31 == 1 {
        !bits
    } else {
        bits | 0x8000_0000
    };
    let layer = (layer as u32) ^ 0x8000_0000;
    ((u64::from(layer) << 32) | u64::from(ordered), id)
}

fn key_layer(key: DrawKey) -> i32 {
    (((key.0 >> 32) as u32) ^ 0x8000_0000) as i32
}

#[derive(Default)]
pub struct WorldDraws {
    order: Vec<(DrawKey, u32)>,
    rects: Vec<DrawRect>,
    sorted: Vec<DrawRect>,
    layered: Vec<(i32, Vec<DrawRect>)>,
    splits: Vec<(i32, usize)>,
}

impl WorldDraws {
    pub fn gather(&mut self, world: &World) -> &[DrawRect] {
        self.order.clear();
        self.rects.clear();
        self.sorted.clear();
        self.splits.clear();
        collect_draws(world, &mut self.order, &mut self.rects);
        if !self.order.is_sorted() {
            self.order.sort_unstable();
        }
        let shaders = world.resource::<LayerShaders>().ok();
        let shaded = |layer: i32| shaders.is_some_and(|s| s.0.iter().any(|l| l.layer == layer));
        for (_, list) in &mut self.layered {
            list.clear();
        }
        let any_shaded = shaders.is_some_and(|s| !s.0.is_empty());
        if !any_shaded {
            let sorted = self.order.iter().map(|&(_, i)| self.rects[i as usize]);
            self.sorted.extend(sorted);
            let mut at = 0;
            while let Some(&(key, _)) = self.order.get(at) {
                let layer = key_layer(key);
                self.splits.push((layer, at));
                at += self.order[at..].partition_point(|&(k, _)| key_layer(k) == layer);
            }
            return &self.sorted;
        }
        for &(key, i) in &self.order {
            let layer = key_layer(key);
            let rect = self.rects[i as usize];
            if !shaded(layer) {
                if self.splits.last().is_none_or(|&(l, _)| l != layer) {
                    self.splits.push((layer, self.sorted.len()));
                }
                self.sorted.push(rect);
                continue;
            }
            match self.layered.iter_mut().find(|(l, _)| *l == layer) {
                Some((_, list)) => list.push(rect),
                None => self.layered.push((layer, vec![rect])),
            }
        }
        &self.sorted
    }

    pub fn sorted(&self) -> &[DrawRect] {
        &self.sorted
    }

    pub fn splits(&self) -> &[(i32, usize)] {
        &self.splits
    }

    pub fn layered(&self) -> &[(i32, Vec<DrawRect>)] {
        &self.layered
    }
}

pub fn gather_world(world: &World) -> Vec<DrawRect> {
    WorldDraws::default().gather(world).to_vec()
}

fn collect_draws(world: &World, order: &mut Vec<(DrawKey, u32)>, rects: &mut Vec<DrawRect>) {
    let view = world.resource::<View2D>().copied().unwrap_or_default();
    let vt = view.transform();
    let clip = [0.0, 0.0, view.screen.x, view.screen.y];
    let half = view.visible_half() + Vec2::splat(4.0);

    let mut push = |key: DrawKey, rect: DrawRect| {
        order.push((key, rects.len() as u32));
        rects.push(rect);
    };

    let has_offsets = world.count::<RenderOffset>() > 0;
    let mut tint = (Color::WHITE, Color::WHITE.to_array());
    for (e, g, s) in world.query::<(&GlobalTransform, &SpriteRenderer)>() {
        if !s.visible || s.color.a <= 0.0 {
            continue;
        }
        let mut m = g.matrix();
        if has_offsets {
            m.w_axis += render_offset(world, e).extend(0.0);
        }
        let origin = m.w_axis.truncate().truncate();
        let scale = Vec2::new(m.x_axis.truncate().length(), m.y_axis.truncate().length());
        if (origin - view.center)
            .abs()
            .cmpgt(half + s.size * scale)
            .any()
        {
            continue;
        }
        let lo = -s.anchor * s.size;
        let hi = lo + s.size;
        let place = |p: Vec2| (p - view.center) * view.zoom + view.screen * 0.5;
        let screen = place(origin);
        let snap = if view.pixel_snap {
            screen.round() - screen
        } else {
            Vec2::ZERO
        };
        let right = m.x_axis.truncate().truncate();
        let down = m.y_axis.truncate().truncate();
        let corner = |x: f32, y: f32| (place(origin + right * x + down * y) + snap).to_array();
        let mut quad = [
            corner(lo.x, lo.y),
            corner(hi.x, lo.y),
            corner(lo.x, hi.y),
            corner(hi.x, hi.y),
        ];
        let axis_aligned = (quad[0][1] - quad[1][1]).abs() < 1e-3;
        if view.pixel_snap && axis_aligned {
            quad = quad.map(|p| [p[0].round(), p[1].round()]);
        }
        let xs = quad.map(|p| p[0]);
        let ys = quad.map(|p| p[1]);
        let min = [
            xs.into_iter().fold(f32::INFINITY, f32::min),
            ys.into_iter().fold(f32::INFINITY, f32::min),
        ];
        let max = [
            xs.into_iter().fold(f32::NEG_INFINITY, f32::max),
            ys.into_iter().fold(f32::NEG_INFINITY, f32::max),
        ];
        let (mut uv_min, mut uv_max) = (s.sprite.uv_min, s.sprite.uv_max);
        if s.flip_x {
            std::mem::swap(&mut uv_min[0], &mut uv_max[0]);
        }
        if s.color != tint.0 {
            tint = (s.color, s.color.to_array());
        }
        push(
            draw_key(s.layer, origin.y + s.sort_offset, e.id),
            DrawRect {
                min,
                max,
                uv_min,
                uv_max,
                color: tint.1,
                z: 0.0,
                tex: s.sprite.tex,
                clip,
                quad: Some(quad),
                uvs: None,
                silhouette: false,
                clip_round: None,
                round: None,
            },
        );
    }
    if let Ok(particles) = world.resource::<Particles>() {
        for p in particles.iter() {
            if (p.pos - view.center).abs().cmpgt(half).any() {
                continue;
            }
            let quad = p.corners().map(|c| {
                let screen = vt.transform_point3(c.extend(0.0)).truncate();
                if view.pixel_snap && !p.align {
                    screen.round().to_array()
                } else {
                    screen.to_array()
                }
            });
            let min = quad
                .iter()
                .fold([f32::MAX; 2], |m, c| [m[0].min(c[0]), m[1].min(c[1])]);
            let max = quad
                .iter()
                .fold([f32::MIN; 2], |m, c| [m[0].max(c[0]), m[1].max(c[1])]);
            let mut color = p.color;
            color.a = p.current_alpha();
            push(
                draw_key(p.layer, p.pos.y, u32::MAX),
                DrawRect {
                    min,
                    max,
                    uv_min: p.draw.uv_min,
                    uv_max: p.draw.uv_max,
                    color: color.to_array(),
                    z: 0.0,
                    tex: p.draw.tex,
                    clip,
                    quad: Some(quad),
                    uvs: None,
                    silhouette: false,
                    clip_round: None,
                    round: None,
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    #[test]
    fn draw_keys_order_by_layer_then_height() {
        let sorted = [
            draw_key(-2, 9.0, 0),
            draw_key(0, -5.0, 0),
            draw_key(0, -0.5, 0),
            draw_key(0, 3.0, 1),
            draw_key(0, 3.0, 2),
            draw_key(7, -90.0, 0),
        ];
        assert!(sorted.is_sorted());
        assert_eq!(key_layer(sorted[0]), -2);
        assert_eq!(key_layer(sorted[5]), 7);
    }

    #[test]
    fn losing_static_moves_again() {
        let mut world = World::new();
        let e = world.spawn();
        world.insert(e, Transform::default());
        world.insert(e, Static);
        propagate_transforms(&mut world);
        world.get_mut::<Transform>(e).unwrap().position.x = 4.0;
        propagate_transforms(&mut world);
        assert_eq!(world.get::<GlobalTransform>(e).unwrap().position().x, 0.0);
        world.remove::<Static>(e);
        propagate_transforms(&mut world);
        assert_eq!(world.get::<GlobalTransform>(e).unwrap().position().x, 4.0);
    }

    fn draw(view: View2D, x: f32, offset: f32) -> DrawRect {
        let mut world = World::new();
        world.insert_resource(view);
        let e = world.spawn();
        world.insert(
            e,
            GlobalTransform(Mat4::from_translation(Vec3::new(x, 0.0, 0.0))),
        );
        world.insert(e, SpriteRenderer::default());
        world.insert(e, RenderOffset(Vec3::new(offset, 0.0, 0.0)));
        gather_world(&world).remove(0)
    }

    fn view(pixel_snap: bool) -> View2D {
        View2D {
            zoom: 10.0,
            screen: Vec2::new(100.0, 100.0),
            pixel_snap,
            ..Default::default()
        }
    }

    #[test]
    fn sprites_land_on_whole_screen_pixels() {
        let d = draw(view(true), 0.123, 0.0);
        assert_eq!(d.min[0], d.min[0].round());
        assert_ne!(draw(view(false), 0.123, 0.0).min[0], d.min[0]);
    }

    #[test]
    fn scaled_sprites_keep_whole_pixel_edges() {
        let mut world = World::new();
        world.insert_resource(view(true));
        let e = world.spawn();
        let scale = Mat4::from_scale(Vec3::new(1.0, 1.073, 1.0));
        world.insert(e, GlobalTransform(scale));
        world.insert(e, SpriteRenderer::default());
        let d = gather_world(&world).remove(0);
        assert_eq!(d.max[1], d.max[1].round());
        assert_eq!(d.min[1], d.min[1].round());
    }

    #[test]
    fn scaled_sprites_are_not_culled_early() {
        let mut world = World::new();
        world.insert_resource(view(true));
        let e = world.spawn();
        let m = Mat4::from_scale_rotation_translation(
            Vec3::new(100.0, 1.0, 1.0),
            glam::Quat::IDENTITY,
            Vec3::new(40.0, 0.0, 0.0),
        );
        world.insert(e, GlobalTransform(m));
        world.insert(e, SpriteRenderer::default());
        assert_eq!(gather_world(&world).len(), 1);
    }

    #[test]
    fn shaded_layers_leave_the_main_list() {
        let mut world = World::new();
        world.insert_resource(view(false));
        world.insert_resource(LayerShaders(vec![super::super::LayerShader::new(5, "")]));
        for layer in [0, 5, 5] {
            let e = world.spawn();
            world.insert(e, GlobalTransform::default());
            world.insert(e, SpriteRenderer::default().layer(layer));
        }
        let mut draws = WorldDraws::default();
        assert_eq!(draws.gather(&world).len(), 1);
        assert_eq!(draws.layered()[0].1.len(), 2);
        assert_eq!(draws.splits(), [(0, 0)]);
    }

    #[test]
    fn ties_draw_in_spawn_order() {
        let mut world = World::new();
        world.insert_resource(view(false));
        for i in 0..64 {
            let e = world.spawn();
            world.insert(e, GlobalTransform::default());
            let sprite = SpriteRenderer::default().color(crate::color::Color::new(
                i as f32 / 64.0,
                0.0,
                0.0,
                1.0,
            ));
            world.insert(e, sprite);
        }
        let reds: Vec<f32> = gather_world(&world).iter().map(|d| d.color[0]).collect();
        assert!(reds.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn render_offset_moves_only_the_drawing() {
        let moved = draw(view(true), 0.0, 1.0);
        let base = draw(view(true), 1.0, 0.0);
        assert_eq!(moved.min, base.min);
    }
}
