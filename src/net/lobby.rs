use super::session::Net;
use super::{Connection, Multiplayer, PlayerId, Shared};
use crate::ecs::{Component, Entity, Resource, Stage, SysResult, World};

const LONGEST_NAME: usize = 24;
const LONGEST_LINE: usize = 200;
const MOST_LINES: usize = 100;

#[derive(Clone, Copy, Debug)]
pub struct LobbyRules {
    pub min_players: usize,
    pub start_when_ready: bool,
    pub wait_for_loading: bool,
    pub loading_limit: f32,
}

#[derive(Multiplayer, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LobbyPhase {
    #[default]
    Waiting,
    Loading,
    Playing,
}

impl Default for LobbyRules {
    fn default() -> Self {
        LobbyRules {
            min_players: 1,
            start_when_ready: true,
            wait_for_loading: false,
            loading_limit: 30.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LobbyPlayer {
    pub id: PlayerId,
    pub name: String,
    pub ready: bool,
    pub loaded: bool,
    pub host: bool,
    pub me: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lobby {
    pub players: Vec<LobbyPlayer>,
    pub phase: LobbyPhase,
}

impl Lobby {
    pub fn is_started(&self) -> bool {
        self.phase != LobbyPhase::Waiting
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChatLine {
    pub from: PlayerId,
    pub name: String,
    pub text: String,
}

#[derive(Component, Multiplayer, Clone, Default, PartialEq)]
struct LobbySeat {
    name: String,
    ready_for: u32,
    loaded_for: u32,
}

#[derive(Resource, Multiplayer, Clone, Copy, Default, PartialEq)]
struct LobbyMatch {
    number: u32,
    phase: LobbyPhase,
}

#[derive(Multiplayer)]
struct LobbyChat(String);

#[derive(Multiplayer)]
enum LobbyOrder {
    Start,
    End,
}

#[derive(Resource)]
struct Desk {
    rules: LobbyRules,
    mine: LobbySeat,
    prepared: u32,
    begun: u32,
    loading: f32,
    chat: Vec<ChatLine>,
    on_loading: Vec<fn(&mut World)>,
    on_started: Vec<fn(&mut World)>,
    on_ended: Vec<fn(&mut World)>,
}

fn clean(text: &str, most: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let shown = line.chars().filter(|c| !c.is_control());
    shown.take(most).collect()
}

fn seats(world: &World) -> impl Iterator<Item = (Entity, PlayerId, &LobbySeat)> {
    let seats = world.query::<(&LobbySeat, &Shared)>();
    seats.map(|(e, seat, shared)| (e, shared.owner(), seat))
}

fn current(world: &World) -> LobbyMatch {
    world.resource::<LobbyMatch>().copied().unwrap_or_default()
}

fn hear(world: &mut World, LobbyChat(text): LobbyChat, from: PlayerId) {
    let text = clean(&text, LONGEST_LINE);
    let name = seats(world).find(|(_, owner, _)| *owner == from);
    let name = name.map_or(String::new(), |(.., seat)| clean(&seat.name, LONGEST_NAME));
    if let Ok(desk) = world.resource_mut::<Desk>()
        && !text.is_empty()
    {
        if desk.chat.len() >= MOST_LINES {
            desk.chat.remove(0);
        }
        desk.chat.push(ChatLine { from, name, text });
    }
}

fn obey(world: &mut World, order: LobbyOrder, from: PlayerId) {
    let own_server = world.is_server() && from == world.player_id();
    let allowed = world.is_leader() && (from == world.room_host() || own_server);
    if !allowed {
        return;
    }
    match order {
        LobbyOrder::Start => start(world),
        LobbyOrder::End => {
            if let Ok(game) = world.resource_mut::<LobbyMatch>() {
                game.phase = LobbyPhase::Waiting;
            }
        }
    }
}

fn start(world: &mut World) {
    let Ok(desk) = world.resource_mut::<Desk>() else {
        return;
    };
    desk.loading = 0.0;
    let phase = match desk.rules.wait_for_loading {
        true => LobbyPhase::Loading,
        false => LobbyPhase::Playing,
    };
    if let Ok(game) = world.resource_mut::<LobbyMatch>()
        && game.phase == LobbyPhase::Waiting
    {
        game.number += 1;
        game.phase = phase;
    }
}

fn watch_loading(world: &mut World) -> SysResult {
    let (dt, number, serves) = (world.dt(), current(world).number, world.is_server());
    let desk = world.resource_mut::<Desk>()?;
    desk.loading += dt;
    let late = desk.loading >= desk.rules.loading_limit;
    let me = !serves || desk.mine.loaded_for == number;
    let loaded = |player: &PlayerId| {
        let mut seats = seats(world);
        seats.any(|(_, owner, seat)| owner == *player && seat.loaded_for == number)
    };
    if late || me && world.players().iter().all(loaded) {
        world.resource_mut::<LobbyMatch>()?.phase = LobbyPhase::Playing;
    }
    Ok(())
}

fn all_ready(world: &World, rules: LobbyRules) -> bool {
    let players = world.players();
    let next = current(world).number + 1;
    let ready = |player: &PlayerId| {
        let mut seats = seats(world);
        seats.any(|(_, owner, seat)| owner == *player && seat.ready_for == next)
    };
    !players.is_empty() && players.len() >= rules.min_players && players.iter().all(ready)
}

fn sit(world: &mut World) -> SysResult {
    let mine = world.resource::<Desk>()?.mine.clone();
    let me = world.player_id();
    let seat = seats(world).find(|(_, owner, _)| *owner == me);
    match seat.map(|(e, _, seat)| (e, *seat == mine)) {
        Some((_, true)) => {}
        Some((e, false)) => {
            if let Some(seat) = world.get_mut::<LobbySeat>(e) {
                *seat = mine;
            }
        }
        None => {
            let e = world.spawn_avatar();
            world.insert(e, mine);
        }
    }
    Ok(())
}

fn run_lobby(world: &mut World) -> SysResult {
    if !world.is_online() || world.is_reconnecting() {
        return Ok(());
    }
    if !world.is_server() {
        sit(world)?;
    }
    let rules = world.resource::<Desk>()?.rules;
    let phase = world.is_leader().then(|| current(world).phase);
    match phase {
        Some(LobbyPhase::Waiting) if rules.start_when_ready && all_ready(world, rules) => {
            start(world);
        }
        Some(LobbyPhase::Loading) => watch_loading(world)?,
        _ => {}
    }
    let now = current(world);
    let desk = world.resource_mut::<Desk>()?;
    let active = now.phase != LobbyPhase::Waiting;
    let mut hooks: Vec<fn(&mut World)> = Vec::new();
    if desk.prepared != 0 && (!active || desk.prepared != now.number) {
        hooks.extend(&desk.on_ended);
        (desk.prepared, desk.begun) = (0, 0);
    }
    if active && desk.prepared != now.number {
        desk.prepared = now.number;
        if rules.wait_for_loading {
            hooks.extend(&desk.on_loading);
        }
    }
    let loaded = !rules.wait_for_loading || desk.mine.loaded_for == now.number;
    if now.phase == LobbyPhase::Playing && loaded && desk.begun != now.number {
        desk.begun = now.number;
        hooks.extend(&desk.on_started);
    }
    for hook in hooks {
        hook(world);
    }
    Ok(())
}

pub(super) fn stage(world: &World) -> Option<Connection> {
    let desk = world.resource::<Desk>().ok()?;
    let game = current(world);
    let loaded = !desk.rules.wait_for_loading || desk.mine.loaded_for == game.number;
    match game.phase {
        LobbyPhase::Waiting => Some(Connection::Lobby),
        LobbyPhase::Playing if loaded => None,
        _ => Some(Connection::Loading),
    }
}

pub(super) fn clear(world: &mut World) {
    let Ok(desk) = world.resource_mut::<Desk>() else {
        return;
    };
    desk.mine.ready_for = 0;
    desk.mine.loaded_for = 0;
    (desk.prepared, desk.begun) = (0, 0);
    desk.chat.clear();
    world.insert_resource(LobbyMatch::default());
    let seats: Vec<Entity> = seats(world).map(|(e, ..)| e).collect();
    for e in seats {
        world.despawn(e);
    }
}

impl World {
    pub fn add_lobby(&mut self, rules: LobbyRules) {
        if let Ok(desk) = self.resource_mut::<Desk>() {
            desk.rules = rules;
            return;
        }
        self.insert_resource(LobbyMatch::default());
        self.insert_resource(Desk {
            rules,
            mine: LobbySeat::default(),
            prepared: 0,
            begun: 0,
            loading: 0.0,
            on_loading: Vec::new(),
            chat: Vec::new(),
            on_started: Vec::new(),
            on_ended: Vec::new(),
        });
        self.sync::<LobbySeat>(|_, _| {});
        self.sync_resource::<LobbyMatch>();
        self.on_message::<LobbyChat>(hear);
        self.on_message::<LobbyOrder>(obey);
        self.add_system_to(Stage::PreUpdate, run_lobby);
    }

    fn desk(&mut self) -> Option<&mut Desk> {
        let desk = self.resource_mut::<Desk>().ok();
        if desk.is_none() {
            log::error!("call add_lobby in the setup first");
        }
        desk
    }

    pub fn lobby(&self) -> Lobby {
        let Ok(desk) = self.resource::<Desk>() else {
            return Lobby::default();
        };
        let game = current(self);
        let (me, host) = (
            self.player_id(),
            self.resource::<Net>().map_or(0, |n| n.host),
        );
        let players = self.players().iter().map(|&id| {
            let seat = seats(self).find(|(_, owner, _)| *owner == id);
            let seat = seat.map(|(.., seat)| seat);
            let seat = if id == me { Some(&desk.mine) } else { seat };
            LobbyPlayer {
                id,
                name: seat.map_or(String::new(), |s| clean(&s.name, LONGEST_NAME)),
                ready: seat.is_some_and(|s| s.ready_for == game.number + 1),
                loaded: game.number > 0 && seat.is_some_and(|s| s.loaded_for == game.number),
                host: id == host,
                me: id == me,
            }
        });
        Lobby {
            players: players.collect(),
            phase: game.phase,
        }
    }

    pub fn chat_lines(&self) -> &[ChatLine] {
        self.resource::<Desk>().map_or(&[], |desk| &desk.chat)
    }

    pub fn set_player_name(&mut self, name: &str) {
        if let Some(desk) = self.desk() {
            desk.mine.name = clean(name, LONGEST_NAME);
        }
    }

    pub fn set_ready(&mut self, ready: bool) {
        let game = current(self);
        let waiting = self.is_online() && game.phase == LobbyPhase::Waiting;
        if let Some(desk) = self.desk()
            && waiting
        {
            desk.mine.ready_for = if ready { game.number + 1 } else { 0 };
        }
    }

    pub fn set_loaded(&mut self) {
        let game = current(self);
        if let Some(desk) = self.desk()
            && game.phase != LobbyPhase::Waiting
        {
            desk.mine.loaded_for = game.number;
        }
    }

    pub fn on_match_loading(&mut self, run: fn(&mut World)) {
        if let Some(desk) = self.desk() {
            desk.on_loading.push(run);
        }
    }

    pub fn say(&mut self, text: &str) {
        let text = clean(text, LONGEST_LINE);
        if self.desk().is_some() && !text.is_empty() {
            self.send(LobbyChat(text));
        }
    }

    pub fn start_match(&mut self) {
        if self.desk().is_some() {
            self.send_to_leader(LobbyOrder::Start);
        }
    }

    pub fn end_match(&mut self) {
        if self.desk().is_some() {
            self.send_to_leader(LobbyOrder::End);
        }
    }

    pub fn on_match_started(&mut self, run: fn(&mut World)) {
        if let Some(desk) = self.desk() {
            desk.on_started.push(run);
        }
    }

    pub fn on_match_ended(&mut self, run: fn(&mut World)) {
        if let Some(desk) = self.desk() {
            desk.on_ended.push(run);
        }
    }
}
