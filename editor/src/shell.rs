use tungstengine::ecs::prelude::*;
use tungstengine::ui::{Rect, Tabs, UI};

pub type ModuleFrame = fn(&mut World, &mut UI);

const TAB_W: f32 = 110.0;
const TAB_Z: f32 = 100.0;
const TAB_PAD: f32 = 2.0;
pub const SHELL_H: f32 = 28.0;

#[derive(Clone, Copy)]
pub struct EditorModule {
    pub name: &'static str,
    pub frame: ModuleFrame,
}

#[derive(Resource, Default)]
pub struct EditorShell {
    modules: Vec<EditorModule>,
    active: usize,
    pub bar_owner: Option<usize>,
    #[cfg(feature = "scene")]
    menu: crate::scene::menu::MenuState,
}

pub fn modes(world: &World) -> (Vec<&'static str>, usize) {
    world
        .resource::<EditorShell>()
        .map(|s| (s.modules.iter().map(|m| m.name).collect(), s.active))
        .unwrap_or_default()
}

pub fn set_mode(world: &mut World, i: usize) {
    if let Ok(s) = world.resource_mut::<EditorShell>()
        && i < s.modules.len()
    {
        s.active = i;
        #[cfg(feature = "scene")]
        {
            s.menu = Default::default();
        }
    }
}

impl EditorShell {
    pub fn add(&mut self, name: &'static str, frame: ModuleFrame) -> &mut Self {
        self.modules.push(EditorModule { name, frame });
        self
    }

    pub fn active(&self) -> Option<EditorModule> {
        self.modules.get(self.active).copied()
    }

    pub fn select(&mut self, name: &str) -> bool {
        match self.modules.iter().position(|m| m.name == name) {
            Some(i) => {
                self.active = i;
                true
            }
            None => false,
        }
    }
}

#[cfg(feature = "2d")]
pub struct Editor2d {
    pub title: &'static str,
    pub width: f32,
    pub height: f32,
    pub modules: &'static [EditorModule],
    pub setup: fn(&mut World),
}

#[cfg(feature = "2d")]
pub fn run_2d(editor: Editor2d) -> Result<(), winit::error::EventLoopError> {
    use tungstengine::runtime::d2::{App, WindowConfig};
    let mut world = World::new();
    world.insert_resource(WindowConfig {
        title: editor.title.into(),
        width: editor.width,
        height: editor.height,
        fullscreen: true,
    });
    world.insert_resource(Time::default());
    (editor.setup)(&mut world);
    install(&mut world, editor.modules);
    App::new(world, frame).run()
}

#[cfg(feature = "scene")]
pub fn run_3d(
    mut world: World,
    modules: &[EditorModule],
) -> Result<(), winit::error::EventLoopError> {
    install(&mut world, modules);
    tungstengine::runtime::d3::App::new(world, frame).run()
}

pub fn install(world: &mut World, modules: &[EditorModule]) {
    let mut shell = EditorShell::default();
    for m in modules {
        shell.add(m.name, m.frame);
    }
    world.insert_resource(shell);
}

pub fn frame(world: &mut World, ui: &mut UI) {
    let Ok(shell) = world.resource::<EditorShell>() else {
        return;
    };
    let Some(module) = shell.active() else {
        return;
    };
    let tabs: Vec<&'static str> = shell.modules.iter().map(|m| m.name).collect();
    let active = shell.active;
    let owner = shell.bar_owner;
    #[cfg(feature = "scene")]
    if owner.is_some() && owner != Some(active) {
        let mut menu = shell.menu;
        use crate::scene::menu;
        let list = menu::menus(&tabs, active, false);
        menu::block(ui, &list, &menu);
        (module.frame)(world, ui);
        let title = tabs[active];
        let picked = menu::bar(ui, &list, &mut menu, title, |c| {
            c == menu::Cmd::Mode(active)
        });
        if let Ok(s) = world.resource_mut::<EditorShell>() {
            s.menu = menu;
        }
        if let Some(menu::Cmd::Mode(i)) = picked {
            set_mode(world, i);
        }
        return;
    }
    (module.frame)(world, ui);
    if tabs.len() < 2 || owner.is_some() {
        return;
    }
    let w = tabs.len() as f32 * TAB_W;
    let r = Rect::new(ui.width - w - TAB_PAD, TAB_PAD, w, SHELL_H - TAB_PAD * 2.0).with_z(TAB_Z);
    ui.block_pointer(r);
    if let Some(i) = ui.add(
        Tabs::new(r, &tabs)
            .selected(active)
            .width(TAB_W)
            .id("editor-tabs"),
    ) && i != active
        && let Ok(s) = world.resource_mut::<EditorShell>()
    {
        s.active = i;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(_: &mut World, _: &mut UI) {}

    #[test]
    fn selects_modules_by_name() {
        let mut s = EditorShell::default();
        s.add("Scene", a).add("Data", a);
        assert_eq!(s.active().map(|m| m.name), Some("Scene"));
        assert!(s.select("Data"));
        assert_eq!(s.active().map(|m| m.name), Some("Data"));
        assert!(!s.select("Nope"));
    }
}
