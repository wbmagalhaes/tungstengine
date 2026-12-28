#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Entity {
    pub id: u32,
    pub generation: u32,
}

impl Entity {
    pub const NONE: Entity = Entity {
        id: u32::MAX,
        generation: u32::MAX,
    };
}
