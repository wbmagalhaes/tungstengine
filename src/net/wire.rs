use super::{BitReader, BitWriter, EntityIds, Multiplayer, NetError, NetId, NetValue, PlayerId};

pub(super) const ROOM: NetId = NetId {
    player: 0,
    index: 0,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Reliable,
    Unreliable,
}

#[derive(Multiplayer, Clone, Copy, Debug, PartialEq)]
pub(super) enum To {
    Others,
    Leader,
    Player(PlayerId),
}

#[derive(Multiplayer, Clone, Debug, PartialEq)]
pub(super) struct Slot {
    pub index: usize,
    pub data: Vec<u8>,
}

#[derive(Multiplayer, Clone, Debug, PartialEq)]
pub(super) enum Op {
    Welcome {
        you: PlayerId,
        players: Vec<PlayerId>,
        first: bool,
    },
    PlayerJoined(PlayerId),
    PlayerLeft(PlayerId),
    Spawn {
        id: NetId,
        owner: PlayerId,
        avatar: bool,
    },
    Despawn(NetId),
    Own {
        id: NetId,
        owner: PlayerId,
    },
    Set {
        id: NetId,
        kind: u16,
        slots: Vec<Slot>,
    },
    Heard {
        by: PlayerId,
        of: PlayerId,
        offset: i64,
    },
    Remove {
        id: NetId,
        kind: u16,
    },
    Message {
        to: To,
        kind: u16,
        data: Vec<u8>,
    },
}

#[derive(Multiplayer, Clone, Debug, PartialEq)]
pub(super) struct Batch {
    pub from: PlayerId,
    pub tick: u32,
    pub ops: Vec<Op>,
}

impl Batch {
    pub fn encode(&self) -> Vec<u8> {
        let ids = EntityIds::default();
        let mut w = BitWriter::new(&ids);
        self.write(&mut w);
        w.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, NetError> {
        Batch::read(&mut BitReader::new(bytes, &EntityIds::default()))
    }
}

pub(super) fn numbered(slots: Vec<Vec<u8>>) -> Vec<Slot> {
    let slots = slots.into_iter().enumerate();
    slots.map(|(index, data)| Slot { index, data }).collect()
}
