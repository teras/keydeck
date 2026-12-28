// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025 Panayotis Katsaloulis

use crate::keyboard_wayland::WaylandKeyboardSession;
use crate::platform::process_escape_sequences;
use crate::session::{detect_session_type, SessionType};
use std::env;
use std::sync::atomic::{AtomicBool, Ordering};
use std::str::FromStr;
use std::sync::Mutex;
use std::{thread, time::Duration};
use strum::{Display, EnumString};
use x11rb::protocol::xproto::{GetKeyboardMappingReply, Keycode, Keysym};
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{
    connection::Connection,
    protocol::{xproto::ConnectionExt, xtest},
    rust_connection::RustConnection,
    NONE,
};

const KEY_PRESS: u8 = 2;
const KEY_RELEASE: u8 = 3;

/// An empty keysym slot in a keyboard mapping row.
const NO_SYMBOL: Keysym = 0;

/// Delay in milliseconds between key press/release events.
/// This ensures the X server has time to process each key event properly.
/// Reducing this value makes key sending faster but may cause issues on slower systems.
const KEY_EVENT_DELAY_MS: u64 = 5;

// --- Dispatch layer ---

enum KeyboardBackend {
    X11,
    Wayland(WaylandKeyboardSession),
}

/// The backend in use, chosen on first keystroke. Held in a `Mutex<Option<_>>`
/// rather than a `LazyLock` so that a choice is never permanent: a portal
/// session can be revoked and an X server can go away, and in both cases the
/// next keystroke should pick a backend again instead of failing forever. The
/// lock also serialises key delivery, which is what we want anyway — two
/// devices typing into the same session at once would interleave keystrokes.
static KEYBOARD: Mutex<Option<KeyboardBackend>> = Mutex::new(None);

/// Whether an X display is reachable at all. Without `DISPLAY` the X11 backend
/// can only fail, so there is no point in falling back to it.
fn x11_available() -> bool {
    env::var_os("DISPLAY").is_some()
}

/// Whether a thread is choosing the backend now. Looked at and changed only with `KEYBOARD` locked.
static OPENING: AtomicBool = AtomicBool::new(false);

/// Whether keys can be sent at once. On Wayland the user is asked first, which may take as long as they like: that is waited for
/// on a thread, and `done` is told how it ended. Who asks meanwhile is told by the same end.
pub fn keyboard_ready(done: impl FnOnce(Option<String>) + Send + 'static) -> bool {
    let backend = KEYBOARD.lock().unwrap_or_else(|e| e.into_inner());
    if backend.is_some() || detect_session_type() != SessionType::Wayland {
        return true;
    }
    if !OPENING.swap(true, Ordering::Relaxed) {
        std::thread::spawn(move || {
            let chosen = select_backend(); // without the lock
            let mut backend = KEYBOARD.lock().unwrap_or_else(|e| e.into_inner());
            let error = match chosen {
                Ok(b) => { *backend = Some(b); None }
                Err(e) => Some(e),
            };
            OPENING.store(false, Ordering::Relaxed);
            drop(backend);
            done(error);
        });
    }
    false
}

fn select_backend() -> Result<KeyboardBackend, String> {
    if detect_session_type() == SessionType::Wayland {
        match WaylandKeyboardSession::new() {
            Ok(session) => {
                info_log!("Using Wayland RemoteDesktop portal for keyboard input");
                return Ok(KeyboardBackend::Wayland(session));
            }
            Err(e) if x11_available() => warn_log!(
                "Wayland RemoteDesktop portal unavailable ({}), falling back to X11/XWayland - \
                 native Wayland windows will not receive keys",
                e
            ),
            Err(e) => {
                return Err(format!(
                    "Wayland RemoteDesktop portal unavailable and no X display to fall back to: {}",
                    e
                ))
            }
        }
    } else if !x11_available() {
        return Err(
            "No keyboard backend: the session looks like X11 but DISPLAY is not set".to_string(),
        );
    }
    info_log!("Using X11 XTest for keyboard input");
    Ok(KeyboardBackend::X11)
}

/// Runs `action` on the active backend, selecting one on first use.
///
/// A failure discards the backend so the next call selects again, and a failed
/// Wayland portal is retried through X11 right away: the portal session is the
/// fragile part (it dies when the user revokes the Remote Control grant, or
/// when xdg-desktop-portal restarts), while XWayland is nearly always there as
/// a degraded path.
fn with_backend(action: impl Fn(&KeyboardBackend) -> Result<(), String>) -> Result<(), String> {
    let mut backend = KEYBOARD
        .lock()
        .map_err(|e| format!("Keyboard backend lock poisoned: {}", e))?;
    if backend.is_none() {
        *backend = Some(select_backend()?);
    }

    let active = backend.as_ref().expect("backend selected above");
    let was_wayland = matches!(active, KeyboardBackend::Wayland(_));
    let error = match action(active) {
        Ok(()) => return Ok(()),
        Err(e) => e,
    };

    *backend = None;
    if !was_wayland || !x11_available() {
        return Err(error);
    }

    warn_log!(
        "Wayland keyboard input failed ({}), retrying through X11/XWayland",
        error
    );
    let result = action(&KeyboardBackend::X11);
    if result.is_ok() {
        *backend = Some(KeyboardBackend::X11);
    }
    result
}

/// The keys of a combination, the ones that a sign needs (Shift for "?") before it. A letter is its key, whatever its case.
pub(crate) fn parts<K: PartialEq + Copy>(combination: &str, shifts: &[K], sign: impl Fn(char) -> Result<(K, bool), String>, name: impl Fn(&str) -> Result<K, String>) -> Result<Vec<K>, String> {
    let mut keys = Vec::new();
    for part in combination.split('+') {
        let mut chars = part.chars();
        match (chars.next(), chars.next()) {
            (None, _) => return Err("Empty key part in key combination".to_string()),
            (Some(c), None) => {
                let (key, shift) = sign(c)?;
                if shift && !c.is_alphabetic() && !keys.iter().any(|k| shifts.contains(k)) { keys.push(shifts[0]); }
                keys.push(key);
            }
            _ => keys.push(name(&part.to_lowercase())?),
        }
    }
    Ok(keys)
}
fn keysyms(combination: &str) -> Result<Vec<Keysym>, String> {
    parts(combination, &[Keys::LShift as u32, Keys::RShift as u32], keysym_for_char, |n| Keys::from_str(n).map(|k| k as u32).map_err(|_| format!("Unknown key '{n}'")))
}

/// Whether it is written right, for every backend.
pub fn check_key_combination(combination: &str) -> Result<(), String> {
    keysyms(combination)?;
    crate::keyboard_wayland::keycodes(combination).map(|_| ())
}

pub fn send_key_combination(combination: &str) -> Result<(), String> {
    // what is written wrong is no fault of the backend, which would be given up for another
    check_key_combination(combination)?;
    with_backend(|backend| match backend {
        KeyboardBackend::X11 => send_key_combination_x11(combination),
        KeyboardBackend::Wayland(session) => session.send_key_combination(combination),
    })
}

pub fn send_string(text: &str) -> Result<(), String> {
    with_backend(|backend| match backend {
        KeyboardBackend::X11 => send_string_x11(text),
        KeyboardBackend::Wayland(session) => session.send_string(text),
    })
}

// --- X11 backend ---

// Modifier keys as an enum with direct mapping to keysyms
#[derive(Debug, PartialEq, Eq)]
#[repr(u32)]
#[derive(EnumString, Display)]
#[strum(serialize_all = "lowercase")]
enum Keys {
    #[strum(serialize = "esc", serialize = "escape")]
    Esc = 0xff1b,
    #[strum(
        serialize = "ctrl",
        serialize = "lctrl",
        serialize = "control",
        serialize = "lcontrol"
    )]
    LCtrl = 0xffe3,
    #[strum(serialize = "rctrl", serialize = "rcontrol")]
    RCtrl = 0xffe4,
    #[strum(serialize = "alt", serialize = "lalt")]
    LAlt = 0xffe9,
    RAlt = 0xffea,
    #[strum(serialize = "shift", serialize = "lshift")]
    LShift = 0xffe1,
    RShift = 0xffe2,
    #[strum(serialize = "super", serialize = "lsuper")]
    LSuper = 0xffeb,
    RSuper = 0xffec,
    AltGr = 0xfe03,
    F1 = 0xffbe,
    F2 = 0xffbf,
    F3 = 0xffc0,
    F4 = 0xffc1,
    F5 = 0xffc2,
    F6 = 0xffc3,
    F7 = 0xffc4,
    F8 = 0xffc5,
    F9 = 0xffc6,
    F10 = 0xffc7,
    F11 = 0xffc8,
    F12 = 0xffc9,
    NumLock = 0xff7f,
    ScrollLock = 0xff14,
    CapsLock = 0xffe5,
    Insert = 0xff63,
    Delete = 0xffff,
    Home = 0xff50,
    End = 0xff57,
    PageUp = 0xff55,
    PageDown = 0xff56,
    PrintScreen = 0xff61,
    Pause = 0xff13,
    Menu = 0xff67,
    Space = 0x0020,
    Tab = 0xff09,
    Backspace = 0xff08,
    Enter = 0xff0d,
    ArrowUp = 0xff52,
    ArrowDown = 0xff54,
    ArrowLeft = 0xff51,
    ArrowRight = 0xff53,
    #[strum(serialize = "volumeup", serialize = "audiovolumeup")]
    VolumeUp = 0x1008ff13,
    #[strum(serialize = "volumedown", serialize = "audiovolumedown")]
    VolumeDown = 0x1008ff11,
    #[strum(serialize = "volumemute", serialize = "audiovolumemute")]
    VolumeMute = 0x1008ff12,
    #[strum(serialize = "micmute", serialize = "audiomicmute")]
    MicMute = 0x1008ffb2,
    #[strum(serialize = "mediaplaypause", serialize = "playpause")]
    MediaPlayPause = 0x1008ff14,
    MediaStop = 0x1008ff15,
    #[strum(serialize = "medianext", serialize = "nexttrack")]
    MediaNext = 0x1008ff17,
    #[strum(
        serialize = "mediaprev",
        serialize = "prevtrack",
        serialize = "mediatrackprevious"
    )]
    MediaPrev = 0x1008ff16,
    #[strum(serialize = "brightnessup", serialize = "monbrightnessup")]
    BrightnessUp = 0x1008ff02,
    #[strum(serialize = "brightnessdown", serialize = "monbrightnessdown")]
    BrightnessDown = 0x1008ff03,
    BrowserBack = 0x1008ff26,
    BrowserForward = 0x1008ff27,
    BrowserRefresh = 0x1008ff29,
    BrowserHome = 0x1008ff18,
    BrowserSearch = 0x1008ff1b,
    BrowserFavorites = 0x1008ff30,
    LaunchMail = 0x1008ff19,
    LaunchCalculator = 0x1008ff1d,
    LaunchExplorer = 0x1008ff5d,
    #[strum(serialize = "sleep", serialize = "standby")]
    Sleep = 0x1008ff2f,
    Eject = 0x1008ff2c,
}

fn keysym_for_char(ch: char) -> Result<(Keysym, bool), String> {
    match ch {
        'a'..='z' => Ok((ch as u32 - 'a' as u32 + 0x61, false)),
        'A'..='Z' => Ok((ch as u32 - 'A' as u32 + 0x61, true)),
        '0'..='9' => Ok((ch as u32 - '0' as u32 + 0x30, false)),
        ' ' => Ok((0x20, false)),
        '!' => Ok((0x31, true)),
        '@' => Ok((0x32, true)),
        '#' => Ok((0x33, true)),
        '$' => Ok((0x34, true)),
        '%' => Ok((0x35, true)),
        '^' => Ok((0x36, true)),
        '&' => Ok((0x37, true)),
        '*' => Ok((0x38, true)),
        '(' => Ok((0x39, true)),
        ')' => Ok((0x30, true)),
        '_' => Ok((0x2D, true)),
        '+' => Ok((0x3D, true)),
        '{' => Ok((0x5B, true)),
        '}' => Ok((0x5D, true)),
        ':' => Ok((0x3B, true)),
        '"' => Ok((0x27, true)),
        '<' => Ok((0x2C, true)),
        '>' => Ok((0x2E, true)),
        '?' => Ok((0x2F, true)),
        '~' => Ok((0x60, true)),
        '|' => Ok((0x5C, true)),
        '-' => Ok((0x2D, false)),
        '=' => Ok((0x3D, false)),
        '[' => Ok((0x5B, false)),
        ']' => Ok((0x5D, false)),
        ';' => Ok((0x3B, false)),
        '\'' => Ok((0x27, false)),
        ',' => Ok((0x2C, false)),
        '.' => Ok((0x2E, false)),
        '/' => Ok((0x2F, false)),
        '\\' => Ok((0x5C, false)),
        '`' => Ok((0x60, false)),
        _ => Err(format!("Unsupported character: {}", ch)),
    }
}

/// Maps any character to its X11 keysym: Latin-1 code points map directly,
/// everything else uses the `0x01000000 | codepoint` Unicode keysym form. This
/// is layout-agnostic — the keysym identifies the character itself, not a key
/// position, so it can be typed regardless of the active keyboard layout.
pub(crate) fn char_to_keysym(ch: char) -> Keysym {
    let cp = ch as u32;
    if cp < 0x100 {
        cp
    } else {
        0x0100_0000 | cp
    }
}

fn keysym_to_keycode(
    keysym: Keysym,
    keysym_mapping: &GetKeyboardMappingReply,
    min_keycode: Keycode,
) -> Result<u8, String> {
    for (i, keysym_list) in keysym_mapping
        .keysyms
        .chunks(keysym_mapping.keysyms_per_keycode as usize)
        .enumerate()
    {
        for &mapped_keysym in keysym_list {
            if mapped_keysym == keysym {
                return Ok(min_keycode + i as u8);
            }
        }
    }
    Err(format!("Keysym not found: {}", keysym))
}

fn send_key_event(keycode: &u8, conn: &RustConnection, event_type: u8) -> Result<(), String> {
    let device_id = 0;
    if let Err(e) = xtest::fake_input(
        conn,
        event_type,
        *keycode,
        x11rb::CURRENT_TIME,
        NONE,
        0,
        0,
        device_id,
    ) {
        return Err(format!("Error sending key event: {}", e));
    }
    if let Err(e) = conn.flush() {
        return Err(format!("Error flushing connection: {}", e));
    }
    Ok(())
}

fn press_key_combination(
    combo: &str,
    conn: &RustConnection,
    keyboard_mapping: &GetKeyboardMappingReply,
    min_keycode: Keycode,
) -> Result<(), String> {
    let keycodes = keysyms(combo)?.into_iter().map(|k| keysym_to_keycode(k, keyboard_mapping, min_keycode)).collect::<Result<Vec<u8>, String>>()?;

    for keycode in &keycodes {
        send_key_event(keycode, conn, KEY_PRESS)?;
        thread::sleep(Duration::from_millis(KEY_EVENT_DELAY_MS));
    }
    for keycode in keycodes.iter().rev() {
        send_key_event(keycode, conn, KEY_RELEASE)?;
        thread::sleep(Duration::from_millis(KEY_EVENT_DELAY_MS));
    }
    Ok(())
}

fn send_key_combination_x11(combination: &str) -> Result<(), String> {
    let (conn, _) = RustConnection::connect(None).map_err(|e| e.to_string())?;

    let xtest_available = conn
        .query_extension(b"XTEST")
        .map(|r| r.reply().map(|x| x.present).unwrap_or(false))
        .unwrap_or(false);
    if !xtest_available {
        return Err("XTest extension is not available".to_string());
    }

    let setup = conn.setup();
    let min_keycode = setup.min_keycode;
    let max_keycode = setup.max_keycode;

    let keyboard_mapping = conn
        .get_keyboard_mapping(min_keycode, max_keycode - min_keycode + 1)
        .map_err(|e| e.to_string())?;
    let keysym_mapping = keyboard_mapping.reply().map_err(|e| e.to_string())?;

    press_key_combination(combination, &conn, &keysym_mapping, min_keycode)
}

pub(crate) fn keysym_for_control_char(ch: char) -> Option<Keysym> {
    match ch {
        '\n' | '\r' => Some(0xff0d),
        '\t' => Some(0xff09),
        '\x1b' => Some(0xff1b),
        _ => None,
    }
}

/// Finds a keycode with no keysyms bound to any level (all `NoSymbol`), which we
/// can safely borrow and rebind temporarily.
fn find_free_keycode(mapping: &GetKeyboardMappingReply, min_keycode: Keycode) -> Option<Keycode> {
    let per = mapping.keysyms_per_keycode as usize;
    mapping
        .keysyms
        .chunks(per)
        .enumerate()
        .find(|(_, chunk)| chunk.iter().all(|&k| k == NO_SYMBOL))
        .map(|(i, _)| min_keycode + i as u8)
}

/// Binds `keysym` to every level of `keycode`. Filling all levels with the same
/// keysym means neither Shift nor CapsLock can select a different character, so
/// the key always produces exactly `keysym`. Pass `NO_SYMBOL` to release it.
fn rebind_keycode(
    conn: &RustConnection,
    keycode: Keycode,
    keysyms_per_keycode: u8,
    keysym: Keysym,
) -> Result<(), String> {
    let syms = vec![keysym; keysyms_per_keycode as usize];
    conn.change_keyboard_mapping(1, keycode, keysyms_per_keycode, &syms)
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn tap_keycode(conn: &RustConnection, keycode: Keycode) -> Result<(), String> {
    send_key_event(&keycode, conn, KEY_PRESS)?;
    thread::sleep(Duration::from_millis(KEY_EVENT_DELAY_MS));
    send_key_event(&keycode, conn, KEY_RELEASE)?;
    thread::sleep(Duration::from_millis(KEY_EVENT_DELAY_MS));
    Ok(())
}

fn send_string_x11(text: &str) -> Result<(), String> {
    let (conn, _) = RustConnection::connect(None).map_err(|e| e.to_string())?;

    let xtest_available = conn
        .query_extension(b"XTEST")
        .map(|r| r.reply().map(|x| x.present).unwrap_or(false))
        .unwrap_or(false);
    if !xtest_available {
        return Err("XTest extension is not available".to_string());
    }

    let setup = conn.setup();
    let min_keycode = setup.min_keycode;
    let max_keycode = setup.max_keycode;

    let keyboard_mapping = conn
        .get_keyboard_mapping(min_keycode, max_keycode - min_keycode + 1)
        .map_err(|e| e.to_string())?;
    let keysym_mapping = keyboard_mapping.reply().map_err(|e| e.to_string())?;
    let keysyms_per_keycode = keysym_mapping.keysyms_per_keycode;

    // Borrow an unused keycode and rebind it on the fly to whatever keysym we
    // need. Typing via this scratch keycode is independent of the active layout
    // and works for arbitrary Unicode, not just US-ASCII.
    let scratch_keycode = find_free_keycode(&keysym_mapping, min_keycode)
        .ok_or("No free keycode available for layout-independent typing")?;

    let processed_chars = process_escape_sequences(text);

    let result = (|| {
        for ch in processed_chars {
            if let Some(control_keysym) = keysym_for_control_char(ch) {
                // Enter/Tab/Esc are physical keys whose keycode is stable across
                // layouts, so we tap them directly instead of remapping.
                let keycode = keysym_to_keycode(control_keysym, &keysym_mapping, min_keycode)?;
                tap_keycode(&conn, keycode)?;
            } else {
                rebind_keycode(&conn, scratch_keycode, keysyms_per_keycode, char_to_keysym(ch))?;
                // Ensure the server has applied the remap before we press.
                conn.sync().map_err(|e| e.to_string())?;
                tap_keycode(&conn, scratch_keycode)?;
            }
        }
        Ok::<(), String>(())
    })();

    // Always release the borrowed keycode, even if typing failed partway.
    let _ = rebind_keycode(&conn, scratch_keycode, keysyms_per_keycode, NO_SYMBOL);
    let _ = conn.sync();

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combinations() {
        assert_eq!(keysyms("Ctrl+T").unwrap(), [Keys::LCtrl as u32, 't' as u32], "a letter without Shift");
        assert_eq!(keysyms("?").unwrap(), [Keys::LShift as u32, '/' as u32]);
        assert_eq!(keysyms("RShift+?").unwrap(), [Keys::RShift as u32, '/' as u32], "once");
        assert_eq!(crate::keyboard_wayland::keycodes("Ctrl+?").unwrap(), [29, 42, 53]);
        assert!(keysyms("Ctrl+Nokey").is_err() && keysyms("Ctrl+").is_err() && crate::keyboard_wayland::keycodes("Ctrl+Nokey").is_err());
        // each name is known to both
        for n in ["altgr", "ralt", "super", "f12", "printscreen", "playpause", "micmute", "eject", "pageup", "menu"] { keysyms(n).unwrap(); crate::keyboard_wayland::keycodes(n).unwrap(); }
    }
}
