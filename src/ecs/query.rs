use std::any::{Any, TypeId};
use std::marker::PhantomData;

use super::entity::Entity;
use super::marker::Component;
use super::sparse::{Index, SparseSet};
use super::world::World;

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

pub trait FilterParam<'w> {
    type Column;
    fn id() -> TypeId;
    fn column(any: Option<&'w mut dyn Any>) -> Option<Self::Column>;
    fn read(world: &'w World) -> Option<Self::Column>;
    fn drive(column: &Self::Column) -> Option<&'w [Entity]>;
    fn matches(column: &Self::Column, e: Entity) -> bool;
}

impl<'w, T: Component> FilterParam<'w> for With<T> {
    type Column = Index<'w>;

    fn id() -> TypeId {
        TypeId::of::<T>()
    }

    fn column(any: Option<&'w mut dyn Any>) -> Option<Self::Column> {
        let set: &'w SparseSet<T> = any?.downcast_mut::<SparseSet<T>>()?;
        Some(set.index())
    }

    fn read(world: &'w World) -> Option<Self::Column> {
        Some(world.storage::<T>()?.index())
    }

    fn drive(column: &Self::Column) -> Option<&'w [Entity]> {
        Some(column.entities())
    }

    #[inline]
    fn matches(column: &Self::Column, e: Entity) -> bool {
        column.of(e).is_some()
    }
}

impl<'w, T: Component> FilterParam<'w> for Without<T> {
    type Column = Option<Index<'w>>;

    fn id() -> TypeId {
        TypeId::of::<T>()
    }

    fn column(any: Option<&'w mut dyn Any>) -> Option<Self::Column> {
        let set: Option<&'w SparseSet<T>> =
            any.and_then(|a| a.downcast_mut::<SparseSet<T>>().map(|s| &*s));
        Some(set.map(|s| s.index()))
    }

    fn read(world: &'w World) -> Option<Self::Column> {
        Some(world.storage::<T>().map(|s| s.index()))
    }

    fn drive(_: &Self::Column) -> Option<&'w [Entity]> {
        None
    }

    #[inline]
    fn matches(column: &Self::Column, e: Entity) -> bool {
        column.is_none_or(|index| index.of(e).is_none())
    }
}

#[derive(Clone, Copy)]
pub struct Driver<'w> {
    slot: usize,
    entities: &'w [Entity],
}

#[inline]
fn offer<'w>(best: &mut Option<Driver<'w>>, slot: usize, entities: Option<&'w [Entity]>) {
    if let Some(entities) = entities
        && best.is_none_or(|b| entities.len() < b.entities.len())
    {
        *best = Some(Driver { slot, entities });
    }
}

pub trait QueryData<'w> {
    type Item;
    type Columns;
    const LEN: usize;
    fn ids(out: &mut [TypeId]);
    fn take(slots: &mut [Option<&'w mut dyn Any>]) -> Option<Self::Columns>;
    fn drive(columns: &Self::Columns, best: &mut Option<Driver<'w>>);
    fn get(columns: &mut Self::Columns, driver: usize, i: usize, e: Entity) -> Option<Self::Item>;
}

pub trait ReadData<'w>: QueryData<'w> {
    fn read(world: &'w World) -> Option<Self::Columns>;
}

impl<'w> QueryData<'w> for () {
    type Item = Entity;
    type Columns = ();
    const LEN: usize = 0;

    fn ids(_: &mut [TypeId]) {}

    fn take(_: &mut [Option<&'w mut dyn Any>]) -> Option<Self::Columns> {
        Some(())
    }

    fn drive(_: &Self::Columns, _: &mut Option<Driver<'w>>) {}

    #[inline]
    fn get(_: &mut Self::Columns, _: usize, _: usize, e: Entity) -> Option<Self::Item> {
        Some(e)
    }
}

impl<'w> ReadData<'w> for () {
    fn read(_: &'w World) -> Option<Self::Columns> {
        Some(())
    }
}

macro_rules! impl_bare_data {
    ($($m:tt)?) => {
        impl<'w, T: Component> QueryData<'w> for &'w $($m)? T {
            type Item = (Entity, &'w $($m)? T);
            type Columns = <&'w $($m)? T as QueryParam<'w>>::Column;
            const LEN: usize = 1;

            fn ids(out: &mut [TypeId]) {
                out[0] = <&'w $($m)? T as QueryParam<'w>>::id();
            }

            fn take(slots: &mut [Option<&'w mut dyn Any>]) -> Option<Self::Columns> {
                <&'w $($m)? T as QueryParam<'w>>::column(slots[0].take())
            }

            fn drive(columns: &Self::Columns, best: &mut Option<Driver<'w>>) {
                offer(best, 0, <&'w $($m)? T as QueryParam<'w>>::drive(columns));
            }

            #[inline]
            fn get(columns: &mut Self::Columns, driver: usize, i: usize, e: Entity) -> Option<Self::Item> {
                let item = if driver == 0 {
                    <&'w $($m)? T as QueryParam<'w>>::at(columns, i)
                } else {
                    <&'w $($m)? T as QueryParam<'w>>::fetch(columns, e)?
                };
                Some((e, item))
            }
        }
    };
}

impl_bare_data!();
impl_bare_data!(mut);

impl<'w, T: Component> ReadData<'w> for &'w T {
    fn read(world: &'w World) -> Option<Self::Columns> {
        <&'w T as ReadParam<'w>>::read(world)
    }
}

macro_rules! impl_data {
    ($($i:tt $p:ident),+) => {
        impl<'w, $($p: QueryParam<'w>),+> QueryData<'w> for ($($p,)+) {
            type Item = (Entity, $($p::Item,)+);
            type Columns = ($($p::Column,)+);
            const LEN: usize = [$($i),+].len();

            fn ids(out: &mut [TypeId]) {
                $(out[$i] = $p::id();)+
            }

            fn take(slots: &mut [Option<&'w mut dyn Any>]) -> Option<Self::Columns> {
                Some(($($p::column(slots[$i].take())?,)+))
            }

            fn drive(columns: &Self::Columns, best: &mut Option<Driver<'w>>) {
                $(offer(best, $i, $p::drive(&columns.$i));)+
            }

            #[inline]
            fn get(columns: &mut Self::Columns, driver: usize, i: usize, e: Entity) -> Option<Self::Item> {
                Some((e, $(
                    if driver == $i { $p::at(&mut columns.$i, i) } else { $p::fetch(&mut columns.$i, e)? },
                )+))
            }
        }

        impl<'w, $($p: ReadParam<'w>),+> ReadData<'w> for ($($p,)+) {
            fn read(world: &'w World) -> Option<Self::Columns> {
                Some(($($p::read(world)?,)+))
            }
        }
    };
}

impl_data!(0 A);
impl_data!(0 A, 1 B);
impl_data!(0 A, 1 B, 2 C);
impl_data!(0 A, 1 B, 2 C, 3 D);
impl_data!(0 A, 1 B, 2 C, 3 D, 4 E);
impl_data!(0 A, 1 B, 2 C, 3 D, 4 E, 5 F);
impl_data!(0 A, 1 B, 2 C, 3 D, 4 E, 5 F, 6 G);
impl_data!(0 A, 1 B, 2 C, 3 D, 4 E, 5 F, 6 G, 7 H);

pub trait QueryFilter<'w> {
    type Columns;
    const LEN: usize;
    fn ids(out: &mut [TypeId]);
    fn take(slots: &mut [Option<&'w mut dyn Any>]) -> Option<Self::Columns>;
    fn read(world: &'w World) -> Option<Self::Columns>;
    fn drive(columns: &Self::Columns, best: &mut Option<Driver<'w>>, slot: usize);
    fn matches(columns: &Self::Columns, driver: usize, slot: usize, e: Entity) -> bool;
}

impl<'w> QueryFilter<'w> for () {
    type Columns = ();
    const LEN: usize = 0;

    fn ids(_: &mut [TypeId]) {}

    fn take(_: &mut [Option<&'w mut dyn Any>]) -> Option<Self::Columns> {
        Some(())
    }

    fn read(_: &'w World) -> Option<Self::Columns> {
        Some(())
    }

    fn drive(_: &Self::Columns, _: &mut Option<Driver<'w>>, _: usize) {}

    #[inline]
    fn matches(_: &Self::Columns, _: usize, _: usize, _: Entity) -> bool {
        true
    }
}

impl<'w, P: FilterParam<'w>, R: QueryFilter<'w>> QueryFilter<'w> for (P, R) {
    type Columns = (P::Column, R::Columns);
    const LEN: usize = 1 + R::LEN;

    fn ids(out: &mut [TypeId]) {
        out[0] = P::id();
        R::ids(&mut out[1..]);
    }

    fn take(slots: &mut [Option<&'w mut dyn Any>]) -> Option<Self::Columns> {
        let column = P::column(slots[0].take())?;
        Some((column, R::take(&mut slots[1..])?))
    }

    fn read(world: &'w World) -> Option<Self::Columns> {
        Some((P::read(world)?, R::read(world)?))
    }

    fn drive(columns: &Self::Columns, best: &mut Option<Driver<'w>>, slot: usize) {
        offer(best, slot, P::drive(&columns.0));
        R::drive(&columns.1, best, slot + 1);
    }

    #[inline]
    fn matches(columns: &Self::Columns, driver: usize, slot: usize, e: Entity) -> bool {
        (driver == slot || P::matches(&columns.0, e)) && R::matches(&columns.1, driver, slot + 1, e)
    }
}

struct Cursor<'w, D: QueryData<'w>, F: QueryFilter<'w>> {
    data: D::Columns,
    filter: F::Columns,
    entities: &'w [Entity],
    driver: usize,
    at: usize,
}

impl<'w, D: QueryData<'w>, F: QueryFilter<'w>> Cursor<'w, D, F> {
    fn start<W>(data: Option<D::Columns>, filter: Option<F::Columns>) -> State<'w, D, F, W> {
        let (Some(data), Some(filter)) = (data, filter) else {
            return State::Done;
        };
        let mut best = None;
        D::drive(&data, &mut best);
        F::drive(&filter, &mut best, D::LEN);
        let Some(Driver { slot, entities }) = best else {
            return State::Done;
        };
        State::Running(Self {
            data,
            filter,
            entities,
            driver: slot,
            at: 0,
        })
    }

    #[inline]
    fn next(&mut self) -> Option<D::Item> {
        while let Some(&e) = self.entities.get(self.at) {
            let i = self.at;
            self.at += 1;
            if F::matches(&self.filter, self.driver, D::LEN, e)
                && let Some(item) = D::get(&mut self.data, self.driver, i, e)
            {
                return Some(item);
            }
        }
        None
    }

    fn remaining(&self) -> usize {
        self.entities.len() - self.at
    }
}

enum State<'w, D: QueryData<'w>, F: QueryFilter<'w>, W> {
    Pending(W),
    Running(Cursor<'w, D, F>),
    Done,
}

impl<'w, D: QueryData<'w>, F: QueryFilter<'w>, W> State<'w, D, F, W> {
    fn begun<G: QueryFilter<'w>>(self) -> State<'w, D, G, W> {
        match self {
            State::Pending(world) => State::Pending(world),
            _ => panic!("query filters must be added before iteration starts"),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            State::Pending(_) => (0, None),
            State::Running(cursor) => (0, Some(cursor.remaining())),
            State::Done => (0, Some(0)),
        }
    }
}

const MAX_COLUMNS: usize = 16;

fn borrow_columns<'w>(
    world: &'w mut World,
    ids: &[TypeId],
) -> [Option<&'w mut dyn Any>; MAX_COLUMNS] {
    let mut slots = [const { None }; MAX_COLUMNS];
    macro_rules! disjoint {
        ($($n:literal)+) => {
            match ids.len() {
                $($n => {
                    let ids: [TypeId; $n] = ids.try_into().unwrap();
                    for (slot, column) in slots.iter_mut().zip(world.columns_disjoint_any_mut(ids)) {
                        *slot = column;
                    }
                })+
                _ => {}
            }
        };
    }
    disjoint!(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16);
    slots
}

pub struct Query<'w, D: ReadData<'w>, F: QueryFilter<'w> = ()> {
    state: State<'w, D, F, &'w World>,
}

impl<'w, D: ReadData<'w>, F: QueryFilter<'w>> Query<'w, D, F> {
    pub fn with<T: Component>(self) -> Query<'w, D, (With<T>, F)> {
        Query {
            state: self.state.begun(),
        }
    }

    pub fn without<T: Component>(self) -> Query<'w, D, (Without<T>, F)> {
        Query {
            state: self.state.begun(),
        }
    }

    pub fn single(mut self) -> Option<D::Item> {
        let first = self.next();
        debug_assert!(
            self.next().is_none(),
            "single query matched more than one entity"
        );
        first
    }
}

impl<'w, D: ReadData<'w>, F: QueryFilter<'w>> Iterator for Query<'w, D, F> {
    type Item = D::Item;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if let State::Pending(world) = self.state {
            self.state = Cursor::start(D::read(world), F::read(world));
        }
        match &mut self.state {
            State::Running(cursor) => cursor.next(),
            _ => None,
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.state.size_hint()
    }
}

pub struct QueryMut<'w, D: QueryData<'w>, F: QueryFilter<'w> = ()> {
    state: State<'w, D, F, &'w mut World>,
}

impl<'w, D: QueryData<'w>, F: QueryFilter<'w>> QueryMut<'w, D, F> {
    pub fn with<T: Component>(self) -> QueryMut<'w, D, (With<T>, F)> {
        QueryMut {
            state: self.state.begun(),
        }
    }

    pub fn without<T: Component>(self) -> QueryMut<'w, D, (Without<T>, F)> {
        QueryMut {
            state: self.state.begun(),
        }
    }

    pub fn single(mut self) -> Option<D::Item> {
        let first = self.next();
        debug_assert!(
            self.next().is_none(),
            "single query matched more than one entity"
        );
        first
    }

    fn start(world: &'w mut World) -> State<'w, D, F, &'w mut World> {
        const {
            assert!(
                D::LEN + F::LEN <= MAX_COLUMNS,
                "a query takes at most 16 columns"
            )
        };
        let mut ids = [TypeId::of::<()>(); MAX_COLUMNS];
        D::ids(&mut ids[..D::LEN]);
        F::ids(&mut ids[D::LEN..D::LEN + F::LEN]);
        let mut slots = borrow_columns(world, &ids[..D::LEN + F::LEN]);
        let (data, filter) = slots.split_at_mut(D::LEN);
        Cursor::start(D::take(data), F::take(filter))
    }
}

impl<'w, D: QueryData<'w>, F: QueryFilter<'w>> Iterator for QueryMut<'w, D, F> {
    type Item = D::Item;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if matches!(self.state, State::Pending(_))
            && let State::Pending(world) = std::mem::replace(&mut self.state, State::Done)
        {
            self.state = Self::start(world);
        }
        match &mut self.state {
            State::Running(cursor) => cursor.next(),
            _ => None,
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.state.size_hint()
    }
}

impl World {
    pub fn query<'w, D: ReadData<'w>>(&'w self) -> Query<'w, D> {
        Query {
            state: State::Pending(self),
        }
    }

    pub fn query_mut<'w, D: QueryData<'w>>(&'w mut self) -> QueryMut<'w, D> {
        QueryMut {
            state: State::Pending(self),
        }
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
        for (_, a, _) in world.query_mut::<(&mut A, &B)>().without::<C>() {
            a.0 += 10;
        }
        assert_eq!(world.get::<A>(awake).unwrap().0, 11);
        assert_eq!(world.get::<A>(asleep).unwrap().0, 1);
        let hits: Vec<Entity> = world.query::<&A>().without::<C>().map(|(e, _)| e).collect();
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
        for (_, a) in world.query_mut::<&mut A>().with::<C>() {
            a.0 = 5;
        }
        assert_eq!(world.get::<A>(tagged).unwrap().0, 5);
        assert_eq!(world.get::<A>(plain).unwrap().0, 1);
        let hits: Vec<Entity> = world.query::<(&A,)>().with::<C>().map(|(e, _)| e).collect();
        assert_eq!(hits, vec![tagged]);
    }

    #[test]
    fn filters_chain_and_mix() {
        let mut world = World::new();
        let hit = world.spawn();
        world.insert(hit, A(1));
        world.insert(hit, B(0));
        let both = world.spawn();
        world.insert(both, A(2));
        world.insert(both, B(0));
        world.insert(both, C(0));
        let neither = world.spawn();
        world.insert(neither, A(3));
        let hits: Vec<(Entity, i32)> = world
            .query::<&A>()
            .with::<B>()
            .without::<C>()
            .map(|(e, a)| (e, a.0))
            .collect();
        assert_eq!(hits, vec![(hit, 1)]);
        let n = world
            .query_mut::<(&mut A,)>()
            .without::<B>()
            .without::<C>()
            .count();
        assert_eq!(n, 1);
    }

    #[test]
    fn filters_on_missing_columns() {
        let mut world = World::new();
        let e = world.spawn();
        world.insert(e, A(1));
        assert_eq!(world.query::<&A>().without::<B>().count(), 1);
        assert_eq!(world.query_mut::<&mut A>().without::<B>().count(), 1);
        assert_eq!(world.query::<&A>().with::<B>().count(), 0);
        assert_eq!(world.query_mut::<&mut A>().with::<B>().count(), 0);
    }

    #[test]
    fn filter_only_queries_yield_entities() {
        let mut world = World::new();
        let e = world.spawn();
        world.insert(e, A(1));
        let other = world.spawn();
        world.insert(other, B(1));
        assert_eq!(world.query::<()>().count(), 0);
        assert_eq!(world.query::<()>().without::<B>().count(), 0);
        assert_eq!(world.query::<()>().with::<A>().single(), Some(e));
        assert_eq!(
            world.query::<()>().with::<A>().without::<B>().single(),
            Some(e)
        );
        assert_eq!(
            world.query_mut::<()>().with::<B>().without::<A>().single(),
            Some(other)
        );
        assert_eq!(world.query::<()>().with::<A>().with::<B>().count(), 0);
    }

    #[test]
    fn with_drives_and_without_never_drives() {
        let mut world = World::new();
        let es: Vec<Entity> = (0..5).map(|_| world.spawn()).collect();
        for (i, &e) in es.iter().enumerate() {
            world.insert(e, A(i as i32));
        }
        world.insert(es[3], C(0));
        world.insert(es[1], C(0));
        let order: Vec<Entity> = world.query::<&A>().with::<C>().map(|(e, _)| e).collect();
        assert_eq!(order, vec![es[3], es[1]]);
        let order: Vec<Entity> = world
            .query_mut::<&mut A>()
            .with::<C>()
            .map(|(e, _)| e)
            .collect();
        assert_eq!(order, vec![es[3], es[1]]);
        let order: Vec<Entity> = world.query::<&A>().without::<C>().map(|(e, _)| e).collect();
        assert_eq!(order, vec![es[0], es[2], es[4]]);
        world.insert(es[0], B(0));
        let order: Vec<Entity> = world.query::<&A>().without::<B>().map(|(e, _)| e).collect();
        assert_eq!(order, vec![es[1], es[2], es[3], es[4]]);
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
        let (e, a) = world.query::<&A>().with::<C>().single().unwrap();
        assert_eq!((e, a.0), (cam, 7));
        world
            .query_mut::<&mut A>()
            .with::<C>()
            .single()
            .unwrap()
            .1
            .0 = 9;
        assert_eq!(world.get::<A>(cam).unwrap().0, 9);
        assert!(world.query::<&A>().with::<B>().single().is_none());
    }

    #[test]
    fn a_filter_on_the_data_component_still_matches_on_shared_reads() {
        let mut world = World::new();
        let e = world.spawn();
        world.insert(e, A(1));
        assert_eq!(world.query::<&A>().with::<A>().count(), 1);
        assert_eq!(world.query::<&A>().without::<A>().count(), 0);
    }

    #[test]
    #[should_panic(expected = "before iteration starts")]
    fn filters_after_iteration_started_panic() {
        let mut world = World::new();
        let e = world.spawn();
        world.insert(e, A(1));
        let mut q = world.query::<&A>();
        q.next();
        let _ = q.with::<B>();
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "more than one entity")]
    fn single_asserts_a_unique_match() {
        let mut world = World::new();
        for _ in 0..2 {
            let e = world.spawn();
            world.insert(e, A(1));
        }
        let _ = world.query::<&A>().single();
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
        println!(
            "bench 10k: query_mut (&mut A, &B, &C) {mut_us:.1} us/pass, query (&A, &B, &C) {shared_us:.1} us/pass, sum {sum}"
        );
    }
}
