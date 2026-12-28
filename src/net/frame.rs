use super::{Channel, PlayerId};

const RELIABLE: u8 = 0;
const UNRELIABLE: u8 = 1;
const UNRELIABLE_EXCEPT: u8 = 2;

pub(super) struct Frame {
    pub channel: Channel,
    pub bytes: Vec<u8>,
    pub skip: Vec<PlayerId>,
}

impl Frame {
    pub fn new(channel: Channel, bytes: Vec<u8>) -> Self {
        let skip = Vec::new();
        Frame {
            channel,
            bytes,
            skip,
        }
    }

    pub fn pack(self) -> Vec<u8> {
        let mut bytes = self.bytes;
        if self.channel == Channel::Reliable {
            bytes.push(RELIABLE);
        } else if self.skip.is_empty() {
            bytes.push(UNRELIABLE);
        } else {
            let skip = &self.skip[..self.skip.len().min(u8::MAX as usize)];
            bytes.extend(skip.iter().flat_map(|p| p.to_le_bytes()));
            bytes.extend([skip.len() as u8, UNRELIABLE_EXCEPT]);
        }
        bytes
    }

    pub fn unpack(mut bytes: Vec<u8>) -> Option<Self> {
        match bytes.pop()? {
            RELIABLE => Some(Frame::new(Channel::Reliable, bytes)),
            UNRELIABLE => Some(Frame::new(Channel::Unreliable, bytes)),
            UNRELIABLE_EXCEPT => {
                let count = bytes.pop()? as usize;
                let start = bytes.len().checked_sub(count * 2)?;
                let (pairs, _) = bytes[start..].as_chunks();
                let skip = pairs.iter().map(|p| PlayerId::from_le_bytes(*p)).collect();
                bytes.truncate(start);
                Some(Frame {
                    channel: Channel::Unreliable,
                    bytes,
                    skip,
                })
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_keep_who_to_skip() {
        for (channel, skip) in [
            (Channel::Reliable, vec![]),
            (Channel::Unreliable, vec![]),
            (Channel::Unreliable, vec![2, 700]),
        ] {
            let mut frame = Frame::new(channel, vec![9, 8, 7]);
            frame.skip = skip.clone();
            let back = Frame::unpack(frame.pack()).unwrap();
            assert_eq!(
                (back.channel, back.bytes, back.skip),
                (channel, vec![9, 8, 7], skip)
            );
        }
        assert!(Frame::unpack(vec![]).is_none());
        assert!(Frame::unpack(vec![1, 200, 2]).is_none());
        assert!(Frame::unpack(vec![1, 9]).is_none());
    }
}
