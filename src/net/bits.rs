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
        BitWriter::after(Vec::new(), ids)
    }

    pub fn after(bytes: Vec<u8>, ids: &'a EntityIds) -> Self {
        let bits = bytes.len() * 8;
        BitWriter { ids, bytes, bits }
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
        debug_assert!(count <= u64::BITS);
        if count == 0 {
            return;
        }
        let used = self.bits % 8;
        let kept = value & (u64::MAX >> (u64::BITS - count));
        let mut wide = (kept as u128) << used;
        if used > 0 {
            wide |= self.bytes.pop().unwrap_or(0) as u128;
        }
        let len = (used + count as usize).div_ceil(8);
        let end = self.bytes.len() + len;
        self.bytes.extend_from_slice(&wide.to_le_bytes());
        self.bytes.truncate(end);
        self.bits += count as usize;
    }

    pub fn bytes(&mut self, bytes: &[u8]) {
        if self.bits.is_multiple_of(8) {
            self.bytes.extend_from_slice(bytes);
            self.bits += bytes.len() * 8;
            return;
        }
        let (words, rest) = bytes.as_chunks();
        for word in words {
            self.bits(u64::from_le_bytes(*word), u64::BITS);
        }
        for &byte in rest {
            self.bits(byte as u64, u8::BITS);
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
        if count == 0 {
            return Ok(0);
        }
        let (first, used) = (self.at / 8, self.at % 8);
        let len = (used + count as usize).div_ceil(8);
        let mut wide = [0; 16];
        match self.bytes.get(first..first + 16) {
            Some(near) => wide.copy_from_slice(near),
            None => wide[..len].copy_from_slice(&self.bytes[first..first + len]),
        }
        self.at += count as usize;
        let value = (u128::from_le_bytes(wide) >> used) as u64;
        Ok(value & (u64::MAX >> (u64::BITS - count)))
    }

    pub fn bytes(&mut self, len: usize) -> Result<Vec<u8>, NetError> {
        if self.remaining_bits() / 8 < len {
            return Err(NetError::UnexpectedEnd);
        }
        if self.at.is_multiple_of(8) {
            let start = self.at / 8;
            self.at += len * 8;
            return Ok(self.bytes[start..start + len].to_vec());
        }
        let mut bytes = Vec::with_capacity(len);
        for _ in 0..len / 8 {
            bytes.extend_from_slice(&self.bits(u64::BITS)?.to_le_bytes());
        }
        for _ in 0..len % 8 {
            bytes.push(self.bits(u8::BITS)? as u8);
        }
        Ok(bytes)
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
