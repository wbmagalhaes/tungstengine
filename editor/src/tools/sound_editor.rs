use std::collections::BTreeMap;

use tungstengine::audio::{Audio, Drone, SAMPLE_RATE, Volume};
use tungstengine::ecs::prelude::*;
use tungstengine::rng::Rng;
use tungstengine::sfx::{Param, Sfx, SfxBank, SfxEntry, Spatial};
use tungstengine::ui::{DirTree, DirTreeState, Rect, Slider, Tabs, UI, Waveform, Widget, button};

const PAD: f32 = 20.0;
const LIST_W: f32 = 250.0;
const TAB_H: f32 = 32.0;
const ROW: f32 = 26.0;
const GAP: f32 = 6.0;
const SLIDER: f32 = 30.0;
const HALF_GAP: f32 = 12.0;
const WAVE_H: f32 = 110.0;
const WAVE_SCALE: f32 = 1.2;
const MAX_DISTANCE: f32 = 30.0;

struct Wave {
    sound: Sfx,
    spin: f32,
    samples: Vec<f32>,
}

#[derive(Resource)]
pub struct SoundEditor {
    title: String,
    groups: Vec<String>,
    group: usize,
    picked: Option<String>,
    edits: BTreeMap<String, SfxEntry>,
    variant: usize,
    rolled: Option<Sfx>,
    rng: Rng,
    distance: f32,
    side: f32,
    spin: f32,
    looping: Option<(String, Drone)>,
    started: Option<(String, f32)>,
    wave: Option<Wave>,
    status: Option<(String, bool)>,
    tree: DirTreeState,
    body_h: f32,
}

impl SoundEditor {
    pub fn new(title: &str, groups: &[&str]) -> Self {
        SoundEditor {
            title: title.to_string(),
            groups: groups.iter().map(|g| g.to_string()).collect(),
            group: 0,
            picked: None,
            edits: BTreeMap::new(),
            variant: 0,
            rolled: None,
            rng: Rng::seeded(0x50_0D),
            distance: 1.0,
            side: 0.0,
            spin: 1.0,
            looping: None,
            started: None,
            wave: None,
            status: None,
            tree: DirTreeState::default(),
            body_h: 0.0,
        }
    }
}

pub fn stop(world: &mut World) {
    if let Ok(ed) = world.resource_mut::<SoundEditor>() {
        ed.looping = None;
        ed.started = None;
    }
}

fn groups(ed: &SoundEditor, bank: &SfxBank) -> Vec<String> {
    let mut out = ed.groups.clone();
    let mut extra: Vec<String> = bank
        .entries()
        .map(|(_, e)| e.group.clone())
        .filter(|g| !out.contains(g))
        .collect();
    extra.sort();
    extra.dedup();
    out.extend(extra);
    out
}

fn placement(world: &World, ed: &SoundEditor, entry: &SfxEntry) -> (f32, f32) {
    let sfx = world.resource::<Volume>().map_or(1.0, |v| v.sfx);
    match entry.spatial {
        Some(s) => (sfx * s.falloff(ed.distance), s.pan(ed.side)),
        None => (sfx, 0.0),
    }
}

fn current(world: &World, name: &str) -> Option<SfxEntry> {
    let ed = world.resource::<SoundEditor>().ok()?;
    if let Some(e) = ed.edits.get(name) {
        return Some(e.clone());
    }
    world.resource::<SfxBank>().ok()?.entry(name).cloned()
}

fn audible(ed: &SoundEditor, entry: &SfxEntry) -> Sfx {
    ed.rolled.unwrap_or_else(|| entry.variant(ed.variant))
}

fn play(world: &mut World, ui: &UI, name: &str) {
    let Some(entry) = current(world, name) else {
        return;
    };
    let Ok(ed) = world.resource::<SoundEditor>() else {
        return;
    };
    let playing_this = ed.looping.as_ref().is_some_and(|(n, _)| n == name);
    let (k, pan) = placement(world, ed, &entry);
    let sound = audible(ed, &entry);
    let drone = if playing_this {
        None
    } else {
        world
            .resource::<Audio>()
            .ok()
            .and_then(|a| sound.play(a, k, pan))
    };
    if let Ok(ed) = world.resource_mut::<SoundEditor>() {
        if playing_this {
            ed.looping = None;
            ed.started = None;
        } else {
            if let Some(d) = drone {
                ed.looping = Some((name.to_string(), d));
            }
            ed.started = Some((name.to_string(), ui.time()));
        }
    }
}

fn update_loop(world: &World) {
    let Ok(ed) = world.resource::<SoundEditor>() else {
        return;
    };
    let Some((name, drone)) = &ed.looping else {
        return;
    };
    let Some(entry) = current(world, name) else {
        return;
    };
    let (k, pan) = placement(world, ed, &entry);
    audible(ed, &entry).sustain(drone, ed.spin, k, pan);
}

fn slider(ui: &mut UI, value: &mut f32, r: Rect, id: &str, label: &str, min: f32, max: f32) {
    let shown = format!("{:.3}", *value);
    Slider::new(value, r, id)
        .range(min, max)
        .label(label)
        .readout(&shown)
        .render(ui);
}

fn sliders(ui: &mut UI, params: Vec<Param<'_>>, x: f32, y: &mut f32, w: f32, z: f32, prefix: &str) {
    let odd = params.len() % 2 == 1;
    let half = (w - HALF_GAP) * 0.5;
    for (i, param) in params.into_iter().enumerate() {
        let col = (i % 2) as f32;
        let r = Rect::new(x + col * (half + HALF_GAP), *y, half, SLIDER).with_z(z + 0.01);
        let id = format!("sfx-{prefix}-{}", param.name);
        slider(ui, param.value, r, &id, param.name, param.min, param.max);
        if i % 2 == 1 {
            *y += SLIDER + GAP;
        }
    }
    if odd {
        *y += SLIDER + GAP;
    }
}

pub fn draw(world: &mut World, ui: &mut UI, card: Rect) {
    if world.resource::<SoundEditor>().is_err() {
        world.insert_resource(SoundEditor::new("Sounds", &[]));
    }
    update_loop(world);
    let width = card.w;
    let z = card.z;
    ui.block_pointer(card);
    let th = ui.theme;
    let (title, note, ok, warn) = (th.label, th.disabled_fg, th.value, th.danger);
    ui.fill(card, th.panel_bg);

    let Ok(ed) = world.resource::<SoundEditor>() else {
        return;
    };
    ui.label(card.x + PAD, card.y + PAD, &ed.title, title, 24.0, z + 0.01);
    let Ok(bank) = world.resource::<SfxBank>() else {
        ui.label(
            card.x + PAD,
            card.y + 70.0,
            "no sound bank",
            note,
            14.0,
            z + 0.01,
        );
        return;
    };
    let all_groups = groups(ed, bank);
    if all_groups.is_empty() {
        ui.label(
            card.x + PAD,
            card.y + 70.0,
            "no sounds in assets",
            note,
            14.0,
            z + 0.01,
        );
        return;
    }
    let mut group = ed.group.min(all_groups.len() - 1);
    let mut picked = ed.picked.clone();
    let mut variant = ed.variant;
    let mut rolled = ed.rolled;
    let mut distance = ed.distance;
    let mut side = ed.side;
    let mut spin = ed.spin;
    let mut status = ed.status.clone();
    let looping = ed.looping.as_ref().map(|(n, _)| n.clone());

    let (tree_state, body_h) = (ed.tree.clone(), ed.body_h);
    let tabs_y = card.y + PAD + 40.0;
    let labels: Vec<&str> = all_groups.iter().map(String::as_str).collect();
    let tabs_rect = Rect::new(card.x + PAD, tabs_y, width - PAD * 2.0, TAB_H).with_z(z + 0.01);
    let tab_w = ((width - PAD * 2.0) / labels.len() as f32).min(160.0);
    if let Some(g) = ui.add(
        Tabs::new(tabs_rect, &labels)
            .selected(group)
            .width(tab_w)
            .id("sfx-groups"),
    ) && g != group
    {
        group = g;
        picked = None;
    }

    let listed: Vec<(String, String, bool)> = bank
        .entries()
        .filter(|(_, e)| e.group == all_groups[group])
        .map(|(n, e)| {
            let label = if e.label.is_empty() { n } else { &e.label };
            let dirty = ed.edits.get(n).is_some_and(|x| x != e);
            (n.to_string(), label.to_string(), dirty)
        })
        .collect();
    if picked
        .as_ref()
        .is_none_or(|p| !listed.iter().any(|(n, _, _)| n == p))
    {
        picked = listed.first().map(|(n, _, _)| n.clone());
    }

    let top = tabs_y + TAB_H + 16.0;
    let list_view =
        Rect::new(card.x + PAD, top, LIST_W, card.y + card.h - top - PAD).with_z(z + 0.01);
    let root = std::path::PathBuf::from(bank.dir());
    let files: Vec<std::path::PathBuf> = listed.iter().map(|(n, _, _)| bank.path_for(n)).collect();
    let label_of = |p: &std::path::Path| {
        let i = files.iter().position(|f| f == p)?;
        let (name, label, dirty) = &listed[i];
        let mark = if *dirty { " *" } else { "" };
        let playing = if looping.as_deref() == Some(name) { " (loop)" } else { "" };
        Some(format!("{label}{mark}{playing}"))
    };
    let current = picked.as_ref().map(|n| bank.path_for(n));
    let mut tree = tree_state;
    if let Some(path) = ui.add(
        DirTree::new(list_view, "sfx-list", &root, &files, &mut tree)
            .selected(current.as_deref())
            .label(&label_of),
    ) && let Some(i) = files.iter().position(|f| *f == path)
    {
        picked = Some(listed[i].0.clone());
    }

    let Some(name) = picked.clone() else {
        return;
    };
    let Some(saved) = bank.entry(&name).cloned() else {
        return;
    };
    let picked_changed = ed.picked.as_ref() != Some(&name);
    if picked_changed {
        variant = 0;
        rolled = None;
    }
    let mut entry = ed
        .edits
        .get(&name)
        .cloned()
        .unwrap_or_else(|| saved.clone());
    let errors = bank.errors().to_vec();
    let started = ed.started.clone();

    let x = card.x + PAD * 2.0 + LIST_W;
    let w = width - LIST_W - PAD * 3.0 - 10.0;
    let body_view = Rect::new(x, top, w + 10.0, card.y + card.h - top - PAD).with_z(z + 0.01);
    let body_off = ui.scroll_y("sfx-body", body_view, body_h);
    ui.push_clip(body_view);
    let mut y = top - body_off;
    let label = if entry.label.is_empty() {
        &name
    } else {
        &entry.label
    };
    ui.label(x, y, label, title, 18.0, z + 0.01);
    let tag = format!("{name}.toml  {}", entry.sound.kind());
    ui.label(
        x + w - ui.text_width(12.0, &tag),
        y + 4.0,
        &tag,
        note,
        12.0,
        z + 0.01,
    );
    y += 28.0;
    if let Some(text) = &entry.note {
        for line in ui.wrap_text(13.0, text, w) {
            ui.label(x, y, &line, note, 13.0, z + 0.01);
            y += 17.0;
        }
        y += 4.0;
    }

    let before = entry.clone();
    let count = entry.variant_count();
    variant = variant.min(count - 1);
    if !entry.variants.is_empty() {
        let bw = ((w - GAP * (count - 1) as f32) / count as f32).min(90.0);
        for i in 0..count {
            let r = Rect::new(x + i as f32 * (bw + GAP), y, bw, ROW).with_z(z + 0.01);
            let text = format!("{}", i + 1);
            if button(ui, r, &text, i != variant, &format!("sfx-variant-{i}")) {
                variant = i;
                rolled = None;
            }
        }
        y += ROW + GAP;
    }
    let mut shown = entry.variant(variant);
    sliders(ui, shown.params(), x, &mut y, w, z, "param");
    if shown != entry.variant(variant) {
        if entry.variants.is_empty() {
            entry.sound = shown;
        } else {
            let base = entry.sound;
            let mut overrides = entry.variants[variant].clone();
            for (k, v) in shown.values() {
                let mut probe = base;
                probe.set(k, v);
                if probe != base || overrides.contains_key(k) {
                    overrides.insert(k.to_string(), v);
                }
            }
            entry.variants[variant] = overrides;
        }
    }
    if matches!(entry.sound, Sfx::Motor(_)) {
        let r = Rect::new(x, y, w, SLIDER).with_z(z + 0.01);
        slider(
            ui,
            &mut spin,
            r,
            "sfx-spin",
            "spin (preview only)",
            0.0,
            1.0,
        );
        y += SLIDER + GAP;
    }

    ui.label(x, y + 4.0, "Variation", title, 14.0, z + 0.01);
    y += 22.0;
    sliders(ui, entry.variation.params(), x, &mut y, w, z, "var");

    let spatial_label = if entry.spatial.is_some() {
        "Spatial: on"
    } else {
        "Spatial: off"
    };
    if button(
        ui,
        Rect::new(x, y, 140.0, ROW).with_z(z + 0.01),
        spatial_label,
        true,
        "sfx-spatial",
    ) {
        entry.spatial = match entry.spatial {
            Some(_) => None,
            None => Some(Spatial::default()),
        };
    }
    y += ROW + GAP;
    if let Some(mut spatial) = entry.spatial {
        sliders(ui, spatial.params(), x, &mut y, w, z, "spatial");
        entry.spatial = Some(spatial);
        let half = (w - HALF_GAP) * 0.5;
        let label = format!("distance (range {:.1} m)", spatial.range);
        let r = Rect::new(x, y, half, SLIDER).with_z(z + 0.01);
        slider(
            ui,
            &mut distance,
            r,
            "sfx-distance",
            &label,
            0.0,
            MAX_DISTANCE,
        );
        let r = Rect::new(x + half + HALF_GAP, y, half, SLIDER).with_z(z + 0.01);
        slider(ui, &mut side, r, "sfx-side", "side", -1.0, 1.0);
        y += SLIDER + GAP;
    }
    y += 4.0;

    if entry != before {
        rolled = None;
    }
    let preview = rolled.unwrap_or_else(|| entry.variant(variant));
    let fresh = |wave: &Wave| wave.sound == preview && wave.spin == spin;
    let rebuild = ed.wave.as_ref().is_none_or(|wave| !fresh(wave));
    let wave_rect = Rect::new(x, y, w, WAVE_H).with_z(z + 0.01);
    let fresh_samples = rebuild.then(|| preview.samples(spin));
    let samples: &[f32] = fresh_samples
        .as_deref()
        .or(ed.wave.as_ref().map(|w| w.samples.as_slice()))
        .unwrap_or(&[]);
    let seconds = samples.len() as f32 / SAMPLE_RATE as f32;
    let head = started
        .as_ref()
        .filter(|(n, _)| *n == name)
        .map(|(_, t0)| (ui.time() - t0) / seconds.max(1e-3))
        .and_then(|t| {
            if preview.looping() {
                Some(t.fract())
            } else {
                (t <= 1.0).then_some(t)
            }
        });
    ui.add(Waveform::new(wave_rect, samples).head(head).scale(WAVE_SCALE));
    let caption = if rolled.is_some() {
        format!("{seconds:.2} s  random roll")
    } else {
        format!("{seconds:.2} s")
    };
    ui.label(x, y + WAVE_H + 4.0, &caption, note, 12.0, z + 0.01);
    y += WAVE_H + 24.0;

    let dirty = entry != saved;
    let looping_this = looping.as_deref() == Some(name.as_str());
    let bw = (w - GAP * 3.0) / 4.0;
    let button_at = |i: f32| Rect::new(x + i * (bw + GAP), y, bw, ROW + 6.0).with_z(z + 0.01);
    let play_label = if looping_this { "Stop" } else { "Play" };
    let pressed = button(ui, button_at(0.0), play_label, true, "sfx-play");
    let random = button(ui, button_at(1.0), "Play random", true, "sfx-random");
    let save = button(
        ui,
        button_at(2.0),
        if dirty { "Save *" } else { "Save" },
        dirty,
        "sfx-save",
    );
    let revert = button(ui, button_at(3.0), "Revert", dirty, "sfx-revert");
    y += ROW + 18.0;
    if let Some((text, ok_flag)) = &status {
        ui.label(x, y, text, if *ok_flag { ok } else { warn }, 13.0, z + 0.01);
        y += 20.0;
    }
    for e in errors.iter().take(4) {
        ui.label(x, y, e, warn, 12.0, z + 0.01);
        y += 16.0;
    }
    ui.pop_clip();
    let body_content = y - (top - body_off);

    let mut save_result = None;
    if save {
        save_result = world
            .resource_mut::<SfxBank>()
            .ok()
            .map(|b| b.save(&name, &entry));
    }
    if revert {
        entry = saved.clone();
        rolled = None;
        status = Some(("reverted".to_string(), true));
    }
    let saved_ok = matches!(save_result, Some(Ok(_)));
    match save_result {
        Some(Ok(path)) => status = Some((format!("saved to {}", path.display()), true)),
        Some(Err(e)) => status = Some((format!("save failed: {e}"), false)),
        None => {}
    }

    let base_changed =
        |a: &Sfx, b: &Sfx| matches!((a, b), (Sfx::Motor(a), Sfx::Motor(b)) if a.base != b.base);
    let rebuilt = looping_this && base_changed(&before.variant(variant), &entry.variant(variant));
    if let Ok(ed) = world.resource_mut::<SoundEditor>() {
        if random {
            let count = entry.variant_count();
            let pick = (ed.rng.unit() * count as f32) as usize % count;
            let index = (ed.rng.unit() * 10.0).floor();
            let rng = &mut ed.rng;
            variant = pick;
            rolled = Some(entry.pick(pick, index, &mut || rng.unit()));
        }
        if picked_changed || rebuilt || random {
            ed.looping = None;
            ed.started = None;
        }
        ed.group = group;
        ed.picked = picked;
        ed.variant = variant;
        ed.rolled = rolled;
        ed.distance = distance;
        ed.side = side;
        ed.spin = spin;
        ed.status = status;
        ed.tree = tree;
        ed.body_h = body_content;
        if entry == saved || saved_ok {
            ed.edits.remove(&name);
        } else {
            ed.edits.insert(name.clone(), entry.clone());
        }
        if let Some(samples) = fresh_samples {
            ed.wave = Some(Wave {
                sound: preview,
                spin,
                samples,
            });
        }
    }
    if pressed || rebuilt || random {
        play(world, ui, &name);
    }
}
