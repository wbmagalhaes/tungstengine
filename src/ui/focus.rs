use super::rect::Rect;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavInput {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    pub next: bool,
    pub prev: bool,
    pub confirm: bool,
    pub back: bool,
}

impl NavInput {
    pub fn moves(&self) -> bool {
        self.up || self.down || self.left || self.right || self.next || self.prev
    }

    pub fn any(&self) -> bool {
        self.moves() || self.confirm || self.back
    }

    pub fn merge(&mut self, other: NavInput) {
        self.up |= other.up;
        self.down |= other.down;
        self.left |= other.left;
        self.right |= other.right;
        self.next |= other.next;
        self.prev |= other.prev;
        self.confirm |= other.confirm;
        self.back |= other.back;
    }

    fn direction(&self) -> Option<(f32, f32)> {
        match (self.up, self.down, self.left, self.right) {
            (true, false, _, _) => Some((0.0, -1.0)),
            (false, true, _, _) => Some((0.0, 1.0)),
            (_, _, true, false) => Some((-1.0, 0.0)),
            (_, _, false, true) => Some((1.0, 0.0)),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavOpts {
    pub can_focus: bool,
    pub start_focus: bool,
    pub order: Option<i32>,
}

impl Default for NavOpts {
    fn default() -> Self {
        NavOpts {
            can_focus: true,
            start_focus: false,
            order: None,
        }
    }
}

impl NavOpts {
    pub const OFF: NavOpts = NavOpts {
        can_focus: false,
        start_focus: false,
        order: None,
    };
}

pub trait Navigable: Sized {
    fn nav_opts(&mut self) -> &mut NavOpts;

    fn can_focus(mut self, on: bool) -> Self {
        self.nav_opts().can_focus = on;
        self
    }

    fn start_focus(mut self, on: bool) -> Self {
        self.nav_opts().start_focus = on;
        self
    }

    fn nav_order(mut self, order: i32) -> Self {
        self.nav_opts().order = Some(order);
        self
    }

    fn nav(mut self, opts: NavOpts) -> Self {
        *self.nav_opts() = opts;
        self
    }
}

impl Navigable for NavOpts {
    fn nav_opts(&mut self) -> &mut NavOpts {
        self
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Focusable {
    pub id: u64,
    pub rect: Rect,
    pub opts: NavOpts,
}

pub fn order_pool(pool: &mut [Focusable]) {
    pool.sort_by_key(|f| f.opts.order.unwrap_or(0));
}

const CROSS_WEIGHT: f32 = 3.0;
const CENTER_WEIGHT: f32 = 0.1;

fn span(a: (f32, f32), b: (f32, f32)) -> f32 {
    (b.0 - a.1).max(a.0 - b.1).max(0.0)
}

fn spatial(pool: &[Focusable], from: Rect, (dx, dy): (f32, f32)) -> Option<u64> {
    let center = |r: Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let along = |r: Rect| {
        if dx != 0.0 {
            (r.x, r.x + r.w)
        } else {
            (r.y, r.y + r.h)
        }
    };
    let across = |r: Rect| {
        if dx != 0.0 {
            (r.y, r.y + r.h)
        } else {
            (r.x, r.x + r.w)
        }
    };
    let (fx, fy) = center(from);
    pool.iter()
        .filter_map(|f| {
            let (id, r) = (f.id, f.rect);
            let (cx, cy) = center(r);
            let ahead = (cx - fx) * dx + (cy - fy) * dy;
            if ahead <= 0.5 {
                return None;
            }
            let (a, b) = (along(from), along(r));
            let gap = if dx + dy > 0.0 { b.0 - a.1 } else { a.0 - b.1 };
            let cross = span(across(from), across(r));
            let off = ((cx - fx) * dy).abs() + ((cy - fy) * dx).abs();
            let score = gap.max(0.0) + cross * CROSS_WEIGHT + off * CENTER_WEIGHT;
            Some((id, score, cross <= 0.0))
        })
        .fold(None, |best: Option<(u64, f32, bool)>, c| match best {
            Some(b) if (b.2, -b.1) >= (c.2, -c.1) => Some(b),
            _ => Some(c),
        })
        .map(|(id, _, _)| id)
}

pub fn start(pool: &[Focusable]) -> Option<u64> {
    pool.iter()
        .find(|f| f.opts.start_focus)
        .or(pool.first())
        .map(|f| f.id)
}

pub fn resolve(pool: &[Focusable], current: Option<u64>, nav: NavInput) -> Option<u64> {
    let at = current.and_then(|c| pool.iter().position(|f| f.id == c));
    let Some(at) = at else {
        return if nav.prev && !nav.next {
            pool.last().map(|f| f.id)
        } else {
            start(pool)
        };
    };
    let n = pool.len();
    if nav.next && !nav.prev {
        return Some(pool[(at + 1) % n].id);
    }
    if nav.prev && !nav.next {
        return Some(pool[(at + n - 1) % n].id);
    }
    let dir = nav.direction()?;
    spatial(pool, pool[at].rect, dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(id: u64, x: f32, y: f32, w: f32) -> Focusable {
        Focusable {
            id,
            rect: Rect::new(x, y, w, 40.0),
            opts: NavOpts::default(),
        }
    }

    fn go(pool: &[Focusable], from: u64, f: impl FnOnce(&mut NavInput)) -> Option<u64> {
        let mut nav = NavInput::default();
        f(&mut nav);
        resolve(pool, Some(from), nav)
    }

    #[test]
    fn grid_moves_one_cell_per_direction() {
        let pool: Vec<_> = (0..9)
            .map(|i| cell(i, (i % 3) as f32 * 120.0, (i / 3) as f32 * 60.0, 100.0))
            .collect();
        assert_eq!(go(&pool, 4, |n| n.right = true), Some(5));
        assert_eq!(go(&pool, 4, |n| n.left = true), Some(3));
        assert_eq!(go(&pool, 4, |n| n.up = true), Some(1));
        assert_eq!(go(&pool, 4, |n| n.down = true), Some(7));
        assert_eq!(go(&pool, 2, |n| n.right = true), None);
        assert_eq!(go(&pool, 0, |n| n.up = true), None);
    }

    #[test]
    fn column_walks_rows_in_order() {
        let pool: Vec<_> = (0..4)
            .map(|i| cell(i, 0.0, i as f32 * 60.0, 300.0))
            .collect();
        assert_eq!(go(&pool, 0, |n| n.down = true), Some(1));
        assert_eq!(go(&pool, 2, |n| n.down = true), Some(3));
        assert_eq!(go(&pool, 2, |n| n.up = true), Some(1));
    }

    #[test]
    fn rows_of_different_widths_line_up_by_overlap() {
        let pool = vec![
            cell(1, 0.0, 0.0, 400.0),
            cell(2, 0.0, 60.0, 150.0),
            cell(3, 250.0, 60.0, 150.0),
            cell(4, 0.0, 120.0, 400.0),
        ];
        assert_eq!(go(&pool, 3, |n| n.down = true), Some(4));
        assert_eq!(go(&pool, 3, |n| n.up = true), Some(1));
        assert_eq!(go(&pool, 2, |n| n.right = true), Some(3));
        assert_eq!(go(&pool, 1, |n| n.down = true), Some(2));
        assert_eq!(go(&pool, 3, |n| n.left = true), Some(2));
    }

    #[test]
    fn next_and_prev_follow_registration_order_and_wrap() {
        let pool = vec![
            cell(7, 0.0, 200.0, 50.0),
            cell(8, 0.0, 0.0, 50.0),
            cell(9, 300.0, 100.0, 50.0),
        ];
        assert_eq!(go(&pool, 7, |n| n.next = true), Some(8));
        assert_eq!(go(&pool, 9, |n| n.next = true), Some(7));
        assert_eq!(go(&pool, 7, |n| n.prev = true), Some(9));
    }

    #[test]
    fn no_focus_starts_at_the_ends() {
        let pool = vec![cell(1, 0.0, 0.0, 50.0), cell(2, 0.0, 60.0, 50.0)];
        let down = NavInput {
            down: true,
            ..Default::default()
        };
        let prev = NavInput {
            prev: true,
            ..Default::default()
        };
        assert_eq!(resolve(&pool, None, down), Some(1));
        assert_eq!(resolve(&pool, None, prev), Some(2));
        assert_eq!(resolve(&[], None, down), None);
    }

    #[test]
    fn start_focus_wins_over_the_first_and_order_sorts_next() {
        let mut pool = vec![
            cell(1, 0.0, 0.0, 50.0),
            Focusable {
                opts: NavOpts::default().nav_order(1),
                ..cell(2, 0.0, 60.0, 50.0)
            },
            Focusable {
                opts: NavOpts::default().start_focus(true),
                ..cell(3, 0.0, 120.0, 50.0)
            },
            cell(4, 0.0, 180.0, 50.0),
        ];
        assert_eq!(resolve(&pool, None, NavInput::default()), Some(3));
        order_pool(&mut pool);
        let ids: Vec<u64> = pool.iter().map(|f| f.id).collect();
        assert_eq!(ids, vec![1, 3, 4, 2]);
        assert_eq!(go(&pool, 4, |n| n.next = true), Some(2));
        assert_eq!(go(&pool, 2, |n| n.next = true), Some(1));
    }

    #[test]
    fn order_breaks_spatial_ties() {
        let mut pool = vec![
            cell(1, 0.0, 0.0, 400.0),
            Focusable {
                opts: NavOpts::default().nav_order(1),
                ..cell(2, 0.0, 60.0, 150.0)
            },
            cell(3, 250.0, 60.0, 150.0),
        ];
        assert_eq!(go(&pool, 1, |n| n.down = true), Some(2));
        order_pool(&mut pool);
        assert_eq!(go(&pool, 1, |n| n.down = true), Some(3));
    }
}
