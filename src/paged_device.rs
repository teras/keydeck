// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025 Panayotis Katsaloulis

use crate::context::ContextVars;
use crate::device_trait::KeydeckDevice;
use crate::dynamic_params::evaluate_dynamic_params;
use crate::event::{send, DeviceEvent, WaitEventType};
use crate::platform::set_focus;
#[cfg(not(feature = "demo"))]
use crate::platform as keys;
#[cfg(feature = "demo")]
use crate::virtual_device as keys;
use crate::listener_button::button_listener;
use crate::listener_time::TimeManager;
use crate::pages::{
    Action, Button, ButtonConfig, Encoder, FocusChangeRestorePolicy, MacroCall, Page, Pages, RefreshTarget, ServiceConfig,
};
use crate::services::ServicesState;
use crate::render::{self, Visual};
use image::{DynamicImage, RgbaImage};
use indexmap::IndexMap;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;

/// What a list of actions is inside of: what comes after its last one, and after one that fails.
enum Inside {
    /// A button's, an encoder's or a page's own list.
    List,
    /// A macro's: `return` ends it, and what called it goes on.
    Macro,
    And,
    Try { otherwise: Option<Vec<Action>> },
    Else,
    /// The ones not tried yet.
    Or { others: VecDeque<Action> },
    Not,
}
struct Frame { inside: Inside, actions: VecDeque<Action> }
impl Frame {
    fn new(inside: Inside, actions: Vec<Action>) -> Frame { Frame { inside, actions: actions.into() } }
}

/// The timer of those that wait for the keyboard: none has this number.
const FOR_KEYBOARD: u64 = 0;

/// Actions that stopped at a `wait` or a `wait_for`, or until keys may be sent, with all that they are inside of.
struct Paused {
    frames: Vec<Frame>,
    /// The timer that ends the pause: its own, whatever other timers end.
    timer: u64,
    /// `wait_for`: the event that ends it well; the timer is then an error.
    event: Option<WaitEventType>,
    /// Of a page's `on_tick`, not of the user's press.
    of_tick: bool,
}

/// Seconds as they are written in a configuration: less than nothing is nothing.
fn seconds(s: f64) -> Duration { Duration::from_secs_f64(if s > 0.0 { s.min(31_536_000.0) } else { 0.0 }) }

/// Everything a device draws from, i.e. exactly what a config reload replaces.
///
/// These travel together through `PagedDevice::new` and `reload`, and through
/// `initialize_device` before them; passing them as one value keeps "what the
/// config says" in one place instead of a parameter list that has to be kept in
/// the same order at four call sites.
pub struct DeviceConf {
    pub pages: Arc<Pages>,
    pub colors: Arc<Option<IndexMap<String, String>>>,
    pub button_templates: Arc<Option<IndexMap<String, Button>>>,
    pub macros: Arc<Option<IndexMap<String, crate::pages::Macro>>>,
    pub services_config: Arc<Option<IndexMap<String, ServiceConfig>>>,
    pub services_state: ServicesState,
    pub services_active: Arc<AtomicBool>,
    pub brightness: u8,
    pub background_image: Option<String>,
}

/// The daemon-wide facilities a device talks to. Unlike `DeviceConf` these
/// outlive any reload — the same channel, timers and variables are handed to
/// every device for the lifetime of the process.
#[derive(Clone)]
pub struct DaemonServices {
    pub event_tx: Sender<DeviceEvent>,
    pub time_manager: Arc<TimeManager>,
    pub context_vars: ContextVars,
}

pub struct PagedDevice {
    device: Box<dyn KeydeckDevice>,
    serial: String,
    pages: Arc<Pages>,
    colors: Arc<Option<IndexMap<String, String>>>,
    button_templates: Arc<Option<IndexMap<String, Button>>>,
    macros: Arc<Option<IndexMap<String, crate::pages::Macro>>>,
    services_config: Arc<Option<IndexMap<String, ServiceConfig>>>,
    services_state: ServicesState,
    services_active: Arc<AtomicBool>,
    context_vars: ContextVars,
    image_dir: Option<String>,
    current_page_ref: RefCell<usize>,
    button_images: RefCell<Vec<String>>,
    button_canvases: RefCell<Vec<Option<RgbaImage>>>,
    button_pressed: RefCell<Vec<bool>>,
    /// Tracks whether the device was openable on the previous cycle, so we can
    /// detect the disconnected→connected transition and force a full redraw.
    was_connected: Cell<bool>,
    /// Windows shares this device's single HID handle between rendering and
    /// reading, so the reader cannot exist before the device opens. Tracks
    /// whether it has been started yet. Other platforms open their own handle
    /// and wait inside the listener thread, so they need no such state.
    #[cfg(target_os = "windows")]
    reader_started: Cell<bool>,
    active_events: Arc<AtomicBool>,
    last_active_page: RefCell<Option<String>>,
    last_auto_target_page: RefCell<Option<String>>,
    current_class: RefCell<String>,
    current_title: RefCell<String>,
    paused: RefCell<Vec<Paused>>,
    /// The page that each button was pressed on, while it is held.
    pressed_on: RefCell<Vec<Option<usize>>>,
    time_manager: Arc<TimeManager>,
    background_image: Option<String>,
    event_tx: Sender<DeviceEvent>,
}

/// So deep may actions be inside actions, and so many macros may be called without a pause between: one that calls itself would
/// never end.
const MOST_DEPTH: usize = 64;
const MOST_CALLS: u32 = 1000;

impl PagedDevice {
    pub fn new(
        conf: DeviceConf,
        image_dir: Option<String>,
        services: &DaemonServices,
        device: Box<dyn KeydeckDevice>,
        serial: String,
        initial_page: Option<String>,
    ) -> Self {
        let DeviceConf {
            pages,
            colors,
            button_templates,
            macros,
            services_config,
            services_state,
            services_active,
            brightness,
            background_image,
        } = conf;
        let tx = &services.event_tx;
        let time_manager = services.time_manager.clone();
        let context_vars = services.context_vars.clone();
        // Identity is the enumeration serial — the key used for the devices map,
        // per-serial page config, and timer routing. Deriving it from the open
        // handle (device.serial_number()) was fragile: a device that starts
        // disconnected (boot-race, missing uaccess) would get "Unknown" and keep
        // it after reconnect, breaking timer/wait routing which keys on this.
        let button_count = { device.button_count() as usize };
        let active_events = Arc::new(AtomicBool::new(true));
        // Initial device setup only runs when the device is actually openable.
        // On a boot-race / missing-permission start the first open here logs a
        // single ERROR + hint and arms the backoff; the reset/clear/background
        // calls below would otherwise each emit their own "waiting for backoff"
        // error. The disconnected start is recorded in `was_connected` so the
        // first successful tick redraws everything.
        let initially_connected = device.ensure_connected();

        // Input reading strategy is platform-specific (see `listener_button`).
        // Linux and macOS open their own handle by serial and wait for it inside
        // the thread. Windows shares this device's handle, so the reader can only
        // be asked for once the device opens — asking earlier panics, and with
        // `panic = "abort"` that takes the whole daemon down into the same
        // restart loop this gate exists to prevent. When the device starts
        // unopenable the listener is started later, from `handle_tick`.
        #[cfg(target_os = "windows")]
        let reader_started = Cell::new(false);
        #[cfg(target_os = "windows")]
        if initially_connected {
            button_listener(device.get_reader(), &serial, tx, &active_events);
            reader_started.set(true);
        }
        #[cfg(not(target_os = "windows"))]
        button_listener(&serial, tx, &active_events);
        if initially_connected {
            device
                .reset()
                .unwrap_or_else(|e| error_log!("Error while resetting device: {}", e));
            device
                .clear_all_button_images()
                .unwrap_or_else(|e| error_log!("Error while clearing button images: {}", e));

            // Set runtime background image (BGPIC) if configured
            if let Some(ref bg_path) = background_image {
                match render::open(std::path::Path::new(bg_path)) {
                    Ok(img) => {
                        device.set_background_image(img).unwrap_or_else(|e| {
                            error_log!("Failed to set background image '{}': {}", bg_path, e);
                        });
                    }
                    Err(e) => {
                        error_log!("Failed to load background image '{}': {}", bg_path, e);
                    }
                }
            }
        }

        // Determine which page to display initially
        // Priority: initial_page (if exists) > main_page (if exists) > first page
        let start_page_name = if let Some(page_name) = initial_page {
            // Check if the requested initial page exists in the new configuration
            if pages.pages.contains_key(&page_name) {
                page_name
            } else {
                // Requested page doesn't exist anymore, fall back to main page
                verbose_log!(
                    "Requested initial page '{}' not found, falling back to main page",
                    page_name
                );
                match &pages.main_page {
                    Some(name) if pages.pages.contains_key(name) => name.clone(),
                    _ => pages
                        .pages
                        .get_index(0)
                        .map(|(name, _)| name.clone())
                        .unwrap_or_default(),
                }
            }
        } else {
            // No initial page requested, use main page if it exists, otherwise first page
            match &pages.main_page {
                Some(name) if pages.pages.contains_key(name) => name.clone(),
                _ => pages
                    .pages
                    .get_index(0)
                    .map(|(name, _)| name.clone())
                    .unwrap_or_default(),
            }
        };

        let paged_device = PagedDevice {
            device,
            serial,
            pages,
            colors,
            button_templates,
            macros,
            services_config,
            services_state,
            services_active,
            context_vars,
            image_dir,
            // Initialize to sentinel value so first set_page() will trigger refresh
            current_page_ref: RefCell::new(usize::MAX),
            button_images: RefCell::new(vec![String::new(); button_count]),
            button_canvases: RefCell::new(vec![None; button_count]),
            button_pressed: RefCell::new(vec![false; button_count]),
            was_connected: Cell::new(initially_connected),
            #[cfg(target_os = "windows")]
            reader_started,
            active_events,
            last_active_page: RefCell::new(None),
            last_auto_target_page: RefCell::new(None),
            current_class: RefCell::new(String::new()),
            current_title: RefCell::new(String::new()),
            paused: RefCell::new(Vec::new()),
            pressed_on: RefCell::new(vec![None; button_count]),
            time_manager,
            background_image,
            event_tx: tx.clone(),
        };

        // Set the initial page (will trigger refresh because current_page_ref is MAX)
        if !start_page_name.is_empty() {
            if let Err(e) = paged_device.set_page(&start_page_name, false) {
                error_log!(
                    "Failed to set initial page '{}': {}. Device will remain uninitialized.",
                    start_page_name,
                    e
                );
                error_log!(
                    "Available pages: {:?}",
                    paged_device.pages.pages.keys().collect::<Vec<_>>()
                );
            }
        } else {
            error_log!(
                "No valid page found for device initialization. Device will remain uninitialized."
            );
            error_log!(
                "Available pages: {:?}",
                paged_device.pages.pages.keys().collect::<Vec<_>>()
            );
        }

        // Validate encoder configuration against device capabilities
        let device_encoder_count = paged_device.device.encoder_count();
        for (page_name, page) in paged_device.pages.pages.iter() {
            if let Some(encoders) = &page.encoders {
                for enc_key in encoders.keys() {
                    if device_encoder_count == 0 {
                        warn_log!(
                            "Page '{}' defines '{}' but device '{}' does not support encoders",
                            page_name, enc_key, paged_device.serial
                        );
                    } else if let Some(idx_str) = enc_key.strip_prefix("encoder") {
                        if let Ok(idx) = idx_str.parse::<usize>() {
                            if idx > device_encoder_count {
                                warn_log!(
                                    "Page '{}' defines '{}' but device '{}' only has {} encoder(s)",
                                    page_name, enc_key, paged_device.serial, device_encoder_count
                                );
                            }
                        }
                    }
                }
            }
        }

        // The hardware may not accept brightness commands immediately after reset/reconnect
        // Try at 100ms first, then again at 1000ms to ensure it gets set
        paged_device.time_manager.schedule_brightness(
            paged_device.serial.clone(),
            brightness,
            Duration::from_millis(100),
        );
        paged_device.time_manager.schedule_brightness(
            paged_device.serial.clone(),
            brightness,
            Duration::from_millis(1000),
        );

        paged_device
    }

    pub fn get_hardware(&self) -> &dyn KeydeckDevice {
        self.device.as_ref()
    }

    // TODO: Expose serial in the config UI so the user can identify connected devices
    #[allow(dead_code)]
    pub fn get_serial(&self) -> &str {
        &self.serial
    }

    /// Returns the name of the currently displayed page, or None if no page is set
    pub fn get_current_page_name(&self) -> Option<String> {
        let current_page_idx = { *self.current_page_ref.borrow() };
        if current_page_idx == usize::MAX {
            None
        } else {
            self.pages
                .pages
                .get_index(current_page_idx)
                .map(|(name, _)| name.clone())
        }
    }

    pub fn handle_tick(&self) {
        // Skip tick if no valid page is set
        if !self.has_valid_page() {
            return;
        }

        // Connection gate: while the device is unopenable (waiting out a
        // reconnect backoff), do no work — no render, no icon loads from disk,
        // no flush. On the disconnected→connected transition, force a full
        // redraw: after a permission fix / replug the device's screen state is
        // unknown, and the per-button cache would otherwise suppress redraws.
        let connected = self.device.ensure_connected();

        // A device that was unopenable at startup has no reader yet on Windows;
        // now that it opens, start reading. Once only — the flag is never reset,
        // since the listener survives reconnects on its own.
        #[cfg(target_os = "windows")]
        if connected && !self.reader_started.get() {
            button_listener(
                self.device.get_reader(),
                &self.serial,
                &self.event_tx,
                &self.active_events,
            );
            self.reader_started.set(true);
        }

        if connected != self.was_connected.get() {
            self.was_connected.set(connected);
            if connected {
                verbose_log!(
                    "Device '{}' reconnected; redrawing current page",
                    self.serial
                );
                self.invalidate_all_buttons();
                self.refresh_page();
            }
        }
        if !connected {
            return;
        }

        let current_page = { *self.current_page_ref.borrow() };
        if let Some(page) = self.find_page(current_page) {
            if let Some(actions) = &page.on_tick {
                // the ones of the last tick may be waiting still
                if !self.paused.borrow().iter().any(|p| p.of_tick) {
                    if let Err(e) = self.run(vec![Frame::new(Inside::List, actions.clone())], true) {
                        error_log!("Error executing tick actions: {}", e);
                    }
                }
            }
        }
    }

    pub fn disable(&self) {
        self.active_events
            .store(false, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn terminate(&self) {
        self.disable();
        self.device
            .shutdown()
            .unwrap_or_else(|e| error_log!("Error while shutting down device: {}", e));
    }

    /// Reload configuration without reinitializing the device
    pub fn reload(&mut self, conf: DeviceConf) {
        let DeviceConf {
            pages,
            colors,
            button_templates,
            macros,
            services_config,
            services_state,
            services_active,
            brightness,
            background_image,
        } = conf;
        verbose_log!("Reloading configuration for device {}", self.serial);

        // Get current page name before updating pages reference
        let current_page_name = self.get_current_page_name();

        // Update all Arc references
        self.pages = pages;
        self.colors = colors;
        self.button_templates = button_templates;
        self.macros = macros;
        self.services_config = services_config;
        self.services_state = services_state;
        self.services_active = services_active;

        // Update brightness
        self.device.set_brightness(brightness).unwrap_or_else(|e| {
            error_log!("Error setting brightness: {}", e);
        });

        // Handle background image changes
        let background_changed = self.background_image != background_image;
        if background_changed {
            if let Some(ref bg_path) = background_image {
                // Background added or changed: send new BGPIC
                match render::open(std::path::Path::new(bg_path)) {
                    Ok(img) => {
                        self.device.set_background_image(img).unwrap_or_else(|e| {
                            error_log!("Failed to set background image '{}': {}", bg_path, e);
                        });
                    }
                    Err(e) => {
                        error_log!("Failed to load background image '{}': {}", bg_path, e);
                    }
                }
            } else {
                // Background removed: clear via BGCLE
                self.device.clear_background_image().unwrap_or_else(|e| {
                    error_log!("Failed to clear background image: {}", e);
                });
            }

            self.background_image = background_image;

            // Invalidate button caches: background change affects what's visible behind buttons
            let button_count = self.device.button_count() as usize;
            *self.button_images.borrow_mut() = vec![String::new(); button_count];
            *self.button_canvases.borrow_mut() = vec![None; button_count];
        }

        // Check if current page still exists in new configuration
        let page_exists = if let Some(ref page_name) = current_page_name {
            self.pages.pages.contains_key(page_name)
        } else {
            false
        };

        // it may be elsewhere among the pages now
        if let Some(at) = current_page_name.as_ref().and_then(|n| self.pages.pages.get_index_of(n)) {
            *self.current_page_ref.borrow_mut() = at;
        }

        if !page_exists {
            // Current page doesn't exist anymore, go to default page
            verbose_log!("Current page no longer exists, switching to default page");

            // Try main page first, then first page (same logic as in new())
            let default_page_name = match &self.pages.main_page {
                Some(name) if self.pages.pages.contains_key(name) => Some(name.clone()),
                _ => self.pages.pages.get_index(0).map(|(name, _)| name.clone()),
            };

            if let Some(page_name) = default_page_name {
                if let Some(page_index) = self.pages.pages.get_index_of(&page_name) {
                    *self.current_page_ref.borrow_mut() = page_index;
                }
            }
        }

        // Drawn again whole: a named colour or an icon's file may be another under the same name
        self.pressed_on.borrow_mut().iter_mut().for_each(|p| *p = None);
        self.invalidate_all_buttons();
        self.refresh_page();
    }

    /// An event came: the actions that wait for it go on.
    pub fn check_pending_event(&self, event_type: &WaitEventType) {
        self.go_on(|p| p.event.as_ref() == Some(event_type), |_| None);
    }
    /// A timer ended: a `wait` goes on, a `wait_for` failed.
    pub fn timer_ended(&self, id: u64) {
        self.go_on(|p| p.timer == id, |p| p.event.as_ref().map(|e| format!("Nothing came of '{}' in time", e.as_str())));
    }
    /// Keys can be sent now, or not at all.
    pub fn keyboard_ready(&self, error: &Option<String>) {
        self.go_on(|p| p.timer == FOR_KEYBOARD, |_| error.clone());
    }
    fn go_on(&self, which: impl Fn(&Paused) -> bool, failed: impl Fn(&Paused) -> Option<String>) {
        let ready: Vec<Paused> = {
            let mut all = self.paused.borrow_mut();
            let (ready, rest) = std::mem::take(&mut *all).into_iter().partition(|p| which(p));
            *all = rest;
            ready
        };
        for p in ready {
            let error = failed(&p);
            if let Err(e) = self.run_from(p.frames, error, p.of_tick) {
                error_log!("{}", e);
            }
        }
    }

    /// The user did something else: what waits is given up.
    fn cancel_pending_actions(&self) {
        let mut all = self.paused.borrow_mut();
        if all.iter().any(|p| !p.of_tick) {
            verbose_log!("Canceling the actions that were waiting");
        }
        all.retain(|p| p.of_tick);
    }

    /// Returns true if the button has actions configured on the current page
    fn button_has_actions(&self, button_id: u8) -> bool {
        let current_page = *self.current_page_ref.borrow();
        self.find_button(current_page, button_id)
            .and_then(|b| b.actions.as_ref())
            .is_some_and(|a| !a.is_empty())
    }

    pub fn button_down(&self, button_id: u8) {
        if let Some(p) = self.pressed_on.borrow_mut().get_mut((button_id as usize).wrapping_sub(1)) {
            *p = Some(*self.current_page_ref.borrow());
        }
        if !self.device.supports_button_press_feedback() {
            return;
        }
        if !self.button_has_actions(button_id) {
            return;
        }
        self.button_pressed.borrow_mut()[button_id as usize - 1] = true;
        self.invalidate_and_refresh_button(button_id)
            .unwrap_or_else(|e| error_log!("Error refreshing pressed button: {}", e));
    }

    pub fn button_up(&self, button_id: u8) {
        // pressed on another page than the one that is shown now: it was not this page's button (a device may tell of the end alone)
        let on = self.pressed_on.borrow_mut().get_mut((button_id as usize).wrapping_sub(1)).and_then(|p| p.take());
        if on.is_some_and(|p| p != *self.current_page_ref.borrow()) {
            return;
        }
        if !self.button_has_actions(button_id) {
            return;
        }
        if self.device.supports_button_press_feedback() {
            self.button_pressed.borrow_mut()[button_id as usize - 1] = false;
            self.invalidate_and_refresh_button(button_id)
                .unwrap_or_else(|e| error_log!("Error refreshing released button: {}", e));
        }

        self.cancel_pending_actions();
        let current_page = { *self.current_page_ref.borrow() };
        if let Some(button) = self.find_button(current_page, button_id) {
            if let Some(actions) = &button.actions {
                if let Err(e) = self.execute_actions(actions.clone()) {
                    error_log!("{}", e);
                }
            }
        }
    }

    fn expand_single_macro(&self, call: MacroCall) -> Result<Vec<Action>, String> {
        crate::pages::expand_macro(self.macros.as_ref().as_ref(), &call)
    }

    /// Runs a list of actions until its end, a failure that nothing takes, or a pause (which is not a failure).
    fn execute_actions(&self, actions: Vec<Action>) -> Result<(), String> { self.run(vec![Frame::new(Inside::List, actions)], false) }
    fn run(&self, frames: Vec<Frame>, of_tick: bool) -> Result<(), String> { self.run_from(frames, None, of_tick) }

    /// The lists are a stack of their own and not calls inside calls, so that a pause may be inside any of them: all of it is
    /// kept and goes on from there. `error`: what the pause ended with.
    fn run_from(&self, mut frames: Vec<Frame>, mut error: Option<String>, of_tick: bool) -> Result<(), String> {
        let mut calls = 0;
        loop {
            if let Some(e) = error.take() {
                // out of what it is inside of, until something takes it
                let Some(f) = frames.pop() else { return Err(e) };
                match f.inside {
                    Inside::Try { otherwise } => {
                        verbose_log!("Try block failed: {}", e);
                        if let Some(actions) = otherwise { frames.push(Frame::new(Inside::Else, actions)); }
                    }
                    Inside::Or { mut others } => match others.pop_front() {
                        Some(next) => {
                            verbose_log!("OR: failed, the next one: {}", e);
                            frames.push(Frame { inside: Inside::Or { others }, actions: [next].into() });
                        }
                        None => error = Some(e),
                    },
                    Inside::Not => verbose_log!("NOT: failed ({}), so it is well", e),
                    Inside::List | Inside::Macro | Inside::And | Inside::Else => error = Some(e),
                }
                continue;
            }
            let Some(top) = frames.last_mut() else { return Ok(()) };
            let Some(action) = top.actions.pop_front() else {
                if matches!(top.inside, Inside::Not) { error = Some("NOT condition: action succeeded (inverted to failure)".to_string()); }
                frames.pop();
                continue;
            };
            if frames.len() >= MOST_DEPTH {
                error = Some("Actions nested too deep: does a macro call itself?".to_string());
                frames.pop();
                continue;
            }
            match action {
                Action::Wait { wait } => {
                    let timer = self.time_manager.schedule_timer(self.serial.clone(), seconds(wait as f64), true);
                    self.paused.borrow_mut().push(Paused { frames, timer, event: None, of_tick });
                    return Ok(());
                }
                Action::WaitFor { wait_for_event, timeout } => match WaitEventType::from_str(&wait_for_event) {
                    Ok(event) => {
                        let timer = self.time_manager.schedule_timer(self.serial.clone(), seconds(timeout.unwrap_or(1.0)), false);
                        self.paused.borrow_mut().push(Paused { frames, timer, event: Some(event), of_tick });
                        return Ok(());
                    }
                    Err(e) => error = Some(e),
                },
                Action::Try { try_actions, else_actions } => frames.push(Frame::new(Inside::Try { otherwise: else_actions }, try_actions)),
                Action::And { and_actions } => frames.push(Frame::new(Inside::And, and_actions)),
                Action::Or { or_actions } => {
                    let mut others: VecDeque<Action> = or_actions.into();
                    match others.pop_front() {
                        Some(first) => frames.push(Frame { inside: Inside::Or { others }, actions: [first].into() }),
                        None => error = Some("All OR conditions failed".to_string()),
                    }
                }
                Action::Not { not_action } => frames.push(Frame::new(Inside::Not, vec![*not_action])),
                Action::Macro(call) => {
                    calls += 1;
                    if calls > MOST_CALLS {
                        error = Some("Too many macros without a pause: does one call itself?".to_string());
                        continue;
                    }
                    match self.expand_single_macro(call) {
                        Ok(actions) => {
                            // the last thing of a macro takes its place: one may go round with a wait, for as long as it likes
                            if frames.last().is_some_and(|f| f.actions.is_empty() && matches!(f.inside, Inside::Macro)) { frames.pop(); }
                            frames.push(Frame::new(Inside::Macro, actions));
                        }
                        Err(e) => error = Some(e),
                    }
                }
                Action::Return { .. } => {
                    // the end of the macro, or of the whole list, from whatever it is inside of there
                    while let Some(f) = frames.pop() {
                        if matches!(f.inside, Inside::Macro | Inside::List) { break; }
                    }
                }
                Action::Fail { .. } => error = Some("Fail action executed".to_string()),
                Action::Key { .. } | Action::Text { .. } if !self.may_send_keys() => {
                    // it goes on from this same action, once the user has answered
                    if let Some(top) = frames.last_mut() { top.actions.push_front(action); }
                    self.paused.borrow_mut().push(Paused { frames, timer: FOR_KEYBOARD, event: None, of_tick });
                    return Ok(());
                }
                action => error = self.perform(action).err(),
            }
        }
    }

    fn may_send_keys(&self) -> bool {
        let tx = self.event_tx.clone();
        keys::keyboard_ready(move |error| send(&tx, DeviceEvent::KeyboardReady { error }))
    }

    /// One action that has no others in it.
    fn perform(&self, action: Action) -> Result<(), String> {
            match action {
                Action::Exec { exec, wait, into } => {
                    // Capturing stdout (`into`) inherently requires waiting for the command,
                    // so it forces synchronous execution and exit-status checking.
                    if wait.unwrap_or(false) || into.is_some() {
                        // Synchronous: wait for command to complete and check exit status
                        let output = crate::platform::shell_command(&exec)
                            .output()
                            .map_err(|e| format!("Failed to execute command '{}': {}", exec, e))?;

                        if !output.status.success() {
                            let stderr = String::from_utf8_lossy(&output.stderr);
                            let exit_code = output
                                .status
                                .code()
                                .map_or("unknown".to_string(), |c| c.to_string());
                            return Err(format!(
                                "Command '{}' failed with exit code {}: {}",
                                exec,
                                exit_code,
                                stderr.trim()
                            ));
                        }

                        // Capture trimmed stdout into a context variable. Same clear-on-empty
                        // grammar as `Action::Set`, routed through the same event so it reuses
                        // the central dedup + page re-evaluation in engine.rs.
                        if let Some(key) = into {
                            let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
                            send(
                                &self.event_tx,
                                DeviceEvent::SetContextVar {
                                    key,
                                    value: if value.is_empty() { None } else { Some(value) },
                                },
                            );
                        }
                    } else {
                        // Asynchronous: fire and forget, but reap the child in a
                        // background thread so finished commands don't linger as zombies.
                        let mut child = crate::platform::shell_command(&exec)
                            .spawn()
                            .map_err(|e| format!("Failed to execute command '{}': {}", exec, e))?;
                        std::thread::spawn(move || {
                            let _ = child.wait();
                        });
                    }
                }
                Action::Set { set } => {
                    // Set a context variable in-daemon, same key=value grammar as
                    // `--set` (empty value clears). Routed through the event loop so
                    // it reuses the central dedup + page re-evaluation in engine.rs.
                    let (key, value) = match set.split_once('=') {
                        Some((k, v)) => (k.trim().to_string(), v.to_string()),
                        None => (set.trim().to_string(), String::new()),
                    };
                    if key.is_empty() {
                        return Err(format!("set action requires key=value, got '{}'", set));
                    }
                    send(
                        &self.event_tx,
                        DeviceEvent::SetContextVar {
                            key,
                            value: if value.is_empty() { None } else { Some(value) },
                        },
                    );
                }
                Action::Jump { jump } => {
                    self.set_page(&jump, false)?;
                }
                Action::AutoJump { auto_jump: _ } => {
                    let class = { self.current_class.borrow().clone() };
                    let title = { self.current_title.borrow().clone() };
                    self.focus_changed(&class, &title, true)
                }
                Action::Focus { focus } => {
                    // Focus action: match against both window class and title
                    set_focus(&focus, &focus)?;
                    verbose_log!(
                        "Requested focus for '{}' (checking both class and title)",
                        focus
                    );
                }
                Action::Key { key } => {
                    keys::send_key_combination(&key)?;
                }
                Action::Text { text } => {
                    keys::send_string(&text)?;
                }
                Action::Refresh { refresh } => {
                    match refresh {
                        RefreshTarget::Dynamic(_) => {
                            // Refresh all dynamic buttons
                            verbose_log!("Refresh: updating all dynamic buttons");
                            let current_page = { *self.current_page_ref.borrow() };
                            let button_count = self.device.button_count();

                            for button_id in 1..=button_count {
                                if let Some(button) = self.find_button(current_page, button_id) {
                                    // Hybrid: explicit dynamic flag takes precedence, otherwise use computed
                                    let is_dynamic =
                                        button.dynamic.unwrap_or(button.is_dynamic_computed);
                                    if is_dynamic {
                                        self.invalidate_and_refresh_button(button_id)?;
                                    }
                                }
                            }
                        }
                        RefreshTarget::Single(button_id) => {
                            // Refresh single button
                            verbose_log!("Refresh: updating button {}", button_id);
                            self.invalidate_and_refresh_button(button_id)?;
                        }
                        RefreshTarget::Multiple(button_ids) => {
                            // Refresh multiple buttons
                            verbose_log!("Refresh: updating {} buttons", button_ids.len());
                            for button_id in button_ids {
                                self.invalidate_and_refresh_button(button_id)?;
                            }
                        }
                    }
                }
                // the rest are the run's own
                _ => {}
            }
        Ok(())
    }

    pub fn encoder_down(&self, _encoder_id: u8) {
        self.cancel_pending_actions();
    }

    pub fn encoder_up(&self, encoder_id: u8) {
        self.cancel_pending_actions();
        let current_page = { *self.current_page_ref.borrow() };
        if let Some(encoder) = self.find_encoder(current_page, encoder_id) {
            if let Some(actions) = &encoder.press {
                if let Err(e) = self.execute_actions(actions.clone()) {
                    error_log!("{}", e);
                }
            }
        }
    }

    pub fn encoder_twist(&self, encoder_id: u8, value: i8) {
        self.cancel_pending_actions();
        let current_page = { *self.current_page_ref.borrow() };
        if let Some(encoder) = self.find_encoder(current_page, encoder_id) {
            let actions = if value > 0 {
                &encoder.twist_right
            } else {
                &encoder.twist_left
            };
            if let Some(actions) = actions {
                if let Err(e) = self.execute_actions(actions.clone()) {
                    error_log!("{}", e);
                }
            }
        }
    }

    pub fn touch_point_down(&self, _point_id: u8) {
        self.cancel_pending_actions();
    }

    pub fn touch_point_up(&self, _point_id: u8) {
        self.cancel_pending_actions();
    }

    pub fn touch_screen_press(&self, _x: u16, _y: u16) {
        self.cancel_pending_actions();
    }

    pub fn touch_screen_long_press(&self, _x: u16, _y: u16) {
        self.cancel_pending_actions();
    }

    pub fn touch_screen_swipe(&self, _from: (u16, u16), _to: (u16, u16)) {
        self.cancel_pending_actions();
    }

    pub fn focus_changed(&self, class: &str, title: &str, force_change: bool) {
        {
            self.current_class.replace(class.to_string());
            self.current_title.replace(title.to_string());
        }

        // If device has no pages configured, nothing to do
        if self.pages.pages.is_empty() {
            return;
        }

        if class.is_empty() && title.is_empty() {
            return;
        }
        if !force_change {
            let old_page = { *self.current_page_ref.borrow() };
            if let Some((name, page)) = self.pages.pages.get_index(old_page) {
                if page.lock.unwrap_or(false) {
                    detail_log!(
                        "[{}] Focus change ignored: current page '{}' is locked",
                        self.serial,
                        name
                    );
                    return;
                }
            }
        }

        // Determine what page the auto-matching logic would select. A page matches when
        // its `when` condition holds (DNF: any group; all keys in a group; any value of a
        // key). Reserved keys `window`/`class`/`title` test the focused window
        // (case-insensitive substring); any other key tests an external context variable.
        let class_lower = class.to_lowercase();
        let title_lower = title.to_lowercase();
        let vars = self.context_vars.read().unwrap();
        let mut target_page: Option<String> = None;
        for (name, page) in &self.pages.pages {
            if let Some(when) = &page.when {
                let matched = when.matches(|key, value| {
                    let value = value.to_lowercase();
                    match key {
                        "window" => class_lower.contains(&value) || title_lower.contains(&value),
                        "class" => class_lower.contains(&value),
                        "title" => title_lower.contains(&value),
                        _ => vars.get(key).is_some_and(|cur| cur.to_lowercase() == value),
                    }
                });
                if matched {
                    target_page = Some(name.clone());
                    break;
                }
            }
        }
        drop(vars);

        // Compare with the last auto-selected target page (skip if force_change=true, e.g., from auto_jump)
        if !force_change {
            let last_target = { self.last_auto_target_page.borrow().clone() };
            if target_page == last_target {
                // Target hasn't changed, swallow the event
                verbose_log!(
                    "Focus event: target page unchanged ({:?}), staying on current page",
                    target_page
                );
                return;
            }
        }

        // Target has changed (or force_change=true), update tracking
        verbose_log!(
            "Focus event: target page changed to {:?} (force_change={})",
            target_page,
            force_change
        );
        self.last_auto_target_page.replace(target_page.clone());

        // If we found a matching page, switch to it
        if let Some(page_name) = target_page {
            if let Err(error) = self.set_page(&page_name, true) {
                error_log!("{}", error);
            }
            return;
        }

        // No matching page found - apply restore policy based on restore_mode
        match self.pages.restore_mode {
            FocusChangeRestorePolicy::Last => {
                // Restore to last active page if available
                let last_active_page = { self.last_active_page.borrow().clone() };
                if let Some(last_active_page) = last_active_page {
                    if let Err(e) = self.set_page(&last_active_page, false) {
                        error_log!("{}", e);
                    }
                    self.last_active_page.take();
                }
            }
            FocusChangeRestorePolicy::Main => {
                // Always restore to main page when no match found
                let main_page = match &self.pages.main_page {
                    Some(page_name) => Some(page_name),
                    None => self.pages.pages.get_index(0).map(|(name, _)| name),
                };
                if let Some(main_page) = main_page {
                    if let Err(e) = self.set_page(main_page, false) {
                        error_log!("{}", e);
                    }
                } else {
                    error_log!("Cannot restore to main page: no pages available");
                }
                self.last_active_page.take();
            }
            FocusChangeRestorePolicy::Keep => {
                // Keep current page, do nothing
            }
        }
    }

    /// Invalidates cache and refreshes a single button with dynamic parameter evaluation.
    /// Returns error if button number is invalid or button doesn't exist in config.
    fn invalidate_and_refresh_button(&self, button_id: u8) -> Result<(), String> {
        let button_count = self.device.button_count();

        // Validate button range
        if button_id < 1 || button_id > button_count {
            return Err(format!(
                "Invalid button number: {} (valid range: 1-{})",
                button_id, button_count
            ));
        }

        let current_page = { *self.current_page_ref.borrow() };

        // If button has no config, nothing to refresh
        let button = match self.find_button(current_page, button_id) {
            Some(b) => b,
            None => return Ok(()),
        };

        // Invalidate cache for this button
        {
            let mut button_images = self.button_images.borrow_mut();
            button_images[button_id as usize - 1] = String::new();
        }

        // Re-render button (update_button will evaluate dynamic params internally)
        let mut invalid_indices = Vec::new();
        self.update_button(
            button,
            button_id,
            &mut invalid_indices,
        );

        // Flush to device
        self.device
            .flush()
            .map_err(|e| format!("Failed to flush device: {}", e))?;

        Ok(())
    }

    fn update_button(&self, button: &Button, button_index: u8, invalid_indices: &mut Vec<u8>) {
        // Do not render or load icons from disk while the device is unopenable.
        // The tick loop is already gated in handle_tick; this also covers
        // button/focus-driven renders that arrive during a disconnect.
        if !self.device.ensure_connected() {
            return;
        }
        let at = button_index as usize - 1;
        let (w, h) = self.device.button_image_size();
        let feedback = self.device.supports_button_press_feedback();
        let effect = feedback.then_some(&self.pages.press_effect);
        let evaluate = |text: &str| {
            evaluate_dynamic_params(text, &self.services_config, &self.services_state, &self.services_active, &self.context_vars)
        };
        let mut visual = Visual::new(button, &evaluate);
        let icon_dir = self.image_dir.as_deref().map(std::path::Path::new);
        // without an icon that is not there, the rest of the button is shown
        let missing = visual.icon.take_if(|i| render::find(i, icon_dir).is_none());

        // the same picture is not sent again
        let key = visual.key(effect);
        if self.button_images.borrow()[at] == key {
            return;
        }
        self.button_images.borrow_mut()[at] = key;
        if let Some(icon) = missing {
            warn_log!("Image not found: {}", icon);
        }

        if visual.is_empty() {
            self.button_canvases.borrow_mut()[at] = None;
            self.device
                .clear_button_image(button_index - 1)
                .unwrap_or_else(|e| error_log!("Error while clearing button image: {}", e));
            return;
        }
        let canvas = match visual.canvas((w as u32, h as u32), effect, icon_dir, &self.colors) {
            Ok(canvas) => canvas,
            Err(e) => {
                error_log!("{}", e);
                invalid_indices.push(button_index);
                return;
            }
        };
        self.button_canvases.borrow_mut()[at] = Some(canvas.clone());
        let pressed = self.button_pressed.borrow()[at];
        let image = match effect {
            Some(effect) => render::with_effect(&canvas, (w as u32, h as u32), effect, pressed, &self.colors),
            None => canvas,
        };
        self.device
            .set_button_image(button_index - 1, DynamicImage::ImageRgba8(image))
            .unwrap_or_else(|e| error_log!("Error while setting button image: {}", e));
    }

    /// Clear a button and its cache entry
    fn clear_button(&self, button_index: u8) {
        // Clear the button image on the device
        self.device
            .clear_button_image(button_index - 1)
            .unwrap_or_else(|e| {
                error_log!("Error while clearing button image: {}", e);
            });

        // Clear the cache for this button so it can be redrawn properly next time
        let mut button_images = self.button_images.borrow_mut();
        button_images[button_index as usize - 1] = String::new();
    }

    /// Invalidate the per-button device-state cache so the next render redraws
    /// every button. Used after a reconnect, where the device's on-screen
    /// contents are unknown. Does not clear decoded image data.
    fn invalidate_all_buttons(&self) {
        let button_count = self.device.button_count() as usize;
        *self.button_images.borrow_mut() = vec![String::new(); button_count];
    }

    fn refresh_page(&self) {
        // Skip all device I/O (clears, renders, flush) while disconnected — the
        // reconnect transition in handle_tick redraws the page once the device
        // is openable again.
        if !self.device.ensure_connected() {
            return;
        }

        // If no valid page is set, clear all buttons and return
        if !self.has_valid_page() {
            let button_count = self.device.button_count();
            for button_index in 1..=button_count {
                self.clear_button(button_index);
            }
            self.device
                .flush()
                .unwrap_or_else(|e| error_log!("Error while flushing device: {}", e));
            return;
        }

        let button_count = self.device.button_count();
        let current_page = { *self.current_page_ref.borrow() };
        let mut invalid_indices = Vec::new();
        for button_index in 1..=button_count {
            if let Some(button) = self.find_button(current_page, button_index).as_ref() {
                self.update_button(
                    button,
                    button_index,
                    &mut invalid_indices,
                );
            } else {
                self.clear_button(button_index);
            }
        }
        self.device
            .flush()
            .unwrap_or_else(|e| error_log!("Error while flushing device: {}", e));
        // Process all invalid button indices
        for &button_index in &invalid_indices {
            self.clear_button(button_index);
        }
    }

    fn set_page(&self, page_name: &String, is_auto: bool) -> Result<(), String> {
        let page = self.pages.pages.get_index_of(page_name);
        if let Some(page) = page {
            let old_page = { *self.current_page_ref.borrow_mut() };
            if page != old_page {
                detail_log!("[{}] Page changed to '{}'", self.serial, page_name);

                if is_auto {
                    if self.last_active_page.borrow().is_none() {
                        // only if the page that the old_page refers to is not locked, update the active page
                        if let Some((name, target_page)) = self.pages.pages.get_index(old_page) {
                            if !target_page.lock.unwrap_or(false) {
                                self.last_active_page.replace(Some(name.clone()));
                            }
                        }
                    }
                } else {
                    if self
                        .pages
                        .pages
                        .get_index(page)
                        .is_none_or(|(_, target_page)| !target_page.lock.unwrap_or(false))
                    {
                        self.last_active_page.take();
                    }
                }
                self.current_page_ref.replace(page);
                self.button_pressed.borrow_mut().iter_mut().for_each(|p| *p = false);
                self.refresh_page();
                send(&self.event_tx, DeviceEvent::PageShown { sn: self.serial.clone() });
            }
            Ok(())
        } else {
            Err(format!("Page not found: {}", page_name))
        }
    }

    fn find_page(&self, page_id: usize) -> Option<&Page> {
        self.pages.pages.get_index(page_id).map(|(_, page)| page)
    }

    fn has_valid_page(&self) -> bool {
        let current = *self.current_page_ref.borrow();
        current != usize::MAX && self.pages.pages.get_index(current).is_some()
    }

    fn find_button(&self, page_id: usize, button_id: u8) -> Option<&Button> {
        let key = format!("button{}", button_id); // Generate the key based on button_id
        let page = self.find_page(page_id)?;
        if let Some(bc) = page.buttons.get(&key) {
            match bc {
                ButtonConfig::Template(template) => {
                    match self.button_templates.as_ref().as_ref()?.get(template) {
                        Some(button) => Some(button),
                        None => {
                            warn_log!("Button template '{}' not found", template);
                            None
                        }
                    }
                }
                ButtonConfig::Detailed(bc) => Some(bc),
            }
        } else {
            None
        }
    }

    fn find_encoder(&self, page_id: usize, encoder_id: u8) -> Option<&Encoder> {
        let key = format!("encoder{}", encoder_id);
        let page = self.find_page(page_id)?;
        page.encoders.as_ref()?.get(&key)
    }
}

