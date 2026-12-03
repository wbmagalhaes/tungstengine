use std::any::{Any, TypeId};
use std::marker::PhantomData;

use super::entity::Entity;
use super::marker::Component;
use super::sparse::{Index, SparseSet};
use super::world::World;

pub trait Query<'w> {
    type Item;
    fn run(world: &'w World) -> impl Iterator<Item = Self::Item>;
}

pub trait QueryMut<'w> {
    type Item;
    fn run(world: &'w mut World) -> impl Iterator<Item = Self::Item>;
}

pub trait QueryParam<'w> {
    type Item;
    type Column;
    fn id() -> TypeId;
    fn column(any: Option<&'w mut dyn Any>) -> Option<Self::Column>;
    fn drive(column: &Self::Column) -> Option<&'w [Entity]>;
    fn at(column: &mut Self::Column, i: usize) -> Self::Item;
    fn fetch(column: &mut Self::Column, e: Entity) -> Option<Self::Item>;
}

pub trait ReadParam<'w>: QueryParam<'w> {
    fn read(world: &'w World) -> Option<Self::Column>;
}

pub struct RefColumn<'w, T> {
    index: Index<'w>,
    values: &'w [T],
}

impl<'w, T: Component> QueryParam<'w> for &'w T {
    type Item = &'w T;
    type Column = RefColumn<'w, T>;

    fn id() -> TypeId {
        TypeId::of::<T>()
    }

    fn column(any: Option<&'w mut dyn Any>) -> Option<Self::Column> {
        let set: &'w SparseSet<T> = any?.downcast_mut::<SparseSet<T>>()?;
        Some(RefColumn {
            index: set.index(),
            values: set.values(),
        })
    }

    fn drive(column: &Self::Column) -> Option<&'w [Entity]> {
        Some(column.index.entities())
    }

    #[inline]
    fn at(column: &mut Self::Column, i: usize) -> Self::Item {
        &column.values[i]
    }

    #[inline]
    fn fetch(column: &mut Self::Column, e: Entity) -> Option<Self::Item> {
        column.index.of(e).map(|i| &column.values[i])
    }
}

impl<'w, T: Component> ReadParam<'w> for &'w T {
    fn read(world: &'w World) -> Option<Self::Column> {
        let set = world.storage::<T>()?;
        Some(RefColumn {
            index: set.index(),
            values: set.values(),
        })
    }
}

pub struct MutColumn<'w, T> {
    index: Index<'w>,
    values: *mut T,
    world: PhantomData<&'w mut [T]>,
}

impl<'w, T: Component> QueryParam<'w> for &'w mut T {
    type Item = &'w mut T;
    type Column = MutColumn<'w, T>;

    fn id() -> TypeId {
        TypeId::of::<T>()
    }

    fn column(any: Option<&'w mut dyn Any>) -> Option<Self::Column> {
        let (index, values) = any?.downcast_mut::<SparseSet<T>>()?.parts_mut();
        Some(MutColumn {
            index,
            values: values.as_mut_ptr(),
            world: PhantomData,
        })
    }

    fn drive(column: &Self::Column) -> Option<&'w [Entity]> {
        Some(column.index.entities())
    }

    #[inline]
    fn at(column: &mut Self::Column, i: usize) -> Self::Item {
        debug_assert!(i < column.index.entities().len());
        // SAFETY: the dense values are borrowed exclusively for 'w and never resized
        // during the query, `i` is in bounds, and the driving column yields each index
        // only once, so no two returned references point at the same value.
        unsafe { &mut *column.values.add(i) }
    }

    #[inline]
    fn fetch(column: &mut Self::Column, e: Entity) -> Option<Self::Item> {
        let i = column.index.of(e)?;
        // SAFETY: the column is borrowed exclusively for 'w, the values are never resized
        // during the query, and the driving column yields each entity only once, so no
        // two returned references point at the same value.
        Some(unsafe { &mut *column.values.add(i) })
    }
}

pub struct With<T>(PhantomData<T>);

pub struct Without<T>(PhantomData<T>);

impl<'w, T: Component> QueryParam<'w> for With<T> {
    type Item = ();
    type Column = Index<'w>;

    fn id() -> TypeId {
        TypeId::of::<T>()
    }

    fn column(any: Option<&'w mut dyn Any>) -> Option<Self::Column> {
        let set: &'w SparseSet<T> = any?.downcast_mut::<SparseSet<T>>()?;
        Some(set.index())
    }

    fn drive(column: &Self::Column) -> Option<&'w [Entity]> {
        Some(column.entities())
    }

    fn at(_: &mut Self::Column, _: usize) -> Self::Item {}

    #[inline]
    fn fetch(column: &mut Self::Column, e: Entity) -> Option<Self::Item> {
        column.of(e).map(|_| ())
    }
}

impl<'w, T: Component> ReadParam<'w> for With<T> {
    fn read(world: &'w World) -> Option<Self::Column> {
        Some(world.storage::<T>()?.index())
    }
}

impl<'w, T: Component> QueryParam<'w> for Without<T> {
    type Item = ();
    type Column = Option<Index<'w>>;

    fn id() -> TypeId {
        TypeId::of::<T>()
    }

    fn column(any: Option<&'w mut dyn Any>) -> Option<Self::Column> {
        let set: Option<&'w SparseSet<T>> = any.and_then(|a| a.downcast_mut::<SparseSet<T>>().map(|s| &*s));
        Some(set.map(|s| s.index()))
    }

    fn drive(_: &Self::Column) -> Option<&'w [Entity]> {
        None
    }

    fn at(_: &mut Self::Column, _: usize) -> Self::Item {}

    #[inline]
    fn fetch(column: &mut Self::Column, e: Entity) -> Option<Self::Item> {
        match column {
            Some(index) if index.of(e).is_some() => None,
            _ => Some(()),
        }
    }
}

impl<'w, T: Component> ReadParam<'w> for Without<T> {
    fn read(world: &'w World) -> Option<Self::Column> {
        Some(world.storage::<T>().map(|s| s.index()))
    }
}

macro_rules! drive {
    ($cols:expr; $($i:tt $p:ident),+) => {
        $cols.into_iter().flat_map(|mut cols| {
            let drivers = [$($p::drive(&cols.$i)),+];
            let (k, entities) = drivers
                .iter()
                .enumerate()
                .filter_map(|(k, d)| d.map(|d| (k, d)))
                .min_by_key(|(_, d)| d.len())
                .unwrap_or((usize::MAX, &[]));
            entities.iter().enumerate().filter_map(move |(i, &e)| {
                Some((e, $(
                    if k == $i { $p::at(&mut cols.$i, i) } else { $p::fetch(&mut cols.$i, e)? },
                )+))
            })
        })
    };
}

macro_rules! impl_query {
    ($($i:tt $p:ident),+) => {
        impl<'w, $($p: ReadParam<'w>),+> Query<'w> for ($($p,)+) {
            type Item = (Entity, $($p::Item,)+);

            #[allow(non_snake_case)]
            fn run(world: &'w World) -> impl Iterator<Item = Self::Item> {
                let cols = (move || Some(($($p::read(world)?,)+)))();
                drive!(cols; $($i $p),+)
            }
        }

        impl<'w, $($p: QueryParam<'w>),+> QueryMut<'w> for ($($p,)+) {
            type Item = (Entity, $($p::Item,)+);

            #[allow(non_snake_case)]
            fn run(world: &'w mut World) -> impl Iterator<Item = Self::Item> {
                let [$($p),+] = world.columns_disjoint_any_mut([$($p::id()),+]);
                let cols = (move || Some(($($p::column($p)?,)+)))();
                drive!(cols; $($i $p),+)
            }
        }
    };
}

impl_query!(0 A);
impl_query!(0 A, 1 B);
impl_query!(0 A, 1 B, 2 C);
impl_query!(0 A, 1 B, 2 C, 3 D);
impl_query!(0 A, 1 B, 2 C, 3 D, 4 E);
impl_query!(0 A, 1 B, 2 C, 3 D, 4 E, 5 F);
impl_query!(0 A, 1 B, 2 C, 3 D, 4 E, 5 F, 6 G);
impl_query!(0 A, 1 B, 2 C, 3 D, 4 E, 5 F, 6 G, 7 H);

impl World {
    pub fn query<'w, Q: Query<'w>>(&'w self) -> impl Iterator<Item = Q::Item> {
        Q::run(self)
    }

    pub fn query_mut<'w, Q: QueryMut<'w>>(&'w mut self) -> impl Iterator<Item = Q::Item> {
        Q::run(self)
    }

    pub fn single<'w, Q: Query<'w>>(&'w self) -> Option<Q::Item> {
        let mut found = Q::run(self);
        let first = found.next();
        debug_assert!(found.next().is_none(), "single query matched more than one entity");
        first
    }

    pub fn single_mut<'w, Q: QueryMut<'w>>(&'w mut self) -> Option<Q::Item> {
        let mut found = Q::run(self);
        let first = found.next();
        debug_assert!(found.next().is_none(), "single query matched more than one entity");
        first
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct A(i32);
    struct B(i32);
    struct C(i32);

    impl Component for A {}
    impl Component for B {}
    impl Component for C {}

    #[test]
    fn query_mut_takes_several_mutable_columns() {
        let mut world = World::new();
        for i in 0..10 {
            let e = world.spawn();
            world.insert(e, A(i));
            world.insert(e, B(i));
            if i % 2 == 0 {
                world.insert(e, C(1));
            }
        }
        for (_, a, b, c) in world.query_mut::<(&mut A, &mut B, &C)>() {
            a.0 += c.0;
            b.0 -= c.0;
        }
        let sum: i32 = world.query::<(&A, &B)>().map(|(_, a, b)| a.0 - b.0).sum();
        assert_eq!(sum, 10);
    }

    #[test]
    fn query_mut_can_lead_with_a_shared_column() {
        let mut world = World::new();
        let e = world.spawn();
        world.insert(e, A(2));
        world.insert(e, B(3));
        for (_, a, b) in world.query_mut::<(&A, &mut B)>() {
            b.0 += a.0;
        }
        assert_eq!(world.get::<B>(e).unwrap().0, 5);
    }

    #[test]
    fn repeating_a_component_returns_nothing_instead_of_aliasing() {
        let mut world = World::new();
        let e = world.spawn();
        world.insert(e, A(1));
        assert_eq!(world.query_mut::<(&mut A, &A)>().count(), 0);
    }

    #[test]
    fn query_shared_two() {
        let mut world = World::new();
        let e = world.spawn();
        world.insert(e, A(1));
        world.insert(e, B(2));
        let lone = world.spawn();
        world.insert(lone, A(9));

        let mut hits: Vec<_> = world
            .query::<(&A, &B)>()
            .map(|(_, a, b)| (a.0, b.0))
            .collect();
        hits.sort();
        assert_eq!(hits, vec![(1, 2)]);
    }

    #[test]
    fn query_mut_three_writes_first_reads_rest() {
        let mut world = World::new();
        let e = world.spawn();
        world.insert(e, A(0));
        world.insert(e, B(10));
        world.insert(e, C(100));

        for (_, a, b, c) in world.query_mut::<(&mut A, &B, &C)>() {
            a.0 += b.0 + c.0;
        }

        assert_eq!(world.get::<A>(e).unwrap().0, 110);
    }

    #[test]
    fn query_skips_entities_missing_a_component() {
        let mut world = World::new();
        let both = world.spawn();
        world.insert(both, A(1));
        world.insert(both, B(1));
        let only_a = world.spawn();
        world.insert(only_a, A(1));

        let count = world.query_mut::<(&mut A, &B)>().count();
        assert_eq!(count, 1);
    }

    #[test]
    fn without_skips_entities_that_have_the_component() {
        let mut world = World::new();
        let awake = world.spawn();
        world.insert(awake, A(1));
        world.insert(awake, B(1));
        let asleep = world.spawn();
        world.insert(asleep, A(1));
        world.insert(asleep, B(1));
        world.insert(asleep, C(0));
        for (_, a, _, ()) in world.query_mut::<(&mut A, &B, Without<C>)>() {
            a.0 += 10;
        }
        assert_eq!(world.get::<A>(awake).unwrap().0, 11);
        assert_eq!(world.get::<A>(asleep).unwrap().0, 1);
        let hits: Vec<Entity> = world.query::<(&A, Without<C>)>().map(|(e, ..)| e).collect();
        assert_eq!(hits, vec![awake]);
    }

    #[test]
    fn with_keeps_only_entities_that_have_the_component() {
        let mut world = World::new();
        let tagged = world.spawn();
        world.insert(tagged, A(1));
        world.insert(tagged, C(0));
        let plain = world.spawn();
        world.insert(plain, A(1));
        for (_, a, ()) in world.query_mut::<(&mut A, With<C>)>() {
            a.0 = 5;
        }
        assert_eq!(world.get::<A>(tagged).unwrap().0, 5);
        assert_eq!(world.get::<A>(plain).unwrap().0, 1);
        let hits: Vec<Entity> = world.query::<(With<C>, &A)>().map(|(e, ..)| e).collect();
        assert_eq!(hits, vec![tagged]);
    }

    #[test]
    fn filters_on_missing_columns() {
        let mut world = World::new();
        let e = world.spawn();
        world.insert(e, A(1));
        assert_eq!(world.query::<(&A, Without<B>)>().count(), 1);
        assert_eq!(world.query_mut::<(&mut A, Without<B>)>().count(), 1);
        assert_eq!(world.query::<(&A, With<B>)>().count(), 0);
        assert_eq!(world.query_mut::<(&mut A, With<B>)>().count(), 0);
    }

    #[test]
    fn without_never_drives_but_with_does() {
        let mut world = World::new();
        let e = world.spawn();
        world.insert(e, A(1));
        assert_eq!(world.query::<(Without<B>,)>().count(), 0);
        assert_eq!(world.query::<(With<A>,)>().count(), 1);
        assert_eq!(world.query_mut::<(With<A>, Without<B>)>().count(), 1);
    }

    #[test]
    fn a_rare_marker_drives_and_single_finds_it() {
        let mut world = World::new();
        for i in 0..100 {
            let e = world.spawn();
            world.insert(e, A(i));
        }
        let cam = world.spawn();
        world.insert(cam, A(7));
        world.insert(cam, C(0));
        let (e, a, ()) = world.single::<(&A, With<C>)>().unwrap();
        assert_eq!((e, a.0), (cam, 7));
        world.single_mut::<(&mut A, With<C>)>().unwrap().1.0 = 9;
        assert_eq!(world.get::<A>(cam).unwrap().0, 9);
        assert!(world.single::<(&A, With<B>)>().is_none());
    }

    #[test]
    fn smallest_column_drives_iteration() {
        let mut world = World::new();
        let es: Vec<Entity> = (0..5).map(|_| world.spawn()).collect();
        for (i, &e) in es.iter().enumerate() {
            world.insert(e, A(i as i32));
        }
        world.insert(es[4], B(0));
        world.insert(es[2], B(0));
        let order: Vec<Entity> = world.query::<(&A, &B)>().map(|(e, ..)| e).collect();
        assert_eq!(order, vec![es[4], es[2]]);
        let order: Vec<Entity> = world.query_mut::<(&mut A, &B)>().map(|(e, ..)| e).collect();
        assert_eq!(order, vec![es[4], es[2]]);
    }

    #[test]
    fn removal_and_despawn_keep_queries_consistent() {
        let mut world = World::new();
        let es: Vec<Entity> = (0..6).map(|_| world.spawn()).collect();
        for (i, &e) in es.iter().enumerate() {
            world.insert(e, A(i as i32));
            world.insert(e, B(i as i32));
        }
        assert_eq!(world.remove::<A>(es[0]).map(|a| a.0), Some(0));
        world.despawn(es[3]);
        let reused = world.spawn();
        world.insert(reused, A(100));
        for (e, a, b) in world.query_mut::<(&mut A, &mut B)>() {
            assert_ne!(e, es[0]);
            assert_ne!(e, es[3]);
            assert_eq!(a.0, b.0);
            b.0 += 1;
        }
        assert_eq!(world.get::<A>(es[3]).map(|a| a.0), None);
        assert_eq!(world.get::<A>(reused).map(|a| a.0), Some(100));
        assert_eq!(world.query::<(&A, &B)>().count(), 4);
    }

    fn bench_world(n: i32) -> World {
        let mut world = World::new();
        for i in 0..n {
            let e = world.spawn();
            world.insert(e, A(i));
            world.insert(e, B(1));
            world.insert(e, C(2));
        }
        world
    }

    #[test]
    #[ignore]
    fn bench_query_mut_three_columns() {
        let mut world = bench_world(10_000);
        let passes = 200;
        let start = web_time::Instant::now();
        for _ in 0..passes {
            for (_, a, b, c) in world.query_mut::<(&mut A, &B, &C)>() {
                a.0 = a.0.wrapping_add(b.0 + c.0);
            }
        }
        let mut_us = start.elapsed().as_secs_f64() * 1e6 / passes as f64;
        let start = web_time::Instant::now();
        let mut sum = 0i64;
        for _ in 0..passes {
            for (_, a, b, c) in world.query::<(&A, &B, &C)>() {
                sum += (a.0 + b.0 + c.0) as i64;
            }
        }
        let shared_us = start.elapsed().as_secs_f64() * 1e6 / passes as f64;
        println!("bench 10k: query_mut (&mut A, &B, &C) {mut_us:.1} us/pass, query (&A, &B, &C) {shared_us:.1} us/pass, sum {sum}");
    }
}
