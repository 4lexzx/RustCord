//! RustCord's scroll areas: egui's, scrolled the way Discord's are.
//!
//! egui lets any mouse button drag a list's content along, and lets it glide
//! on after a quick flick. That is meant for touch screens; with a mouse it
//! made a click on a list (with the slightest move) start it scrolling.
//! Discord scrolls with the wheel, the scrollbar, the keyboard and fingers,
//! so a drag scrolls here only while the input is a touch screen's.
//!
//! Every scroll area is made here (clippy.toml disallows egui's own
//! constructors elsewhere).

#![allow(clippy::disallowed_methods)]

use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::{Event, RawInput, ScrollArea};

/// The last pointer input came from a touch screen.
static TOUCH: AtomicBool = AtomicBool::new(false);

/// From the raw input hook, before the frame: a frame with touches switches
/// dragging on; one with mouse input and no touch switches it off. (egui-winit
/// sends a touch as touch events plus a pretend mouse in the same frame.) It
/// stays as it was in between, so a flicked list glides on after the finger
/// lifts.
pub fn note_input(raw: &RawInput) {
    let mut mouse = false;
    for e in &raw.events {
        match e {
            Event::Touch { .. } => {
                TOUCH.store(true, Ordering::Relaxed);
                return;
            }
            Event::PointerMoved(_) | Event::PointerButton { .. } | Event::MouseWheel { .. } => mouse = true,
            _ => {}
        }
    }
    if mouse {
        TOUCH.store(false, Ordering::Relaxed);
    }
}

fn touch() -> bool {
    TOUCH.load(Ordering::Relaxed)
}

/// A list that scrolls up and down.
pub fn vertical() -> ScrollArea {
    ScrollArea::vertical().drag_to_scroll(touch())
}

/// A row that scrolls sideways.
pub fn horizontal() -> ScrollArea {
    ScrollArea::horizontal().drag_to_scroll(touch())
}

/// Something that scrolls both ways.
pub fn both() -> ScrollArea {
    ScrollArea::both().drag_to_scroll(touch())
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{pos2, Modifiers, PointerButton, TouchDeviceId, TouchId, TouchPhase};

    fn frame(events: Vec<Event>) {
        note_input(&RawInput { events, ..Default::default() });
    }

    #[test]
    fn only_a_touch_screen_drags_lists() {
        let at = pos2(10.0, 10.0);
        let click = Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
        frame(vec![click.clone()]);
        assert!(!touch());
        let finger = Event::Touch { device_id: TouchDeviceId(1), id: TouchId(1), phase: TouchPhase::Start, pos: at, force: None };
        // (With the pretend mouse egui-winit adds.)
        frame(vec![finger, Event::PointerMoved(at), click.clone()]);
        assert!(touch());
        // Nothing new: a flicked list glides on.
        frame(vec![]);
        assert!(touch());
        frame(vec![Event::PointerMoved(pos2(20.0, 20.0))]);
        assert!(!touch());
    }
}
