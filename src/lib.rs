// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025-2026 Panayotis Katsaloulis

//! KeyDeck's server, which draws on the decks and runs what their buttons say. Its window is another program (`config/`), which
//! uses this library for what the two have in common: the configuration, and how a button looks.

#[macro_use]
pub mod utils;

pub mod context;
pub mod device_info;
pub mod device_manager;
pub mod device_registry_init;
pub mod device_trait;
pub mod dynamic_detection;
pub mod dynamic_params;
pub mod elgato_device;
pub mod event;
pub mod graphics_renderer;
pub mod integrations;
pub mod konsole;
mod listener_button;
#[cfg(unix)]
pub mod listener_context;
mod listener_device;
mod listener_tick;
mod listener_time;
pub mod lock;
pub mod mirajazz_device;
pub mod paged_device;
pub mod pages;
pub mod platform;
pub mod press_effect;
pub mod render;
pub mod server;
pub mod services;
pub mod system_info;
pub mod text_renderer;
pub mod validate;
#[cfg(feature = "demo")]
pub mod virtual_device;

// Where the decks are looked for.
#[cfg(not(feature = "demo"))]
use device_manager as decks;
#[cfg(feature = "demo")]
use virtual_device as decks;


// Linux-only native backends (X11 / Wayland / KWin / logind / signals).
// On Windows and macOS these are provided by `platform::{windows,macos}`.
#[cfg(target_os = "linux")]
mod focus_property;
#[cfg(target_os = "linux")]
mod focus_property_wayland;
#[cfg(target_os = "linux")]
mod keyboard;
#[cfg(target_os = "linux")]
mod keyboard_wayland;
#[cfg(target_os = "linux")]
pub mod kwin_script;
#[cfg(target_os = "linux")]
mod listener_focus;
#[cfg(target_os = "linux")]
mod listener_focus_wayland;
#[cfg(target_os = "linux")]
mod listener_signal;
#[cfg(target_os = "linux")]
mod listener_sleep;
#[cfg(target_os = "linux")]
pub mod session;

pub use keydeck_types::*;
use std::sync::atomic::AtomicU8;

/// Verbosity level: 0 = normal, 1 = detailed, 2 = verbose/debug
pub static VERBOSITY: AtomicU8 = AtomicU8::new(0);
