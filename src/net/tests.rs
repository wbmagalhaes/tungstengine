use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Debug;

use glam::{DVec2, DVec3, IVec2, IVec3, Quat, UVec2, Vec2, Vec3, Vec4};

use super::{BitReader, BitWriter, EntityIds, Multiplayer, NetError, NetId, NetValue};
use crate::color::Color;
use crate::ecs::{Component, Entity, Transform, World};
use crate::num::BigNumber;

fn encode(value: &impl NetValue, ids: &EntityIds) -> Vec<u8> {
    let mut w = BitWriter::new(ids);
    value.write(&mut w);
    w.finish()
}

fn decode<T: NetValue>(bytes: &[u8]) -> Result<T, NetError> {
    T::read(&mut BitReader::new(bytes, &EntityIds::default()))
}

#[track_caller]
fn round_trip<T: NetValue + PartialEq + Debug>(value: T) {
    let ids = EntityIds::default();
    let mut w = BitWriter::new(&ids);
    w.bit(true);
    value.write(&mut w);
    let written = w.len_bits();
    let bytes = w.finish();
    let mut r = BitReader::new(&bytes, &ids);
    assert_eq!(r.bit(), Ok(true));
    assert_eq!(T::read(&mut r).as_ref(), Ok(&value));
    assert_eq!(bytes.len() * 8 - r.remaining_bits(), written);
}

#[derive(Component, Multiplayer, Debug, PartialEq)]
struct Player {
    #[net(smooth)]
    pos: Vec2,
    hp: i32,
    #[net(skip)]
    blink: f32,
    #[net(smooth)]
    aim: f32,
    mood: Mood,
}

#[derive(Multiplayer, Debug, PartialEq)]
enum Mood {
    Calm,
    Angry { at: Option<String>, level: u8 },
    Counting(u32, bool),
}

#[derive(Multiplayer, Debug, PartialEq)]
struct Marker;

#[derive(Multiplayer, Debug, PartialEq)]
struct Pair(i32, #[net(skip)] u8, String);

fn player() -> Player {
    Player {
        pos: Vec2::new(1.5, -2.0),
        hp: -7,
        blink: 0.0,
        aim: 0.25,
        mood: Mood::Angry {
            at: Some("gato".into()),
            level: 9,
        },
    }
}

#[test]
fn integers_round_trip_at_their_limits() {
    round_trip((u8::MAX, u16::MAX, u32::MAX, u64::MAX));
    round_trip((i8::MIN, i16::MIN, i32::MIN, i64::MIN));
    round_trip((i8::MAX, i16::MAX, i32::MAX, i64::MAX));
    round_trip((0u64, 0i64, usize::MAX, isize::MIN));
}

#[test]
fn plain_values_round_trip() {
    round_trip((true, false, 'ç', '🦐'));
    round_trip((f32::MIN_POSITIVE, f32::INFINITY, f64::MAX, -0.1f64));
    round_trip(String::from("camarão 🦐"));
    round_trip(String::new());
    round_trip(Color::rgb(12, 200, 7));
    round_trip(());
}

#[test]
fn math_types_round_trip() {
    round_trip((Vec2::new(1.0, -2.0), Vec3::new(1.0, 2.0, 3.0), Vec4::ONE));
    round_trip((DVec2::new(1e12, -0.001), DVec3::new(0.1, 0.2, 0.3)));
    round_trip((IVec2::new(-5, 9), IVec3::MIN, UVec2::MAX));
    round_trip(Quat::from_rotation_z(0.7));
}

#[test]
fn big_numbers_keep_every_bit() {
    for value in [
        BigNumber::ZERO,
        BigNumber::from_f64(-0.3),
        BigNumber::from_f64(1_234_567.89),
        BigNumber::new(9.99, 4_000_000),
        BigNumber::new(-1.1, -300),
    ] {
        round_trip(value);
        let bytes = encode(&value, &EntityIds::default());
        let back: BigNumber = decode(&bytes).unwrap();
        assert_eq!(encode(&back, &EntityIds::default()), bytes);
    }
}

#[test]
fn collections_round_trip() {
    round_trip(vec![Some(1u32), None, Some(3)]);
    round_trip([[1i32, 2], [3, 4]]);
    round_trip(HashMap::from([
        (1u32, "a".to_string()),
        (2, "b".to_string()),
    ]));
    round_trip(BTreeMap::from([(-1i32, 1.5f32), (4, 2.5)]));
    round_trip(HashSet::from([3u8, 5, 8]));
    round_trip(Vec::<u64>::new());
}

#[test]
fn small_numbers_take_few_bits() {
    let ids = EntityIds::default();
    let mut w = BitWriter::new(&ids);
    3u64.write(&mut w);
    (-2i32).write(&mut w);
    true.write(&mut w);
    assert_eq!(w.len_bits(), 11);
}

#[test]
fn derived_types_round_trip() {
    round_trip(player());
    round_trip(Mood::Calm);
    round_trip(Mood::Counting(70_000, true));
    round_trip(Marker);
    round_trip(Pair(4, 0, "x".into()));
}

#[test]
fn skipped_fields_stay_local() {
    let sent = Player {
        blink: 5.0,
        ..player()
    };
    let bytes = encode(&sent, &EntityIds::default());
    assert_eq!(decode::<Player>(&bytes).unwrap(), player());
}

#[test]
fn one_field_updates_alone() {
    assert_eq!((Player::FIELDS, Marker::FIELDS, Mood::FIELDS), (2, 0, 1));
    let ids = EntityIds::default();
    let mut w = BitWriter::new(&ids);
    player().write_field(0, &mut w);
    let bytes = w.finish();

    let mut other = Player {
        pos: Vec2::ZERO,
        hp: 100,
        blink: 3.0,
        aim: 0.0,
        mood: Mood::Calm,
    };
    let mut r = BitReader::new(&bytes, &ids);
    other.read_field(0, &mut r).unwrap();
    assert_eq!((other.hp, other.blink), (-7, 3.0));
    assert_eq!((other.pos, &other.mood), (Vec2::ZERO, &Mood::Calm));
    assert_eq!(other.read_field(2, &mut r), Err(NetError::InvalidData));
}

#[test]
fn smooth_fields_blend_between_two_samples() {
    let mut shown = player();
    let from = shown.smooth();
    let to = Player {
        pos: Vec2::new(3.5, 2.0),
        aim: 0.75,
        ..player()
    }
    .smooth();
    shown.blend(&from, &to, 0.5);
    assert_eq!((shown.pos, shown.aim), (Vec2::new(2.5, 0.0), 0.5));
    assert_eq!(shown.hp, -7);
    round_trip(to);
}

#[test]
fn transform_blends_as_a_whole() {
    let mut shown = Transform::default();
    let from = shown.smooth();
    let to = Transform::from_pos_rot(Vec3::X * 4.0, Quat::from_rotation_z(1.0)).smooth();
    shown.blend(&from, &to, 0.5);
    let half = Transform::from_pos_rot(Vec3::X * 2.0, Quat::from_rotation_z(0.5));
    assert!(shown.approx_eq(&half, 1e-5));
}

#[test]
fn entities_become_the_receivers_own() {
    let id = NetId {
        player: 2,
        index: 40,
    };
    let (mut here, mut there) = (World::new(), World::new());
    there.spawn();
    let (mine, theirs) = (here.spawn(), there.spawn());
    let (mut here_ids, mut there_ids) = (EntityIds::default(), EntityIds::default());
    here_ids.link(mine, id);
    there_ids.link(theirs, id);

    let bytes = encode(&mine, &here_ids);
    let read = |ids: &EntityIds| Entity::read(&mut BitReader::new(&bytes, ids)).unwrap();
    assert_eq!(read(&there_ids), theirs);

    assert_eq!(there_ids.unlink(theirs), Some(id));
    let unknown = read(&there_ids);
    assert_eq!(unknown, Entity::NONE);
    assert!(!there.is_alive(unknown));
}

#[test]
fn broken_messages_are_errors() {
    let bytes = encode(&player(), &EntityIds::default());
    for len in 0..bytes.len() {
        assert_eq!(
            decode::<Player>(&bytes[..len]),
            Err(NetError::UnexpectedEnd)
        );
    }
    let ids = EntityIds::default();
    assert_eq!(
        decode::<Mood>(&encode(&9u64, &ids)),
        Err(NetError::InvalidData)
    );
    assert_eq!(
        decode::<Vec<()>>(&encode(&u64::MAX, &ids)),
        Err(NetError::InvalidData)
    );
    assert_eq!(decode::<u64>(&[0xff; 16]), Err(NetError::InvalidData));
    assert_eq!(
        decode::<u16>(&encode(&70_000u32, &ids)),
        Err(NetError::InvalidData)
    );
}
