use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{BuildHasher, Hash};

use glam::{DVec2, DVec3, IVec2, IVec3, Quat, UVec2, Vec2, Vec3, Vec4};

use super::{BitReader, BitWriter, NetError, NetId};
use crate::color::Color;
use crate::ecs::Entity;

const MAX_ITEMS: usize = 1 << 20;

pub trait NetValue: Sized {
    fn write(&self, w: &mut BitWriter);

    fn read(r: &mut BitReader) -> Result<Self, NetError>;
}

macro_rules! integers {
    ($write:ident, $read:ident, $wide:ty: $($t:ty),*) => {$(
        impl NetValue for $t {
            fn write(&self, w: &mut BitWriter) {
                w.$write(*self as $wide);
            }

            fn read(r: &mut BitReader) -> Result<Self, NetError> {
                <$t>::try_from(r.$read()?).map_err(|_| NetError::InvalidData)
            }
        }
    )*};
}

integers!(unsigned, unsigned, u64: u16, u32, u64, usize);
integers!(signed, signed, i64: i16, i32, i64, isize);

macro_rules! fixed {
    ($($t:ty, $raw:ty, $bits:literal, $to:expr, $from:expr;)*) => {$(
        impl NetValue for $t {
            fn write(&self, w: &mut BitWriter) {
                w.bits($to(*self) as u64, $bits);
            }

            fn read(r: &mut BitReader) -> Result<Self, NetError> {
                Ok($from(r.bits($bits)? as $raw))
            }
        }
    )*};
}

fixed! {
    u8, u8, 8, |v: u8| v, |v: u8| v;
    i8, u8, 8, |v: i8| v as u8, |v: u8| v as i8;
    f32, u32, 32, f32::to_bits, f32::from_bits;
    f64, u64, 64, f64::to_bits, f64::from_bits;
}

macro_rules! vectors {
    ($($t:ty: $($field:ident),*;)*) => {$(
        impl NetValue for $t {
            fn write(&self, w: &mut BitWriter) {
                $(self.$field.write(w);)*
            }

            fn read(r: &mut BitReader) -> Result<Self, NetError> {
                let mut value = <$t>::default();
                $(value.$field = NetValue::read(r)?;)*
                Ok(value)
            }
        }
    )*};
}

vectors! {
    Vec2: x, y;
    Vec3: x, y, z;
    Vec4: x, y, z, w;
    DVec2: x, y;
    DVec3: x, y, z;
    IVec2: x, y;
    IVec3: x, y, z;
    UVec2: x, y;
    Quat: x, y, z, w;
}

macro_rules! tuples {
    ($($name:ident)*) => {
        impl<$($name: NetValue),*> NetValue for ($($name,)*) {
            #[allow(non_snake_case)]
            fn write(&self, w: &mut BitWriter) {
                let ($($name,)*) = self;
                $($name.write(w);)*
            }

            fn read(r: &mut BitReader) -> Result<Self, NetError> {
                Ok(($($name::read(r)?,)*))
            }
        }
    };
}

tuples!(A);
tuples!(A B);
tuples!(A B C);
tuples!(A B C D);

impl NetValue for () {
    fn write(&self, _: &mut BitWriter) {}

    fn read(_: &mut BitReader) -> Result<Self, NetError> {
        Ok(())
    }
}

impl NetValue for bool {
    fn write(&self, w: &mut BitWriter) {
        w.bit(*self);
    }

    fn read(r: &mut BitReader) -> Result<Self, NetError> {
        r.bit()
    }
}

impl NetValue for char {
    fn write(&self, w: &mut BitWriter) {
        w.unsigned(*self as u64);
    }

    fn read(r: &mut BitReader) -> Result<Self, NetError> {
        char::from_u32(u32::read(r)?).ok_or(NetError::InvalidData)
    }
}

impl NetValue for String {
    fn write(&self, w: &mut BitWriter) {
        self.len().write(w);
        for byte in self.bytes() {
            byte.write(w);
        }
    }

    fn read(r: &mut BitReader) -> Result<Self, NetError> {
        String::from_utf8(Vec::read(r)?).map_err(|_| NetError::InvalidData)
    }
}

impl NetValue for Color {
    fn write(&self, w: &mut BitWriter) {
        [self.r, self.g, self.b, self.a].write(w);
    }

    fn read(r: &mut BitReader) -> Result<Self, NetError> {
        let [r, g, b, a] = NetValue::read(r)?;
        Ok(Color { r, g, b, a })
    }
}

impl NetValue for NetId {
    fn write(&self, w: &mut BitWriter) {
        self.player.write(w);
        self.index.write(w);
    }

    fn read(r: &mut BitReader) -> Result<Self, NetError> {
        Ok(NetId {
            player: NetValue::read(r)?,
            index: NetValue::read(r)?,
        })
    }
}

impl NetValue for Entity {
    fn write(&self, w: &mut BitWriter) {
        w.ids().net(*self).write(w);
    }

    fn read(r: &mut BitReader) -> Result<Self, NetError> {
        let id = Option::<NetId>::read(r)?;
        Ok(id.and_then(|id| r.ids().local(id)).unwrap_or(Entity::NONE))
    }
}

impl<T: NetValue> NetValue for Option<T> {
    fn write(&self, w: &mut BitWriter) {
        w.bit(self.is_some());
        if let Some(value) = self {
            value.write(w);
        }
    }

    fn read(r: &mut BitReader) -> Result<Self, NetError> {
        r.bit()?.then(|| T::read(r)).transpose()
    }
}

impl<T: NetValue, const N: usize> NetValue for [T; N] {
    fn write(&self, w: &mut BitWriter) {
        for item in self {
            item.write(w);
        }
    }

    fn read(r: &mut BitReader) -> Result<Self, NetError> {
        let items = (0..N).map(|_| T::read(r)).collect::<Result<Vec<_>, _>>()?;
        items.try_into().map_err(|_| NetError::InvalidData)
    }
}

fn read_items<T: NetValue, C: FromIterator<T>>(r: &mut BitReader) -> Result<C, NetError> {
    let len = usize::read(r)?;
    if len > MAX_ITEMS {
        return Err(NetError::InvalidData);
    }
    (0..len).map(|_| T::read(r)).collect()
}

impl<T: NetValue> NetValue for Vec<T> {
    fn write(&self, w: &mut BitWriter) {
        self.len().write(w);
        for item in self {
            item.write(w);
        }
    }

    fn read(r: &mut BitReader) -> Result<Self, NetError> {
        read_items(r)
    }
}

impl<T: NetValue + Eq + Hash, S: BuildHasher + Default> NetValue for HashSet<T, S> {
    fn write(&self, w: &mut BitWriter) {
        self.len().write(w);
        for item in self {
            item.write(w);
        }
    }

    fn read(r: &mut BitReader) -> Result<Self, NetError> {
        read_items(r)
    }
}

impl<K: NetValue + Eq + Hash, V: NetValue, S: BuildHasher + Default> NetValue for HashMap<K, V, S> {
    fn write(&self, w: &mut BitWriter) {
        self.len().write(w);
        for (key, value) in self {
            key.write(w);
            value.write(w);
        }
    }

    fn read(r: &mut BitReader) -> Result<Self, NetError> {
        read_items::<(K, V), _>(r)
    }
}

impl<K: NetValue + Ord, V: NetValue> NetValue for BTreeMap<K, V> {
    fn write(&self, w: &mut BitWriter) {
        self.len().write(w);
        for (key, value) in self {
            key.write(w);
            value.write(w);
        }
    }

    fn read(r: &mut BitReader) -> Result<Self, NetError> {
        read_items::<(K, V), _>(r)
    }
}
