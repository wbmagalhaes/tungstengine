use std::any::TypeId;
use std::hash::Hasher;

use super::kind::{Kind, bytes};
use super::session::{Net, Shared, receive, scoped, send};
use super::wire::{Op, PROTOCOL, To};
use super::{BitReader, Conditions, Multiplayer, NetConfig, NetValue, PlayerId, Transport};
use crate::ecs::{Component, Entity, FastHasher, Resource, Stage, World};

type Handler<M> = fn(&mut World, M, PlayerId);

struct Handles<M> {
    run: Handler<M>,
    kind: u16,
}

impl<M: 'static> Resource for Handles<M> {}

fn deliver<M: NetValue + 'static>(world: &mut World, data: &[u8], from: PlayerId) {
    let Ok(net) = world.resource::<Net>() else {
        return;
    };
    match M::read(&mut BitReader::new(data, &net.ids)) {
        Ok(message) => {
            if let Ok(run) = world.resource::<Handles<M>>().map(|h| h.run) {
                run(world, message, from);
            }
        }
        Err(e) => log::warn!("dropped a player message: {e}"),
    }
}

impl World {
    fn net(&mut self) -> &mut Net {
        if self.resource::<Net>().is_err() {
            let mut net = Net::default();
            net.kinds.push(Kind::parent());
            self.insert_resource(net);
            super::account::install(self);
            self.add_system_to(Stage::PreUpdate, receive);
            self.add_system_to(Stage::Late, send);
        }
        self.resource_mut::<Net>().expect("Net was just inserted")
    }

    fn register(&mut self, kind: Kind) {
        let kinds = &mut self.net().kinds;
        if kinds.iter().all(|k| k.type_id != kind.type_id) {
            kinds.push(kind);
        }
    }

    pub fn sync<T: Component + Multiplayer>(&mut self, on_arrive: fn(&mut World, Entity)) {
        self.register(Kind::component::<T>(on_arrive));
    }

    pub fn save_component<T: Component + Multiplayer>(&mut self) {
        let kinds = &mut self.net().kinds;
        match kinds.iter_mut().find(|k| k.type_id == TypeId::of::<T>()) {
            Some(kind) => kind.always_saved = true,
            None => log::error!("call sync before save_component for `{}`", T::SHAPE),
        }
    }

    pub fn sync_resource<T: Resource + Multiplayer>(&mut self) {
        self.register(Kind::resource::<T>());
    }

    pub fn on_message<M: Multiplayer>(&mut self, run: Handler<M>) {
        if let Ok(handles) = self.resource_mut::<Handles<M>>() {
            handles.run = run;
            return;
        }
        let messages = &mut self.net().messages;
        let kind = messages.len() as u16;
        messages.push((M::SHAPE, deliver::<M>));
        self.insert_resource(Handles { run, kind });
    }

    pub fn on_joined(&mut self, run: fn(&mut World)) {
        self.net().joined.push(run);
    }

    pub fn join(&mut self, transport: impl Transport + 'static) {
        self.leave_room();
        let config = self.net_config();
        let net = self.net();
        net.config = config;
        net.clocks.buffer = config.buffer();
        net.transport = Some(Box::new(transport));
    }

    pub fn leave_room(&mut self) {
        self.net();
        scoped(self, |world, net| net.close(world));
        super::lobby::clear(self);
    }

    pub(super) fn net_config(&self) -> NetConfig {
        let config = self.resource::<NetConfig>();
        config.copied().unwrap_or_default().valid()
    }

    pub fn net_version(&mut self) -> u64 {
        let mut hasher = FastHasher::default();
        let config = self.net_config();
        hasher.write_u64(config.sends_per_second.to_bits());
        hasher.write_u64(config.clock_precision.to_bits());
        hasher.write_u32(config.sight.unwrap_or(0.0).to_bits());
        let net = self.net();
        for shape in net
            .kinds
            .iter()
            .map(|k| k.shape)
            .chain(net.message_shapes())
        {
            hasher.write(shape.as_bytes());
            hasher.write_u64(shape.len() as u64);
        }
        hasher.finish()
    }

    pub(super) fn version_tag(&mut self) -> String {
        format!("{PROTOCOL:x}-{:016x}", self.net_version())
    }

    pub fn is_server(&self) -> bool {
        self.resource::<Net>()
            .is_ok_and(|net| net.online() && net.me == net.server_id)
    }

    pub fn has_server(&self) -> bool {
        self.resource::<Net>().is_ok_and(|net| net.server_id != 0)
    }

    pub fn room_host(&self) -> PlayerId {
        self.resource::<Net>().map_or(0, |net| net.host)
    }

    pub fn is_room_host(&self) -> bool {
        self.is_online() && self.room_host() == self.player_id()
    }

    pub fn give_room(&mut self, player: PlayerId) {
        self.net().outgoing.push(Op::Host(player));
    }

    pub fn kick(&mut self, player: PlayerId) {
        self.net().outgoing.push(Op::Kick(player));
    }

    pub fn was_kicked(&self) -> bool {
        self.resource::<Net>().is_ok_and(|net| net.kicked)
    }

    pub fn simulate_network(&mut self, conditions: Conditions) {
        self.net().simulated.get_or_insert_default().conditions = conditions;
    }

    pub fn is_unsteady(&self) -> bool {
        let net = self.resource::<Net>().ok();
        let transport = net.and_then(|net| net.transport.as_ref());
        transport.is_some_and(|t| t.is_unsteady())
    }

    pub fn uses_udp(&self) -> bool {
        let net = self.resource::<Net>().ok();
        let transport = net.and_then(|net| net.transport.as_ref());
        transport.is_some_and(|t| t.uses_udp())
    }

    pub fn is_joining(&self) -> bool {
        self.resource::<Net>()
            .is_ok_and(|net| net.transport.is_some() && !net.online())
    }

    pub fn is_online(&self) -> bool {
        self.resource::<Net>().is_ok_and(Net::online)
    }

    pub fn player_id(&self) -> PlayerId {
        self.resource::<Net>().map_or(0, |net| net.me)
    }

    pub fn players(&self) -> &[PlayerId] {
        self.resource::<Net>().map_or(&[], |net| &net.players)
    }

    pub fn is_leader(&self) -> bool {
        self.resource::<Net>().map_or(true, Net::leads)
    }

    pub fn is_mine(&self, e: Entity) -> bool {
        self.get::<Shared>(e)
            .is_none_or(|shared| shared.owner == self.player_id())
    }

    pub fn spawn_shared(&mut self) -> Entity {
        let e = self.spawn();
        self.share(e);
        e
    }

    pub fn spawn_avatar(&mut self) -> Entity {
        let e = self.spawn();
        self.share_avatar(e);
        e
    }

    pub fn share(&mut self, e: Entity) {
        self.publish(e, false);
    }

    pub fn share_avatar(&mut self, e: Entity) {
        self.publish(e, true);
    }

    fn publish(&mut self, e: Entity, avatar: bool) {
        if self.has::<Shared>(e) {
            return;
        }
        let owner = self.player_id();
        self.insert(e, Shared { owner, avatar });
        self.net().publish(e, avatar);
    }

    pub fn take(&mut self, e: Entity) {
        self.net();
        scoped(self, |world, net| net.take(world, e));
    }

    pub fn send<M: NetValue + 'static>(&mut self, message: M) {
        self.post(To::Others, message);
    }

    pub fn send_to_leader<M: NetValue + 'static>(&mut self, message: M) {
        self.post(To::Leader, message);
    }

    pub fn send_to<M: NetValue + 'static>(&mut self, player: PlayerId, message: M) {
        self.post(To::Player(player), message);
    }

    fn post<M: NetValue + 'static>(&mut self, to: To, message: M) {
        let Ok(kind) = self.resource::<Handles<M>>().map(|h| h.kind) else {
            log::error!("no on_message for `{}`", std::any::type_name::<M>());
            return;
        };
        let net = self.net();
        let me = net.me;
        let (here, away) = match to {
            To::Others => (true, true),
            To::Leader => (net.leads(), !net.leads()),
            To::Player(player) => (player == me, player != me),
        };
        if away && net.online() {
            let data = bytes(&message, &net.ids);
            net.outgoing.push(Op::Message { to, kind, data });
        }
        if here {
            net.local.push(Box::new(move |world| {
                if let Ok(run) = world.resource::<Handles<M>>().map(|h| h.run) {
                    run(world, message, me);
                }
            }));
        }
    }
}
