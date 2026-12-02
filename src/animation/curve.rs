use serde::{Deserialize, Serialize};

use super::Ease;

pub const MAX_KEYS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Key {
    pub t: f32,
    pub v: f32,
    pub tin: f32,
    pub tout: f32,
}

impl Key {
    pub fn new(t: f32, v: f32, tin: f32, tout: f32) -> Self {
        Key { t, v, tin, tout }
    }

    pub fn smooth(t: f32, v: f32, slope: f32) -> Self {
        Key::new(t, v, slope, slope)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    Ease(Ease),
    Keys { keys: [Key; MAX_KEYS], len: u8 },
}

impl Default for Curve {
    fn default() -> Self {
        Curve::Ease(Ease::Linear)
    }
}

impl From<Ease> for Curve {
    fn from(e: Ease) -> Self {
        Curve::Ease(e)
    }
}

const BAKE_SAMPLES: usize = 5;
const SLOPE_STEP: f32 = 1e-3;

impl Curve {
    pub fn keys(list: &[Key]) -> Self {
        let mut keys = [Key::default(); MAX_KEYS];
        let mut sorted: Vec<Key> = list.iter().copied().take(MAX_KEYS).collect();
        sorted.sort_by(|a, b| a.t.total_cmp(&b.t));
        for (slot, k) in keys.iter_mut().zip(&sorted) {
            *slot = *k;
        }
        Curve::Keys {
            keys,
            len: sorted.len() as u8,
        }
    }

    pub fn linear(points: &[(f32, f32)]) -> Self {
        let slope = |i: usize, j: usize| {
            let (a, b) = (points[i], points[j]);
            (b.1 - a.1) / (b.0 - a.0).max(1e-6)
        };
        let n = points.len();
        let keys: Vec<Key> = points
            .iter()
            .enumerate()
            .map(|(i, &(t, v))| {
                let tin = if i > 0 { slope(i - 1, i) } else { 0.0 };
                let tout = if i + 1 < n { slope(i, i + 1) } else { 0.0 };
                Key::new(
                    t,
                    v,
                    if i > 0 { tin } else { tout },
                    if i + 1 < n { tout } else { tin },
                )
            })
            .collect();
        Curve::keys(&keys)
    }

    pub fn key_list(&self) -> Vec<Key> {
        match self {
            Curve::Ease(_) => Vec::new(),
            Curve::Keys { keys, len } => keys[..*len as usize].to_vec(),
        }
    }

    pub fn baked(&self) -> Curve {
        match self {
            Curve::Keys { .. } => *self,
            Curve::Ease(_) => {
                let keys: Vec<Key> = (0..BAKE_SAMPLES)
                    .map(|i| {
                        let t = i as f32 / (BAKE_SAMPLES - 1) as f32;
                        let a = (t - SLOPE_STEP).max(0.0);
                        let b = (t + SLOPE_STEP).min(1.0);
                        let slope = (self.eval(b) - self.eval(a)) / (b - a);
                        Key::smooth(t, self.eval(t), slope)
                    })
                    .collect();
                Curve::keys(&keys)
            }
        }
    }

    pub fn eval(&self, t: f32) -> f32 {
        match self {
            Curve::Ease(e) => e.apply(t),
            Curve::Keys { keys, len } => hermite(&keys[..*len as usize], t),
        }
    }

    pub fn lerp<T: super::Lerp>(&self, from: T, to: T, t: f32) -> T {
        from.lerp(to, self.eval(t))
    }
}

fn hermite(keys: &[Key], t: f32) -> f32 {
    let (Some(first), Some(last)) = (keys.first(), keys.last()) else {
        return t.clamp(0.0, 1.0);
    };
    if t <= first.t {
        return first.v;
    }
    if t >= last.t {
        return last.v;
    }
    let i = keys.windows(2).position(|w| t < w[1].t).unwrap_or(0);
    let (a, b) = (keys[i], keys[i + 1]);
    let span = (b.t - a.t).max(1e-6);
    let s = (t - a.t) / span;
    let (s2, s3) = (s * s, s * s * s);
    let h00 = 2.0 * s3 - 3.0 * s2 + 1.0;
    let h10 = s3 - 2.0 * s2 + s;
    let h01 = -2.0 * s3 + 3.0 * s2;
    let h11 = s3 - s2;
    h00 * a.v + h10 * span * a.tout + h01 * b.v + h11 * span * b.tin
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CurveDef {
    Ease(Ease),
    Keys(Vec<[f64; 4]>),
}

pub(crate) fn clean(v: f32) -> f64 {
    v.to_string().parse().unwrap_or(v as f64)
}

impl Serialize for Curve {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let def = match self {
            Curve::Ease(e) => CurveDef::Ease(*e),
            Curve::Keys { .. } => CurveDef::Keys(
                self.key_list()
                    .iter()
                    .map(|k| [clean(k.t), clean(k.v), clean(k.tin), clean(k.tout)])
                    .collect(),
            ),
        };
        def.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Curve {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match CurveDef::deserialize(d)? {
            CurveDef::Ease(e) => Curve::Ease(e),
            CurveDef::Keys(list) => {
                let keys: Vec<Key> = list
                    .iter()
                    .map(|k| Key::new(k[0] as f32, k[1] as f32, k[2] as f32, k[3] as f32))
                    .collect();
                Curve::keys(&keys)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_keys_match_a_triangle() {
        let c = Curve::linear(&[(0.0, 0.0), (0.5, 1.0), (1.0, 0.0)]);
        for i in 0..=20 {
            let t = i as f32 / 20.0;
            let tri = 1.0 - (t - 0.5).abs() * 2.0;
            assert!((c.eval(t) - tri).abs() < 1e-5, "{t}");
        }
    }

    #[test]
    fn baked_ease_stays_close() {
        let e = Curve::Ease(Ease::InOutQuad);
        let b = e.baked();
        for i in 0..=20 {
            let t = i as f32 / 20.0;
            assert!((e.eval(t) - b.eval(t)).abs() < 0.03, "{t}");
        }
    }

    #[test]
    fn curve_round_trips_through_toml() {
        #[derive(Serialize, Deserialize)]
        struct W {
            a: Curve,
            b: Curve,
        }
        let w = W {
            a: Curve::Ease(Ease::OutCubic),
            b: Curve::linear(&[(0.0, 0.0), (1.0, 2.0)]),
        };
        let text = toml::to_string(&w).unwrap();
        let back: W = toml::from_str(&text).unwrap();
        assert_eq!(back.a, w.a);
        assert_eq!(back.b, w.b);
    }
}
