use serde::{Deserialize, Serialize};

use super::Ease;

pub const MAX_KEYS: usize = 16;
const SPAN_SAMPLES: [f32; 3] = [0.25, 0.5, 0.75];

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wrap {
    #[default]
    Once,
    PingPong,
}

impl Wrap {
    pub const ALL: [Wrap; 2] = [Wrap::Once, Wrap::PingPong];

    pub fn name(self) -> &'static str {
        match self {
            Wrap::Once => "once",
            Wrap::PingPong => "ping pong",
        }
    }

    pub fn local(self, t: f32) -> f32 {
        match self {
            Wrap::Once => t,
            Wrap::PingPong => {
                let t = t.clamp(0.0, 1.0);
                if t <= 0.5 { t * 2.0 } else { 2.0 - t * 2.0 }
            }
        }
    }

    pub fn span(self) -> f32 {
        match self {
            Wrap::Once => 1.0,
            Wrap::PingPong => 0.5,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum Curve {
    Ease(Ease),
    Keys {
        keys: [Key; MAX_KEYS],
        len: u8,
        wrap: Wrap,
    },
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
            wrap: Wrap::Once,
        }
    }

    pub fn with_keys(&self, list: &[Key]) -> Curve {
        match Curve::keys(list) {
            Curve::Keys { keys, len, .. } => Curve::Keys {
                keys,
                len,
                wrap: self.wrap(),
            },
            other => other,
        }
    }

    pub fn wrap(&self) -> Wrap {
        match self {
            Curve::Ease(_) => Wrap::Once,
            Curve::Keys { wrap, .. } => *wrap,
        }
    }

    pub fn with_wrap(self, wrap: Wrap) -> Curve {
        if wrap == self.wrap() {
            return self;
        }
        match self.baked() {
            Curve::Keys { keys, len, .. } => Curve::Keys { keys, len, wrap },
            other => other,
        }
    }

    pub fn shape(&self, t: f32) -> f32 {
        match self {
            Curve::Ease(e) => e.apply(t),
            Curve::Keys { keys, len, .. } => hermite(&keys[..*len as usize], t),
        }
    }

    pub fn with_ease(self, ease: Ease) -> Curve {
        match self.wrap() {
            Wrap::Once => Curve::Ease(ease),
            wrap => Curve::Ease(ease).with_wrap(wrap),
        }
    }

    pub fn with_ease_span(self, from: f32, to: f32, ease: Ease) -> Curve {
        let wrap = self.wrap();
        let (lo, hi) = (from.min(to), from.max(to));
        let keys = self.baked().key_list();
        let Some(a) = keys.iter().copied().find(|k| (k.t - lo).abs() < 1e-5) else {
            return self;
        };
        let Some(b) = keys.iter().copied().find(|k| (k.t - hi).abs() < 1e-5) else {
            return self;
        };
        let dt = (b.t - a.t).max(1e-6);
        let dv = b.v - a.v;
        let slope = |f: f32| {
            let x0 = (f - SLOPE_STEP).max(0.0);
            let x1 = (f + SLOPE_STEP).min(1.0);
            (ease.apply(x1) - ease.apply(x0)) / (x1 - x0) * dv / dt
        };
        let mut out: Vec<Key> = keys
            .iter()
            .copied()
            .filter(|k| k.t <= lo + 1e-5 || k.t >= hi - 1e-5)
            .collect();
        for k in out.iter_mut() {
            if (k.t - lo).abs() < 1e-5 {
                k.tout = slope(0.0);
            }
            if (k.t - hi).abs() < 1e-5 {
                k.tin = slope(1.0);
            }
        }
        if ease != Ease::Linear {
            for f in SPAN_SAMPLES {
                out.push(Key::smooth(
                    a.t + dt * f,
                    a.v + dv * ease.apply(f),
                    slope(f),
                ));
            }
        }
        if out.len() > MAX_KEYS {
            return self;
        }
        match Curve::keys(&out) {
            Curve::Keys { keys, len, .. } => Curve::Keys { keys, len, wrap },
            other => other,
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
            Curve::Keys { keys, len, .. } => keys[..*len as usize].to_vec(),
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
        self.shape(self.wrap().local(t))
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
struct CurveDef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ease: Option<Ease>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    keys: Option<Vec<[f64; 4]>>,
    #[serde(default, skip_serializing_if = "is_once")]
    wrap: Wrap,
}

fn is_once(w: &Wrap) -> bool {
    *w == Wrap::Once
}

pub(crate) fn clean(v: f32) -> f64 {
    v.to_string().parse().unwrap_or(v as f64)
}

impl Serialize for Curve {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let def = match self {
            Curve::Ease(e) => CurveDef {
                ease: Some(*e),
                keys: None,
                wrap: Wrap::Once,
            },
            Curve::Keys { wrap, .. } => CurveDef {
                ease: None,
                keys: Some(
                    self.key_list()
                        .iter()
                        .map(|k| [clean(k.t), clean(k.v), clean(k.tin), clean(k.tout)])
                        .collect(),
                ),
                wrap: *wrap,
            },
        };
        def.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Curve {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let def = CurveDef::deserialize(d)?;
        let shape = match (def.ease, def.keys) {
            (_, Some(list)) => {
                let keys: Vec<Key> = list
                    .iter()
                    .map(|k| Key::new(k[0] as f32, k[1] as f32, k[2] as f32, k[3] as f32))
                    .collect();
                Curve::keys(&keys)
            }
            (Some(e), None) => Curve::Ease(e),
            (None, None) => return Err(serde::de::Error::custom("curve needs `ease` or `keys`")),
        };
        Ok(shape.with_wrap(def.wrap))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ping_pong_mirrors_the_second_half() {
        let c = Curve::Ease(Ease::InOutQuad).with_wrap(Wrap::PingPong);
        for i in 0..=20 {
            let t = i as f32 / 40.0;
            assert!((c.eval(t) - c.eval(1.0 - t)).abs() < 1e-5, "{t}");
        }
        assert!((c.eval(0.5) - 1.0).abs() < 1e-4);
        assert!(c.eval(0.0).abs() < 1e-4 && c.eval(1.0).abs() < 1e-4);
        let text = toml::to_string(&std::collections::BTreeMap::from([("c", c)])).unwrap();
        assert!(text.contains("wrap = \"ping_pong\""), "{text}");
        let back: std::collections::BTreeMap<String, Curve> = toml::from_str(&text).unwrap();
        assert_eq!(back["c"].wrap(), Wrap::PingPong);
    }

    #[test]
    fn ease_on_one_span_keeps_the_other_spans() {
        let tri = Curve::linear(&[(0.0, 0.0), (0.5, 1.0), (1.0, 0.0)]);
        let c = tri.with_ease_span(0.0, 0.5, Ease::InOutQuad);
        for i in 10..=20 {
            let t = i as f32 / 20.0;
            assert!((c.eval(t) - tri.eval(t)).abs() < 1e-5, "{t}");
        }
        assert!((c.eval(0.25) - Ease::InOutQuad.apply(0.5)).abs() < 0.02);
        assert!((c.eval(0.0)).abs() < 1e-6 && (c.eval(0.5) - 1.0).abs() < 1e-6);
    }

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
