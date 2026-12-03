use super::entity::Entity;

const EMPTY: u32 = u32::MAX;

#[derive(Clone, Copy)]
pub struct Index<'a> {
    entities: &'a [Entity],
    sparse: &'a [u32],
}

impl<'a> Index<'a> {
    pub fn entities(&self) -> &'a [Entity] {
        self.entities
    }

    #[inline]
    pub fn of(&self, e: Entity) -> Option<usize> {
        let i = *self.sparse.get(e.id as usize)?;
        if i == EMPTY {
            return None;
        }
        let i = i as usize;
        (self.entities[i] == e).then_some(i)
    }
}

pub struct SparseSet<T> {
    dense: Vec<T>,
    entities: Vec<Entity>,
    sparse: Vec<u32>,
}

impl<T> Default for SparseSet<T> {
    fn default() -> Self {
        Self {
            dense: Vec::new(),
            entities: Vec::new(),
            sparse: Vec::new(),
        }
    }
}

impl<T> SparseSet<T> {
    pub fn values(&self) -> &[T] {
        &self.dense
    }

    pub fn index(&self) -> Index<'_> {
        Index {
            entities: &self.entities,
            sparse: &self.sparse,
        }
    }

    pub fn parts_mut(&mut self) -> (Index<'_>, &mut [T]) {
        (
            Index {
                entities: &self.entities,
                sparse: &self.sparse,
            },
            &mut self.dense,
        )
    }

    #[inline]
    pub fn index_of(&self, e: Entity) -> Option<usize> {
        self.index().of(e)
    }

    pub fn contains(&self, e: Entity) -> bool {
        self.index_of(e).is_some()
    }

    pub fn get(&self, e: Entity) -> Option<&T> {
        self.index_of(e).map(|i| &self.dense[i])
    }

    pub fn get_mut(&mut self, e: Entity) -> Option<&mut T> {
        self.index_of(e).map(|i| &mut self.dense[i])
    }

    pub fn insert(&mut self, e: Entity, value: T) -> Option<T> {
        let slot = e.id as usize;
        if slot >= self.sparse.len() {
            self.sparse.resize(slot + 1, EMPTY);
        }
        let i = self.sparse[slot];
        if i != EMPTY {
            let i = i as usize;
            let same = self.entities[i] == e;
            self.entities[i] = e;
            let old = std::mem::replace(&mut self.dense[i], value);
            return same.then_some(old);
        }
        self.sparse[slot] = self.dense.len() as u32;
        self.dense.push(value);
        self.entities.push(e);
        None
    }

    pub fn remove(&mut self, e: Entity) -> Option<T> {
        let i = self.index_of(e)?;
        self.sparse[e.id as usize] = EMPTY;
        let value = self.dense.swap_remove(i);
        self.entities.swap_remove(i);
        if let Some(&moved) = self.entities.get(i) {
            self.sparse[moved.id as usize] = i as u32;
        }
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ent(id: u32, generation: u32) -> Entity {
        Entity { id, generation }
    }

    #[test]
    fn swap_remove_keeps_sparse_index_right() {
        let mut set = SparseSet::default();
        for id in 0..5 {
            set.insert(ent(id, 0), id * 10);
        }
        assert_eq!(set.remove(ent(1, 0)), Some(10));
        assert_eq!(set.remove(ent(1, 0)), None);
        assert_eq!(set.values().len(), 4);
        for id in [0, 2, 3, 4] {
            assert_eq!(set.get(ent(id, 0)), Some(&(id * 10)));
        }
        assert_eq!(set.remove(ent(4, 0)), Some(40));
        assert_eq!(set.get(ent(3, 0)), Some(&30));
        assert_eq!(set.index().entities().len(), set.values().len());
    }

    #[test]
    fn stale_generation_misses() {
        let mut set = SparseSet::default();
        set.insert(ent(3, 1), 7);
        assert_eq!(set.get(ent(3, 0)), None);
        assert_eq!(set.remove(ent(3, 0)), None);
        assert!(set.contains(ent(3, 1)));
        assert_eq!(set.insert(ent(3, 2), 8), None);
        assert_eq!(set.get(ent(3, 2)), Some(&8));
        assert_eq!(set.get(ent(3, 1)), None);
        assert_eq!(set.values().len(), 1);
    }
}
