use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Deserialize;

use crate::audio::{self, Audio, Bus, Drone, NoiseShape, Voice};
use crate::ecs::prelude::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
pub struct BlipSound {
    pub freq: f32,
    pub gain: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
pub struct PlopSound {
    pub pitch: f32,
    pub gain: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
pub struct ThumpSound {
    pub pitch: f32,
    pub body: f32,
    pub scuff: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
pub struct ChimeSound {
    pub base: f32,
    pub step: f32,
    pub notes: f32,
    pub gap_ms: f32,
    pub gain: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
pub struct NoiseSound {
    pub length: f32,
    pub attack: f32,
    pub smooth: f32,
    pub sweep: f32,
    pub gain: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
pub struct BuzzSound {
    pub freq: f32,
    pub length: f32,
    pub gain: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
pub struct ToneSound {
    pub freq: f32,
    pub gain: f32,
    pub delay_ms: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
pub struct MotorSound {
    pub base: f32,
    pub gain: f32,
    pub pitch_idle: f32,
    pub pitch_span: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
pub struct StaticSound {
    pub gain: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
pub struct SwarmSound {
    pub gain: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
pub struct HissSound {
    pub gain: f32,
    pub pitch: f32,
    pub burst_gain: f32,
    pub burst_pitch: f32,
}

impl BlipSound {
    pub(crate) fn play(&self, audio: &Audio) {
        self.play_scaled(audio, 1.0);
    }

    pub(crate) fn play_scaled(&self, audio: &Audio, gain: f32) {
        audio.blip(self.freq, self.gain * gain);
    }
}

impl PlopSound {
    pub(crate) fn play(&self, audio: &Audio) {
        self.play_scaled(audio, 1.0, 0.0);
    }

    pub(crate) fn play_scaled(&self, audio: &Audio, gain: f32, pan: f32) {
        audio.plop_at(self.pitch, self.gain * gain, pan);
    }
}

impl ThumpSound {
    pub(crate) fn play(&self, audio: &Audio, seed: u32) {
        self.play_scaled(audio, 1.0, 0.0, seed);
    }

    pub(crate) fn play_scaled(&self, audio: &Audio, gain: f32, pan: f32, seed: u32) {
        audio.thump(self.pitch, self.body * gain, self.scuff * gain, pan, seed);
    }
}

impl ChimeSound {
    pub(crate) fn play(&self, audio: &Audio) {
        self.play_scaled(audio, 1.0);
    }

    pub(crate) fn play_scaled(&self, audio: &Audio, gain: f32) {
        for (freq, delay) in self.tones() {
            audio.tone(freq, self.gain * gain, delay);
        }
    }

    fn tones(&self) -> Vec<(f32, Duration)> {
        let notes = self.notes.round().max(1.0) as u32;
        (0..notes)
            .map(|i| {
                let freq = self.base * self.step.powi(i as i32);
                let delay = Duration::from_millis((self.gap_ms * i as f32) as u64);
                (freq, delay)
            })
            .collect()
    }
}

impl NoiseSound {
    pub(crate) fn play(&self, audio: &Audio) {
        self.play_scaled(audio, 1.0);
    }

    pub(crate) fn play_scaled(&self, audio: &Audio, gain: f32) {
        audio.noise(self.shape(), self.gain * gain);
    }

    pub(crate) fn voice(&self, audio: &Audio) -> Voice {
        audio.noise_voice(self.shape(), self.gain)
    }

    fn shape(&self) -> NoiseShape {
        NoiseShape {
            length: self.length,
            attack: self.attack,
            smooth: self.smooth,
            sweep: self.sweep,
        }
    }
}

impl BuzzSound {
    pub(crate) fn play(&self, audio: &Audio) {
        self.play_scaled(audio, 1.0);
    }

    pub(crate) fn play_scaled(&self, audio: &Audio, gain: f32) {
        audio.buzz(self.freq, self.length, self.gain * gain);
    }

    pub(crate) fn voice(&self, audio: &Audio) -> Voice {
        audio.buzz_voice(self.freq, self.length, self.gain)
    }
}

impl ToneSound {
    pub(crate) fn play(&self, audio: &Audio) {
        self.play_scaled(audio, 1.0);
    }

    pub(crate) fn play_scaled(&self, audio: &Audio, gain: f32) {
        audio.tone(self.freq, self.gain * gain, self.delay());
    }

    fn delay(&self) -> Duration {
        Duration::from_millis(self.delay_ms.max(0.0) as u64)
    }
}

impl MotorSound {
    pub(crate) fn drone(&self, audio: &Audio) -> Drone {
        audio.drone(self.base)
    }

    pub fn set(&self, drone: &Drone, spin: f32, gain: f32) {
        let ease = smoothstep(spin);
        drone.set(
            self.gain * ease * gain,
            self.pitch_idle + self.pitch_span * ease,
        );
    }
}

impl StaticSound {
    pub(crate) fn drone(&self, audio: &Audio) -> Drone {
        audio.radio_static()
    }

    pub fn set(&self, drone: &Drone, gain: f32) {
        drone.set(self.gain * gain, 1.0);
    }
}

impl SwarmSound {
    pub(crate) fn drone(&self, audio: &Audio) -> Drone {
        audio.swarm()
    }

    pub fn set(&self, drone: &Drone, gain: f32) {
        drone.set(self.gain * gain, 1.0);
    }
}

impl HissSound {
    pub(crate) fn drone(&self, audio: &Audio) -> Drone {
        audio.hiss()
    }

    pub fn set(&self, drone: &Drone, burst: f32, gain: f32) {
        let (level, pitch) = self.at(burst);
        drone.set(level * gain, pitch);
    }

    pub fn at(&self, burst: f32) -> (f32, f32) {
        let b = burst.clamp(0.0, 1.0);
        (
            self.gain + (self.burst_gain - self.gain) * b,
            self.pitch + (self.burst_pitch - self.pitch) * b,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Sfx {
    Blip(BlipSound),
    Plop(PlopSound),
    Thump(ThumpSound),
    Chime(ChimeSound),
    Noise(NoiseSound),
    Buzz(BuzzSound),
    Tone(ToneSound),
    Motor(MotorSound),
    Static(StaticSound),
    Swarm(SwarmSound),
    Hiss(HissSound),
}

pub struct Param<'a> {
    pub name: &'static str,
    pub value: &'a mut f32,
    pub min: f32,
    pub max: f32,
}

fn p<'a>(name: &'static str, value: &'a mut f32, min: f32, max: f32) -> Param<'a> {
    Param {
        name,
        value,
        min,
        max,
    }
}

pub const PREVIEW_SEED: u32 = 0xD3B6;
const LOOP_PREVIEW: f32 = 1.0;

impl Sfx {
    pub fn kind(&self) -> &'static str {
        match self {
            Sfx::Blip(_) => "blip",
            Sfx::Plop(_) => "plop",
            Sfx::Thump(_) => "thump",
            Sfx::Chime(_) => "chime",
            Sfx::Noise(_) => "noise",
            Sfx::Buzz(_) => "buzz",
            Sfx::Tone(_) => "tone",
            Sfx::Motor(_) => "motor",
            Sfx::Static(_) => "static",
            Sfx::Swarm(_) => "swarm",
            Sfx::Hiss(_) => "hiss",
        }
    }

    pub fn looping(&self) -> bool {
        matches!(
            self,
            Sfx::Motor(_) | Sfx::Static(_) | Sfx::Swarm(_) | Sfx::Hiss(_)
        )
    }

    pub fn params(&mut self) -> Vec<Param<'_>> {
        match self {
            Sfx::Blip(s) => vec![
                p("freq", &mut s.freq, 40.0, 2400.0),
                p("gain", &mut s.gain, 0.0, 1.0),
            ],
            Sfx::Plop(s) => vec![
                p("pitch", &mut s.pitch, 40.0, 1200.0),
                p("gain", &mut s.gain, 0.0, 1.5),
            ],
            Sfx::Thump(s) => vec![
                p("pitch", &mut s.pitch, 20.0, 400.0),
                p("body", &mut s.body, 0.0, 2.0),
                p("scuff", &mut s.scuff, 0.0, 2.0),
            ],
            Sfx::Chime(s) => vec![
                p("base", &mut s.base, 40.0, 1200.0),
                p("step", &mut s.step, 1.0, 2.5),
                p("notes", &mut s.notes, 1.0, 6.0),
                p("gap_ms", &mut s.gap_ms, 0.0, 600.0),
                p("gain", &mut s.gain, 0.0, 0.5),
            ],
            Sfx::Noise(s) => vec![
                p("length", &mut s.length, 0.01, 1.0),
                p("attack", &mut s.attack, 0.0, 0.3),
                p("smooth", &mut s.smooth, 0.0, 1.0),
                p("sweep", &mut s.sweep, -1.0, 1.0),
                p("gain", &mut s.gain, 0.0, 1.5),
            ],
            Sfx::Buzz(s) => vec![
                p("freq", &mut s.freq, 20.0, 600.0),
                p("length", &mut s.length, 0.02, 3.0),
                p("gain", &mut s.gain, 0.0, 1.0),
            ],
            Sfx::Tone(s) => vec![
                p("freq", &mut s.freq, 100.0, 4000.0),
                p("gain", &mut s.gain, 0.0, 0.5),
                p("delay_ms", &mut s.delay_ms, 0.0, 600.0),
            ],
            Sfx::Motor(s) => vec![
                p("base", &mut s.base, 30.0, 400.0),
                p("gain", &mut s.gain, 0.0, 1.5),
                p("pitch_idle", &mut s.pitch_idle, 0.25, 2.0),
                p("pitch_span", &mut s.pitch_span, 0.0, 1.5),
            ],
            Sfx::Static(s) => vec![p("gain", &mut s.gain, 0.0, 0.5)],
            Sfx::Swarm(s) => vec![p("gain", &mut s.gain, 0.0, 0.5)],
            Sfx::Hiss(s) => vec![
                p("gain", &mut s.gain, 0.0, 0.5),
                p("pitch", &mut s.pitch, 0.25, 2.0),
                p("burst_gain", &mut s.burst_gain, 0.0, 1.0),
                p("burst_pitch", &mut s.burst_pitch, 0.25, 2.0),
            ],
        }
    }

    pub fn values(&self) -> Vec<(&'static str, f32)> {
        let mut copy = *self;
        copy.params()
            .into_iter()
            .map(|p| (p.name, *p.value))
            .collect()
    }

    pub(crate) fn play(&self, audio: &Audio, gain: f32, pan: f32) -> Option<Drone> {
        match self {
            Sfx::Blip(s) => s.play_scaled(audio, gain),
            Sfx::Plop(s) => s.play_scaled(audio, gain, pan),
            Sfx::Thump(s) => s.play_scaled(audio, gain, pan, PREVIEW_SEED),
            Sfx::Chime(s) => s.play_scaled(audio, gain),
            Sfx::Noise(s) => s.play_scaled(audio, gain),
            Sfx::Buzz(s) => s.play_scaled(audio, gain),
            Sfx::Tone(s) => s.play_scaled(audio, gain),
            Sfx::Motor(s) => return Some(s.drone(audio)),
            Sfx::Static(s) => return Some(s.drone(audio)),
            Sfx::Swarm(s) => return Some(s.drone(audio)),
            Sfx::Hiss(s) => return Some(s.drone(audio)),
        }
        None
    }

    pub fn sustain(&self, drone: &Drone, spin: f32, gain: f32, pan: f32) {
        match self {
            Sfx::Motor(s) => s.set(drone, spin, gain),
            Sfx::Static(s) => s.set(drone, gain),
            Sfx::Swarm(s) => s.set(drone, gain),
            Sfx::Hiss(s) => s.set(drone, spin, gain),
            _ => {}
        }
        drone.pan(pan);
    }

    pub fn samples(&self, spin: f32) -> Vec<f32> {
        let loop_len = (LOOP_PREVIEW * audio::SAMPLE_RATE as f32) as usize;
        match self {
            Sfx::Blip(s) => audio::tone_samples(s.freq, s.gain),
            Sfx::Plop(s) => audio::plop_samples(s.pitch, s.gain),
            Sfx::Thump(s) => audio::thump_samples(s.pitch, s.body, s.scuff, PREVIEW_SEED),
            Sfx::Chime(s) => {
                let mut out = Vec::new();
                for (freq, delay) in s.tones() {
                    mix(&mut out, &audio::tone_samples(freq, s.gain), delay);
                }
                out
            }
            Sfx::Noise(s) => audio::noise_samples(s.shape(), s.gain),
            Sfx::Buzz(s) => audio::buzz_samples(s.freq, s.length, s.gain),
            Sfx::Tone(s) => {
                let mut out = Vec::new();
                mix(&mut out, &audio::tone_samples(s.freq, s.gain), s.delay());
                out
            }
            Sfx::Motor(s) => {
                let ease = smoothstep(spin);
                let pitch = (s.pitch_idle + s.pitch_span * ease).clamp(0.25, 4.0);
                let gain = s.gain * ease;
                audio::motor_samples(s.base * pitch, loop_len)
                    .into_iter()
                    .map(|v| v * gain)
                    .collect()
            }
            Sfx::Static(s) => scaled(audio::static_samples(loop_len), s.gain),
            Sfx::Swarm(s) => scaled(audio::swarm_samples(loop_len), s.gain),
            Sfx::Hiss(s) => scaled(audio::hiss_samples(loop_len), s.at(spin).0),
        }
    }
}

fn smoothstep(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

fn scaled(samples: Vec<f32>, gain: f32) -> Vec<f32> {
    samples.into_iter().map(|v| v * gain).collect()
}

fn mix(out: &mut Vec<f32>, samples: &[f32], delay: Duration) {
    let start = (delay.as_secs_f32() * audio::SAMPLE_RATE as f32) as usize;
    if out.len() < start + samples.len() {
        out.resize(start + samples.len(), 0.0);
    }
    for (o, s) in out[start..].iter_mut().zip(samples) {
        *o += s;
    }
}

pub trait SfxKind: Copy + Default {
    const KIND: &'static str;
    fn from_sfx(sfx: &Sfx) -> Option<Self>;
    fn into_sfx(self) -> Sfx;
}

macro_rules! kind {
    ($t:ty, $v:ident, $k:literal) => {
        impl SfxKind for $t {
            const KIND: &'static str = $k;
            fn from_sfx(sfx: &Sfx) -> Option<Self> {
                match sfx {
                    Sfx::$v(s) => Some(*s),
                    _ => None,
                }
            }
            fn into_sfx(self) -> Sfx {
                Sfx::$v(self)
            }
        }
    };
}

kind!(BlipSound, Blip, "blip");
kind!(PlopSound, Plop, "plop");
kind!(ThumpSound, Thump, "thump");
kind!(ChimeSound, Chime, "chime");
kind!(NoiseSound, Noise, "noise");
kind!(BuzzSound, Buzz, "buzz");
kind!(ToneSound, Tone, "tone");
kind!(MotorSound, Motor, "motor");
kind!(StaticSound, Static, "static");
kind!(SwarmSound, Swarm, "swarm");
kind!(HissSound, Hiss, "hiss");

impl Sfx {
    pub fn pitch_mut(&mut self) -> Option<&mut f32> {
        match self {
            Sfx::Blip(s) => Some(&mut s.freq),
            Sfx::Plop(s) => Some(&mut s.pitch),
            Sfx::Thump(s) => Some(&mut s.pitch),
            Sfx::Chime(s) => Some(&mut s.base),
            Sfx::Buzz(s) => Some(&mut s.freq),
            Sfx::Tone(s) => Some(&mut s.freq),
            Sfx::Motor(s) => Some(&mut s.base),
            Sfx::Noise(_) | Sfx::Static(_) | Sfx::Swarm(_) | Sfx::Hiss(_) => None,
        }
    }

    pub fn gain_mut(&mut self) -> &mut f32 {
        match self {
            Sfx::Blip(s) => &mut s.gain,
            Sfx::Plop(s) => &mut s.gain,
            Sfx::Thump(s) => &mut s.body,
            Sfx::Chime(s) => &mut s.gain,
            Sfx::Noise(s) => &mut s.gain,
            Sfx::Buzz(s) => &mut s.gain,
            Sfx::Tone(s) => &mut s.gain,
            Sfx::Motor(s) => &mut s.gain,
            Sfx::Static(s) => &mut s.gain,
            Sfx::Swarm(s) => &mut s.gain,
            Sfx::Hiss(s) => &mut s.gain,
        }
    }

    pub fn scuff_mut(&mut self) -> Option<&mut f32> {
        match self {
            Sfx::Thump(s) => Some(&mut s.scuff),
            _ => None,
        }
    }

    pub fn set(&mut self, name: &str, value: f32) -> bool {
        match self.params().into_iter().find(|p| p.name == name) {
            Some(p) => {
                *p.value = value;
                true
            }
            None => false,
        }
    }
}

pub const NEAR: f32 = 2.0;
pub const NEAR_SHARE: f32 = 0.3;
pub const EDGE_SHARE: f32 = 0.6;
pub const PAN: f32 = 0.85;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spatial {
    pub range: f32,
    pub near: f32,
    pub near_share: f32,
    pub edge_share: f32,
    pub pan: f32,
}

impl Default for Spatial {
    fn default() -> Self {
        Spatial {
            range: 10.0,
            near: NEAR,
            near_share: NEAR_SHARE,
            edge_share: EDGE_SHARE,
            pan: PAN,
        }
    }
}

impl Spatial {
    pub fn falloff(&self, distance: f32) -> f32 {
        let near = self.near.min(self.range * self.near_share);
        let rolloff = near / distance.max(near);
        let edge = self.range * self.edge_share;
        let t = ((distance - edge) / (self.range - edge).max(f32::EPSILON)).clamp(0.0, 1.0);
        rolloff * (1.0 - crate::animation::Ease::InOutCubic.apply(t))
    }

    pub fn pan(&self, side: f32) -> f32 {
        side * self.pan
    }

    pub fn params(&mut self) -> Vec<Param<'_>> {
        vec![
            p("range", &mut self.range, 0.5, 30.0),
            p("near", &mut self.near, 0.0, 10.0),
            p("near_share", &mut self.near_share, 0.0, 1.0),
            p("edge_share", &mut self.edge_share, 0.0, 1.0),
            p("pan", &mut self.pan, 0.0, 1.0),
        ]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Variation {
    pub pitch_jitter: f32,
    pub gain_jitter: f32,
    pub scuff_jitter: f32,
    pub pitch_offset_min: f32,
    pub pitch_offset_max: f32,
    pub pitch_step: f32,
}

impl Variation {
    pub fn params(&mut self) -> Vec<Param<'_>> {
        vec![
            p("pitch_jitter", &mut self.pitch_jitter, 0.0, 0.5),
            p("gain_jitter", &mut self.gain_jitter, 0.0, 0.5),
            p("scuff_jitter", &mut self.scuff_jitter, 0.0, 0.5),
            p("pitch_offset_min", &mut self.pitch_offset_min, -200.0, 0.0),
            p("pitch_offset_max", &mut self.pitch_offset_max, 0.0, 200.0),
            p("pitch_step", &mut self.pitch_step, 0.0, 200.0),
        ]
    }

    pub fn is_empty(&self) -> bool {
        *self == Variation::default()
    }

    pub fn apply(&self, mut sound: Sfx, index: f32, roll: &mut dyn FnMut() -> f32) -> Sfx {
        let jitter = |u: f32, spread: f32| 1.0 + (u * 2.0 - 1.0) * spread;
        if self.pitch_jitter != 0.0
            && let Some(pitch) = sound.pitch_mut()
        {
            *pitch *= jitter(roll(), self.pitch_jitter);
        }
        if self.gain_jitter != 0.0 {
            *sound.gain_mut() *= jitter(roll(), self.gain_jitter);
        }
        if self.scuff_jitter != 0.0
            && let Some(scuff) = sound.scuff_mut()
        {
            *scuff *= jitter(roll(), self.scuff_jitter);
        }
        if (self.pitch_offset_min != 0.0 || self.pitch_offset_max != 0.0)
            && let Some(pitch) = sound.pitch_mut()
        {
            let u = roll();
            *pitch += self.pitch_offset_min + u * (self.pitch_offset_max - self.pitch_offset_min);
        }
        if let Some(pitch) = sound.pitch_mut() {
            *pitch += index * self.pitch_step;
        }
        sound
    }
}

pub type Overrides = BTreeMap<String, f32>;

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(try_from = "RawEntry")]
pub struct SfxEntry {
    pub label: String,
    pub note: Option<String>,
    pub spatial: Option<Spatial>,
    pub variation: Variation,
    pub variants: Vec<Overrides>,
    pub bus: Bus,
    pub sound: Sfx,
}

#[derive(Deserialize)]
struct RawEntry {
    #[serde(default)]
    label: String,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    spatial: bool,
    range: Option<f32>,
    near: Option<f32>,
    near_share: Option<f32>,
    edge_share: Option<f32>,
    pan: Option<f32>,
    #[serde(default)]
    pitch_jitter: f32,
    #[serde(default)]
    gain_jitter: f32,
    #[serde(default)]
    scuff_jitter: f32,
    #[serde(default)]
    pitch_offset_min: f32,
    #[serde(default)]
    pitch_offset_max: f32,
    #[serde(default)]
    pitch_step: f32,
    #[serde(default, rename = "variant")]
    variants: Vec<Overrides>,
    #[serde(default)]
    bus: Bus,
    #[serde(flatten)]
    sound: Sfx,
}

impl TryFrom<RawEntry> for SfxEntry {
    type Error = String;

    fn try_from(raw: RawEntry) -> Result<Self, String> {
        let base = Spatial::default();
        let spatial = raw.spatial.then(|| Spatial {
            range: raw.range.unwrap_or(base.range),
            near: raw.near.unwrap_or(base.near),
            near_share: raw.near_share.unwrap_or(base.near_share),
            edge_share: raw.edge_share.unwrap_or(base.edge_share),
            pan: raw.pan.unwrap_or(base.pan),
        });
        let mut probe = raw.sound;
        for (i, v) in raw.variants.iter().enumerate() {
            for (k, value) in v {
                if !probe.set(k, *value) {
                    return Err(format!("variant {} sets unknown param {k}", i + 1));
                }
            }
        }
        Ok(SfxEntry {
            label: raw.label,
            note: raw.note,
            spatial,
            variation: Variation {
                pitch_jitter: raw.pitch_jitter,
                gain_jitter: raw.gain_jitter,
                scuff_jitter: raw.scuff_jitter,
                pitch_offset_min: raw.pitch_offset_min,
                pitch_offset_max: raw.pitch_offset_max,
                pitch_step: raw.pitch_step,
            },
            variants: raw.variants,
            bus: raw.bus,
            sound: raw.sound,
        })
    }
}

impl SfxEntry {
    pub fn new(sound: Sfx) -> Self {
        SfxEntry {
            label: String::new(),
            note: None,
            spatial: None,
            variation: Variation::default(),
            variants: Vec::new(),
            bus: Bus::default(),
            sound,
        }
    }

    pub fn variant_count(&self) -> usize {
        self.variants.len().max(1)
    }

    pub fn variant(&self, i: usize) -> Sfx {
        let mut sound = self.sound;
        if let Some(v) = self.variants.get(i) {
            for (k, value) in v {
                sound.set(k, *value);
            }
        }
        sound
    }

    pub fn pick(&self, variant: usize, index: f32, roll: &mut dyn FnMut() -> f32) -> Sfx {
        self.variation.apply(self.variant(variant), index, roll)
    }
}

pub fn parse(text: &str) -> Result<SfxEntry, String> {
    toml::from_str(text).map_err(|e| e.to_string())
}

fn clean(v: f32) -> toml::Value {
    toml::Value::Float(v.to_string().parse::<f64>().unwrap_or(v as f64))
}

pub fn format(entry: &SfxEntry) -> String {
    let mut lines = vec![format!(
        "label = {}",
        toml::Value::String(entry.label.clone())
    )];
    if let Some(note) = &entry.note {
        lines.push(format!("note = {}", toml::Value::String(note.clone())));
    }
    if entry.bus != Bus::default() {
        lines.push(format!("bus = \"{}\"", entry.bus.name()));
    }
    if let Some(mut spatial) = entry.spatial {
        lines.push("spatial = true".to_string());
        for p in spatial.params() {
            lines.push(format!("{} = {}", p.name, clean(*p.value)));
        }
    }
    let mut variation = entry.variation;
    for p in variation.params() {
        if *p.value != 0.0 {
            lines.push(format!("{} = {}", p.name, clean(*p.value)));
        }
    }
    lines.push(format!("kind = \"{}\"", entry.sound.kind()));
    for (name, value) in entry.sound.values() {
        lines.push(format!("{name} = {}", clean(value)));
    }
    let params: Vec<&'static str> = entry.sound.values().into_iter().map(|(n, _)| n).collect();
    for v in &entry.variants {
        lines.push(String::new());
        lines.push("[[variant]]".to_string());
        for name in &params {
            if let Some(value) = v.get(*name) {
                lines.push(format!("{name} = {}", clean(*value)));
            }
        }
    }
    lines.join("\n") + "\n"
}

#[derive(Resource, Default)]
pub struct SfxBank {
    dir: String,
    entries: BTreeMap<String, SfxEntry>,
    errors: Vec<String>,
    stamp: Option<SystemTime>,
    primed: bool,
    version: u64,
}

impl SfxBank {
    pub fn new(dir: &str) -> Self {
        let mut bank = SfxBank {
            dir: dir.to_string(),
            ..Default::default()
        };
        bank.load();
        bank
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn errors(&self) -> &[String] {
        &self.errors
    }

    pub fn entries(&self) -> impl Iterator<Item = (&str, &SfxEntry)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v))
    }

    pub fn entry(&self, name: &str) -> Option<&SfxEntry> {
        self.entries.get(name)
    }

    pub fn get<T: SfxKind>(&self, name: &str) -> T {
        match self.entries.get(name).map(|e| T::from_sfx(&e.sound)) {
            Some(Some(s)) => s,
            Some(None) => {
                log::warn!("sound {name} is not a {}", T::KIND);
                T::default()
            }
            None => {
                log::warn!("sound {name} not found in {}", self.dir);
                T::default()
            }
        }
    }

    pub fn bus(&self, name: &str) -> Bus {
        self.entries.get(name).map_or_else(Bus::default, |e| e.bus)
    }

    pub fn spatial(&self, name: &str) -> Spatial {
        self.entries
            .get(name)
            .and_then(|e| e.spatial)
            .unwrap_or_else(|| {
                log::warn!("sound {name} is not spatial");
                Spatial::default()
            })
    }

    pub fn vary<T: SfxKind>(
        &self,
        name: &str,
        base: T,
        variant: usize,
        index: f32,
        roll: &mut dyn FnMut() -> f32,
    ) -> T {
        let Some(entry) = self.entries.get(name) else {
            return base;
        };
        let mut sound = base.into_sfx();
        if let Some(v) = entry.variants.get(variant) {
            for (k, value) in v {
                sound.set(k, *value);
            }
        }
        T::from_sfx(&entry.variation.apply(sound, index, roll)).unwrap_or(base)
    }

    pub fn variant_count(&self, name: &str) -> usize {
        self.entries.get(name).map_or(1, SfxEntry::variant_count)
    }

    pub fn dir(&self) -> &str {
        &self.dir
    }

    pub fn path_for(&self, name: &str) -> PathBuf {
        self.files()
            .into_iter()
            .find(|p| p.file_stem().is_some_and(|s| s == name))
            .unwrap_or_else(|| Path::new(&self.dir).join(format!("{name}.toml")))
    }

    fn files(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = crate::assets::read_dir_all(&self.dir)
            .unwrap_or_default()
            .into_iter()
            .filter(|p| p.extension().is_some_and(|e| e == "toml"))
            .collect();
        files.sort();
        files
    }

    fn stamp_now(&self) -> Option<SystemTime> {
        let mut latest = crate::assets::modified(&self.dir);
        for p in self.files() {
            if let Some(m) = crate::assets::modified(&p) {
                latest = Some(latest.map_or(m, |l| l.max(m)));
            }
        }
        latest
    }

    pub fn load(&mut self) {
        self.entries.clear();
        self.errors.clear();
        for path in self.files() {
            let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let parsed = crate::assets::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|t| parse(&t));
            match parsed {
                Ok(entry) => {
                    self.entries.insert(name.to_string(), entry);
                }
                Err(e) => {
                    log::error!("sound {}: {e}", path.display());
                    self.errors.push(format!("{name}: {e}"));
                }
            }
        }
        self.stamp = self.stamp_now();
        self.version += 1;
    }

    pub fn save(&mut self, name: &str, entry: &SfxEntry) -> Result<PathBuf, String> {
        let path = self.path_for(name);
        write(&path, &format(entry))?;
        self.entries.insert(name.to_string(), entry.clone());
        self.stamp = self.stamp_now();
        self.version += 1;
        Ok(path)
    }

    fn changed_on_disk(&mut self) -> bool {
        let now = self.stamp_now();
        let primed = self.primed;
        self.primed = true;
        if !primed {
            self.stamp = now;
            return false;
        }
        now != self.stamp
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, text).map_err(|e| e.to_string())
}

#[cfg(target_arch = "wasm32")]
fn write(_path: &Path, _text: &str) -> Result<(), String> {
    Err("saving is not available on the web".to_string())
}

pub fn sfx_hot_reload(world: &mut World) -> SysResult {
    let Ok(bank) = world.resource_mut::<SfxBank>() else {
        return Ok(());
    };
    if bank.changed_on_disk() {
        log::debug!("hot-reload sounds");
        bank.load();
    }
    Ok(())
}

pub fn sfx_spatial(world: &World, name: &str) -> Spatial {
    world
        .resource::<SfxBank>()
        .map_or_else(|_| Spatial::default(), |b| b.spatial(name))
}

pub fn sfx_vary<T: SfxKind>(
    world: &World,
    name: &str,
    base: T,
    variant: usize,
    index: f32,
    roll: &mut dyn FnMut() -> f32,
) -> T {
    world
        .resource::<SfxBank>()
        .map_or(base, |b| b.vary(name, base, variant, index, roll))
}

pub struct Bound<'a, T> {
    data: T,
    name: &'a str,
    bank: Option<&'a SfxBank>,
    audio: &'a Audio,
    bus: Bus,
}

pub fn sound<'a, T: SfxKind>(world: &'a World, name: &'a str) -> Bound<'a, T> {
    let bank = world.resource::<SfxBank>().ok();
    Bound {
        data: bank.map_or_else(T::default, |b| b.get(name)),
        name,
        bank,
        audio: world.audio(),
        bus: bank.map_or_else(Bus::default, |b| b.bus(name)),
    }
}

pub fn bind<T>(world: &World, data: T) -> Bound<'_, T> {
    Bound {
        data,
        name: "",
        bank: None,
        audio: world.audio(),
        bus: Bus::default(),
    }
}

impl<T> std::ops::Deref for Bound<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.data
    }
}

impl<'a, T: Copy> Bound<'a, T> {
    pub fn data(&self) -> T {
        self.data
    }

    pub fn audio(&self) -> &'a Audio {
        self.audio
    }

    pub fn bus(&self) -> Bus {
        self.bus
    }

    pub fn on_bus(self, bus: Bus) -> Self {
        Bound { bus, ..self }
    }

    fn on<R>(&self, f: impl FnOnce(&Audio) -> R) -> R {
        self.audio.on_bus(self.bus, || f(self.audio))
    }

    pub fn map(self, f: impl FnOnce(T) -> T) -> Self {
        Bound {
            data: f(self.data),
            ..self
        }
    }

    pub fn spatial(&self) -> Spatial {
        self.bank
            .map_or_else(Spatial::default, |b| b.spatial(self.name))
    }
}

impl<T: SfxKind> Bound<'_, T> {
    pub fn vary(self, variant: usize, index: f32, roll: &mut dyn FnMut() -> f32) -> Self {
        let data = self.bank.map_or(self.data, |b| {
            b.vary(self.name, self.data, variant, index, roll)
        });
        Bound { data, ..self }
    }
}

impl Bound<'_, BlipSound> {
    pub fn play(&self) {
        self.on(|audio| self.data.play(audio));
    }

    pub fn play_scaled(&self, gain: f32) {
        self.on(|audio| self.data.play_scaled(audio, gain));
    }
}

impl Bound<'_, PlopSound> {
    pub fn play(&self) {
        self.on(|audio| self.data.play(audio));
    }

    pub fn play_scaled(&self, gain: f32, pan: f32) {
        self.on(|audio| self.data.play_scaled(audio, gain, pan));
    }
}

impl Bound<'_, ThumpSound> {
    pub fn play(&self, seed: u32) {
        self.on(|audio| self.data.play(audio, seed));
    }

    pub fn play_scaled(&self, gain: f32, pan: f32, seed: u32) {
        self.on(|audio| self.data.play_scaled(audio, gain, pan, seed));
    }
}

impl Bound<'_, ChimeSound> {
    pub fn play(&self) {
        self.on(|audio| self.data.play(audio));
    }

    pub fn play_scaled(&self, gain: f32) {
        self.on(|audio| self.data.play_scaled(audio, gain));
    }
}

impl Bound<'_, NoiseSound> {
    pub fn play(&self) {
        self.on(|audio| self.data.play(audio));
    }

    pub fn play_scaled(&self, gain: f32) {
        self.on(|audio| self.data.play_scaled(audio, gain));
    }

    pub fn voice(&self) -> Voice {
        self.on(|audio| self.data.voice(audio))
    }
}

impl Bound<'_, BuzzSound> {
    pub fn play(&self) {
        self.on(|audio| self.data.play(audio));
    }

    pub fn play_scaled(&self, gain: f32) {
        self.on(|audio| self.data.play_scaled(audio, gain));
    }

    pub fn voice(&self) -> Voice {
        self.on(|audio| self.data.voice(audio))
    }
}

impl Bound<'_, ToneSound> {
    pub fn play(&self) {
        self.on(|audio| self.data.play(audio));
    }

    pub fn play_scaled(&self, gain: f32) {
        self.on(|audio| self.data.play_scaled(audio, gain));
    }
}

impl Bound<'_, MotorSound> {
    pub fn drone(&self) -> Drone {
        self.on(|audio| self.data.drone(audio))
    }
}

impl Bound<'_, StaticSound> {
    pub fn drone(&self) -> Drone {
        self.on(|audio| self.data.drone(audio))
    }
}

impl Bound<'_, SwarmSound> {
    pub fn drone(&self) -> Drone {
        self.on(|audio| self.data.drone(audio))
    }
}

impl Bound<'_, HissSound> {
    pub fn drone(&self) -> Drone {
        self.on(|audio| self.data.drone(audio))
    }
}

impl Bound<'_, Sfx> {
    pub fn play(&self, gain: f32, pan: f32) -> Option<Drone> {
        self.on(|audio| self.data.play(audio, gain, pan))
    }
}

pub fn sfx<T: SfxKind>(world: &World, name: &str) -> T {
    world
        .resource::<SfxBank>()
        .map_or_else(|_| T::default(), |b| b.get(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sound_kind_plays_on_silent_audio() {
        let world = World::new();
        assert!(world.audio().is_silent());
        let kinds = [
            Sfx::Blip(BlipSound::default()),
            Sfx::Plop(PlopSound::default()),
            Sfx::Thump(ThumpSound::default()),
            Sfx::Chime(ChimeSound::default()),
            Sfx::Noise(NoiseSound::default()),
            Sfx::Buzz(BuzzSound::default()),
            Sfx::Tone(ToneSound::default()),
            Sfx::Motor(MotorSound::default()),
            Sfx::Static(StaticSound::default()),
            Sfx::Swarm(SwarmSound::default()),
            Sfx::Hiss(HissSound::default()),
        ];
        for sfx in kinds {
            if let Some(drone) = bind(&world, sfx).play(0.5, -0.3) {
                sfx.sustain(&drone, 0.5, 0.5, 0.2);
            }
        }
        sound::<BlipSound>(&world, "a").play();
        sound::<PlopSound>(&world, "a").play_scaled(0.5, 0.2);
        sound::<ThumpSound>(&world, "a")
            .vary(0, 1.0, &mut || 0.5)
            .play(3);
        sound::<ChimeSound>(&world, "a").play();
        sound::<NoiseSound>(&world, "a").play_scaled(0.5);
        sound::<BuzzSound>(&world, "a").play();
        sound::<ToneSound>(&world, "a").play();
        assert!(sound::<NoiseSound>(&world, "a").voice().finished());
        assert!(sound::<BuzzSound>(&world, "a").voice().finished());
        let motor = sound::<MotorSound>(&world, "a");
        motor.set(&motor.drone(), 0.5, 1.0);
        let radio = sound::<StaticSound>(&world, "a");
        radio.set(&radio.drone(), 1.0);
        let swarm = sound::<SwarmSound>(&world, "a");
        swarm.set(&swarm.drone(), 1.0);
        let hiss = sound::<HissSound>(&world, "a");
        hiss.set(&hiss.drone(), 0.5, 1.0);
        assert_eq!(hiss.spatial(), Spatial::default());
    }

    #[test]
    fn a_sound_file_round_trips() {
        let mut variant = Overrides::new();
        variant.insert("gain".into(), 0.3);
        let entry = SfxEntry {
            label: "Click".into(),
            note: Some("short".into()),
            spatial: Some(Spatial {
                range: 6.0,
                ..Spatial::default()
            }),
            variation: Variation {
                pitch_jitter: 0.1,
                ..Variation::default()
            },
            variants: vec![variant],
            bus: Bus::Ui,
            sound: Sfx::Noise(NoiseSound {
                length: 0.1,
                attack: 0.01,
                smooth: 0.3,
                sweep: -0.2,
                gain: 0.45,
            }),
        };
        let text = format(&entry);
        assert!(text.contains("gain = 0.45\n"));
        assert_eq!(parse(&text).unwrap(), entry);
    }

    #[test]
    fn a_variant_overrides_and_variation_rolls() {
        let entry = parse(
            "kind = \"plop\"\npitch = 300.0\ngain = 0.4\npitch_jitter = 0.5\npitch_step = 10.0\n\n[[variant]]\ngain = 0.2\n",
        )
        .unwrap();
        assert_eq!(entry.variant_count(), 1);
        let Sfx::Plop(s) = entry.pick(0, 2.0, &mut || 1.0) else {
            panic!()
        };
        assert_eq!(s.pitch, 300.0 * 1.5 + 20.0);
        assert_eq!(s.gain, 0.2);
        assert!(
            parse("kind = \"plop\"\npitch = 1.0\ngain = 1.0\n[[variant]]\nfreq = 2.0\n").is_err()
        );
    }

    #[test]
    fn spatial_falls_off_to_silence_at_range() {
        let s = Spatial {
            range: 10.0,
            ..Spatial::default()
        };
        assert_eq!(s.falloff(0.5), 1.0);
        assert!(s.falloff(5.0) < 1.0);
        assert_eq!(s.falloff(10.0), 0.0);
    }

    #[test]
    fn every_kind_previews_bounded_samples() {
        let all = [
            Sfx::Blip(BlipSound {
                freq: 440.0,
                gain: 0.2,
            }),
            Sfx::Plop(PlopSound {
                pitch: 200.0,
                gain: 0.5,
            }),
            Sfx::Thump(ThumpSound {
                pitch: 90.0,
                body: 0.5,
                scuff: 0.2,
            }),
            Sfx::Chime(ChimeSound {
                base: 300.0,
                step: 1.5,
                notes: 3.0,
                gap_ms: 100.0,
                gain: 0.1,
            }),
            Sfx::Noise(NoiseSound {
                length: 0.2,
                attack: 0.01,
                smooth: 0.4,
                sweep: 0.0,
                gain: 0.5,
            }),
            Sfx::Buzz(BuzzSound {
                freq: 80.0,
                length: 0.3,
                gain: 0.2,
            }),
            Sfx::Tone(ToneSound {
                freq: 900.0,
                gain: 0.1,
                delay_ms: 50.0,
            }),
            Sfx::Motor(MotorSound {
                base: 60.0,
                gain: 0.5,
                pitch_idle: 0.8,
                pitch_span: 0.4,
            }),
            Sfx::Static(StaticSound { gain: 0.1 }),
            Sfx::Swarm(SwarmSound { gain: 0.1 }),
            Sfx::Hiss(HissSound {
                gain: 0.1,
                pitch: 1.0,
                burst_gain: 0.3,
                burst_pitch: 1.2,
            }),
        ];
        for sfx in all {
            let samples = sfx.samples(1.0);
            assert!(!samples.is_empty(), "{}", sfx.kind());
            assert!(samples.iter().any(|v| v.abs() > 1e-4), "{}", sfx.kind());
            assert!(
                samples.iter().all(|v| v.is_finite() && v.abs() < 4.0),
                "{}",
                sfx.kind()
            );
            assert_eq!(parse(&format(&SfxEntry::new(sfx))).unwrap().sound, sfx);
        }
    }

    #[test]
    fn a_missing_or_mismatched_sound_is_silent() {
        let mut bank = SfxBank::default();
        bank.entries.insert(
            "pop".into(),
            parse("kind = \"plop\"\npitch = 300.0\ngain = 0.4\n").unwrap(),
        );
        assert_eq!(bank.get::<PlopSound>("pop").pitch, 300.0);
        assert_eq!(bank.get::<BlipSound>("pop"), BlipSound::default());
        assert_eq!(bank.get::<PlopSound>("nope"), PlopSound::default());
    }

    #[test]
    fn bus_defaults_to_effects_and_reads_from_toml() {
        let plain = parse("kind = \"blip\"\nfreq = 440.0\ngain = 0.2\n").unwrap();
        assert_eq!(plain.bus, Bus::Effects);
        assert!(!format(&plain).contains("bus"));
        let ui = parse("bus = \"ui\"\nkind = \"blip\"\nfreq = 440.0\ngain = 0.2\n").unwrap();
        assert_eq!(ui.bus, Bus::Ui);
        assert_eq!(parse(&format(&ui)).unwrap().bus, Bus::Ui);
        assert!(parse("bus = \"loud\"\nkind = \"blip\"\n").is_err());
    }

    #[test]
    fn bound_sounds_play_on_their_bus_and_restore_it() {
        let world = World::new();
        let bound = bind(&world, BlipSound::default()).on_bus(Bus::Ui);
        assert_eq!(bound.on(|audio| audio.bus()), Bus::Ui);
        assert_eq!(world.audio().bus(), Bus::Effects);
    }
}
