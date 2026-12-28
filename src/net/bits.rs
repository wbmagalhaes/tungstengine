use std::fmt;

use crate::ecs::{Entity, FastMap};

const CHUNK_BITS: u32 = 4;
const CHUNK_MASK: u64 = (1 << CHUNK_BITS) - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetError {
    UnexpectedEnd,
    InvalidData,
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            NetError::UnexpectedEnd => "network message ended early",
            NetError::InvalidData => "network message has invalid data",
        })
    }
}

impl std::error::Error for NetError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NetId {
    pub player: u16,
    pub index: u32,
}

#[derive(Default)]
pub struct EntityIds {
    to_net: FastMap<Entity, NetId>,
    to_local: FastMap<NetId, Entity>,
}

impl EntityIds {
    pub fn link(&mut self, e: Entity, id: NetId) {
        self.unlink(e);
        if let Some(old) = self.to_local.insert(id, e) {
            self.to_net.remove(&old);
        }
        self.to_net.insert(e, id);
    }

    pub fn unlink(&mut self, e: Entity) -> Option<NetId> {
        let id = self.to_net.remove(&e)?;
        self.to_local.remove(&id);
        Some(id)
    }

    pub fn net(&self, e: Entity) -> Option<NetId> {
        self.to_net.get(&e).copied()
    }

    pub fn local(&self, id: NetId) -> Option<Entity> {
        self.to_local.get(&id).copied()
    }
}

pub struct BitWriter<'a> {
    ids: &'a EntityIds,
    bytes: Vec<u8>,
    bits: usize,
}

impl<'a> BitWriter<'a> {
    pub fn new(ids: &'a EntityIds) -> Self {
        BitWriter {
            ids,
            bytes: Vec::new(),
            bits: 0,
        }
    }

    pub fn ids(&self) -> &'a EntityIds {
        self.ids
    }

    pub fn len_bits(&self) -> usize {
        self.bits
    }

    pub fn finish(self) -> Vec<u8> {
        self.bytes
    }

    pub fn bits(&mut self, value: u64, count: u32) {
        let mut left = count;
        let mut value = value;
        while left > 0 {
            let used = (self.bits % 8) as u32;
            if used == 0 {
                self.bytes.push(0);
            }
            let take = left.min(8 - used);
            let part = (value & ((1 << take) - 1)) as u8;
            if let Some(last) = self.bytes.last_mut() {
                *last |= part << used;
            }
            value >>= take;
            left -= take;
            self.bits += take as usize;
        }
    }

    pub fn bit(&mut self, value: bool) {
        self.bits(value as u64, 1);
    }

    pub fn unsigned(&mut self, mut value: u64) {
        loop {
            let rest = value >> CHUNK_BITS;
            self.bits(value & CHUNK_MASK, CHUNK_BITS);
            self.bit(rest != 0);
            if rest == 0 {
                return;
            }
            value = rest;
        }
    }

    pub fn signed(&mut self, value: i64) {
        self.unsigned(((value << 1) ^ (value >> 63)) as u64);
    }
}

pub struct BitReader<'a> {
    ids: &'a EntityIds,
    bytes: &'a [u8],
    at: usize,
}

impl<'a> BitReader<'a> {
    pub fn new(bytes: &'a [u8], ids: &'a EntityIds) -> Self {
        BitReader { ids, bytes, at: 0 }
    }

    pub fn ids(&self) -> &'a EntityIds {
        self.ids
    }

    pub fn remaining_bits(&self) -> usize {
        self.bytes.len() * 8 - self.at
    }

    pub fn bits(&mut self, count: u32) -> Result<u64, NetError> {
        if self.remaining_bits() < count as usize {
            return Err(NetError::UnexpectedEnd);
        }
        let mut value = 0;
        let mut done = 0;
        while done < count {
            let used = (self.at % 8) as u32;
            let take = (count - done).min(8 - used);
            let part = (self.bytes[self.at / 8] >> used) as u64 & ((1 << take) - 1);
            value |= part << done;
            done += take;
            self.at += take as usize;
        }
        Ok(value)
    }

    pub fn bit(&mut self) -> Result<bool, NetError> {
        Ok(self.bits(1)? == 1)
    }

    pub fn unsigned(&mut self) -> Result<u64, NetError> {
        let mut value = 0;
        for shift in (0..u64::BITS).step_by(CHUNK_BITS as usize) {
            value |= self.bits(CHUNK_BITS)? << shift;
            if !self.bit()? {
                return Ok(value);
            }
        }
        Err(NetError::InvalidData)
    }

    pub fn signed(&mut self) -> Result<i64, NetError> {
        let raw = self.unsigned()?;
        Ok((raw >> 1) as i64 ^ -((raw & 1) as i64))
    }
}
