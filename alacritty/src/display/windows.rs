use std::cell::Cell;
use std::rc::Rc;

use winit::event::ElementState;
use winit::event_loop::EventLoopProxy;

use crate::config::window::{Borderless, WindowConfig};
use crate::display::window::Window;
use crate::event::Event;

mod geometry;
mod native;
mod paint;
mod palette;

pub use native::restore_transparency;
use native::{Frame, watch_display_changes};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct TitleLayout {
    width: f32,
    height: f32,
    button_width: f32,
    outer_height: f32,
    edge: f32,
    radius: f32,
    grip: f32,
    top_grip: f32,
    control_margin: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptionButton {
    Minimize,
    Maximize,
    Close,
}

impl CaptionButton {
    const ALL: [Self; 3] = [Self::Minimize, Self::Maximize, Self::Close];
}

pub struct Chrome {
    enabled: bool,
    layout: Rc<Cell<TitleLayout>>,
    frame: Option<Frame>,
    hovered: Option<CaptionButton>,
    pressed: Option<CaptionButton>,
}

impl Chrome {
    pub fn new(enabled: bool) -> Self {
        Self { enabled, layout: Rc::default(), frame: None, hovered: None, pressed: None }
    }

    pub fn watch_display_changes(&self, window: &Window, proxy: EventLoopProxy<Event>) {
        watch_display_changes(window, proxy, self.layout.clone());
    }

    pub fn update_config(
        &mut self,
        window: &Window,
        old: &Borderless,
        config: &WindowConfig,
    ) -> bool {
        let before = Self::insets(window, old, (f32::MAX, f32::MAX));
        let after = Self::insets(window, &config.borderless, (f32::MAX, f32::MAX));
        let mut size = window.inner_size();
        let enabled = config.borderless.enabled;
        let changed = self.enabled != enabled;
        if changed {
            self.enabled = enabled;
            self.layout.set(TitleLayout::default());
            self.hovered = None;
            self.pressed = None;
            if !enabled {
                self.reset_frame(window);
            }
            window.update_decorations(config);
        }
        if before != after && !window.is_maximized() && !window.is_fullscreen() {
            let edge_delta = 2 * (after.1 as i32 - before.1 as i32);
            size.width = size.width.saturating_add_signed(edge_delta).max(1);
            let dy = edge_delta + after.0 as i32 - before.0 as i32;
            size.height = size.height.saturating_add_signed(dy).max(1);
            window.request_inner_size(size);
        }
        changed || enabled
    }

    pub fn move_pointer(&mut self, x: f64, y: f64) -> (bool, bool) {
        let layout = self.layout.get();
        let hovered = layout.control_at(x, y);
        let redraw = self.hovered != hovered;
        self.hovered = hovered;
        let inside_bar = (0. ..f64::from(layout.edge + layout.height)).contains(&y);
        (inside_bar, redraw)
    }

    pub fn pointer_left(&mut self) -> bool {
        self.hovered.take().is_some()
    }

    pub fn mouse_input(
        &mut self,
        state: ElementState,
        left: bool,
    ) -> (bool, Option<CaptionButton>) {
        if !left {
            return (self.hovered.is_some(), None);
        }

        match state {
            ElementState::Pressed => {
                self.pressed = self.hovered;
                (self.pressed.is_some(), None)
            },
            ElementState::Released => {
                let pressed = self.pressed.take();
                let action = pressed.filter(|_| pressed == self.hovered);
                (pressed.is_some(), action)
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caption_controls_follow_the_right_edge() {
        let layout =
            TitleLayout { width: 600., height: 32., button_width: 46., ..Default::default() };
        assert_eq!(layout.control_at(461., 1.), None);
        assert_eq!(layout.control_at(462., 1.), Some(CaptionButton::Minimize));
        assert_eq!(layout.control_at(508., 1.), Some(CaptionButton::Maximize));
        assert_eq!(layout.control_at(554., 1.), Some(CaptionButton::Close));
        assert_eq!(layout.control_at(599., 32.), None);
        assert_eq!(layout.control_at(600., 1.), None);
    }

    #[test]
    fn caption_click_requires_press_and_release_on_the_same_control() {
        let mut chrome = Chrome::new(true);
        chrome.layout.set(TitleLayout {
            width: 300.,
            height: 32.,
            button_width: 40.,
            ..Default::default()
        });
        chrome.move_pointer(290., 16.);
        assert_eq!(chrome.mouse_input(ElementState::Pressed, true), (true, None));
        chrome.move_pointer(250., 16.);
        assert_eq!(chrome.mouse_input(ElementState::Released, true), (true, None));
        assert_eq!(chrome.mouse_input(ElementState::Pressed, true), (true, None));
        assert_eq!(
            chrome.mouse_input(ElementState::Released, true),
            (true, Some(CaptionButton::Maximize))
        );
    }
}
