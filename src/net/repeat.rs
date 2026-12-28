use std::collections::VecDeque;

const MOST_BYTES: usize = 1150;
const MOST_COPIES: usize = 3;
const REMEMBERED: u32 = 64;
const LOSS_DRIFT: f32 = 0.02;

#[derive(Default)]
pub(super) struct Repeater {
    next: u32,
    recent: VecDeque<Vec<u8>>,
    pub loss: f32,
}

impl Repeater {
    fn copies(&self) -> usize {
        match self.loss {
            loss if loss < 0.005 => 0,
            loss if loss < 0.05 => 1,
            loss if loss < 0.12 => 2,
            _ => MOST_COPIES,
        }
    }

    pub fn pack(&mut self, out: &mut Vec<u8>, bytes: &[u8]) {
        self.next += 1;
        out.extend(self.next.to_le_bytes());
        let mut put = |bytes: &[u8]| {
            out.extend((bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(bytes);
            out.len()
        };
        put(bytes);
        for old in self.recent.iter().take(self.copies()) {
            if put(old) + bytes.len() > MOST_BYTES {
                break;
            }
        }
        self.recent.truncate(MOST_COPIES - 1);
        self.recent.push_front(bytes.to_vec());
    }
}

#[derive(Default)]
pub(super) struct Catcher {
    newest: u32,
    seen: u64,
    pub loss: f32,
}

impl Catcher {
    fn is_new(&mut self, number: u32) -> bool {
        if number > self.newest {
            let ahead = number - self.newest;
            self.seen = self.seen.checked_shl(ahead).unwrap_or(0) | 1;
            self.newest = number;
            return true;
        }
        let bit = 1u64.checked_shl(self.newest - number).unwrap_or(0);
        let new = self.newest - number < REMEMBERED && self.seen & bit == 0;
        self.seen |= bit;
        new
    }

    fn measure(&mut self, number: u32) {
        if self.newest == 0 || number <= self.newest {
            return;
        }
        for _ in 1..(number - self.newest).min(REMEMBERED) {
            self.loss += (1.0 - self.loss) * LOSS_DRIFT;
        }
        self.loss -= self.loss * LOSS_DRIFT;
    }

    pub fn open(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        let Some((number, mut rest)) = data.split_first_chunk() else {
            return Vec::new();
        };
        let number = u32::from_le_bytes(*number);
        self.measure(number);
        let mut found = Vec::new();
        for back in 0..=MOST_COPIES as u32 {
            let Some((len, after)) = rest.split_first_chunk() else {
                break;
            };
            let len = u16::from_le_bytes(*len) as usize;
            let Some((bytes, after)) = after.split_at_checked(len) else {
                break;
            };
            rest = after;
            if number > back {
                found.push((number - back, bytes));
            }
        }
        let fresh = found.into_iter().rev();
        fresh
            .filter(|(number, _)| self.is_new(*number))
            .map(|(_, bytes)| bytes.to_vec())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::Rng;

    fn through(loss: f32) -> (usize, usize) {
        let mut rng = Rng::seeded(3);
        let (mut from, mut to) = (Repeater::default(), Catcher::default());
        let (mut got, mut last, mut sent) = (0, 0, 0);
        for i in 1..=6000u32 {
            let mut data = Vec::new();
            from.pack(&mut data, &i.to_le_bytes());
            sent += data.len();
            if rng.chance(loss) {
                continue;
            }
            for bytes in to.open(&data) {
                let value = u32::from_le_bytes(bytes.try_into().unwrap());
                assert!(value > last, "{value} after {last}");
                last = value;
                got += (i > 1000) as usize;
            }
            from.loss = to.loss;
        }
        (5000 - got.min(5000), sent / 6000)
    }

    #[test]
    fn repeats_hide_losses_and_cost_nothing_without_them() {
        assert_eq!(through(0.0), (0, 10));
        let (missing, _) = through(0.15);
        assert!(missing <= 15, "{missing} of 5000 missing");
        let (missing, _) = through(0.05);
        assert!(missing <= 15, "{missing} of 5000 missing");
    }

    #[test]
    fn repeats_arrive_once_and_garbage_is_ignored() {
        let (mut from, mut to) = (Repeater::default(), Catcher::default());
        from.loss = 1.0;
        let mut data = Vec::new();
        from.pack(&mut data, b"one");
        assert_eq!(to.open(&data), [b"one".to_vec()]);
        assert!(to.open(&data).is_empty());
        assert!(to.open(&[1, 2]).is_empty());
        assert!(to.open(&[9, 0, 0, 0, 255, 255, 1]).is_empty());
    }
}
