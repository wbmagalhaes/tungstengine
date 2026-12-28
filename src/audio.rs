pub use ecs_macros::Sound;
use std::any::Any;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rodio::{OutputStream, OutputStreamHandle, Sink, Source};

use crate::ecs::prelude::*;

static QUEUE: Mutex<Vec<String>> = Mutex::new(Vec::new());

const MIN_REPEAT_GAP: f32 = 0.12;

#[derive(Resource, Default)]
pub struct Sounds {
    tones: HashMap<String, Vec<(f32, f32)>>,
    patches: HashMap<String, Patch>,
    last_played: HashMap<String, f32>,
    seed: u32,
}

impl Sounds {
    pub fn declare(&mut self, sound: impl Sound, tones: &[(f32, f32)]) -> &mut Self {
        self.tones.insert(sound.name().to_string(), tones.to_vec());
        self
    }

    pub fn declare_patch(&mut self, sound: impl Sound, patch: Patch) -> &mut Self {
        self.patches.insert(sound.name().to_string(), patch);
        self
    }

    pub fn patch(&self, name: &str) -> Option<&Patch> {
        self.patches.get(name)
    }

    fn varied(&mut self, name: &str) -> Option<Patch> {
        self.seed = self
            .seed
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        let roll = (self.seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0;
        let patch = self.patches.get(name)?;
        Some(patch.pitched(1.0 + patch.vary * roll))
    }

    pub fn tones(&self, name: &str) -> &[(f32, f32)] {
        self.tones.get(name).map_or(&[], Vec::as_slice)
    }

    fn ready(&mut self, name: &str, now: f32) -> bool {
        let last = self.last_played.get(name).copied();
        let gap = self.patches.get(name).map_or(MIN_REPEAT_GAP, |p| p.gap);
        if last.is_some_and(|t| now - t < gap) {
            return false;
        }
        self.last_played.insert(name.to_string(), now);
        true
    }
}

pub fn queue_sound(name: &str) {
    if let Ok(mut queue) = QUEUE.lock() {
        queue.push(name.to_string());
    }
}

pub fn take_queued_sounds() -> Vec<String> {
    QUEUE
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Bus {
    #[default]
    Effects,
    Music,
    Ui,
    Voice,
}

impl Bus {
    pub const ALL: [Bus; 4] = [Bus::Effects, Bus::Music, Bus::Ui, Bus::Voice];

    pub fn name(self) -> &'static str {
        match self {
            Bus::Effects => "effects",
            Bus::Music => "music",
            Bus::Ui => "ui",
            Bus::Voice => "voice",
        }
    }

    fn index(self) -> usize {
        self as usize
    }

    fn from_index(i: u8) -> Bus {
        Bus::ALL.get(i as usize).copied().unwrap_or_default()
    }
}

#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    pub master: f32,
    pub sfx: f32,
    pub bgm: f32,
    pub ui: f32,
    pub voice: f32,
    pub mute_background: bool,
}

impl Default for Volume {
    fn default() -> Self {
        Volume {
            master: 1.0,
            sfx: 1.0,
            bgm: 1.0,
            ui: 1.0,
            voice: 1.0,
            mute_background: false,
        }
    }
}

impl Volume {
    pub fn category(&self, bus: Bus) -> f32 {
        match bus {
            Bus::Effects => self.sfx,
            Bus::Music => self.bgm,
            Bus::Ui => self.ui,
            Bus::Voice => self.voice,
        }
    }

    pub fn level(&self, bus: Bus, focused: bool) -> f32 {
        if self.mute_background && !focused {
            return 0.0;
        }
        self.master * self.category(bus)
    }
}

static FOCUSED: AtomicBool = AtomicBool::new(true);

pub fn set_focused(focused: bool) {
    FOCUSED.store(focused, Ordering::Relaxed);
}

pub fn is_focused() -> bool {
    FOCUSED.load(Ordering::Relaxed)
}

#[derive(Clone)]
pub struct Levels {
    buses: [Arc<AtomicU32>; 4],
}

impl Default for Levels {
    fn default() -> Self {
        Levels::new(Volume::default())
    }
}

impl Levels {
    pub fn new(volume: Volume) -> Self {
        Levels {
            buses: Bus::ALL.map(|bus| Arc::new(AtomicU32::new(volume.level(bus, true).to_bits()))),
        }
    }

    fn slot(&self, bus: Bus) -> &Arc<AtomicU32> {
        &self.buses[bus.index()]
    }

    pub fn level(&self, bus: Bus) -> f32 {
        f32::from_bits(self.slot(bus).load(Ordering::Relaxed))
    }

    pub fn sfx(&self) -> f32 {
        self.level(Bus::Effects)
    }

    pub fn bgm(&self) -> f32 {
        self.level(Bus::Music)
    }

    pub fn gain(&self, bus: Bus, gain: f32) -> f32 {
        gain * self.level(bus)
    }

    pub fn sync(&self, volume: Volume, focused: bool) -> bool {
        Bus::ALL
            .map(|bus| store_changed(self.slot(bus), volume.level(bus, focused)))
            .contains(&true)
    }
}

fn store_changed(slot: &AtomicU32, value: f32) -> bool {
    let bits = value.to_bits();
    if slot.load(Ordering::Relaxed) == bits {
        return false;
    }
    slot.store(bits, Ordering::Relaxed);
    true
}

pub fn sync_volume(world: &mut World) {
    let volume = world.resource::<Volume>().copied().unwrap_or_default();
    world.audio().levels.sync(volume, is_focused());
}

struct Output {
    _stream: Box<dyn Any>,
    handle: OutputStreamHandle,
}

#[derive(Resource)]
pub struct Audio {
    output: Option<Output>,
    levels: Levels,
    bus: AtomicU8,
}

thread_local! {
    static SILENT_AUDIO: &'static Audio = Box::leak(Box::new(Audio::silent()));
}

impl World {
    pub fn audio(&self) -> &Audio {
        match self.resource::<Audio>() {
            Ok(audio) => audio,
            Err(_) => SILENT_AUDIO.with(|silent| *silent),
        }
    }
}

impl Audio {
    pub fn open() -> Audio {
        Audio {
            output: OutputStream::try_default()
                .ok()
                .map(|(stream, handle)| Output {
                    _stream: Box::new(stream),
                    handle,
                }),
            levels: Levels::default(),
            bus: AtomicU8::new(0),
        }
    }

    pub fn silent() -> Audio {
        Audio {
            output: None,
            levels: Levels::default(),
            bus: AtomicU8::new(0),
        }
    }

    pub fn is_silent(&self) -> bool {
        self.output.is_none()
    }

    pub fn install(world: &mut World) {
        if world.resource::<Audio>().is_err() {
            world.insert_resource(Audio::open());
        }
        sync_volume(world);
    }

    pub fn install_silent(world: &mut World) {
        world.insert_resource(Audio::silent());
        sync_volume(world);
    }

    pub fn levels(&self) -> &Levels {
        &self.levels
    }

    fn play_raw<S>(&self, source: S)
    where
        S: Source<Item = f32> + Send + 'static,
    {
        if let Some(output) = &self.output {
            let _ = output.handle.play_raw(source);
        }
    }

    pub fn stream(&self, samples: impl Iterator<Item = f32> + Send + 'static) -> Option<Stream> {
        let sink = self.sink()?;
        sink.append(Samples(samples));
        Some(Stream { _sink: sink })
    }

    fn sink(&self) -> Option<Sink> {
        Sink::try_new(&self.output.as_ref()?.handle).ok()
    }

    pub fn bus(&self) -> Bus {
        Bus::from_index(self.bus.load(Ordering::Relaxed))
    }

    pub fn on_bus<R>(&self, bus: Bus, f: impl FnOnce() -> R) -> R {
        let previous = self.bus.swap(bus as u8, Ordering::Relaxed);
        let out = f();
        self.bus.store(previous, Ordering::Relaxed);
        out
    }

    fn sfx(&self, gain: f32) -> f32 {
        self.levels.gain(self.bus(), gain) * MASTER
    }

    pub fn blip(&self, freq: f32, gain: f32) {
        self.tone(freq, gain, Duration::ZERO);
    }

    pub fn vowel(&self, sound: VowelSound, gain: f32) {
        let src = VowelTone::new(
            sound,
            self.levels.gain(Bus::Voice, gain * VOWEL_GAIN) * MASTER,
        );
        self.play_raw(src);
    }

    pub fn noise(&self, shape: NoiseShape, gain: f32) {
        self.play_raw(NoiseBurst::new(shape, self.sfx(gain)));
    }

    pub fn glide(&self, glide: Glide) {
        let gain = self.sfx(glide.gain);
        let delay = Duration::from_secs_f32(glide.delay.max(0.0));
        self.play_raw(GlideTone::new(Glide { gain, ..glide }).delay(delay));
    }

    pub fn play_patch(&self, patch: &Patch) {
        for glide in &patch.glides {
            self.glide(*glide);
        }
        for (shape, gain) in &patch.noises {
            self.noise(*shape, *gain);
        }
    }

    pub fn buzz(&self, freq: f32, length: f32, gain: f32) {
        self.play_raw(Buzz::new(freq, length, self.sfx(gain)));
    }

    pub fn noise_voice(&self, shape: NoiseShape, gain: f32) -> Voice {
        self.voice(NoiseBurst::new(shape, gain))
    }

    pub fn buzz_voice(&self, freq: f32, length: f32, gain: f32) -> Voice {
        self.voice(Buzz::new(freq, length, gain))
    }

    fn voice<S>(&self, source: S) -> Voice
    where
        S: Source<Item = f32> + Send + 'static,
    {
        let sink = self.sink();
        if let Some(sink) = &sink {
            sink.set_volume(MASTER);
            sink.append(Leveled::new(source, self.levels.slot(self.bus()).clone()));
        }
        Voice { sink }
    }

    pub fn plop(&self, pitch: f32, gain: f32) {
        self.plop_at(pitch, gain, 0.0);
    }

    pub fn plop_at(&self, pitch: f32, gain: f32, pan: f32) {
        let pan = Arc::new(AtomicU32::new(pan.to_bits()));
        self.play_raw(Panned::new(Plop::new(pitch, self.sfx(gain)), pan));
    }

    pub fn thump(&self, pitch: f32, body: f32, scuff: f32, pan: f32, seed: u32) {
        let pan = Arc::new(AtomicU32::new(pan.to_bits()));
        self.play_raw(Panned::new(
            Thump::new(pitch, self.sfx(body), self.sfx(scuff), seed),
            pan,
        ));
    }

    pub fn swarm(&self) -> Drone {
        self.sustain(Swarm::new())
    }

    pub fn radio_static(&self) -> Drone {
        self.sustain(Static::new())
    }

    pub fn hiss(&self) -> Drone {
        self.sustain(Hiss::new())
    }

    pub fn drone(&self, base: f32) -> Drone {
        self.sustain(Motor::new(base))
    }

    fn sustain<S>(&self, source: S) -> Drone
    where
        S: Source<Item = f32> + Send + 'static,
    {
        let sink = self.sink();
        let pan = Arc::new(AtomicU32::new(0f32.to_bits()));
        if let Some(sink) = &sink {
            sink.set_volume(0.0);
            sink.append(Panned::new(
                Leveled::new(source, self.levels.slot(self.bus()).clone()),
                pan.clone(),
            ));
        }
        Drone { sink, pan }
    }

    pub fn tone(&self, freq: f32, gain: f32, delay: Duration) {
        let src = SoftTone::new(freq, self.sfx(gain)).delay(delay);
        self.play_raw(src);
    }

    pub fn music_tone(&self, freq: f32, gain: f32, delay: Duration) {
        let src = SoftTone::new(freq, self.levels.gain(Bus::Music, gain) * MASTER).delay(delay);
        self.play_raw(src);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vowel {
    A,
    E,
    I,
    O,
    U,
    Uh,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VowelSound {
    pub freq: f32,
    pub vowel: Vowel,
    pub blend: Vowel,
    pub tract: f32,
    pub brightness: f32,
    pub gain: f32,
    pub whisper: bool,
    pub roughness: f32,
    pub hold: f32,
}

const VOWEL_AH: &[(f32, f32)] = &[
    (170.0, 1.0),
    (430.0, 0.92),
    (787.0, 1.0),
    (1092.0, 0.93),
    (1297.0, 0.96),
    (1524.0, 0.7),
    (1690.0, 0.57),
    (2027.0, 0.41),
    (2367.0, 0.31),
    (2600.0, 0.3),
    (2935.0, 0.3),
    (3220.0, 0.12),
    (3410.0, 0.0),
];
const VOWEL_EH: &[(f32, f32)] = &[
    (170.0, 1.0),
    (340.0, 0.94),
    (601.0, 0.99),
    (850.0, 0.78),
    (1190.0, 0.63),
    (1584.0, 0.57),
    (2097.0, 0.7),
    (2386.0, 0.55),
    (2716.0, 0.5),
    (2833.0, 0.485),
    (3063.0, 0.31),
    (3404.0, 0.08),
    (3570.0, 0.0),
];
const VOWEL_EE: &[(f32, f32)] = &[
    (170.0, 0.98),
    (337.0, 1.0),
    (510.0, 0.75),
    (850.0, 0.49),
    (1190.0, 0.35),
    (1870.0, 0.25),
    (2380.0, 0.33),
    (2607.0, 0.44),
    (3060.0, 0.25),
    (3400.0, 0.26),
    (3573.0, 0.13),
    (3737.0, 0.0),
];
const VOWEL_OH: &[(f32, f32)] = &[
    (170.0, 0.96),
    (283.0, 0.93),
    (510.0, 1.0),
    (680.0, 0.88),
    (907.0, 0.82),
    (1023.0, 0.69),
    (1193.0, 0.5),
    (1533.0, 0.26),
    (1873.0, 0.11),
    (2213.0, 0.01),
    (2300.0, 0.0),
];
const VOWEL_OO: &[(f32, f32)] = &[
    (170.0, 0.96),
    (368.0, 1.0),
    (510.0, 0.84),
    (680.0, 0.75),
    (793.0, 0.72),
    (1020.0, 0.44),
    (1360.0, 0.17),
    (1703.0, 0.0),
];

const VOWEL_UH: &[(f32, f32)] = &[
    (170.0, 0.98),
    (384.0, 0.91),
    (677.0, 1.0),
    (847.0, 0.88),
    (1014.0, 0.8),
    (1184.0, 0.79),
    (1354.0, 0.8),
    (1524.0, 0.66),
    (1694.0, 0.53),
    (2030.0, 0.37),
    (2367.0, 0.31),
    (2707.0, 0.32),
    (2877.0, 0.2),
    (3047.0, 0.08),
    (3170.0, 0.0),
];

impl Vowel {
    fn presence(self) -> f32 {
        match self {
            Vowel::U => 1.8,
            Vowel::O => 1.5,
            Vowel::I => 1.2,
            _ => 1.0,
        }
    }

    fn envelope(self) -> &'static [(f32, f32)] {
        match self {
            Vowel::A => VOWEL_AH,
            Vowel::E => VOWEL_EH,
            Vowel::I => VOWEL_EE,
            Vowel::O => VOWEL_OH,
            Vowel::U => VOWEL_OO,
            Vowel::Uh => VOWEL_UH,
        }
    }

    fn loudness_at(self, freq: f32) -> f32 {
        let curve = self.envelope();
        let next = curve.iter().position(|&(f, _)| f >= freq);
        match next {
            None => 0.0,
            Some(0) => curve[0].1,
            Some(i) => {
                let ((f0, a0), (f1, a1)) = (curve[i - 1], curve[i]);
                a0 + (a1 - a0) * (freq - f0) / (f1 - f0)
            }
        }
    }
}

pub const VOWEL_LENGTH: f32 = 0.085;
const VOWEL_SWELL: f32 = 0.2;
const VOWEL_RELEASE: f32 = 0.25;
const WHISPER_LENGTH: f32 = 0.12;
const WHISPER_DAMPING: f32 = 0.25;
const WHISPER_LEVEL: f32 = 0.2;
const GOLDEN_RATIO: f32 = 0.618_034;
const JITTER: f32 = 0.015;
const SHIMMER: f32 = 0.14;
const WOBBLE_FOLLOW: f32 = 0.004;

static VOWELS_SPOKEN: AtomicU32 = AtomicU32::new(1);
const VOWEL_GLIDE: f32 = 0.12;
const VOWEL_GAIN: f32 = 0.3;
const HARMONICS: usize = 32;
const FORMANT_CONTRAST: f32 = 2.5;
const GLOTTAL_TILT: f32 = 1.2;

struct VowelTone {
    freqs: [f32; HARMONICS],
    weights: [f32; HARMONICS],
    blended: [f32; HARMONICS],
    phases: [f32; HARMONICS],
    gain: f32,
    n: u32,
    total: u32,
    wobble: Wobble,
    breath: Vec<Resonator>,
}

struct Resonator {
    tuning: f32,
    gain: f32,
    low: f32,
    band: f32,
}

impl Resonator {
    fn new(freq: f32, gain: f32) -> Self {
        let angle = std::f32::consts::PI * freq / RATE as f32;
        Resonator {
            tuning: 2.0 * angle.sin(),
            gain,
            low: 0.0,
            band: 0.0,
        }
    }

    fn filter(&mut self, input: f32) -> f32 {
        self.low += self.tuning * self.band;
        let high = input - self.low - WHISPER_DAMPING * self.band;
        self.band += self.tuning * high;
        self.band * self.gain
    }
}

fn resonators(sound: VowelSound) -> Vec<Resonator> {
    sound
        .vowel
        .envelope()
        .windows(3)
        .filter(|w| w[1].1 >= w[0].1 && w[1].1 >= w[2].1)
        .map(|w| {
            let freq = w[1].0 * sound.tract;
            let tilt = (freq / 1000.0).powf(sound.brightness);
            Resonator::new(freq, w[1].1 * tilt)
        })
        .collect()
}

struct Wobble {
    seed: u32,
    amount: f32,
    period: u32,
    left: u32,
    pitch: f32,
    pitch_goal: f32,
    level: f32,
    level_goal: f32,
}

impl Wobble {
    fn new(freq: f32, amount: f32) -> Self {
        let spoken = VOWELS_SPOKEN.fetch_add(1, Ordering::Relaxed);
        let mut wobble = Wobble {
            seed: spoken.wrapping_mul(0x9e37_79b9) | 1,
            amount,
            period: (RATE as f32 / freq.max(1.0)) as u32,
            left: 0,
            pitch: 0.0,
            pitch_goal: 0.0,
            level: 0.0,
            level_goal: 0.0,
        };
        wobble.pitch = wobble.signed() * JITTER * amount;
        wobble
    }

    fn unit(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        (self.seed >> 8) as f32 / (1u32 << 24) as f32
    }

    fn signed(&mut self) -> f32 {
        self.unit() * 2.0 - 1.0
    }

    fn step(&mut self) {
        if self.left == 0 {
            self.left = self.period;
            self.pitch_goal = self.signed() * JITTER * self.amount;
            self.level_goal = self.unit() * SHIMMER * self.amount;
        }
        self.left -= 1;
        self.pitch += (self.pitch_goal - self.pitch) * WOBBLE_FOLLOW;
        self.level += (self.level_goal - self.level) * WOBBLE_FOLLOW;
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl VowelTone {
    fn new(sound: VowelSound, gain: f32) -> Self {
        let freqs: [f32; HARMONICS] = std::array::from_fn(|i| sound.freq * (i + 1) as f32);
        let spectrum = |vowel: Vowel| {
            let mut weights = freqs.map(|f| {
                vowel.loudness_at(f / sound.tract).powf(FORMANT_CONTRAST)
                    * (sound.freq / f).powf(GLOTTAL_TILT)
                    * (f / 1000.0).powf(sound.brightness)
            });
            let total = weights.iter().sum::<f32>().max(0.001);
            weights.iter_mut().for_each(|w| *w /= total);
            weights
        };
        let weights = spectrum(sound.vowel);
        let blended = spectrum(sound.blend);
        let length = if sound.whisper {
            WHISPER_LENGTH
        } else {
            VOWEL_LENGTH
        };
        VowelTone {
            freqs,
            weights,
            blended,
            phases: std::array::from_fn(|i| (i as f32 * GOLDEN_RATIO).fract()),
            gain: gain * sound.gain * sound.vowel.presence(),
            n: 0,
            total: (length * sound.hold * RATE as f32) as u32,
            wobble: Wobble::new(sound.freq, sound.roughness.clamp(0.0, 1.0)),
            breath: if sound.whisper {
                resonators(sound)
            } else {
                Vec::new()
            },
        }
    }
}

impl Iterator for VowelTone {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.n >= self.total {
            return None;
        }
        let progress = self.n as f32 / self.total as f32;
        self.n += 1;
        let env = smooth(progress / VOWEL_SWELL) * smooth((1.0 - progress) / VOWEL_RELEASE);
        if !self.breath.is_empty() {
            let noise = self.wobble.signed();
            let air: f32 = self.breath.iter_mut().map(|r| r.filter(noise)).sum();
            return Some((air * WHISPER_LEVEL).clamp(-1.0, 1.0) * env * self.gain);
        }
        self.wobble.step();
        let glide = (1.0 - VOWEL_GLIDE * progress) * (1.0 + self.wobble.pitch);
        let morph = smooth(progress);
        let mut wave = 0.0;
        for i in 0..HARMONICS {
            let phase = (self.phases[i] + self.freqs[i] * glide / RATE as f32).fract();
            self.phases[i] = phase;
            let weight = self.weights[i] + (self.blended[i] - self.weights[i]) * morph;
            wave += weight * (std::f32::consts::TAU * phase).sin();
        }
        let body = wave * (1.0 - self.wobble.level);
        Some(body * env * self.gain)
    }
}

impl Source for VowelTone {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        1
    }

    fn sample_rate(&self) -> u32 {
        RATE
    }

    fn total_duration(&self) -> Option<Duration> {
        Some(Duration::from_secs_f32(VOWEL_LENGTH))
    }
}

const MASTER: f32 = 0.35;
const RATE: u32 = 44_100;
const ATTACK: f32 = 0.012;
const LENGTH: f32 = 0.32;
const DECAY: f32 = 11.0;

struct Plop {
    pitch: f32,
    gain: f32,
    n: u32,
    phase: f32,
}

const PLOP_LENGTH: f32 = 0.12;

impl Plop {
    fn new(pitch: f32, gain: f32) -> Self {
        Plop {
            pitch,
            gain,
            n: 0,
            phase: 0.0,
        }
    }
}

impl Iterator for Plop {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let t = self.n as f32 / RATE as f32;
        if t >= PLOP_LENGTH {
            return None;
        }
        self.n += 1;
        let freq = self.pitch * (1.0 + 2.2 * (1.0 - (-t * 45.0).exp()));
        self.phase += std::f32::consts::TAU * freq / RATE as f32;
        let env = (t / 0.003).min(1.0) * (-t * 38.0).exp();
        Some(self.phase.sin() * env * self.gain)
    }
}

impl Source for Plop {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        1
    }

    fn sample_rate(&self) -> u32 {
        RATE
    }

    fn total_duration(&self) -> Option<Duration> {
        Some(Duration::from_secs_f32(PLOP_LENGTH))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glide {
    pub from: f32,
    pub to: f32,
    pub length: f32,
    pub gain: f32,
    pub delay: f32,
    pub snap: f32,
    pub wobble: f32,
    pub wobble_rate: f32,
    pub warmth: f32,
}

impl Default for Glide {
    fn default() -> Self {
        Glide {
            from: 300.0,
            to: 800.0,
            length: 0.1,
            gain: 0.3,
            delay: 0.0,
            snap: 2.0,
            wobble: 0.0,
            wobble_rate: 14.0,
            warmth: 0.12,
        }
    }
}

impl Glide {
    pub fn new(from: f32, to: f32, length: f32, gain: f32) -> Glide {
        Glide {
            from,
            to,
            length,
            gain,
            ..Glide::default()
        }
    }

    pub fn after(self, delay: f32) -> Glide {
        Glide { delay, ..self }
    }

    pub fn snap(self, snap: f32) -> Glide {
        Glide { snap, ..self }
    }

    pub fn wobble(self, wobble: f32, wobble_rate: f32) -> Glide {
        Glide {
            wobble,
            wobble_rate,
            ..self
        }
    }

    pub fn warmth(self, warmth: f32) -> Glide {
        Glide { warmth, ..self }
    }

    pub fn samples(self) -> impl Iterator<Item = f32> {
        GlideTone::new(self)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Patch {
    pub glides: Vec<Glide>,
    pub noises: Vec<(NoiseShape, f32)>,
    pub vary: f32,
    pub gap: f32,
}

impl Default for Patch {
    fn default() -> Self {
        Patch {
            glides: Vec::new(),
            noises: Vec::new(),
            vary: 0.06,
            gap: 0.06,
        }
    }
}

impl Patch {
    pub fn new(glides: impl IntoIterator<Item = Glide>) -> Patch {
        Patch {
            glides: glides.into_iter().collect(),
            ..Patch::default()
        }
    }

    pub fn noise(mut self, shape: NoiseShape, gain: f32) -> Patch {
        self.noises.push((shape, gain));
        self
    }

    pub fn vary(self, vary: f32) -> Patch {
        Patch { vary, ..self }
    }

    fn pitched(&self, by: f32) -> Patch {
        let mut patch = self.clone();
        for g in &mut patch.glides {
            g.from *= by;
            g.to *= by;
        }
        patch
    }

    pub fn samples(&self) -> Vec<f32> {
        let mut out: Vec<f32> = Vec::new();
        let mut mix = |start: usize, samples: Vec<f32>| {
            out.resize(out.len().max(start + samples.len()), 0.0);
            for (o, s) in out[start..].iter_mut().zip(samples) {
                *o += s;
            }
        };
        for g in &self.glides {
            mix((g.delay * RATE as f32) as usize, g.samples().collect());
        }
        for (shape, gain) in &self.noises {
            mix(0, noise_samples(*shape, *gain));
        }
        out
    }
}

struct GlideTone {
    glide: Glide,
    n: u32,
    total: u32,
    phase: f32,
}

const GLIDE_ATTACK: f32 = 0.004;

impl GlideTone {
    fn new(glide: Glide) -> Self {
        GlideTone {
            glide,
            n: 0,
            total: (glide.length.max(0.01) * RATE as f32) as u32,
            phase: 0.0,
        }
    }
}

impl Iterator for GlideTone {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.n >= self.total {
            return None;
        }
        let g = &self.glide;
        let t = self.n as f32 / RATE as f32;
        let k = self.n as f32 / self.total as f32;
        self.n += 1;
        let moved = 1.0 - (1.0 - k).powf(g.snap.max(0.1));
        let shake = (std::f32::consts::TAU * g.wobble_rate * t).sin() * g.wobble * (1.0 - k);
        let freq = g.from * (g.to / g.from).powf(moved) * (1.0 + shake);
        self.phase =
            (self.phase + std::f32::consts::TAU * freq / RATE as f32) % std::f32::consts::TAU;
        let attack = smooth((t / GLIDE_ATTACK).min(1.0));
        let env = attack * (1.0 - k).powi(2);
        let wave = self.phase.sin() + g.warmth * (2.0 * self.phase).sin();
        Some(wave * env * g.gain)
    }
}

impl Source for GlideTone {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        1
    }

    fn sample_rate(&self) -> u32 {
        RATE
    }

    fn total_duration(&self) -> Option<Duration> {
        Some(Duration::from_secs_f32(self.glide.length))
    }
}

struct Thump {
    pitch: f32,
    body: f32,
    scuff: f32,
    n: u32,
    phase: f32,
    seed: u32,
    low: f32,
    lower: f32,
    out: f32,
}

const THUMP_LENGTH: f32 = 0.22;
const THUMP_ATTACK: f32 = 0.035;
const THUMP_SWEEP: f32 = 0.3;
const THUMP_SWEEP_RATE: f32 = 40.0;
const THUMP_DECAY: f32 = 18.0;
const THUMP_NOISE_POLES: [f32; 2] = [0.008, 0.02];
const THUMP_NOISE_GAIN: f32 = 12.0;
const THUMP_NOISE_ATTACK: f32 = 0.03;
const THUMP_NOISE_DECAY: f32 = 14.0;
const THUMP_SMOOTH: f32 = 0.05;

impl Thump {
    fn new(pitch: f32, body: f32, scuff: f32, seed: u32) -> Self {
        Thump {
            pitch,
            body,
            scuff,
            n: 0,
            phase: 0.0,
            seed: seed | 1,
            low: 0.0,
            lower: 0.0,
            out: 0.0,
        }
    }
}

impl Iterator for Thump {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let t = self.n as f32 / RATE as f32;
        if t >= THUMP_LENGTH {
            return None;
        }
        self.n += 1;
        let freq = self.pitch * (1.0 + THUMP_SWEEP * (-t * THUMP_SWEEP_RATE).exp());
        self.phase += std::f32::consts::TAU * freq / RATE as f32;
        let body = self.phase.sin() * (t / THUMP_ATTACK).min(1.0) * (-t * THUMP_DECAY).exp();
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        let white = (self.seed as f32 / u32::MAX as f32) * 2.0 - 1.0;
        let [a, b] = THUMP_NOISE_POLES;
        self.low += (white - self.low) * a;
        self.lower += (self.low - self.lower) * b;
        let scuff = self.lower * (t / THUMP_NOISE_ATTACK).min(1.0) * (-t * THUMP_NOISE_DECAY).exp();
        let mix = body * self.body + scuff * self.scuff * THUMP_NOISE_GAIN;
        self.out += (mix - self.out) * THUMP_SMOOTH;
        Some(self.out)
    }
}

impl Source for Thump {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        1
    }

    fn sample_rate(&self) -> u32 {
        RATE
    }

    fn total_duration(&self) -> Option<Duration> {
        Some(Duration::from_secs_f32(THUMP_LENGTH))
    }
}

pub struct Voice {
    sink: Option<Sink>,
}

impl Voice {
    pub fn fade(&self, level: f32) {
        if let Some(sink) = &self.sink {
            sink.set_volume(level.clamp(0.0, 1.0) * MASTER);
        }
    }

    pub fn finished(&self) -> bool {
        self.sink.as_ref().is_none_or(Sink::empty)
    }
}

pub struct Drone {
    sink: Option<Sink>,
    pan: Arc<AtomicU32>,
}

impl Drone {
    pub fn set(&self, gain: f32, pitch: f32) {
        if let Some(sink) = &self.sink {
            sink.set_volume(gain.max(0.0) * MASTER);
            sink.set_speed(pitch.clamp(0.25, 4.0));
        }
    }

    pub fn pan(&self, pan: f32) {
        self.pan
            .store(pan.clamp(-1.0, 1.0).to_bits(), Ordering::Relaxed);
    }
}

pub fn pan_gains(pan: f32) -> (f32, f32) {
    let a = (pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
    (a.cos(), a.sin())
}

const LEVEL_GLIDE: f32 = 0.002;

struct Leveled<S> {
    source: S,
    level: Arc<AtomicU32>,
    smooth: f32,
}

impl<S> Leveled<S> {
    fn new(source: S, level: Arc<AtomicU32>) -> Self {
        let smooth = f32::from_bits(level.load(Ordering::Relaxed));
        Leveled {
            source,
            level,
            smooth,
        }
    }
}

impl<S: Iterator<Item = f32>> Iterator for Leveled<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let x = self.source.next()?;
        let target = f32::from_bits(self.level.load(Ordering::Relaxed));
        self.smooth += (target - self.smooth) * LEVEL_GLIDE;
        Some(x * self.smooth)
    }
}

impl<S: Source<Item = f32>> Source for Leveled<S> {
    fn current_frame_len(&self) -> Option<usize> {
        self.source.current_frame_len()
    }

    fn channels(&self) -> u16 {
        self.source.channels()
    }

    fn sample_rate(&self) -> u32 {
        self.source.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.source.total_duration()
    }
}

struct Panned<S> {
    source: S,
    pan: Arc<AtomicU32>,
    right: Option<f32>,
    smooth: f32,
}

impl<S> Panned<S> {
    fn new(source: S, pan: Arc<AtomicU32>) -> Self {
        let start = f32::from_bits(pan.load(Ordering::Relaxed));
        Panned {
            source,
            pan,
            right: None,
            smooth: start,
        }
    }
}

impl<S: Iterator<Item = f32>> Iterator for Panned<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if let Some(r) = self.right.take() {
            return Some(r);
        }
        let x = self.source.next()?;
        let target = f32::from_bits(self.pan.load(Ordering::Relaxed));
        self.smooth += (target - self.smooth) * 0.002;
        let (l, r) = pan_gains(self.smooth);
        self.right = Some(x * r);
        Some(x * l)
    }
}

impl<S: Source<Item = f32>> Source for Panned<S> {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        2
    }

    fn sample_rate(&self) -> u32 {
        RATE
    }

    fn total_duration(&self) -> Option<Duration> {
        self.source.total_duration()
    }
}

struct Swarm {
    n: u64,
    phase: f32,
    low: f32,
    gate: f32,
    next: f32,
    on: bool,
    seed: u32,
}

impl Swarm {
    fn new() -> Self {
        Swarm {
            n: 0,
            phase: 0.0,
            low: 0.0,
            gate: 1.0,
            next: 0.8,
            on: true,
            seed: 0x51ED_270B,
        }
    }

    fn roll(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f32 / u32::MAX as f32
    }
}

const SWARM_SMOOTH: f32 = 0.15;
const SWARM_LULL: f32 = 0.5;

impl Iterator for Swarm {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let t = self.n as f32 / RATE as f32;
        self.n += 1;
        if t >= self.next {
            self.on = !self.on;
            let r = self.roll();
            self.next = t + if self.on {
                3.0 + r * 4.0
            } else {
                1.5 + r * 2.5
            };
        }
        let target = if self.on { 1.0 } else { SWARM_LULL };
        self.gate += (target - self.gate) * 0.00005;
        let dart = (t * 0.9).sin() * 0.5 + (t * 2.3 + 1.0).sin() * 0.3;
        let flutter = (t * 37.0).sin() * 0.03;
        let freq = 215.0 * (1.0 + dart * 0.12 + flutter);
        self.phase = (self.phase + freq / RATE as f32).fract();
        let saw = self.phase * 2.0 - 1.0;
        self.low += (saw - self.low) * SWARM_SMOOTH;
        Some(self.low * self.gate)
    }
}

impl Source for Swarm {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        1
    }

    fn sample_rate(&self) -> u32 {
        RATE
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

struct Static {
    n: u64,
    seed: u32,
    low: f32,
    floor: f32,
    crackle: f32,
}

impl Static {
    fn new() -> Self {
        Static {
            n: 0,
            seed: 0x7A1C_3E05,
            low: 0.0,
            floor: 0.0,
            crackle: 0.0,
        }
    }

    fn roll(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f32 / u32::MAX as f32
    }
}

impl Iterator for Static {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let t = self.n as f32 / RATE as f32;
        self.n += 1;
        let white = self.roll() * 2.0 - 1.0;
        self.low += (white - self.low) * 0.45;
        self.floor += (self.low - self.floor) * 0.02;
        let band = self.low - self.floor;
        let swell = 0.7 + 0.3 * ((t * 0.37).sin() * 0.6 + (t * 1.9 + 2.0).sin() * 0.4);
        if self.roll() < 0.0004 {
            self.crackle = 0.6 + self.roll() * 0.6;
        }
        self.crackle *= 0.995;
        let pop = self.crackle * (self.roll() * 2.0 - 1.0);
        Some(band * swell * 0.8 + pop * 0.35)
    }
}

impl Source for Static {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        1
    }

    fn sample_rate(&self) -> u32 {
        RATE
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

struct Hiss {
    n: u64,
    seed: u32,
    low: f32,
    floor: f32,
}

impl Hiss {
    fn new() -> Self {
        Hiss {
            n: 0,
            seed: 0x3E55_5A11,
            low: 0.0,
            floor: 0.0,
        }
    }

    fn roll(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f32 / u32::MAX as f32
    }
}

const HISS_SMOOTH: f32 = 0.7;
const HISS_FLOOR: f32 = 0.12;

impl Iterator for Hiss {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let t = self.n as f32 / RATE as f32;
        self.n += 1;
        let white = self.roll() * 2.0 - 1.0;
        self.low += (white - self.low) * HISS_SMOOTH;
        self.floor += (self.low - self.floor) * HISS_FLOOR;
        let flutter = 0.85 + 0.15 * ((t * 7.3).sin() * 0.6 + (t * 13.1 + 1.0).sin() * 0.4);
        Some((self.low - self.floor) * flutter)
    }
}

impl Source for Hiss {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        1
    }

    fn sample_rate(&self) -> u32 {
        RATE
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

const MOTOR_HUM: f32 = 0.14;
const MOTOR_HUM_SMOOTH: f32 = 0.04;

struct Motor {
    base: f32,
    n: u64,
    seed: u32,
    low: f32,
    rumble: f32,
    hum: f32,
    hum_soft: f32,
    whine: f32,
}

impl Motor {
    fn new(base: f32) -> Self {
        Motor {
            base,
            n: 0,
            seed: 0x2545_F491,
            low: 0.0,
            rumble: 0.0,
            hum: 0.0,
            hum_soft: 0.0,
            whine: 0.0,
        }
    }
}

impl Iterator for Motor {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let t = (self.n % (RATE as u64 * 60)) as f32 / RATE as f32;
        self.n += 1;
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        let white = (self.seed as f32 / u32::MAX as f32) * 2.0 - 1.0;
        self.low += (white - self.low) * 0.07;
        self.rumble += (white - self.rumble) * 0.02;
        let wobble = 1.0 + 0.01 * (t * 5.3).sin();
        let step = self.base * wobble / RATE as f32;
        self.hum = (self.hum + step).fract();
        self.whine = (self.whine + step * 4.0).fract();
        let hum = self.hum * 2.0 - 1.0;
        self.hum_soft += (hum - self.hum_soft) * MOTOR_HUM_SMOOTH;
        let whine = (std::f32::consts::TAU * self.whine).sin();
        Some(self.low * 0.8 + self.rumble * 1.1 + self.hum_soft * MOTOR_HUM + whine * 0.015)
    }
}

impl Source for Motor {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        1
    }

    fn sample_rate(&self) -> u32 {
        RATE
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoiseShape {
    pub length: f32,
    pub attack: f32,
    pub smooth: f32,
    pub sweep: f32,
}

struct NoiseBurst {
    shape: NoiseShape,
    gain: f32,
    n: u32,
    total: u32,
    seed: u32,
    low: f32,
    prev: f32,
}

impl NoiseBurst {
    fn new(shape: NoiseShape, gain: f32) -> Self {
        NoiseBurst {
            shape,
            gain,
            n: 0,
            total: (shape.length.max(0.01) * RATE as f32) as u32,
            seed: 0x9E37_79B9,
            low: 0.0,
            prev: 0.0,
        }
    }
}

impl Iterator for NoiseBurst {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.n >= self.total {
            return None;
        }
        let t = self.n as f32 / RATE as f32;
        let k = self.n as f32 / self.total as f32;
        self.n += 1;
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        let white = (self.seed as f32 / u32::MAX as f32) * 2.0 - 1.0;
        let smooth = (self.shape.smooth + self.shape.sweep * k).clamp(0.01, 0.99);
        self.low += (white - self.low) * smooth;
        let high = self.low - self.prev * 0.6;
        self.prev = self.low;
        let attack = (t / self.shape.attack.max(0.001)).min(1.0);
        let release = (1.0 - k).max(0.0).powf(1.5);
        Some(high * attack * release * self.gain)
    }
}

impl Source for NoiseBurst {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        1
    }

    fn sample_rate(&self) -> u32 {
        RATE
    }

    fn total_duration(&self) -> Option<Duration> {
        Some(Duration::from_secs_f32(self.shape.length))
    }
}

struct Buzz {
    freq: f32,
    gain: f32,
    n: u32,
    total: u32,
}

impl Buzz {
    fn new(freq: f32, length: f32, gain: f32) -> Self {
        Buzz {
            freq,
            gain,
            n: 0,
            total: (length.max(0.01) * RATE as f32) as u32,
        }
    }
}

impl Iterator for Buzz {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.n >= self.total {
            return None;
        }
        let t = self.n as f32 / RATE as f32;
        let k = self.n as f32 / self.total as f32;
        self.n += 1;
        let wobble = 1.0 + 0.06 * (t * 23.0).sin() + 0.03 * (t * 61.0).sin();
        let phase = (self.freq * wobble * t).fract();
        let saw = phase * 2.0 - 1.0;
        let env = (k * 8.0).min(1.0) * (1.0 - k).powf(0.7);
        Some(saw * 0.5 * env * self.gain)
    }
}

impl Source for Buzz {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        1
    }

    fn sample_rate(&self) -> u32 {
        RATE
    }

    fn total_duration(&self) -> Option<Duration> {
        Some(Duration::from_secs_f32(self.total as f32 / RATE as f32))
    }
}

struct SoftTone {
    freq: f32,
    gain: f32,
    n: u32,
    total: u32,
}

impl SoftTone {
    fn new(freq: f32, gain: f32) -> Self {
        SoftTone {
            freq,
            gain,
            n: 0,
            total: (LENGTH * RATE as f32) as u32,
        }
    }
}

impl Iterator for SoftTone {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.n >= self.total {
            return None;
        }
        let t = self.n as f32 / RATE as f32;
        self.n += 1;
        let attack = (t / ATTACK).min(1.0);
        let tail = 1.0 - (t / LENGTH).powi(4);
        let env = attack * (-DECAY * t).exp() * tail;
        let phase = std::f32::consts::TAU * self.freq * t;
        let wave = phase.sin() + 0.15 * (2.0 * phase).sin();
        Some(wave * env * self.gain)
    }
}

impl Source for SoftTone {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        1
    }

    fn sample_rate(&self) -> u32 {
        RATE
    }

    fn total_duration(&self) -> Option<Duration> {
        Some(Duration::from_secs_f32(LENGTH))
    }
}

pub const MUSIC_LAYERS: usize = 4;
pub const MUSIC_PAD: usize = 0;
pub const MUSIC_BASS: usize = 1;
pub const MUSIC_ARP: usize = 2;
pub const MUSIC_BELLS: usize = 3;

const MUSIC_LEVEL: f32 = 0.55;
const STEPS_PER_BEAT: u32 = 2;
const DECLICK: f32 = 0.04;
const SILENT: f32 = 1e-5;
const CHORD_TONES: usize = 4;
const PAD_DETUNED: usize = 2;
const PAD_OCTAVE: f32 = 2.0;
const PAD_CROSSFADE: f32 = 2.5;
const PAD_BREATH: f32 = 0.25;
const PAD_BREATH_HZ: f32 = 0.07;
const PAD_MIX: f32 = 0.3;
const BASS_OCTAVE: f32 = 1.0;
const BASS_EVERY_BEATS: u32 = 2;
const BASS_OFFBEAT: f32 = 0.6;
const BASS_MIX: f32 = 0.34;
const BASS: PingShape = PingShape {
    attack: 0.02,
    decay: 1.8,
    partial: 2.0,
    partial_level: 0.25,
};
const ARP_OCTAVE: f32 = 4.0;
const ARP_ACCENT: f32 = 1.0;
const ARP_SOFT: f32 = 0.65;
const ARP_MIX: f32 = 0.16;
const ARP_UP_DOWN: [usize; 6] = [0, 1, 2, 3, 2, 1];
const ARP: PingShape = PingShape {
    attack: 0.004,
    decay: 5.0,
    partial: 2.0,
    partial_level: 0.2,
};
const BELL_OCTAVE: f32 = 4.0;
const BELL_HIGH_CHANCE: f32 = 0.35;
const BELL_MIX: f32 = 0.11;
const BELL_ECHO_STEPS: u32 = 3;
const BELL_FEEDBACK: f32 = 0.45;
const BELL_WET: f32 = 0.55;
const ECHO_DAMP: f32 = 0.35;
const BELL: PingShape = PingShape {
    attack: 0.003,
    decay: 1.3,
    partial: 2.76,
    partial_level: 0.18,
};
const MUSIC_CUTOFF_HZ: f32 = 2600.0;
const PING_VOICES: usize = 4;
const MUSIC_SEED_SALT: u32 = 0x6D75_7369;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MusicStyle {
    pub root_hz: f32,
    pub bpm: f32,
    pub beats_per_chord: u32,
    pub progression: &'static [[i32; CHORD_TONES]],
    pub scale: &'static [i32],
    pub pad_detune_cents: f32,
    pub arp_rest: f32,
    pub bell_chance: f32,
    pub seed: u32,
}

impl MusicStyle {
    fn valid(&self) -> bool {
        self.root_hz > 0.0
            && self.bpm > 0.0
            && self.beats_per_chord > 0
            && !self.progression.is_empty()
            && !self.scale.is_empty()
    }
}

struct MusicControls {
    gain: AtomicU32,
    layers: [AtomicU32; MUSIC_LAYERS],
}

impl MusicControls {
    fn new() -> Self {
        MusicControls {
            gain: AtomicU32::new(0f32.to_bits()),
            layers: std::array::from_fn(|_| AtomicU32::new(0f32.to_bits())),
        }
    }

    fn gain(&self) -> f32 {
        f32::from_bits(self.gain.load(Ordering::Relaxed))
    }

    fn layer(&self, i: usize) -> f32 {
        f32::from_bits(self.layers[i].load(Ordering::Relaxed))
    }
}

pub struct Music {
    _sink: Option<Sink>,
    controls: Arc<MusicControls>,
}

impl Music {
    pub fn set_gain(&self, gain: f32) {
        self.controls
            .gain
            .store(gain.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn set_layers(&self, layers: [f32; MUSIC_LAYERS]) {
        for (slot, level) in self.controls.layers.iter().zip(layers) {
            slot.store(level.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        }
    }

    pub fn gain(&self) -> f32 {
        self.controls.gain()
    }

    pub fn layers(&self) -> [f32; MUSIC_LAYERS] {
        std::array::from_fn(|i| self.controls.layer(i))
    }
}

impl Audio {
    pub fn music(&self, style: MusicStyle) -> Option<Music> {
        music_on(self.sink(), style, self.levels.slot(Bus::Music).clone())
    }
}

fn music_on(sink: Option<Sink>, style: MusicStyle, bgm: Arc<AtomicU32>) -> Option<Music> {
    if !style.valid() {
        return None;
    }
    let controls = Arc::new(MusicControls::new());
    if let Some(sink) = &sink {
        sink.set_volume(MASTER);
        sink.append(MusicSource::new(style, controls.clone(), bgm));
    }
    Some(Music {
        _sink: sink,
        controls,
    })
}

fn semitones(hz: f32, steps: f32) -> f32 {
    hz * 2f32.powf(steps / 12.0)
}

fn follow_rate(seconds: f32) -> f32 {
    1.0 - (-1.0 / (seconds * RATE as f32)).exp()
}

fn wave(phase: f32) -> f32 {
    (std::f32::consts::TAU * phase).sin()
}

fn advance(phase: &mut f32, freq: f32) {
    *phase = (*phase + freq / RATE as f32).fract();
}

struct MusicRng(u32);

impl MusicRng {
    fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }

    fn pick(&mut self, len: usize) -> usize {
        ((self.unit() * len as f32) as usize).min(len.saturating_sub(1))
    }
}

#[derive(Clone, Copy)]
struct PingShape {
    attack: f32,
    decay: f32,
    partial: f32,
    partial_level: f32,
}

#[derive(Clone, Copy, Default)]
struct Ping {
    freq: f32,
    phase: f32,
    partial_phase: f32,
    level: f32,
    peak: f32,
    rising: bool,
}

struct Pings {
    shape: PingShape,
    voices: [Ping; PING_VOICES],
    rise: f32,
    fall: f32,
}

impl Pings {
    fn new(shape: PingShape) -> Self {
        Pings {
            shape,
            voices: [Ping::default(); PING_VOICES],
            rise: 1.0 / (shape.attack * RATE as f32),
            fall: (-shape.decay / RATE as f32).exp(),
        }
    }

    fn strike(&mut self, freq: f32, peak: f32) {
        let quietest = (0..PING_VOICES)
            .min_by(|a, b| self.voices[*a].level.total_cmp(&self.voices[*b].level))
            .unwrap_or(0);
        self.voices[quietest] = Ping {
            freq,
            peak,
            rising: true,
            ..Ping::default()
        };
    }

    fn next(&mut self) -> f32 {
        let shape = self.shape;
        let mut out = 0.0;
        for v in &mut self.voices {
            if v.rising {
                v.level += self.rise;
                if v.level >= 1.0 {
                    v.level = 1.0;
                    v.rising = false;
                }
            } else {
                v.level *= self.fall;
            }
            if v.level < SILENT {
                continue;
            }
            advance(&mut v.phase, v.freq);
            advance(&mut v.partial_phase, v.freq * shape.partial);
            let tone = wave(v.phase) + shape.partial_level * wave(v.partial_phase);
            out += tone * v.level * v.peak / (1.0 + shape.partial_level);
        }
        out
    }
}

struct Pad {
    from: [f32; CHORD_TONES],
    to: [f32; CHORD_TONES],
    from_phases: [[f32; PAD_DETUNED]; CHORD_TONES],
    to_phases: [[f32; PAD_DETUNED]; CHORD_TONES],
    detune: [f32; PAD_DETUNED],
    fade: f32,
    fade_step: f32,
    breath: f32,
}

impl Pad {
    fn new(cents: f32) -> Self {
        Pad {
            from: [0.0; CHORD_TONES],
            to: [0.0; CHORD_TONES],
            from_phases: [[0.0; PAD_DETUNED]; CHORD_TONES],
            to_phases: [[0.0; PAD_DETUNED]; CHORD_TONES],
            detune: [
                semitones(1.0, -cents / 100.0),
                semitones(1.0, cents / 100.0),
            ],
            fade: 1.0,
            fade_step: 1.0 / (PAD_CROSSFADE * RATE as f32),
            breath: 0.0,
        }
    }

    fn change(&mut self, chord: [f32; CHORD_TONES]) {
        self.from = self.to;
        self.from_phases = self.to_phases;
        self.to = chord;
        self.to_phases = std::array::from_fn(|t| {
            std::array::from_fn(|d| ((t * PAD_DETUNED + d) as f32 * GOLDEN_RATIO).fract())
        });
        self.fade = 0.0;
    }

    fn next(&mut self) -> f32 {
        self.fade = (self.fade + self.fade_step).min(1.0);
        let mix = smooth(self.fade);
        let mut to = 0.0;
        let mut from = 0.0;
        for t in 0..CHORD_TONES {
            for d in 0..PAD_DETUNED {
                advance(&mut self.to_phases[t][d], self.to[t] * self.detune[d]);
                to += wave(self.to_phases[t][d]);
                if mix < 1.0 {
                    advance(&mut self.from_phases[t][d], self.from[t] * self.detune[d]);
                    from += wave(self.from_phases[t][d]);
                }
            }
        }
        advance(&mut self.breath, PAD_BREATH_HZ);
        let breath = 1.0 - PAD_BREATH * (0.5 + 0.5 * wave(self.breath));
        (to * mix + from * (1.0 - mix)) * breath / (CHORD_TONES * PAD_DETUNED) as f32
    }
}

struct Echo {
    line: Vec<f32>,
    at: usize,
    low: f32,
}

impl Echo {
    fn new(len: usize) -> Self {
        Echo {
            line: vec![0.0; len.max(1)],
            at: 0,
            low: 0.0,
        }
    }

    fn next(&mut self, dry: f32) -> f32 {
        let delayed = self.line[self.at];
        self.low += (delayed - self.low) * ECHO_DAMP;
        self.line[self.at] = dry + self.low * BELL_FEEDBACK;
        self.at = (self.at + 1) % self.line.len();
        dry + self.low * BELL_WET
    }
}

struct MusicSource {
    style: MusicStyle,
    controls: Arc<MusicControls>,
    bgm: Arc<AtomicU32>,
    rng: MusicRng,
    step: u32,
    step_left: u32,
    step_len: u32,
    chord: [f32; CHORD_TONES],
    arp_shape: usize,
    pad: Pad,
    bass: Pings,
    arp: Pings,
    bells: Pings,
    echo: Echo,
    gain: f32,
    layers: [f32; MUSIC_LAYERS],
    follow: f32,
    tone_low: f32,
    tone_cut: f32,
}

impl MusicSource {
    fn new(style: MusicStyle, controls: Arc<MusicControls>, bgm: Arc<AtomicU32>) -> Self {
        let step_len = ((60.0 * RATE as f32) / (style.bpm * STEPS_PER_BEAT as f32))
            .round()
            .max(1.0) as u32;
        MusicSource {
            style,
            controls,
            bgm,
            rng: MusicRng((style.seed ^ MUSIC_SEED_SALT) | 1),
            step: 0,
            step_left: 0,
            step_len,
            chord: [0.0; CHORD_TONES],
            arp_shape: 0,
            pad: Pad::new(style.pad_detune_cents),
            bass: Pings::new(BASS),
            arp: Pings::new(ARP),
            bells: Pings::new(BELL),
            echo: Echo::new((step_len * BELL_ECHO_STEPS) as usize),
            gain: 0.0,
            layers: [0.0; MUSIC_LAYERS],
            follow: follow_rate(DECLICK),
            tone_low: 0.0,
            tone_cut: 1.0 - (-std::f32::consts::TAU * MUSIC_CUTOFF_HZ / RATE as f32).exp(),
        }
    }

    fn tick(&mut self) {
        let style = self.style;
        let per_chord = style.beats_per_chord * STEPS_PER_BEAT;
        let in_chord = self.step % per_chord;
        let index = (self.step / per_chord) as usize % style.progression.len();
        self.step = self.step.wrapping_add(1);
        if in_chord == 0 {
            let degrees = style.progression[index];
            self.chord = degrees.map(|d| semitones(style.root_hz, d as f32));
            self.pad.change(self.chord.map(|f| f * PAD_OCTAVE));
            self.arp_shape = self.rng.pick(3);
        }
        if in_chord.is_multiple_of(BASS_EVERY_BEATS * STEPS_PER_BEAT) {
            let peak = if in_chord == 0 { 1.0 } else { BASS_OFFBEAT };
            self.bass.strike(self.chord[0] * BASS_OCTAVE, peak);
        }
        let rest = self.rng.unit() < style.arp_rest;
        if !rest {
            let i = in_chord as usize;
            let tone = match self.arp_shape {
                0 => i % CHORD_TONES,
                1 => CHORD_TONES - 1 - i % CHORD_TONES,
                _ => ARP_UP_DOWN[i % ARP_UP_DOWN.len()],
            };
            let peak = if in_chord.is_multiple_of(STEPS_PER_BEAT) {
                ARP_ACCENT
            } else {
                ARP_SOFT
            };
            self.arp.strike(self.chord[tone] * ARP_OCTAVE, peak);
        }
        let ring = self.rng.unit() < style.bell_chance;
        let degree = style.scale[self.rng.pick(style.scale.len())];
        let high = self.rng.unit() < BELL_HIGH_CHANCE;
        if ring {
            let octave = if high { BELL_OCTAVE * 2.0 } else { BELL_OCTAVE };
            self.bells
                .strike(semitones(style.root_hz, degree as f32) * octave, 1.0);
        }
    }
}

impl Iterator for MusicSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.step_left == 0 {
            self.tick();
            self.step_left = self.step_len;
        }
        self.step_left -= 1;
        let target = self.controls.gain() * f32::from_bits(self.bgm.load(Ordering::Relaxed));
        self.gain += (target - self.gain) * self.follow;
        for i in 0..MUSIC_LAYERS {
            let want = self.controls.layer(i);
            self.layers[i] += (want - self.layers[i]) * self.follow;
        }
        if self.gain < SILENT && target <= 0.0 {
            return Some(0.0);
        }
        let l = self.layers;
        let pad = self.pad.next() * PAD_MIX * l[MUSIC_PAD];
        let bass = self.bass.next() * BASS_MIX * l[MUSIC_BASS];
        let arp = self.arp.next() * ARP_MIX * l[MUSIC_ARP];
        let bells = self.echo.next(self.bells.next()) * BELL_MIX * l[MUSIC_BELLS];
        self.tone_low += (arp + bells - self.tone_low) * self.tone_cut;
        let out = (pad + bass + self.tone_low) * self.gain * MUSIC_LEVEL;
        Some(out.clamp(-1.0, 1.0))
    }
}

impl Source for MusicSource {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        1
    }

    fn sample_rate(&self) -> u32 {
        RATE
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

pub fn drain_sounds(world: &mut World) -> SysResult {
    let queued = take_queued_sounds();
    let now = world.elapsed();
    let Ok(sounds) = world.resource_mut::<Sounds>() else {
        return Ok(());
    };
    let mut due: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut patches: Vec<Patch> = Vec::new();
    for name in &queued {
        if sounds.ready(name, now) {
            match sounds.varied(name) {
                Some(patch) => patches.push(patch),
                None => due.push(sounds.tones(name).to_vec()),
            }
        }
    }
    let audio = world.audio();
    if audio.levels.level(audio.bus()) <= 0.0 {
        return Ok(());
    }
    for patch in &patches {
        audio.play_patch(patch);
    }
    for tones in due {
        for (i, (freq, gain)) in tones.into_iter().enumerate() {
            audio.tone(freq, gain, Duration::from_millis(70 * i as u64));
        }
    }
    Ok(())
}

pub trait Sound: Copy + 'static {
    fn name(self) -> &'static str;

    fn play(self) {
        queue_sound(self.name());
    }
}

#[derive(Sound, Clone, Copy, PartialEq, Eq, Debug)]
pub enum EngineSound {
    Pick,
}

pub mod prelude {
    pub use super::{
        Audio, Drone, EngineSound, Glide, Levels, MUSIC_LAYERS, Music, MusicStyle, NoiseShape,
        Patch, Sound, Sounds, Volume, drain_sounds, pan_gains, sync_volume,
    };
}

pub const SAMPLE_RATE: u32 = RATE;

pub struct Stream {
    _sink: Sink,
}

struct Samples<I>(I);

impl<I: Iterator<Item = f32>> Iterator for Samples<I> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        self.0.next()
    }
}

impl<I: Iterator<Item = f32>> Source for Samples<I> {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        1
    }

    fn sample_rate(&self) -> u32 {
        RATE
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

pub(crate) fn tone_samples(freq: f32, gain: f32) -> Vec<f32> {
    SoftTone::new(freq, gain).collect()
}

pub(crate) fn plop_samples(pitch: f32, gain: f32) -> Vec<f32> {
    Plop::new(pitch, gain).collect()
}

pub(crate) fn thump_samples(pitch: f32, body: f32, scuff: f32, seed: u32) -> Vec<f32> {
    Thump::new(pitch, body, scuff, seed).collect()
}

pub(crate) fn noise_samples(shape: NoiseShape, gain: f32) -> Vec<f32> {
    NoiseBurst::new(shape, gain).collect()
}

pub(crate) fn buzz_samples(freq: f32, length: f32, gain: f32) -> Vec<f32> {
    Buzz::new(freq, length, gain).collect()
}

pub(crate) fn motor_samples(base: f32, count: usize) -> Vec<f32> {
    Motor::new(base).take(count).collect()
}

pub(crate) fn static_samples(count: usize) -> Vec<f32> {
    Static::new().take(count).collect()
}

pub(crate) fn swarm_samples(count: usize) -> Vec<f32> {
    Swarm::new().take(count).collect()
}

pub(crate) fn hiss_samples(count: usize) -> Vec<f32> {
    Hiss::new().take(count).collect()
}

#[cfg(test)]
mod sound_tests {
    use super::*;

    #[test]
    fn thump_is_muffled() {
        let samples: Vec<f32> = Thump::new(60.0, 1.0, 1.0, 7).collect();
        let peak = samples.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        let edge = samples
            .windows(2)
            .fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(peak > 0.1, "{peak}");
        assert!(edge / peak < 0.012, "{}", edge / peak);
    }

    #[test]
    fn glide_lands_on_its_note_without_clicks() {
        let samples: Vec<f32> = Glide::new(200.0, 800.0, 0.2, 1.0)
            .snap(4.0)
            .samples()
            .collect();
        let crossings = |part: &[f32]| {
            part.windows(2)
                .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
                .count() as f32
                / (part.len() as f32 / RATE as f32)
        };
        let half = samples.len() / 2;
        assert!(crossings(&samples[..half / 8]) < 500.0);
        assert!((crossings(&samples[half..]) - 790.0).abs() < 30.0);
        assert!(samples[0].abs() < 0.001 && samples[samples.len() - 1].abs() < 0.001);
    }

    #[test]
    fn patches_vary_their_pitch_and_repeat_sooner() {
        let mut sounds = Sounds::default();
        let patch = Patch::new([Glide::default()]).vary(0.1);
        sounds.declare_patch(EngineSound::Pick, patch);
        let name = EngineSound::Pick.name();
        let a = sounds.varied(name).unwrap().glides[0].from;
        let b = sounds.varied(name).unwrap().glides[0].from;
        assert!(a != b && (a - 300.0).abs() <= 30.1 && (b - 300.0).abs() <= 30.1);
        assert!(sounds.ready(name, 1.0));
        assert!(!sounds.ready(name, 1.03));
        assert!(sounds.ready(name, 1.07));
    }

    #[test]
    fn noise_burst_is_bounded_and_ends() {
        let shape = NoiseShape {
            length: 0.1,
            attack: 0.01,
            smooth: 0.3,
            sweep: 0.2,
        };
        let samples: Vec<f32> = NoiseBurst::new(shape, 1.0).collect();
        assert_eq!(samples.len(), (0.1 * RATE as f32) as usize);
        assert!(samples.iter().all(|x| x.abs() <= 2.0));
        assert!(samples.iter().any(|x| x.abs() > 0.01));
    }

    #[test]
    fn panning_moves_energy_between_ears() {
        let (l, r) = pan_gains(-1.0);
        assert!(l > 0.99 && r < 0.01);
        let (l, r) = pan_gains(1.0);
        assert!(r > 0.99 && l < 0.01);
        let (l, r) = pan_gains(0.0);
        assert!((l - r).abs() < 1e-5);
        let pan = Arc::new(AtomicU32::new(1f32.to_bits()));
        let out: Vec<f32> = Panned::new(Plop::new(500.0, 1.0), pan).collect();
        let left: f32 = out.iter().step_by(2).map(|x| x.abs()).sum();
        let right: f32 = out.iter().skip(1).step_by(2).map(|x| x.abs()).sum();
        assert!(right > left * 10.0);
    }

    #[test]
    fn drone_through_a_sink_is_audible() {
        let (sink, mut out) = Sink::new_idle();
        let pan = Arc::new(AtomicU32::new(0f32.to_bits()));
        sink.append(Panned::new(Motor::new(118.0), pan.clone()));
        let drone = Drone {
            sink: Some(sink),
            pan,
        };
        drone.set(1.0, 1.0);
        drone.pan(0.5);
        let loud: f32 = (0..20_000)
            .filter_map(|_| out.next())
            .map(|x| x.abs())
            .sum();
        assert!(loud > 100.0, "{loud}");
        let (sink, mut out) = Sink::new_idle();
        let pan = Arc::new(AtomicU32::new(0f32.to_bits()));
        sink.append(Panned::new(Swarm::new(), pan.clone()));
        let drone = Drone {
            sink: Some(sink),
            pan,
        };
        drone.set(1.0, 1.0);
        let loud: f32 = (0..20_000)
            .filter_map(|_| out.next())
            .map(|x| x.abs())
            .sum();
        assert!(loud > 100.0, "{loud}");
    }

    #[test]
    fn swarm_is_endless_and_bounded() {
        let samples: Vec<f32> = Swarm::new().take(RATE as usize).collect();
        assert!(samples.iter().all(|x| x.abs() <= 1.0));
        assert!(samples.iter().any(|x| x.abs() > 0.05));
    }

    #[test]
    fn plop_rises_and_ends() {
        let samples: Vec<f32> = Plop::new(500.0, 1.0).collect();
        assert_eq!(samples.len(), (PLOP_LENGTH * RATE as f32).ceil() as usize);
        assert!(samples.iter().all(|x| x.abs() <= 1.0));
    }

    #[test]
    fn motor_is_endless_and_bounded() {
        let samples: Vec<f32> = Motor::new(118.0).take(RATE as usize).collect();
        assert_eq!(samples.len(), RATE as usize);
        assert!(samples.iter().all(|x| x.abs() <= 2.0));
    }

    #[test]
    fn buzz_is_bounded_and_ends() {
        let samples: Vec<f32> = Buzz::new(220.0, 0.2, 1.0).collect();
        assert_eq!(samples.len(), (0.2 * RATE as f32) as usize);
        assert!(samples.iter().all(|x| x.abs() <= 1.0));
    }

    #[derive(Sound, Clone, Copy)]
    enum Test {
        AudioTestPing,
    }

    #[test]
    fn declared_sounds_are_found_by_name() {
        let mut sounds = Sounds::default();
        sounds.declare(Test::AudioTestPing, &[(440.0, 0.5)]);
        assert_eq!(sounds.tones("audio_test_ping"), &[(440.0, 0.5)]);
        assert!(sounds.tones("nope").is_empty());
    }

    #[test]
    fn rapid_repeats_of_a_sound_are_merged() {
        let mut sounds = Sounds::default();
        assert!(sounds.ready("hit", 1.0));
        assert!(!sounds.ready("hit", 1.05));
        assert!(sounds.ready("other", 1.05));
        assert!(sounds.ready("hit", 1.2));
    }

    #[test]
    fn playing_queues_the_sound() {
        Test::AudioTestPing.play();
        assert!(take_queued_sounds().iter().any(|s| s == "audio_test_ping"));
    }
}

#[cfg(test)]
mod vowel_tests {
    use super::*;

    fn sound(vowel: Vowel) -> VowelSound {
        VowelSound {
            freq: 170.0,
            vowel,
            blend: vowel,
            tract: 1.0,
            brightness: 0.0,
            gain: 1.0,
            whisper: false,
            roughness: 1.0,
            hold: 1.0,
        }
    }

    fn loudest(samples: &[f32]) -> f32 {
        samples.iter().fold(0.0, |m, s| m.max(s.abs()))
    }

    #[test]
    fn a_vowel_swells_holds_and_lets_go() {
        let samples: Vec<f32> = VowelTone::new(sound(Vowel::A), 1.0).collect();
        assert_eq!(samples.len(), (VOWEL_LENGTH * RATE as f32) as usize);
        let tenth = samples.len() / 10;
        let peak = loudest(&samples);
        assert!(peak <= 1.0);
        assert!(loudest(&samples[..tenth / 4]) < peak * 0.2);
        assert!(loudest(&samples[4 * tenth..6 * tenth]) > peak * 0.7);
        assert!(samples.last().unwrap().abs() < 0.001);
    }

    #[test]
    fn every_vowel_has_its_own_spectrum() {
        let all = [Vowel::A, Vowel::E, Vowel::I, Vowel::O, Vowel::U, Vowel::Uh];
        for (n, first) in all.iter().enumerate() {
            for second in &all[n + 1..] {
                let a = VowelTone::new(sound(*first), 1.0).weights;
                let b = VowelTone::new(sound(*second), 1.0).weights;
                assert!(a.iter().zip(b).any(|(x, y)| (x - y).abs() > 0.005));
            }
        }
    }

    #[test]
    fn a_vowel_carries_its_weight_low_like_a_voice() {
        for vowel in [Vowel::A, Vowel::E, Vowel::I, Vowel::O, Vowel::U, Vowel::Uh] {
            let w = VowelTone::new(sound(vowel), 1.0).weights;
            let low: f32 = w[..6].iter().sum();
            assert!(low > 0.7, "{vowel:?} {low}");
        }
    }

    #[test]
    fn a_smaller_tract_moves_the_curve_up() {
        let small = VowelSound {
            tract: 1.3,
            ..sound(Vowel::U)
        };
        let high = |t: VowelTone| t.weights[10];
        assert_eq!(high(VowelTone::new(sound(Vowel::U), 1.0)), 0.0);
        assert!(high(VowelTone::new(small, 1.0)) > 0.0);
    }

    #[test]
    fn brightness_favors_high_partials() {
        let bright = VowelSound {
            brightness: 0.6,
            ..sound(Vowel::A)
        };
        let plain = VowelTone::new(sound(Vowel::A), 1.0).weights;
        let lifted = VowelTone::new(bright, 1.0).weights;
        assert!(lifted[10] > plain[10]);
        assert!(lifted[0] < plain[0]);
    }

    #[test]
    fn the_same_vowel_never_comes_out_identical() {
        let a: Vec<f32> = VowelTone::new(sound(Vowel::A), 1.0).collect();
        let b: Vec<f32> = VowelTone::new(sound(Vowel::A), 1.0).collect();
        assert_ne!(a, b);
    }

    #[test]
    fn a_voiced_vowel_carries_no_noise() {
        let tone: Vec<f32> = VowelTone::new(sound(Vowel::A), 1.0).collect();
        let edge = tone
            .windows(2)
            .map(|p| (p[1] - p[0]).abs())
            .fold(0.0f32, f32::max);
        let peak = tone.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(edge < peak * 0.5, "{edge} {peak}");
    }

    #[test]
    fn motor_hum_has_no_saw_edge() {
        let samples: Vec<f32> = Motor::new(118.0).take(RATE as usize / 2).collect();
        let edge = samples
            .windows(2)
            .map(|p| (p[1] - p[0]).abs())
            .fold(0.0f32, f32::max);
        assert!(edge < 0.12, "{edge}");
    }

    #[test]
    fn no_roughness_is_a_clean_tone() {
        let clean = VowelSound {
            roughness: 0.0,
            ..sound(Vowel::A)
        };
        let a: Vec<f32> = VowelTone::new(clean, 1.0).collect();
        let b: Vec<f32> = VowelTone::new(clean, 1.0).collect();
        assert_eq!(a, b);
    }

    #[test]
    fn a_blend_ends_on_the_second_vowel() {
        let glide = VowelSound {
            blend: Vowel::I,
            ..sound(Vowel::O)
        };
        let tone = VowelTone::new(glide, 1.0);
        assert_eq!(tone.weights, VowelTone::new(sound(Vowel::O), 1.0).weights);
        assert_eq!(tone.blended, VowelTone::new(sound(Vowel::I), 1.0).weights);
    }

    #[test]
    fn hold_stretches_the_vowel() {
        let long = VowelSound {
            hold: 2.0,
            ..sound(Vowel::U)
        };
        let short = VowelTone::new(sound(Vowel::U), 1.0).count();
        assert!(VowelTone::new(long, 1.0).count() > short * 3 / 2);
    }

    #[test]
    fn a_whisper_is_air_at_a_lower_level_than_the_voice() {
        let whisper = VowelSound {
            whisper: true,
            ..sound(Vowel::A)
        };
        let rms = |t: VowelTone| {
            let samples: Vec<f32> = t.collect();
            (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
        };
        let air = rms(VowelTone::new(whisper, 1.0));
        let voice = rms(VowelTone::new(sound(Vowel::A), 1.0));
        assert!(air > voice * 0.2 && air < voice);
    }

    #[test]
    fn the_envelope_is_read_in_hertz() {
        assert!(Vowel::I.loudness_at(2607.0) > Vowel::U.loudness_at(2607.0));
        assert_eq!(Vowel::U.loudness_at(2000.0), 0.0);
        assert_eq!(Vowel::A.loudness_at(100.0), 1.0);
    }
}

#[cfg(test)]
mod music_tests {
    use super::*;

    const CHORDS: &[[i32; 4]] = &[
        [0, 4, 7, 11],
        [5, 9, 12, 16],
        [-3, 0, 4, 7],
        [7, 11, 14, 17],
    ];
    const SCALE: &[i32] = &[0, 2, 4, 7, 9];

    fn style(seed: u32) -> MusicStyle {
        MusicStyle {
            root_hz: 110.0,
            bpm: 120.0,
            beats_per_chord: 4,
            progression: CHORDS,
            scale: SCALE,
            pad_detune_cents: 7.0,
            arp_rest: 0.2,
            bell_chance: 0.3,
            seed,
        }
    }

    fn source(seed: u32, gain: f32, layers: [f32; MUSIC_LAYERS]) -> MusicSource {
        source_at(seed, gain, layers, &Levels::default())
    }

    fn source_at(
        seed: u32,
        gain: f32,
        layers: [f32; MUSIC_LAYERS],
        levels: &Levels,
    ) -> MusicSource {
        let controls = Arc::new(MusicControls::new());
        controls.gain.store(gain.to_bits(), Ordering::Relaxed);
        for (slot, level) in controls.layers.iter().zip(layers) {
            slot.store(level.to_bits(), Ordering::Relaxed);
        }
        MusicSource::new(style(seed), controls, levels.slot(Bus::Music).clone())
    }

    #[test]
    fn the_bgm_volume_scales_the_music() {
        let full: Vec<f32> = source(13, 0.8, [1.0; MUSIC_LAYERS])
            .take(RATE as usize * 2)
            .collect();
        let half = Levels::new(Volume {
            sfx: 1.0,
            bgm: 0.5,
            ..Volume::default()
        });
        let quiet: Vec<f32> = source_at(13, 0.8, [1.0; MUSIC_LAYERS], &half)
            .take(RATE as usize * 2)
            .collect();
        for (f, q) in full.iter().zip(&quiet) {
            assert!((f * 0.5 - q).abs() < 1e-5, "{f} {q}");
        }
    }

    #[test]
    fn a_bgm_change_reaches_playing_music() {
        let levels = Levels::default();
        let (sink, mut out) = Sink::new_idle();
        let music = music_on(Some(sink), style(4), levels.slot(Bus::Music).clone()).unwrap();
        music.set_gain(1.0);
        music.set_layers([1.0; MUSIC_LAYERS]);
        let loud: f32 = (0..40_000).filter_map(|_| out.next()).map(f32::abs).sum();
        assert!(loud > 50.0, "{loud}");
        assert!(levels.sync(
            Volume {
                sfx: 1.0,
                bgm: 0.0,
                ..Volume::default()
            },
            true
        ));
        let _: Vec<f32> = (0..40_000).filter_map(|_| out.next()).collect();
        let muted: f32 = (0..20_000).filter_map(|_| out.next()).map(f32::abs).sum();
        assert!(muted < 1e-3, "{muted}");
    }

    fn peak(samples: &[f32]) -> f32 {
        samples.iter().fold(0.0, |m, s| m.max(s.abs()))
    }

    #[test]
    fn music_is_finite_bounded_and_audible() {
        let samples: Vec<f32> = source(7, 1.0, [1.0; MUSIC_LAYERS])
            .take(RATE as usize * 20)
            .collect();
        assert!(samples.iter().all(|s| s.is_finite()));
        let loudest = peak(&samples);
        assert!(loudest < 0.9, "{loudest}");
        assert!(loudest > 0.05, "{loudest}");
    }

    #[test]
    fn every_layer_sounds_alone() {
        for layer in 0..MUSIC_LAYERS {
            let mut layers = [0.0; MUSIC_LAYERS];
            layers[layer] = 1.0;
            let samples: Vec<f32> = source(3, 1.0, layers).take(RATE as usize * 8).collect();
            assert!(peak(&samples) > 0.01, "layer {layer}");
        }
    }

    #[test]
    fn muted_layers_fade_to_silence() {
        let mut music = source(5, 1.0, [1.0; MUSIC_LAYERS]);
        let _: Vec<f32> = music.by_ref().take(RATE as usize * 3).collect();
        for slot in &music.controls.layers {
            slot.store(0f32.to_bits(), Ordering::Relaxed);
        }
        let _: Vec<f32> = music.by_ref().take(RATE as usize).collect();
        let tail: Vec<f32> = music.take(RATE as usize).collect();
        assert!(peak(&tail) < 1e-4, "{}", peak(&tail));
    }

    #[test]
    fn gain_changes_glide_without_clicks() {
        let mut music = source(9, 0.0, [1.0; MUSIC_LAYERS]);
        let _: Vec<f32> = music.by_ref().take(RATE as usize).collect();
        music.controls.gain.store(1f32.to_bits(), Ordering::Relaxed);
        let first: Vec<f32> = music.by_ref().take(64).collect();
        assert!(peak(&first) < 0.05, "{}", peak(&first));
    }

    #[test]
    fn the_same_seed_plays_the_same_music() {
        let a: Vec<f32> = source(11, 1.0, [1.0; MUSIC_LAYERS])
            .take(RATE as usize * 4)
            .collect();
        let b: Vec<f32> = source(11, 1.0, [1.0; MUSIC_LAYERS])
            .take(RATE as usize * 4)
            .collect();
        let c: Vec<f32> = source(12, 1.0, [1.0; MUSIC_LAYERS])
            .take(RATE as usize * 4)
            .collect();
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn a_broken_style_makes_no_music() {
        let (sink, _) = Sink::new_idle();
        let empty = MusicStyle {
            progression: &[],
            ..style(1)
        };
        assert!(
            music_on(
                Some(sink),
                empty,
                Levels::default().slot(Bus::Music).clone()
            )
            .is_none()
        );
    }

    #[test]
    fn the_handle_drives_the_sink() {
        let (sink, mut out) = Sink::new_idle();
        let music = music_on(
            Some(sink),
            style(2),
            Levels::default().slot(Bus::Music).clone(),
        )
        .unwrap();
        let quiet: f32 = (0..20_000).filter_map(|_| out.next()).map(f32::abs).sum();
        assert!(quiet < 1e-3, "{quiet}");
        music.set_gain(2.0);
        music.set_layers([1.0, 1.0, 0.5, -1.0]);
        assert_eq!(music.gain(), 1.0);
        assert_eq!(music.layers(), [1.0, 1.0, 0.5, 0.0]);
        let loud: f32 = (0..40_000).filter_map(|_| out.next()).map(f32::abs).sum();
        assert!(loud > 50.0, "{loud}");
    }
}

#[cfg(test)]
mod volume_tests {
    use super::*;

    struct Constant(f32);

    impl Iterator for Constant {
        type Item = f32;

        fn next(&mut self) -> Option<f32> {
            Some(self.0)
        }
    }

    impl Source for Constant {
        fn current_frame_len(&self) -> Option<usize> {
            None
        }

        fn channels(&self) -> u16 {
            1
        }

        fn sample_rate(&self) -> u32 {
            RATE
        }

        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }

    #[test]
    fn levels_start_at_the_volume_and_store_only_changes() {
        let levels = Levels::new(Volume {
            sfx: 0.5,
            bgm: 0.25,
            ..Volume::default()
        });
        assert_eq!((levels.sfx(), levels.bgm()), (0.5, 0.25));
        assert!(!levels.sync(
            Volume {
                sfx: 0.5,
                bgm: 0.25,
                ..Volume::default()
            },
            true
        ));
        assert!(levels.sync(
            Volume {
                sfx: 0.5,
                bgm: 0.75,
                ..Volume::default()
            },
            true
        ));
        assert_eq!(levels.bgm(), 0.75);
        assert!(!levels.sync(
            Volume {
                sfx: 0.5,
                bgm: 0.75,
                ..Volume::default()
            },
            true
        ));
    }

    #[test]
    fn effective_gain_is_sound_times_call_times_volume() {
        let levels = Levels::new(Volume {
            sfx: 0.5,
            bgm: 0.25,
            ..Volume::default()
        });
        let (sound, call) = (0.4, 0.6);
        assert!((levels.gain(Bus::Effects, sound * call) - sound * call * 0.5).abs() < 1e-6);
        assert!((levels.gain(Bus::Music, sound * call) - sound * call * 0.25).abs() < 1e-6);
        let one_shot: Vec<f32> =
            NoiseBurst::new(sample_shape(), levels.gain(Bus::Effects, sound * call)).collect();
        let full: Vec<f32> = NoiseBurst::new(sample_shape(), sound * call).collect();
        for (o, f) in one_shot.iter().zip(&full) {
            assert!((o - f * 0.5).abs() < 1e-6, "{o} {f}");
        }
    }

    fn sample_shape() -> NoiseShape {
        NoiseShape {
            length: 0.1,
            attack: 0.01,
            smooth: 0.4,
            sweep: 0.0,
        }
    }

    #[test]
    fn a_looping_source_follows_the_shared_sfx_level() {
        let levels = Levels::new(Volume {
            sfx: 0.5,
            bgm: 1.0,
            ..Volume::default()
        });
        let mut leveled = Leveled::new(Constant(0.8), levels.slot(Bus::Effects).clone());
        assert!((leveled.next().unwrap() - 0.4).abs() < 1e-6);
        let copy = levels.clone();
        assert!(copy.sync(
            Volume {
                sfx: 0.25,
                bgm: 1.0,
                ..Volume::default()
            },
            true
        ));
        let first = leveled.next().unwrap();
        assert!(first > 0.39, "{first}");
        let settled = leveled.nth(RATE as usize).unwrap();
        assert!((settled - 0.2).abs() < 1e-4, "{settled}");
    }

    #[test]
    fn a_volume_change_reaches_a_playing_sink() {
        let levels = Levels::default();
        let (sink, mut out) = Sink::new_idle();
        sink.append(Leveled::new(
            Constant(0.5),
            levels.slot(Bus::Effects).clone(),
        ));
        let loud = out.next().unwrap();
        assert!((loud - 0.5).abs() < 1e-6, "{loud}");
        assert!(levels.sync(
            Volume {
                sfx: 0.0,
                bgm: 1.0,
                ..Volume::default()
            },
            true
        ));
        let quiet = out.nth(RATE as usize).unwrap();
        assert!(quiet.abs() < 1e-4, "{quiet}");
    }
}

#[cfg(test)]
mod silent_tests {
    use super::*;

    fn style() -> MusicStyle {
        MusicStyle {
            root_hz: 110.0,
            bpm: 120.0,
            beats_per_chord: 4,
            progression: &[[0, 4, 7, 11]],
            scale: &[0, 2, 4, 7, 9],
            pad_detune_cents: 7.0,
            arp_rest: 0.2,
            bell_chance: 0.3,
            seed: 1,
        }
    }

    #[test]
    fn silent_audio_accepts_every_call() {
        let audio = Audio::silent();
        assert!(audio.is_silent());
        let shape = NoiseShape {
            length: 0.2,
            attack: 0.1,
            smooth: 0.5,
            sweep: 0.0,
        };
        audio.blip(440.0, 0.5);
        audio.vowel(
            VowelSound {
                freq: 170.0,
                vowel: Vowel::A,
                blend: Vowel::E,
                tract: 1.0,
                brightness: 0.0,
                gain: 1.0,
                whisper: false,
                roughness: 1.0,
                hold: 1.0,
            },
            0.5,
        );
        audio.noise(shape, 0.5);
        audio.buzz(120.0, 0.2, 0.5);
        audio.plop(1.0, 0.5);
        audio.plop_at(1.0, 0.5, -0.5);
        audio.thump(1.0, 0.5, 0.5, 0.5, 7);
        audio.tone(440.0, 0.5, Duration::from_millis(10));
        audio.music_tone(440.0, 0.5, Duration::ZERO);
        for voice in [
            audio.noise_voice(shape, 0.5),
            audio.buzz_voice(120.0, 0.2, 0.5),
        ] {
            voice.fade(0.3);
            assert!(voice.finished());
        }
        for drone in [
            audio.swarm(),
            audio.radio_static(),
            audio.hiss(),
            audio.drone(118.0),
        ] {
            drone.set(0.5, 1.2);
            drone.pan(0.4);
        }
        let music = audio.music(style()).unwrap();
        music.set_gain(0.5);
        music.set_layers([1.0; MUSIC_LAYERS]);
        assert_eq!(music.gain(), 0.5);
        assert_eq!(music.layers(), [1.0; MUSIC_LAYERS]);
    }

    #[test]
    fn a_world_without_audio_answers_a_silent_one() {
        let world = World::new();
        assert!(world.audio().is_silent());
        world.audio().blip(440.0, 0.5);
    }

    #[test]
    fn install_silent_keeps_levels_in_sync_and_install_keeps_it() {
        let mut world = World::new();
        world.insert_resource(Volume {
            sfx: 0.5,
            bgm: 0.25,
            ..Volume::default()
        });
        Audio::install_silent(&mut world);
        Audio::install(&mut world);
        let audio = world.audio();
        assert!(audio.is_silent());
        assert_eq!((audio.levels().sfx(), audio.levels().bgm()), (0.5, 0.25));
        world.insert_resource(Volume {
            sfx: 0.0,
            bgm: 1.0,
            ..Volume::default()
        });
        sync_volume(&mut world);
        assert_eq!(world.audio().levels().sfx(), 0.0);
        queue_sound("missing");
        world.insert_resource(Sounds::default());
        drain_sounds(&mut world).unwrap();
    }

    #[test]
    fn final_gain_is_master_times_category() {
        let volume = Volume {
            master: 0.5,
            sfx: 0.8,
            bgm: 0.4,
            ui: 0.2,
            voice: 1.0,
            mute_background: false,
        };
        let levels = Levels::new(volume);
        assert!((levels.level(Bus::Effects) - 0.4).abs() < 1e-6);
        assert!((levels.level(Bus::Music) - 0.2).abs() < 1e-6);
        assert!((levels.level(Bus::Ui) - 0.1).abs() < 1e-6);
        assert!((levels.level(Bus::Voice) - 0.5).abs() < 1e-6);
        assert!(!levels.sync(volume, false));
    }

    #[test]
    fn muting_in_background_silences_every_bus_until_focus_returns() {
        let volume = Volume {
            mute_background: true,
            ..Volume::default()
        };
        let levels = Levels::new(volume);
        assert!(levels.sync(volume, false));
        assert!(Bus::ALL.iter().all(|&bus| levels.level(bus) == 0.0));
        assert!(levels.sync(volume, true));
        assert!(Bus::ALL.iter().all(|&bus| levels.level(bus) == 1.0));
    }

    #[test]
    fn on_bus_scopes_the_category_and_restores_it() {
        let audio = Audio::silent();
        assert_eq!(audio.bus(), Bus::Effects);
        let inner = audio.on_bus(Bus::Ui, || audio.on_bus(Bus::Voice, || audio.bus()));
        assert_eq!(inner, Bus::Voice);
        assert_eq!(audio.bus(), Bus::Effects);
    }
}
