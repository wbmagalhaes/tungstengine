use std::collections::VecDeque;

const KEPT: usize = 8;
const SENDABLE: usize = 4;
const SETTLE: f64 = 0.5;
const MARK_BYTES: usize = 2;

#[cfg(test)]
thread_local! {
    pub(super) static WHOLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn mark(bytes: &[u8]) -> u16 {
    let step = |hash: u32, byte: &u8| (hash ^ *byte as u32).wrapping_mul(0x0100_0193);
    let hash = bytes.iter().fold(0x811c_9dc5, step);
    (hash ^ (hash >> 16)) as u16
}

fn difference(base: &[u8], now: &[u8]) -> Vec<u8> {
    let mut mask = vec![0; now.len().div_ceil(8)];
    let mut changed = Vec::new();
    for (i, (a, b)) in base.iter().zip(now).enumerate() {
        if a != b {
            mask[i / 8] |= 1 << (i % 8);
            changed.push(a ^ b);
        }
    }
    mask.append(&mut changed);
    mask
}

fn restore(base: &[u8], patch: &[u8]) -> Option<Vec<u8>> {
    let (mask, changed) = patch.split_at_checked(base.len().div_ceil(8))?;
    let mut changed = changed.iter();
    let mut now = base.to_vec();
    for (i, byte) in now.iter_mut().enumerate() {
        if mask[i / 8] & (1 << (i % 8)) != 0 {
            *byte ^= changed.next()?;
        }
    }
    changed.next().is_none().then_some(now)
}

#[derive(Default)]
pub(super) struct Bases(VecDeque<(f64, Vec<u8>)>);

impl Bases {
    pub fn push(&mut self, now: f64, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.0.retain(|(_, kept)| kept != bytes);
        self.0.push_back((now, bytes.to_vec()));
        if self.0.len() > KEPT {
            self.0.pop_front();
        }
    }

    pub fn list(&self) -> Vec<Vec<u8>> {
        self.0.iter().map(|(_, bytes)| bytes.clone()).collect()
    }

    pub fn age(&self, now: f64) -> f64 {
        self.0.back().map_or(f64::INFINITY, |(at, _)| now - at)
    }

    pub fn patch(&self, now: f64, bytes: &[u8]) -> Option<(u16, Vec<u8>)> {
        #[cfg(test)]
        if WHOLE.get() {
            return None;
        }
        let recent = self.0.iter().rev().take(SENDABLE);
        let (_, base) = recent
            .filter(|(_, base)| base.len() == bytes.len())
            .find(|(at, _)| now - at >= SETTLE)?;
        let patch = difference(base, bytes);
        (patch.len() + MARK_BYTES < bytes.len()).then(|| (mark(base), patch))
    }

    pub fn resolve(&self, base: u16, patch: &[u8]) -> Option<Vec<u8>> {
        let (_, base) = self.0.iter().rev().find(|(_, kept)| mark(kept) == base)?;
        restore(base, patch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_change_is_a_small_patch() {
        let mut bases = Bases::default();
        let base: Vec<u8> = (0..40).collect();
        bases.push(0.0, &base);
        let mut now = base.clone();
        now[1] = 90;
        now[39] = 0;
        assert!(bases.patch(0.1, &now).is_none());
        let (mark, patch) = bases.patch(1.0, &now).unwrap();
        assert_eq!(patch.len(), 7);
        assert_eq!(bases.resolve(mark, &patch), Some(now));
        assert_eq!(bases.resolve(mark ^ 1, &patch), None);
        assert_eq!(bases.resolve(mark, &patch[..6]), None);
        assert_eq!(bases.resolve(mark, &[]), None);
        let other: Vec<u8> = base.iter().map(|b| b ^ 255).collect();
        assert!(bases.patch(1.0, &other).is_none());
    }
}
