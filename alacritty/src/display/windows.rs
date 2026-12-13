use std::cell::Cell;
use std::rc::Rc;

use winit::event::ElementState;
use winit::event_loop::EventLoopProxy;

use crate::config::window::{Borderless, WindowConfig};
use crate::display::window::Window;
use crate::event::Event;

mod native;
mod paint;

use native::{Frame, watch_display_changes};
pub use native::restore_transparency;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct TitleLayout {
    width: f32,
    height: f32,
    button_width: f32,
}

impl TitleLayout {
    fn controls_start(self) -> f32 {
        self.width - 3. * self.button_width
    }

    fn control_at(self, x: f64, y: f64) -> Option<CaptionButton> {
        if !(0. ..f64::from(self.height)).contains(&y)
            || !(f64::from(self.controls_start())..f64::from(self.width)).contains(&x)
        {
            return None;
        }
        let index = ((x - f64::from(self.controls_start())) / f64::from(self.button_width)) as usize;
        CaptionButton::ALL.get(index).copied()
    }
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

    pub fn update_config(&mut self, window: &Window, config: &WindowConfig) -> bool {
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
        changed || enabled
    }

    pub fn height(&self, window: &Window, config: &Borderless, height: f32) -> f32 {
        if !self.enabled || window.is_fullscreen() {
            return 0.;
        }
        (f32::from(config.title_bar.height.clamp(24, 96)) * window.scale_factor as f32)
            .round()
            .min((height - 1.).max(0.))
    }

    pub fn move_pointer(&mut self, x: f64, y: f64) -> (bool, bool) {
        let layout = self.layout.get();
        let hovered = layout.control_at(x, y);
        let redraw = self.hovered != hovered;
        self.hovered = hovered;
        let inside_bar = (0. ..f64::from(layout.height)).contains(&y);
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
        let layout = TitleLayout { width: 600., height: 32., button_width: 46. };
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
        chrome.layout.set(TitleLayout { width: 300., height: 32., button_width: 40. });
        chrome.move_pointer(290., 16.);
        assert_eq!(chrome.mouse_input(ElementState::Pressed, true), (true, None));
        chrome.move_pointer(250., 16.);
        assert_eq!(chrome.mouse_input(ElementState::Released, true), (true, None));
        assert_eq!(chrome.mouse_input(ElementState::Pressed, true), (true, None));
        assert_eq!(chrome.mouse_input(ElementState::Released, true), (true, Some(CaptionButton::Maximize)));
    }
}
