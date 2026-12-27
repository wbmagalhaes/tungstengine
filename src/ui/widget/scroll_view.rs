use std::hash::Hash;

use crate::animation::Ease;
use crate::ui::immediate::{UI, key_hash};
use crate::ui::rect::Rect;
use crate::ui::style::Transition;
use crate::ui::widget::Widget;

const BAR_WIDTH: f32 = 4.0;
const BAR_MARGIN: f32 = 3.0;
const MIN_THUMB: f32 = 30.0;
const THUMB_ALPHA: f32 = 0.75;
const BAR_FADE: Transition = Transition::new(0.12, Ease::OutCubic).exit(0.35, Ease::InOutQuad);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ScrollAxis {
    #[default]
    Vertical,
    Horizontal,
    Both,
}

pub struct ScrollView<'a, F> {
    rect: Rect,
    id: u64,
    content: &'a mut (f32, f32),
    axis: ScrollAxis,
    grab: bool,
    body: F,
}

impl<'a, F: FnOnce(&mut UI, (f32, f32)) -> (f32, f32)> ScrollView<'a, F> {
    pub fn new(rect: Rect, id: impl Hash, content: &'a mut (f32, f32), body: F) -> Self {
        ScrollView {
            rect,
            id: key_hash(id),
            content,
            axis: ScrollAxis::Vertical,
            grab: false,
            body,
        }
    }

    pub fn axis(mut self, axis: ScrollAxis) -> Self {
        self.axis = axis;
        self
    }

    pub fn grab(mut self) -> Self {
        self.grab = true;
        self
    }
}

fn thumb(ui: &mut UI, track: Rect, offset: f32, max: f32, content: f32, shown: f32, across: bool) {
    let long = if across { track.w } else { track.h };
    let size = (long * long / content).max(MIN_THUMB);
    let at = offset / max * (long - size);
    let rect = if across {
        Rect::new(track.x + at, track.y, size, BAR_WIDTH)
    } else {
        Rect::new(track.x, track.y + at, BAR_WIDTH, size)
    };
    let color = ui.theme.accent.with_alpha(THUMB_ALPHA * shown);
    ui.fill_round(rect.with_z(track.z), color, BAR_WIDTH / 2.0);
}

impl UI {
    pub fn scroll_y(&mut self, id: impl Hash, view: Rect, content_h: f32) -> f32 {
        let key = key_hash(id);
        let offset = self
            .scroll_view(key, view, (view.w, content_h), (false, true))
            .1;
        let max = (content_h - view.h).max(0.0);
        let hover = view.contains(self.cursor());
        let target = f32::from(u8::from(hover && max > 0.0));
        let shown = self.transition((key, "bar"), target, BAR_FADE);
        if shown > 0.0 && max > 0.0 {
            let x = view.x + view.w - BAR_MARGIN - BAR_WIDTH;
            let track = Rect::new(x, view.y, BAR_WIDTH, view.h).with_z(view.z + 0.2);
            thumb(self, track, offset, max, content_h, shown, false);
        }
        offset
    }
}

impl<F: FnOnce(&mut UI, (f32, f32)) -> (f32, f32)> Widget for ScrollView<'_, F> {
    type Out = (f32, f32);

    fn render(self, ui: &mut UI) -> (f32, f32) {
        let t = ui.theme;
        let r = self.rect;
        let horizontal = self.axis != ScrollAxis::Vertical;
        let vertical = self.axis != ScrollAxis::Horizontal;
        if self.grab {
            ui.grab_scroll(self.id, r, (horizontal, vertical));
        }
        let offset = ui.scroll_view(self.id, r, *self.content, (horizontal, vertical));
        let origin = (r.x - offset.0, r.y - offset.1);
        ui.push_clip_round(r, t.border_radius);
        let end = (self.body)(ui, origin);
        ui.pop_clip();
        *self.content = ((end.0 - origin.0).max(0.0), (end.1 - origin.1).max(0.0));

        let (width, height) = *self.content;
        let max_x = if horizontal {
            (width - r.w).max(0.0)
        } else {
            0.0
        };
        let max_y = if vertical {
            (height - r.h).max(0.0)
        } else {
            0.0
        };
        let target = f32::from(u8::from(
            r.contains(ui.cursor()) && (max_x > 0.0 || max_y > 0.0),
        ));
        let shown = ui.transition((self.id, "bar"), target, BAR_FADE);
        if shown > 0.0 {
            let z = r.z + 0.2;
            if max_y > 0.0 {
                let x = r.x + r.w - BAR_MARGIN - BAR_WIDTH;
                let track = Rect::new(x, r.y, BAR_WIDTH, r.h).with_z(z);
                thumb(ui, track, offset.1, max_y, height, shown, false);
            }
            if max_x > 0.0 {
                let y = r.y + r.h - BAR_MARGIN - BAR_WIDTH;
                let track = Rect::new(r.x, y, r.w, BAR_WIDTH).with_z(z);
                thumb(ui, track, offset.0, max_x, width, shown, true);
            }
        }
        offset
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Pointer;

    fn frame(ui: &mut UI, content: &mut (f32, f32), axis: ScrollAxis, wheel: f32) -> (f32, f32) {
        let pointer = Pointer {
            pos: (10.0, 10.0),
            wheel,
            ..Default::default()
        };
        ui.begin(800.0, 600.0, 0.016, pointer);
        let area = Rect::new(0.0, 0.0, 100.0, 100.0);
        let view = ScrollView::new(area, "s", content, |_, at| (at.0 + 300.0, at.1 + 400.0));
        ui.add(view.axis(axis))
    }

    #[test]
    fn vertical_learns_its_size_and_stays_in_limits() {
        let mut ui = UI::new();
        let mut content = (0.0, 0.0);
        frame(&mut ui, &mut content, ScrollAxis::Vertical, 0.0);
        assert_eq!(content, (300.0, 400.0));
        assert_eq!(
            frame(&mut ui, &mut content, ScrollAxis::Vertical, -1.0),
            (0.0, 60.0)
        );
        assert_eq!(
            frame(&mut ui, &mut content, ScrollAxis::Vertical, -100.0),
            (0.0, 300.0)
        );
    }

    #[test]
    fn horizontal_uses_the_wheel_sideways() {
        let mut ui = UI::new();
        let mut content = (0.0, 0.0);
        frame(&mut ui, &mut content, ScrollAxis::Horizontal, 0.0);
        assert_eq!(
            frame(&mut ui, &mut content, ScrollAxis::Horizontal, -1.0),
            (60.0, 0.0)
        );
    }

    #[test]
    fn both_scrolls_down_unless_shift_is_held() {
        let mut ui = UI::new();
        let mut content = (0.0, 0.0);
        frame(&mut ui, &mut content, ScrollAxis::Both, 0.0);
        assert_eq!(
            frame(&mut ui, &mut content, ScrollAxis::Both, -1.0),
            (0.0, 60.0)
        );
        ui.set_edit(crate::ui::input::EditInput {
            shift: true,
            ..Default::default()
        });
        let pointer = Pointer {
            pos: (10.0, 10.0),
            wheel: -1.0,
            ..Default::default()
        };
        ui.begin(800.0, 600.0, 0.016, pointer);
        ui.set_edit(crate::ui::input::EditInput {
            shift: true,
            ..Default::default()
        });
        let area = Rect::new(0.0, 0.0, 100.0, 100.0);
        let view = ScrollView::new(area, "s", &mut content, |_, at| {
            (at.0 + 300.0, at.1 + 400.0)
        });
        assert_eq!(ui.add(view.axis(ScrollAxis::Both)), (60.0, 60.0));
    }

    fn grabbed(
        ui: &mut UI,
        content: &mut (f32, f32),
        y: f32,
        (down, up): (bool, bool),
    ) -> (f32, bool) {
        let pointer = Pointer {
            pos: (10.0, y),
            pressed: down,
            held: !up,
            released: up,
            ..Default::default()
        };
        ui.begin(800.0, 600.0, 0.016, pointer);
        let area = Rect::new(0.0, 0.0, 100.0, 100.0);
        let mut clicked = false;
        let view = ScrollView::new(area, "s", content, |ui, at| {
            let item = Rect::new(at.0, at.1, 80.0, 400.0);
            clicked = ui.interact(item, "item").clicked;
            (at.0 + 100.0, at.1 + 400.0)
        });
        let offset = ui.add(view.grab()).1;
        (offset, clicked)
    }

    #[test]
    fn dragging_the_content_scrolls_it_and_is_not_a_click() {
        let mut ui = UI::new();
        let mut content = (100.0, 400.0);
        grabbed(&mut ui, &mut content, 90.0, (true, false));
        grabbed(&mut ui, &mut content, 80.0, (false, false));
        let (offset, _) = grabbed(&mut ui, &mut content, 30.0, (false, false));
        assert_eq!(offset, 50.0);
        assert_eq!(
            grabbed(&mut ui, &mut content, 30.0, (false, true)),
            (50.0, false)
        );
    }

    #[test]
    fn a_still_press_on_grabbable_content_is_a_click() {
        let mut ui = UI::new();
        let mut content = (100.0, 400.0);
        grabbed(&mut ui, &mut content, 50.0, (true, false));
        grabbed(&mut ui, &mut content, 52.0, (false, false));
        assert_eq!(
            grabbed(&mut ui, &mut content, 52.0, (false, true)),
            (0.0, true)
        );
    }
}
