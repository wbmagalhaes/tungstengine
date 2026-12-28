const LETTERS: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
const LENGTH: usize = 6;

#[cfg(not(target_arch = "wasm32"))]
fn entropy() -> u32 {
    use std::hash::{BuildHasher, Hasher, RandomState};
    RandomState::new().build_hasher().finish() as u32
}

#[cfg(target_arch = "wasm32")]
fn entropy() -> u32 {
    (js_sys::Math::random() * u32::MAX as f64) as u32
}

pub(super) fn new_code() -> String {
    let letters = (0..LENGTH).map(|_| LETTERS[entropy() as usize % LETTERS.len()] as char);
    letters.collect()
}

pub(super) fn read_code(text: &str) -> Option<String> {
    let letters = text.chars().filter(|c| !c.is_whitespace() && *c != '-');
    let code: String = letters.map(|c| c.to_ascii_uppercase()).collect();
    let valid = code.len() == LENGTH && code.bytes().all(|b| LETTERS.contains(&b));
    valid.then_some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_easy_to_say_and_forgiving_to_type() {
        let (a, b) = (new_code(), new_code());
        assert_ne!(a, b);
        assert_eq!(read_code(&a), Some(a.clone()));
        assert_eq!(read_code(" k7q-f2m "), Some("K7QF2M".to_string()));
        assert_eq!(LETTERS.len(), 32);
        for wrong in ["K7QF2", "K7QF20", "K7QF2I", "K7QF2MM", "a/b?c="] {
            assert_eq!(read_code(wrong), None, "{wrong}");
        }
    }
}
