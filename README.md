# Tungstengine

A 2D and 3D game engine in Rust, built on wgpu and winit.

## Features

- Small ECS engine with resources and hierarchy
- 2D sprite renderer and 3D renderer with shadows, post-processing and skeletal animation
- Immediate-mode UI with widgets, tooltips and pause, settings and controls menus
- Input actions with player rebinding, gamepads and multiple players
- Localization from TOML files
- 2D and 3D physics: impulse solver with soft contacts, body-to-body collision, mass, friction, sensors, sleeping, tile collision and raycasts
- Particles: declarative effects, emitters as entities, world and screen space, loadable from TOML
- System stages, so physics and camera run in a fixed order
- Optional pixel-perfect mode for pixel art games
- Scenes and prefabs, tilemaps with layers, autotiling and dual grid
- Save and settings storage on desktop and web
- Yarn Spinner dialog
- Web builds through wasm

## Crates

| Crate | Purpose |
|---|---|
| `tungstengine` | The engine |
| `tungstengine-editor` | Editor shell and 3D scene editor |
| `ecs_macros` | Derive macros |

## Feature flags

| Flag | Enables |
|---|---|
| `2d` | 2D renderer and runtime |
| `3d` | 3D renderer and runtime |
| `scene` | Scenes, prefabs and tilemap spawning |
| `dialog` | Yarn Spinner dialog |
| `multiplayer` | Shared components between players |
| `online` | `multiplayer` plus rooms over the internet |
| `persist` | `multiplayer` plus a dedicated server that saves to SQLite |

## Usage

```toml
[dependencies]
tungstengine = { git = "https://github.com/wbmagalhaes/tungstengine", default-features = false, features = ["2d"] }
```

A game has a `manifest.toml` at its root:

```toml
title = "My Game"
width = 1280.0
height = 720.0
locale = "en"
```

Translations live in `assets/locale/<locale>.toml`.

```rust
use tungstengine::prelude::*;
use tungstengine::runtime::d2::run;

const JUMP_SPEED: f32 = 700.0;
const SIZE: f32 = 64.0;
const GROUND_Y: f32 = 560.0;

#[derive(Action, Clone, Copy)]
enum GameAction {
    Jump,
}

#[derive(Component)]
struct Player;

fn setup(world: &mut World) {
    tungstengine::boot!(world);
    let actions = Actions::default().declare(GameAction::Jump, &[Binding::Key(KeyCode::Space)]);
    world.load_actions(actions);
    world.insert_resource(Physics2D::with_gravity(Vec2::new(0.0, 1800.0)));

    let player = world.spawn();
    world.insert(player, Player);
    world.insert(player, Transform::from_pos(Vec3::new(640.0, 300.0, 0.0)));
    world.insert(player, Collider2D::rect(Vec2::splat(SIZE)));
    world.insert(player, Body2D::default());

    let ground = world.spawn();
    world.insert(ground, Transform::from_pos(Vec3::new(640.0, GROUND_Y + 80.0, 0.0)));
    world.insert(ground, Collider2D::rect(Vec2::new(4000.0, 160.0)));

    world.add_system(jump);
    world.add_physics2d();
}

fn jump(world: &mut World) -> SysResult {
    let pressed = world.input().pressed(GameAction::Jump);
    for (_, body, _) in world.query_mut::<(&mut Body2D, &Player)>() {
        if pressed && body.on_ground {
            body.velocity.y = -JUMP_SPEED;
        }
    }
    Ok(())
}

fn frame(world: &mut World, ui: &mut UI) {
    ui.fill(Rect::new(0.0, GROUND_Y, ui.width, ui.height), Color::GRAY_700);
    for (_, t, _) in world.query::<(&Transform, &Player)>() {
        let (x, y) = (t.position.x - SIZE / 2.0, t.position.y - SIZE / 2.0);
        ui.fill(Rect::new(x, y, SIZE, SIZE).with_z(1.0), Color::AMBER_300);
    }
    ui.add(Text::new(16.0, 16.0, "Press Space to jump"));
}

fn main() -> SysResult {
    run(setup, frame)?;
    Ok(())
}
```

## Systems and stages

`world.add_system` runs in `Stage::Update`. Use `add_system_to` for the others, which always run in this order, whatever order they were added: `PreUpdate`, `Update`, `Physics`, `AfterPhysics`, `Late`.

```rust
world.add_system_to(Stage::PreUpdate, read_input);
world.add_system(movement);
world.add_physics2d();
world.add_system_to(Stage::AfterPhysics, pickups);
world.add_system_to(Stage::Late, camera_follow);
world.add_particles();
```

`add_physics2d_if` and `add_system_to_if` take a condition such as `in_state(Screen::Game)`. `query_mut` accepts any mix of `&T` and `&mut T`.

## Multiplayer

`#[derive(Multiplayer)]` makes a component, resource or message travel between players. Each shared entity has one owner, who writes it. Everyone else receives it.

```rust
#[derive(Component, Multiplayer)]
struct Ship {
    #[net(smooth)]
    pos: Vec2,
    hp: i32,
    #[net(skip)]
    blink: f32,
}

world.sync::<Ship>(dress_ship);
world.sync_resource::<Bank>();
world.on_message::<Hit>(|world, hit, _from| take_damage(world, hit));

if world.host_lan(7777).is_err() {
    world.join_lan("127.0.0.1", 7777);
}
let ship = world.spawn_shared();
world.send(Hit { target, damage: 3 });
```

| Field | How it travels |
|---|---|
| `#[net(smooth)]` | Interpolated, a lost update is skipped |
| `#[net(predict)]` | Like `smooth`, but shown where it should be now |
| no attribute | Sent when it changes, always delivered |
| `#[net(skip)]` | Stays local |
| `#[net(save)]` | Also saved by the dedicated server, works together with `smooth` and `predict` |

| `NetConfig` | Default | Effect |
|---|---|---|
| `sends_per_second` | 60 | More is smoother and uses more data |
| `buffered_sends` | 2 | More hides losses and adds delay |
| `clock_precision` | 0.0001 s | Finer moves more evenly |
| `max_prediction` | 0.25 s | How far `predict` looks ahead, 0 turns it off |

- Register the same types in the same order for every player. A different build is refused.
- The function given to `sync` adds what is local, such as sprites, to entities that arrive.
- When an owner leaves, `spawn_shared` entities pass to the leader and `spawn_avatar` entities go away.
- `world.take(e)` changes the owner. Despawning a shared entity removes it for everyone.
- Resources belong to the leader, the first player in the room. Others ask with `send_to_leader`.
- The same calls work offline, where the only player owns everything.
- `NetConfig` is a resource, read when the player joins a room. All players need the same rate and precision. `max_prediction` can change at any time.
- `predict` works on `f32`, `Vec2`, `Vec3` and `DVec2`. `Transform` predicts its position. It hides the delay of steady movement and corrects itself after a sudden turn.
- A 2D entity with a `Collider2D`, even a sensor, is not predicted through walls.
- `world.simulate_network` adds latency, jitter and loss.
- `host_lan` accepts connections from the whole local network and is native only.

### Online rooms

The `online` feature adds rooms over the internet. Players join with a six-character code.

```rust
let code = world.open_room();
world.join_room("K7QF2M");
```

| `NetConfig` | Default | Effect |
|---|---|---|
| `route` | `Route::Relay` | `Route::Direct` sends movement by UDP between players |
| `server` | None | Address of the room server, like `Some("wss://rooms.example.com")` |

- With `Route::Relay`, everything goes through the room server over TCP and no player sees another's IP address.
- With `Route::Direct`, movement has less delay, but everyone in the room can see each other's IP address, even when the direct connection fails. A pair that cannot connect directly uses the room server, and the engine tries again up to three times.
- Everything except movement always goes through the room server.
- In the browser, `net::room_in_link()` reads the code from a link like `https://example.com/game?room=K7QF2M`.
- `world.room_code()` returns the current code. `world.direct_players()` lists who is connected directly.
- `room-server` is one program for all games. It listens on the addresses in `ROOMS_PLAY` and `ROOMS_DIRECT`. A proxy with TLS sends `/play/` to the first and `/direct/` to the second, without the prefix.
- `make deploy-rooms HOST=<ssh host>` builds it, copies it to `~/room-server/bin` and restarts the `room-server` user service, which must already exist there.

### Connection state

`world.connection()` tells everything a loading screen needs.

```rust
match world.connection() {
    Connection::Offline => draw_menu(ui),
    Connection::Connecting => notice(ui, "Connecting to the server"),
    Connection::Entering => notice(ui, "Entering the room"),
    Connection::Lobby => draw_lobby(world, ui),
    Connection::Loading => notice(ui, "Loading"),
    Connection::Playing { unsteady: false } => {}
    Connection::Playing { unsteady: true } => notice(ui, "Unstable connection"),
    Connection::Reconnecting { .. } => notice(ui, "Reconnecting"),
    Connection::Failed(failure) => draw_failure(ui, failure),
}
```

- `Lobby` and `Loading` only happen with `add_lobby`. Without it, a player in a room is `Playing`.
- `Failure` tells the reason: `NoServer`, `Unreachable`, `Lost`, `RoomFull`, `ServerFull`, `WrongVersion`, `WrongKey`, `Kicked`, `Replaced` or `Closed`. It stays until the next join or `leave_room()`.
- When the connection drops, the engine tries to return to the same room for `NetConfig::reconnect_for` seconds (30, and 0 turns it off). The world stays on screen, `is_online()` stays true, and messages sent meanwhile are lost.
- Whoever returns is the same player, in the same match, with the same avatar. Other objects they owned stay with whoever received them.
- If the room server restarts, the first player to return brings back the world as they saw it, and players can get new ids.

### Big worlds

Set `NetConfig::sight` to send each player only what is near, for worlds with many players.

```rust
world.insert_resource(NetConfig { sight: Some(20.0), ..NetConfig::DEFAULT });
```

- Everything shared within `sight` units of the player's avatar exists in that player's world. What goes farther disappears, and arrives again when it returns. `world.look_from(position)` replaces the avatar as the center.
- A parent and its children always come and go together, by the position of the topmost parent.
- The leader has the whole world. Use a dedicated server, so that no player has to.
- Entities without `Transform`, and those with the `Everywhere` component, exist for everyone.
- An `Entity` field that points to something out of sight arrives as `Entity::NONE`. Links between parent and child are not affected.
- Movement is sent as the difference from a state the others already have, with or without `sight`.

### UDP through the room server

A room server started with `ROOMS_UDP=1` also carries movement by UDP, for games in `Route::Relay` and for pairs that cannot connect directly. Players see the address of the server, never each other's. It needs a server that accepts UDP from the internet, which a TCP proxy or tunnel does not. Without it, or when the connection fails, movement uses TCP in the same room. `world.uses_udp()` tells which one is in use.

When UDP stops arriving, movement freezes for up to 1.5 seconds and then goes by TCP. `world.connection()` is `Playing { unsteady: true }` during that time. With `Route::Direct` this happens when any linked player goes quiet.

### Lobby

The engine keeps the lobby, the game draws it. Call `add_lobby` in the setup of every copy, including the dedicated server.

```rust
world.add_lobby(LobbyRules { min_players: 2, ..Default::default() });
world.on_match_started(spawn_level);
world.on_match_ended(clear_level);

world.set_player_name("Ana");
world.set_ready(true);
world.say("hi");
for player in world.lobby().players {
    draw_row(ui, &player.name, player.ready, player.host);
}
```

- The host is the first player of the room and is never the dedicated server. If the host leaves, the player with the lowest id takes over.
- Only the host can `give_room(player)`, `kick(player)`, `start_match()` and `end_match()`. The dedicated server can too. `start_match` does not wait for everyone to be ready.
- The match starts when every player is ready. Ready counts for one match, so after `end_match` everyone starts as not ready.
- Someone who joins during a match also gets `on_match_started`.
- `world.chat_lines()` has the last 100 lines since this player joined. Names have up to 24 characters and lines up to 200.
- A kicked player gets `Failed(Failure::Kicked)` and cannot return to that room while it exists. Deleting the player key gets around this.
- With `wait_for_loading: true`, the match first goes through `Loading`. Load the level in `world.on_match_loading(run)` and call `world.set_loaded()` when it is done, on every copy, including the dedicated server. `on_match_started` runs when everyone has loaded, or after `loading_limit` seconds (30). `lobby().players` tells who has `loaded`.
- `kick`, `give_room` and `room_host` also work without `add_lobby`.

### Dedicated server

`run_server` runs the game without window, graphics, sound or UI, at 60 ticks per second, until the process is asked to stop. It is always the leader, is not listed in `world.players()` and takes no player's place.

```rust
fn main() -> std::io::Result<()> {
    tungstengine::runtime::d2::run_server(setup_server)
}
```

- `world.host_server(7777)` hosts the room in the same process.
- `world.serve_room("K7QF2M", &key)` serves a room of the room server in `NetConfig::server`. The key is the room server's `ROOMS_KEY`. Without it, no one can serve.
- If the server stops, a player leads. When it returns, it gets back the world as the players left it.
- `world.is_server()` and `world.has_server()` tell who is serving.
- Give the server its own binary. The compiler then leaves graphics and sound libraries out of it.

### Saved worlds

With the `persist` feature, the dedicated server keeps what is marked with `#[net(save)]` in a SQLite file. Without a dedicated server, nothing is saved.

```rust
#[derive(Component, Multiplayer, Default)]
struct Backpack {
    #[net(save)]
    coins: u32,
    #[net(save)]
    items: Vec<String>,
    open: bool,
}

world.persist("world.db")?;
```

- On an avatar, the marked fields belong to the player and come back when that player joins again. `world.on_restored(run)` tells the player's game that they arrived.
- On a synced resource, the marked fields belong to the world.
- Any other shared entity with a marked field is saved whole. A saved world replaces the ones that `setup` creates.
- `#[net(save)]` on the type marks every field. `world.save_component::<Transform>()` does the same for a type of the engine.
- It saves every 30 seconds, when a player leaves and when the server stops. `world.save_world()` saves now.
- Players have no login. The game creates a secret key and keeps it in `NetConfig::player_key`, a file or `localStorage`. Without that key the progress cannot be recovered. `world.account(player)` is the player's fixed identity.
- Two copies of the game that share the key file are the same player, and only the last one to join is saved.
- Every dedicated server a player joins receives that key.
- A renamed field, or one with another type, starts from its default. When an entity no longer fits, the server first copies the old file to `world.db.<time>.bak`.

## Physics

`Physics2D::earth()` gives a gravity that feels right at the default scale, and `physics.jump_speed(height)` turns a jump height into a speed. Bodies only turn when built with `.rotating()`, and colliders follow the `Transform` rotation.

```rust
let body = Body2D::default().friction(0.4).sleepy();
let wall = Collider2D::between(min, max);
let trigger = Collider2D::circle(1.0).offset(offset).sensor();
```

Shapes are `rect`, `circle`, `polygon` and `regular`. For concave shapes, or a body made of several parts, attach colliders as child entities; mass and inertia come from the parts, and `body_of` finds the body from a part:

```rust
let boat = world.spawn();
world.insert(boat, Transform::default());
world.insert(boat, Body2D::default().rotating());
world.attach_colliders(boat, Collider2D::concave(&points));
```

Sensors report through `overlaps` and block nothing. Sleeping is opt-in with `.sleepy()`: a resting body costs almost nothing and wakes when hit or when its velocity is set. 3D has the same API with `Body3D`, `Collider3D` and `add_physics3d`.

## Bloom

Off until the game asks for it. Anything brighter than `threshold` glows, so shaders pick what glows by writing colors above 1.

```rust
world.insert_resource(Bloom { threshold: 1.0, strength: 0.8 });
```

## Particles

Effects are plain data with a builder, and can be loaded with `ParticleEffect::parse` from TOML.

```rust
let sparkle = ParticleEffect::new()
    .count(18)
    .life((0.4, 0.8))
    .speed((3.0, 7.0))
    .sprite(Sprite::CAPSULE)
    .align();

emit_burst(world, pos, sparkle.clone());
world.insert(player, ParticleEmitter::stream(dust).offset(feet));
ui.burst(&sparkle, (x, y), z);
```

`emit_burst` and `ParticleEmitter` work in the world and need `world.add_particles()`. `ui.burst` works in screen pixels and needs no system.

## Sprites

`ui.sprite(rect, GameArt::Chest, color)` takes a sprite enum, a name or a `Sprite`. Use `ui.art(key)` or `world.art(key)` to get a `SpriteDraw`. Each `World` resolves its own sprites, and missing ones draw as a magenta tile.

Set `pixel_perfect = true` in `manifest.toml` for pixel art: sprites land on whole pixels and scale by whole numbers. Without it, sprites scale and filter smoothly.

## Vector drawing

Smooth 2D shapes, drawn in the same pass as the sprites and ordered with them by `layer`. Coordinates are relative to the camera center.

```rust
let scene = world.resource_mut::<VectorScene>()?;
scene.world.zoom = zoom;
scene.world.layer = 2;
scene.world.paint(|m| {
    m.circle(Vec2::ZERO, 1.0, Color::rgb(255, 111, 89));
    m.ribbon(&spine, |t| 0.3 * (1.0 - t), Color::WHITE);
});
```

- `paint` rebuilds the shape every frame. Use it for bodies that bend and for a few objects.
- `add_mesh` once and `batch(mesh, instances)` for crowds. Each `VectorInstance` has its own position, scale, tints and sway.
- `VectorSprite` attaches a mesh to an entity with a `GlobalTransform`.
- `overlay` is drawn after the UI, in pixels from the screen center.

## Fonts

Call `configure_fonts` in the start function to replace any of the five built-in faces with a static `.ttf` or `.otf` from the game:

```rust
configure_fonts(Fonts {
    sans: Some("assets/fonts/Fredoka-Medium.ttf".into()),
    bold: Some("assets/fonts/Fredoka-Bold.ttf".into()),
    ..Default::default()
});
```

Characters the font does not have come from the built-in one, and so does a file that fails to load. Variable fonts only show their default weight.

## UI style

`Style` has `border_radius` and `border`, drawn like CSS: a signed distance in the shader gives antialiased corners at any size, a border follows the curve, and radii that do not fit shrink together. Use `.border_radius(8.0)`, `.border_radius_t`, `.border_radius_tl` and the other sides and corners, `.border_radius_corners(tl, tr, br, bl)`, `.border_size(2.0)` and `.border_color(color)`. `.outline(color, px)`, `.outline_size`, `.outline_color` and `.outline_offset` draw a ring outside the border, with a gap that shows what is behind. `.outline_sweep(color)` runs a conic gradient of that color around the ring, and `.outline_sweep_speed(turns_per_second)` sets its pace. `.scale(s)`, `.translate(offset)`, `.translate_xy(x, y)`, `.translate_x`, `.translate_y` and `.rotate(radians)` transform a button around its center, text included, and clicks still use its original rect. Buttons grow a little on hover and shrink when pressed by default; set `scale` in `.hover` or `.active` to change that. `hover` and `active` are states, not part of a style: `.hover(style)` and `.active(style)` take a `Style` that applies over the normal one, like `:hover` and `:active`. Unset, the radius falls back to `ui.theme.border_radius`, which also rounds widgets without a style. `.backdrop_blur(px)` blurs the game behind any surface, like `backdrop-filter`; frames that use it pay for extra full-screen passes, and the rest pay nothing. Panels clip their children to the rounded shape, like `overflow: hidden`, and `ui.push_clip_round(rect, radius)` does it by hand. `ui.fill_round` and `ui.fill_bordered` draw by hand. `ui.line_smooth`, `ui.arc` and `ui.ring` draw antialiased strokes with round ends; `ui.line` keeps hard edges and is cheaper. The default of 0 keeps square corners.

`.gap(4.0)` sets both axes, and `.gap_xy`, `.gap_x` and `.gap_y` set them apart; `.scale` works the same. `.pad(4.0)` sets every side, `.pad_tb` and `.pad_lr` set pairs, `.pad_t`, `.pad_r`, `.pad_b` and `.pad_l` set one, and `.pad_sides(top, right, bottom, left)` follows the CSS order. `.gradient(angle, from, to)` is a `linear-gradient`, `.gradient_via(angle, from, via, to)` adds a middle color, with 0 pointing up and PI pointing down. Each widget has its own default transitions, and a state can set its own: `.transition(Transition::new(0.15, Ease::OutCubic).exit(0.3, Ease::InOutQuad))` uses one curve going in and another coming out, and without `.exit` both are the same. A change halfway starts from the current value. Custom widgets can use `ui.interact_curved(rect, id, curve)` for their own hover curve. Every field of `Style` is optional and `None` inherits. Widgets resolve it into a `ComputedStyle`, with no options left, from theme to widget style, and widgets with states apply `hover` and `active` on top, the same way CSS goes from declared to computed values.

`Slider` edits 0 to 1 by default; `.range(min, max)` and `.step(n)` use real units, and `.readout(text)` shows the value however the game wants.

`TextInput` and `TextArea` share one editing core: selection, word jumps, double and triple click, drag and clipboard work the same in both, and a line scrolls when it outgrows its box. `ui.icon_line` draws the small plus, minus, cross and chevron icons.

`Switch` is an on and off toggle with a sliding knob, next to `Checkbox` for lists of choices.

`Tabs` is a segmented control with a sliding fill, `Stepper` lights its pills one by one.

`Divider::horizontal(x, y, length)` and `Divider::vertical` draw a line that fades out, `.solid()` keeps it even, and `.label(text)` puts a title before a horizontal line.

Also in `ui`: `ProgressBar`, `Spinner`, `Badge`, `IconButton`, `Dialog`, `Toasts`, `ContextMenu`, `ScrollView` (vertical, horizontal or both with `.axis`, Shift and the wheel scroll sideways), `Accordion`, `RadioGroup`, `Slot` and `KeybindInput`. Pointer checks respect the current clip, so widgets scrolled out of view take no clicks.

`menus::language_tabs`, `language_button` (sets one locale and shows its `flag-<locale>` sprite; `pt-BR` and `en-US` come with the engine, a game adds others by inserting that sprite) and `language_dropdown` switch the language.

A locale file can set `[language] name = "..."` to name itself; `pt-BR` and `en-US` have built-in names.

## UI lists

Widgets get their identity from their label, so repeated labels need a key. Debug builds warn when a label repeats in a frame.

```rust
for item in &shop {
    ui.scope(item.id, |ui| ui.button(rect, "Buy"));
}
```

## Testing

`runtime::d2::Headless` and `runtime::d3::Headless` run a full game without a window, so tests can press keys, advance frames and read the world and on-screen text.

## Conversations

`dialog::conversation(world, ui)` draws the `Dialog` resource as a box at the bottom of the screen, with the speaker, typed text and choices. A click, Space, Enter or the gamepad South button finishes the line, then advances. Choices sit above the box, numbered: up and down, the d-pad or the left stick move the focus, Space, Enter or South picks, and a number key picks directly. The speaker in Yarn is an actor id, never shown: the name comes from `actor.<id>.name`, or `actor.<id>.unknown` until `<<reveal act:id>>`, in the locale files, falling back to the actor's fields. The portrait is the sprite in the actor's `portrait` field, or `actor-<id>`; `<<mood happy>>` in Yarn uses `actor-<id>-happy` when it exists, and `portrait_side` or `<<side right>>` moves it. Both last for the next line only. Typing waits after punctuation followed by a space: a little after commas, longer after `.`, `?` and `!`. While the text types, the speaker mumbles: each vowel typed plays a synthesized vowel sound, touching vowels glide as one sound, consonants stay silent, except `m` and `n` in words without vowels, like `Hmm`, which hum, and `s`, `h`, `x`, `z` and `f` in the others, like `Shh`, which hiss, shaped by the actor's `voice` and the sfx volume: `pitch`, `variation`, `tract` (above 1 moves the vowel curves up, like a smaller throat) and `brightness` (above 0 favors high partials, below 0 sounds muffled) and `roughness` (0 to 1, how much pitch, level and breath drift, so no two vowels come out identical). Pitch and `tract` together set the speaker's size: `pitch = 0.7, tract = 1.0` reads as a man, `pitch = 1.3, tract = 1.17` as a woman, `pitch = 1.8, tract = 1.3` as a child. The mumble follows the punctuation: pitch falls along each phrase and resets at a comma, `!` starts higher, `?` lifts the last word and `...` fades out. `[shout]` and `[whisper]` change the voice and the look of the text they wrap. `Dialog::from_script(name, source)` loads Yarn from a string. To translate, tag each line in Yarn with `#line:id` and pass a TOML table of `id = "speaker: text"` to `Dialog::with_translation(locale, table)`; conversations follow the current locale, and lines without a translation stay as written.

## Rich text

`RichText` takes inline tags: `[b]`, `[i]`, `[color=#hex]`, `[size=20]`, `[wave]`, `[shake]`, `[rainbow]`, `[pulse]` and `[icon=sprite]`. Conversations use it, and add `[pause=0.5/]` and `[speed=2]...[/speed]` for pacing. In Yarn, write tags that do not wrap text with `/]`, and colors without `#`, like `[color=b388ff]`, because `#` starts a line tag there.

## Web builds

Run `scripts/build-web.sh` from the game folder. It needs `wasm-bindgen-cli`, and uses `wasm-opt` when installed. The page comes from `web/` and a game can replace `index.html`, `style.css` or `wrapper.html` in its own `web/` folder, using `{{game}}` to place the canvas.

## Development

```sh
make check
```

## License

MIT, see [LICENSE](LICENSE). The bundled fonts keep their own licenses, see [assets/fonts/licenses](assets/fonts/licenses).
