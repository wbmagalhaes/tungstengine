use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Packed(pub Vec<u8>);

impl Packed {
    pub fn encode(&self) -> String {
        base64(&rle(&self.0))
    }

    pub fn decode(text: &str) -> Option<Packed> {
        unbase64(text).and_then(|b| unrle(&b)).map(Packed)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<Vec<u8>> for Packed {
    fn from(bytes: Vec<u8>) -> Self {
        Packed(bytes)
    }
}

impl Serialize for Packed {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.encode())
    }
}

impl<'de> Deserialize<'de> for Packed {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        Ok(Packed::decode(&text).unwrap_or_default())
    }
}

fn rle(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let v = bytes[i];
        let mut n = 1;
        while i + n < bytes.len() && bytes[i + n] == v && n < 255 {
            n += 1;
        }
        out.push(n as u8);
        out.push(v);
        i += n;
    }
    out
}

fn unrle(bytes: &[u8]) -> Option<Vec<u8>> {
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    Some(
        bytes
            .chunks(2)
            .flat_map(|p| std::iter::repeat_n(p[1], p[0] as usize))
            .collect(),
    )
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for k in 0..4 {
            if k <= chunk.len() {
                out.push(B64[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn unbase64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let chars: Vec<u8> = text.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    for chunk in chars.chunks(4) {
        let mut n = 0u32;
        let mut pad = 0;
        for (k, c) in chunk.iter().enumerate() {
            let v = if *c == b'=' {
                pad += 1;
                0
            } else {
                B64.iter().position(|b| b == c)? as u32
            };
            n |= v << (18 - 6 * k);
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..3 - pad]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize, Deserialize, PartialEq, Debug)]
    struct Doc {
        cells: Packed,
    }

    #[test]
    fn long_runs_pack_small_and_roundtrip() {
        let mut bytes = vec![0u8; 600];
        bytes[10] = 1;
        bytes.extend(std::iter::repeat_n(255, 300));
        let packed = Packed(bytes.clone());
        let text = packed.encode();
        assert!(text.len() < 40, "{text}");
        assert_eq!(Packed::decode(&text), Some(packed));
    }

    #[test]
    fn serializes_as_a_plain_string_field() {
        let doc = Doc {
            cells: Packed(vec![3, 3, 3, 7]),
        };
        let text = toml::to_string(&doc).unwrap();
        assert!(text.starts_with("cells = \""), "{text}");
        let back: Doc = toml::from_str(&text).unwrap();
        assert_eq!(back, doc);
        let broken: Doc = toml::from_str("cells = \"!!\"").unwrap();
        assert!(broken.cells.is_empty());
    }
}
