use eframe::{EframeWinitApplication, UserEvent, egui};
use std::cell::RefCell;
use winit::{
    application::ApplicationHandler,
    event::{DeviceEvent, DeviceId, StartCause, WindowEvent},
    event_loop::ActiveEventLoop,
    keyboard::{KeyCode, PhysicalKey},
    window::WindowId,
};

// USB HID keyboard page, starting at usage 0x04. Fn is usually handled in firmware.
fn usage(key: KeyCode) -> Option<u16> {
    use KeyCode::*;
    #[rustfmt::skip]
    const KEYS: &[KeyCode] = &[
        KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM,
        KeyN, KeyO, KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ,
        Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9, Digit0,
        Enter, Escape, Backspace, Tab, Space, Minus, Equal, BracketLeft, BracketRight,
        Backslash, Semicolon, Quote, Backquote, Comma, Period, Slash, CapsLock,
        F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12, PrintScreen, ScrollLock, Pause,
        Insert, Home, PageUp, Delete, End, PageDown, ArrowRight, ArrowLeft, ArrowDown, ArrowUp,
        NumLock, NumpadDivide, NumpadMultiply, NumpadSubtract, NumpadAdd, NumpadEnter,
        Numpad1, Numpad2, Numpad3, Numpad4, Numpad5, Numpad6, Numpad7, Numpad8, Numpad9,
        Numpad0, NumpadDecimal, IntlBackslash, ContextMenu,
    ];
    let modifiers = [
        ControlLeft,
        ShiftLeft,
        AltLeft,
        SuperLeft,
        ControlRight,
        ShiftRight,
        AltRight,
        SuperRight,
    ];
    if let Some(i) = modifiers.iter().position(|k| *k == key) {
        return Some(0xe0 + i as u16);
    }
    // Usage 0x32 (non-US #) has no separate winit code.
    KEYS.iter().position(|k| *k == key).map(|i| {
        let code = 4 + i as u16;
        if code >= 0x32 { code + 1 } else { code }
    })
}

#[derive(Default)]
struct Tester {
    context: Option<egui::Context>,
    events: Vec<(u16, bool)>,
}
thread_local! { static TESTER: RefCell<Tester> = RefCell::default(); }

pub fn take(ctx: &egui::Context) -> Vec<(u16, bool)> {
    TESTER.with_borrow_mut(|tester| {
        tester.context = Some(ctx.clone());
        std::mem::take(&mut tester.events)
    })
}

pub struct Window(pub EframeWinitApplication<'static>);

impl ApplicationHandler<UserEvent> for Window {
    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let redraw = matches!(event, WindowEvent::RedrawRequested);
        TESTER.with_borrow_mut(|tester| match &event {
            WindowEvent::RedrawRequested => tester.context = None,
            WindowEvent::Focused(false) => *tester = Tester::default(),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if !event.repeat => {
                if let Some(ctx) = &tester.context
                    && let PhysicalKey::Code(key) = event.physical_key
                {
                    tester
                        .events
                        .push((usage(key).unwrap_or_default(), event.state.is_pressed()));
                    ctx.request_repaint();
                }
            }
            _ => {}
        });
        self.0.window_event(el, id, event);
        if redraw {
            TESTER.with_borrow_mut(|tester| tester.events.clear());
        }
    }
    fn resumed(&mut self, el: &ActiveEventLoop) {
        self.0.resumed(el);
    }
    fn suspended(&mut self, el: &ActiveEventLoop) {
        self.0.suspended(el);
    }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        self.0.about_to_wait(el);
    }
    fn exiting(&mut self, el: &ActiveEventLoop) {
        self.0.exiting(el);
    }
    fn new_events(&mut self, el: &ActiveEventLoop, cause: StartCause) {
        self.0.new_events(el, cause);
    }
    fn user_event(&mut self, el: &ActiveEventLoop, event: UserEvent) {
        self.0.user_event(el, event);
    }
    fn device_event(&mut self, el: &ActiveEventLoop, id: DeviceId, event: DeviceEvent) {
        self.0.device_event(el, id, event);
    }
    fn memory_warning(&mut self, el: &ActiveEventLoop) {
        self.0.memory_warning(el);
    }
}

#[test]
fn distinguishes_physical_keys() {
    use KeyCode::*;
    for (key, code) in [
        (ShiftLeft, 0xe1),
        (ShiftRight, 0xe5),
        (CapsLock, 0x39),
        (PrintScreen, 0x46),
        (ContextMenu, 0x65),
        (NumpadEnter, 0x58),
        (Enter, 0x28),
        (Digit1, 0x1e),
        (Numpad1, 0x59),
    ] {
        assert_eq!(usage(key), Some(code));
    }
}
