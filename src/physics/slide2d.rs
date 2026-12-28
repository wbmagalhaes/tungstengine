use glam::Vec2;

use super::d2::{
    Collider2D, Placed, Shape2D, TileCollider, WallGrid, angle_of, bounds, push_out, solids,
};
use crate::ecs::{Entity, Transform, World};

const MAX_SLIDE_STEPS: f32 = 64.0;
const MIN_SLIDE_STEP: f32 = 0.001;

pub(crate) struct Slide {
    pub entity: Entity,
    pub from: Vec2,
    pub to: Vec2,
}

struct Mover {
    slide: usize,
    shape: Shape2D,
    offset: Vec2,
    angle: f32,
    reach: f32,
    area: (Vec2, Vec2),
}

impl Mover {
    fn new(world: &World, slide: usize, path: &Slide) -> Option<Self> {
        let collider = world.get::<Collider2D>(path.entity)?;
        if path.from == path.to {
            return None;
        }
        let angle = angle_of(world.get::<Transform>(path.entity)?);
        let offset = Vec2::from_angle(angle).rotate(collider.offset);
        let (lo, hi) = bounds((collider.shape, offset, angle));
        let reach = ((hi - lo).min_element() * 0.25).max(MIN_SLIDE_STEP);
        Some(Mover {
            slide,
            shape: collider.shape,
            offset,
            angle,
            reach,
            area: (
                path.from.min(path.to) + lo - reach,
                path.from.max(path.to) + hi + reach,
            ),
        })
    }
}

fn touch(a: (Vec2, Vec2), b: (Vec2, Vec2)) -> bool {
    a.0.cmple(b.1).all() && a.1.cmpge(b.0).all()
}

pub(crate) fn slide2d(world: &World, slides: &mut [Slide]) {
    let paths = slides.iter().enumerate();
    let movers: Vec<Mover> = paths
        .filter_map(|(i, path)| Mover::new(world, i, path))
        .collect();
    let areas = movers.iter().map(|m| m.area);
    let Some(everything) = areas.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))) else {
        return;
    };
    let near = solids(world, move |placed| touch(bounds(*placed), everything));
    let (owners, walls): (Vec<Entity>, Vec<Placed>) = near.unzip();
    let grid = WallGrid::new(walls);
    let tiles = world.resource::<TileCollider>().ok().map(|tiles| &tiles.0);
    let (mut found, mut walls) = (Vec::new(), Vec::new());
    for mover in movers {
        let path = &mut slides[mover.slide];
        walls.clear();
        let close = |wall: &Placed| touch(bounds(*wall), mover.area);
        grid.nearby(mover.area, &mut found);
        let others = found.iter().map(|&i| i as usize);
        let others = others.filter(|&i| owners[i] != path.entity);
        walls.extend(others.map(|i| grid.walls[i]).filter(close));
        if let Some(tiles) = tiles {
            tiles.nearby(mover.area, &mut found);
            let blocks = found.iter().map(|&i| tiles.walls[i as usize]);
            walls.extend(blocks.filter(close));
        }
        if walls.is_empty() {
            continue;
        }
        let way = path.to - path.from;
        let steps = (way.length() / mover.reach)
            .ceil()
            .clamp(1.0, MAX_SLIDE_STEPS);
        let step = way / steps;
        let mut at = path.from + mover.offset;
        for _ in 0..steps as u32 {
            at += step;
            for &wall in &walls {
                at += push_out((mover.shape, at, mover.angle), wall).unwrap_or(Vec2::ZERO);
            }
        }
        path.to = at - mover.offset;
    }
}
