//! Remote input capture, coordinate normalization, and Win32 `SendInput` injection.

use zeropulse_core::{InputEvent, Permission, PermissionError, SessionPermissions};

/// Errors produced by input injection or hook management.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum InputError {
    #[error("permission error: {0}")]
    Permission(#[from] PermissionError),

    #[error("input injection blocked: session is not E2EE authenticated")]
    UnauthenticatedSession,

    #[error("win32 SendInput failed")]
    SendInputFailed,
}

/// Normalizes viewport pointer coordinates `(vx, vy)` inside `(vw, vh)`
/// onto target screen coordinates `(sw, sh)`.
pub fn normalize_mouse_coords(
    vx: f32,
    vy: f32,
    vw: f32,
    vh: f32,
    sw: u32,
    sh: u32,
) -> (i32, i32) {
    if vw <= 0.0 || vh <= 0.0 || sw == 0 || sh == 0 {
        return (0, 0);
    }
    let nx = (vx / vw).clamp(0.0, 1.0);
    let ny = (vy / vh).clamp(0.0, 1.0);
    let x = (nx * (sw.saturating_sub(1)) as f32).round() as i32;
    let y = (ny * (sh.saturating_sub(1)) as f32).round() as i32;
    (x, y)
}

/// Converts screen pixel coordinates `(x, y)` on a `(sw, sh)` display
/// into Win32 `MOUSEEVENTF_ABSOLUTE` normalized coordinates `[0..=65535]`.
pub fn to_win32_absolute_coords(x: i32, y: i32, sw: u32, sh: u32) -> (i32, i32) {
    if sw <= 1 || sh <= 1 {
        return (0, 0);
    }
    let clamped_x = x.clamp(0, (sw - 1) as i32);
    let clamped_y = y.clamp(0, (sh - 1) as i32);
    let abs_x = ((clamped_x as i64 * 65535) / (sw - 1) as i64) as i32;
    let abs_y = ((clamped_y as i64 * 65535) / (sh - 1) as i64) as i32;
    (abs_x, abs_y)
}

/// Active monitor rectangle and full virtual desktop bounds in desktop pixel coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenBounds {
    pub monitor_left: i32,
    pub monitor_top: i32,
    pub monitor_width: u32,
    pub monitor_height: u32,
    pub virtual_left: i32,
    pub virtual_top: i32,
    pub virtual_width: u32,
    pub virtual_height: u32,
}

impl ScreenBounds {
    /// Creates bounds for a single primary monitor at `(0, 0)`.
    pub fn single(width: u32, height: u32) -> Self {
        Self {
            monitor_left: 0,
            monitor_top: 0,
            monitor_width: width,
            monitor_height: height,
            virtual_left: 0,
            virtual_top: 0,
            virtual_width: width,
            virtual_height: height,
        }
    }
}

/// Converts monitor-local pixel coordinates `(x, y)` into Win32
/// `MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK` normalized coordinates `[0..=65535]`.
pub fn to_win32_virtual_desktop_coords(x: i32, y: i32, bounds: ScreenBounds) -> (i32, i32) {
    let max_mx = bounds.monitor_width.saturating_sub(1) as i32;
    let max_my = bounds.monitor_height.saturating_sub(1) as i32;
    let desktop_x = bounds.monitor_left + x.clamp(0, max_mx);
    let desktop_y = bounds.monitor_top + y.clamp(0, max_my);
    let rel_x = desktop_x - bounds.virtual_left;
    let rel_y = desktop_y - bounds.virtual_top;
    to_win32_absolute_coords(rel_x, rel_y, bounds.virtual_width, bounds.virtual_height)
}

/// Maps common Windows Virtual-Key codes (including `Alt`, `Tab`, `Win`) to hardware scan codes.
pub fn vk_to_scancode(vk: u16) -> Option<u32> {
    match vk {
        0x08 => Some(0x0E), // Backspace
        0x09 => Some(0x0F), // Tab
        0x0D => Some(0x1C), // Enter
        0x10 => Some(0x2A), // Shift
        0x11 => Some(0x1D), // Ctrl
        0x12 => Some(0x38), // Alt
        0x1B => Some(0x01), // Escape
        0x20 => Some(0x39), // Space
        0x5B => Some(0xE05B), // Left Win (extended)
        0x5C => Some(0xE05C), // Right Win (extended)
        0x25 => Some(0xE04B), // Left
        0x26 => Some(0xE048), // Up
        0x27 => Some(0xE04D), // Right
        0x28 => Some(0xE050), // Down
        0x41..=0x5A => {
            // A-Z standard Set-1 scancodes
            const ALPHA_SCANCODES: [u32; 26] = [
                0x1E, 0x30, 0x2E, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32,
                0x31, 0x18, 0x19, 0x10, 0x13, 0x1F, 0x14, 0x16, 0x2F, 0x11, 0x2D, 0x15, 0x2C,
            ];
            Some(ALPHA_SCANCODES[(vk - 0x41) as usize])
        }
        0x30..=0x39 => {
            // 0-9
            let d = vk - 0x30;
            Some(if d == 0 { 0x0B } else { (d + 1) as u32 })
        }
        _ => None,
    }
}

/// Maps `egui::Key` (cross-platform Linux/X11/Wayland/Windows) to Windows Set-1 hardware scan codes.
/// Extended keys carry the `0xE0` prefix in the high byte (e.g., `0xE048` for ArrowUp).
pub fn egui_key_to_scancode(key: eframe::egui::Key) -> Option<u32> {
    use eframe::egui::Key;
    match key {
        Key::Escape => Some(0x01),
        Key::Num1 => Some(0x02),
        Key::Num2 => Some(0x03),
        Key::Num3 => Some(0x04),
        Key::Num4 => Some(0x05),
        Key::Num5 => Some(0x06),
        Key::Num6 => Some(0x07),
        Key::Num7 => Some(0x08),
        Key::Num8 => Some(0x09),
        Key::Num9 => Some(0x0A),
        Key::Num0 => Some(0x0B),
        Key::Minus => Some(0x0C),
        Key::Equals => Some(0x0D),
        Key::Backspace => Some(0x0E),
        Key::Tab => Some(0x0F),
        Key::Q => Some(0x10),
        Key::W => Some(0x11),
        Key::E => Some(0x12),
        Key::R => Some(0x13),
        Key::T => Some(0x14),
        Key::Y => Some(0x15),
        Key::U => Some(0x16),
        Key::I => Some(0x17),
        Key::O => Some(0x18),
        Key::P => Some(0x19),
        Key::OpenBracket => Some(0x1A),
        Key::CloseBracket => Some(0x1B),
        Key::Enter => Some(0x1C),
        Key::A => Some(0x1E),
        Key::S => Some(0x1F),
        Key::D => Some(0x20),
        Key::F => Some(0x21),
        Key::G => Some(0x22),
        Key::H => Some(0x23),
        Key::J => Some(0x24),
        Key::K => Some(0x25),
        Key::L => Some(0x26),
        Key::Semicolon => Some(0x27),
        Key::Quote => Some(0x28),
        Key::Backtick => Some(0x29),
        Key::Backslash => Some(0x2B),
        Key::Z => Some(0x2C),
        Key::X => Some(0x2D),
        Key::C => Some(0x2E),
        Key::V => Some(0x2F),
        Key::B => Some(0x30),
        Key::N => Some(0x31),
        Key::M => Some(0x32),
        Key::Comma => Some(0x33),
        Key::Period => Some(0x34),
        Key::Slash => Some(0x35),
        Key::Space => Some(0x39),
        Key::F1 => Some(0x3B),
        Key::F2 => Some(0x3C),
        Key::F3 => Some(0x3D),
        Key::F4 => Some(0x3E),
        Key::F5 => Some(0x3F),
        Key::F6 => Some(0x40),
        Key::F7 => Some(0x41),
        Key::F8 => Some(0x42),
        Key::F9 => Some(0x43),
        Key::F10 => Some(0x44),
        Key::F11 => Some(0x57),
        Key::F12 => Some(0x58),
        Key::Home => Some(0xE047),
        Key::ArrowUp => Some(0xE048),
        Key::PageUp => Some(0xE049),
        Key::ArrowLeft => Some(0xE04B),
        Key::ArrowRight => Some(0xE04D),
        Key::End => Some(0xE04F),
        Key::ArrowDown => Some(0xE050),
        Key::PageDown => Some(0xE051),
        Key::Insert => Some(0xE052),
        Key::Delete => Some(0xE053),
        _ => None,
    }
}

/// Coalesces consecutive [`InputEvent::MouseMove`] events while preserving ordering
/// relative to clicks, wheel, and keyboard events.
pub fn coalesce_input_events(events: Vec<InputEvent>) -> Vec<InputEvent> {
    let mut out = Vec::with_capacity(events.len());
    let mut pending_move: Option<InputEvent> = None;

    for ev in events {
        match ev {
            InputEvent::MouseMove { .. } => {
                pending_move = Some(ev);
            }
            other => {
                if let Some(mv) = pending_move.take() {
                    out.push(mv);
                }
                out.push(other);
            }
        }
    }

    if let Some(mv) = pending_move {
        out.push(mv);
    }
    out
}

/// Captures `egui` pointer and keyboard events within `viewport_rect` and converts
/// them into protocol [`InputEvent`]s normalized to `(remote_w, remote_h)`.
pub fn capture_viewport_input_events(
    ctx: &eframe::egui::Context,
    viewport_rect: eframe::egui::Rect,
    remote_w: u32,
    remote_h: u32,
) -> Vec<InputEvent> {
    use eframe::egui::{Event, PointerButton};

    let events = ctx.input(|i| i.events.clone());
    let mut out = Vec::new();
    let vw = viewport_rect.width().max(1.0);
    let vh = viewport_rect.height().max(1.0);

    for ev in events {
        match ev {
            Event::PointerMoved(pos) if viewport_rect.contains(pos) => {
                let (x, y) = normalize_mouse_coords(
                    pos.x - viewport_rect.min.x,
                    pos.y - viewport_rect.min.y,
                    vw,
                    vh,
                    remote_w,
                    remote_h,
                );
                out.push(InputEvent::MouseMove { x, y });
            }
            Event::PointerButton {
                pos,
                button,
                pressed,
                ..
            } if viewport_rect.contains(pos) => {
                let btn = match button {
                    PointerButton::Primary => 0,
                    PointerButton::Secondary => 1,
                    PointerButton::Middle => 2,
                    PointerButton::Extra1 => 3,
                    PointerButton::Extra2 => 4,
                };
                out.push(InputEvent::MouseButton {
                    button: btn,
                    pressed,
                });
            }
            Event::MouseWheel { delta, .. } => {
                let dx = delta.x.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
                let dy = delta.y.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
                if dx != 0 || dy != 0 {
                    out.push(InputEvent::MouseWheel {
                        delta_x: dx,
                        delta_y: dy,
                    });
                }
            }
            Event::Key { key, pressed, .. } => {
                if let Some(scan_code) = egui_key_to_scancode(key) {
                    out.push(InputEvent::Key { scan_code, pressed });
                }
            }
            _ => {}
        }
    }

    coalesce_input_events(out)
}

/// Abstraction over OS input injection for unit/integration testing.
pub trait InputInjector: Send {
    fn inject(&mut self, event: &InputEvent, screen_w: u32, screen_h: u32) -> Result<(), InputError>;

    /// Injects an `InputEvent` using full monitor and virtual desktop bounds.
    fn inject_with_bounds(
        &mut self,
        event: &InputEvent,
        bounds: ScreenBounds,
    ) -> Result<(), InputError> {
        self.inject(event, bounds.monitor_width, bounds.monitor_height)
    }
}

/// Security-gated input handler that enforces E2EE authentication and `Permission::ControlInput`.
pub struct GatedInputHandler<I: InputInjector> {
    injector: I,
    e2ee_authenticated: bool,
    bounds: ScreenBounds,
}

impl<I: InputInjector> GatedInputHandler<I> {
    pub fn new(injector: I, e2ee_authenticated: bool, screen_w: u32, screen_h: u32) -> Self {
        Self {
            injector,
            e2ee_authenticated,
            bounds: ScreenBounds::single(screen_w, screen_h),
        }
    }

    pub fn with_bounds(injector: I, e2ee_authenticated: bool, bounds: ScreenBounds) -> Self {
        Self {
            injector,
            e2ee_authenticated,
            bounds,
        }
    }

    pub fn set_screen_dimensions(&mut self, width: u32, height: u32) {
        self.bounds = ScreenBounds::single(width, height);
    }

    pub fn set_screen_bounds(&mut self, bounds: ScreenBounds) {
        self.bounds = bounds;
    }

    /// Injects an `InputEvent` only if the session is E2EE authenticated and `ControlInput` is granted.
    pub fn handle_event(
        &mut self,
        permissions: SessionPermissions,
        event: &InputEvent,
    ) -> Result<(), InputError> {
        if !self.e2ee_authenticated {
            return Err(InputError::UnauthenticatedSession);
        }
        permissions.require(Permission::ControlInput)?;
        self.injector.inject_with_bounds(event, self.bounds)
    }
}

/// No-op/recording injector for tests and non-Windows targets.
#[derive(Default)]
pub struct RecordingInputInjector {
    pub events: Vec<InputEvent>,
}

impl InputInjector for RecordingInputInjector {
    fn inject(&mut self, event: &InputEvent, _screen_w: u32, _screen_h: u32) -> Result<(), InputError> {
        self.events.push(event.clone());
        Ok(())
    }
}

/// Win32 `SendInput` implementation.
#[cfg(windows)]
#[derive(Default)]
pub struct Win32InputInjector;

#[cfg(windows)]
impl InputInjector for Win32InputInjector {
    fn inject(&mut self, event: &InputEvent, screen_w: u32, screen_h: u32) -> Result<(), InputError> {
        self.inject_with_bounds(event, ScreenBounds::single(screen_w, screen_h))
    }

    fn inject_with_bounds(
        &mut self,
        event: &InputEvent,
        bounds: ScreenBounds,
    ) -> Result<(), InputError> {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
            KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL,
            MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
            MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
            MOUSEEVENTF_WHEEL, MOUSEINPUT,
        };

        let mut input = INPUT::default();
        match *event {
            InputEvent::MouseMove { x, y } => {
                let (dx, dy) = to_win32_virtual_desktop_coords(x, y, bounds);
                input.r#type = INPUT_MOUSE;
                input.Anonymous = INPUT_0 {
                    mi: MOUSEINPUT {
                        dx,
                        dy,
                        mouseData: 0,
                        dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                };
            }
            InputEvent::MouseButton { button, pressed } => {
                let flag = match (button, pressed) {
                    (0, true) => MOUSEEVENTF_LEFTDOWN,
                    (0, false) => MOUSEEVENTF_LEFTUP,
                    (1, true) => MOUSEEVENTF_RIGHTDOWN,
                    (1, false) => MOUSEEVENTF_RIGHTUP,
                    (2, true) => MOUSEEVENTF_MIDDLEDOWN,
                    (2, false) => MOUSEEVENTF_MIDDLEUP,
                    _ => return Ok(()),
                };
                input.r#type = INPUT_MOUSE;
                input.Anonymous = INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: 0,
                        dy: 0,
                        mouseData: 0,
                        dwFlags: flag,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                };
            }
            InputEvent::MouseWheel { delta_x, delta_y } => {
                let (flags, data) = if delta_y != 0 {
                    (MOUSEEVENTF_WHEEL, (delta_y as i32) * 120)
                } else {
                    (MOUSEEVENTF_HWHEEL, (delta_x as i32) * 120)
                };
                input.r#type = INPUT_MOUSE;
                input.Anonymous = INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: 0,
                        dy: 0,
                        mouseData: data as u32,
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                };
            }
            InputEvent::Key { scan_code, pressed } => {
                let mut flags = KEYEVENTF_SCANCODE;
                if !pressed {
                    flags |= KEYEVENTF_KEYUP;
                }
                if (scan_code & 0xE000) == 0xE000 {
                    flags |= KEYEVENTF_EXTENDEDKEY;
                }
                input.r#type = INPUT_KEYBOARD;
                input.Anonymous = INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: Default::default(),
                        wScan: (scan_code & 0xFF) as u16,
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                };
            }
        }

        let sent = unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
        if sent == 1 {
            Ok(())
        } else {
            Err(InputError::SendInputFailed)
        }
    }
}

/// Tracks whether global Windows shortcut capture (`Alt+Tab`, `Win`) is armed
/// when the remote viewport is focused.
#[derive(Debug, Default)]
pub struct GlobalShortcutGuard {
    active: bool,
}

impl GlobalShortcutGuard {
    pub fn set_viewport_focused(&mut self, focused: bool) {
        self.active = focused;
    }

    pub fn is_active(&self) -> bool {
        self.active
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesces_consecutive_mouse_moves_around_clicks() {
        let raw = vec![
            InputEvent::MouseMove { x: 10, y: 10 },
            InputEvent::MouseMove { x: 20, y: 20 },
            InputEvent::MouseMove { x: 30, y: 30 },
            InputEvent::MouseButton {
                button: 0,
                pressed: true,
            },
            InputEvent::MouseMove { x: 40, y: 40 },
            InputEvent::MouseMove { x: 50, y: 50 },
        ];
        let coalesced = coalesce_input_events(raw);
        assert_eq!(
            coalesced,
            vec![
                InputEvent::MouseMove { x: 30, y: 30 },
                InputEvent::MouseButton {
                    button: 0,
                    pressed: true,
                },
                InputEvent::MouseMove { x: 50, y: 50 },
            ]
        );
    }

    #[test]
    fn virtual_desktop_coords_primary_only_matches_absolute() {
        let bounds = ScreenBounds::single(1920, 1080);
        assert_eq!(to_win32_virtual_desktop_coords(0, 0, bounds), (0, 0));
        assert_eq!(
            to_win32_virtual_desktop_coords(1919, 1079, bounds),
            (65535, 65535)
        );
    }

    #[test]
    fn virtual_desktop_coords_second_monitor_right_of_primary() {
        let bounds = ScreenBounds {
            monitor_left: 1920,
            monitor_top: 0,
            monitor_width: 1920,
            monitor_height: 1080,
            virtual_left: 0,
            virtual_top: 0,
            virtual_width: 3840,
            virtual_height: 1080,
        };
        let (dx_min, dy_min) = to_win32_virtual_desktop_coords(0, 0, bounds);
        assert!(dx_min > 32767, "expected x in right half of virtual desktop, got {dx_min}");
        assert_eq!(dy_min, 0);
        assert_eq!(
            to_win32_virtual_desktop_coords(1919, 1079, bounds),
            (65535, 65535)
        );
    }

    #[test]
    fn virtual_desktop_coords_second_monitor_left_of_primary_negative_origin() {
        // Second monitor (1280x720) placed to the left of primary (1920x1080)
        let bounds = ScreenBounds {
            monitor_left: -1280,
            monitor_top: 0,
            monitor_width: 1280,
            monitor_height: 720,
            virtual_left: -1280,
            virtual_top: 0,
            virtual_width: 3200,
            virtual_height: 1080,
        };
        assert_eq!(to_win32_virtual_desktop_coords(0, 0, bounds), (0, 0));
        let (dx_max, dy_max) = to_win32_virtual_desktop_coords(1279, 719, bounds);
        // 1279 / 3199 * 65535 = 26201, 719 / 1079 * 65535 = 43669
        assert_eq!((dx_max, dy_max), (26201, 43669));
    }

    #[test]
    fn virtual_desktop_coords_clamps_out_of_range_local_pointer() {
        let bounds = ScreenBounds {
            monitor_left: 1920,
            monitor_top: 0,
            monitor_width: 1920,
            monitor_height: 1080,
            virtual_left: 0,
            virtual_top: 0,
            virtual_width: 3840,
            virtual_height: 1080,
        };
        assert_eq!(
            to_win32_virtual_desktop_coords(-50, -20, bounds),
            to_win32_virtual_desktop_coords(0, 0, bounds)
        );
        assert_eq!(
            to_win32_virtual_desktop_coords(5000, 3000, bounds),
            (65535, 65535)
        );
    }
}
