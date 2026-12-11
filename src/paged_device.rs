// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025 Panayotis Katsaloulis

use crate::context::ContextVars;
use crate::device_manager::find_path;
use crate::device_trait::KeydeckDevice;
use crate::dynamic_params::evaluate_dynamic_params;
use crate::event::{send, DeviceEvent, WaitEventType};
use crate::graphics_renderer;
use crate::platform::{process_escape_sequences, send_key_combination, send_string, set_focus};
use crate::listener_button::button_listener;
use crate::listener_time::TimeManager;
use crate::pages::{
    Action, Button, ButtonConfig, Direction, DrawConfig, Encoder, FocusChangeRestorePolicy,
    GraphicType, MacroCall, Page, Pages, RefreshTarget, ServiceConfig, TextConfig,
};
use crate::services::ServicesState;
use crate::text_renderer;
use crate::press_effect::compose_button;
use crate::{detail_log, error_log, verbose_log, warn_log};
use image::imageops::overlay;
use image::{open, DynamicImage, Rgba, RgbaImage};
use indexmap::IndexMap;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Represents a queue of actions waiting to be executed after an event occurs.
/// Created when a WaitFor action is executed, and resumed when the corresponding event arrives.
struct PendingActionQueue {
    /// Remaining actions to execute after the event
    actions: Vec<Action>,
    /// Timestamp when this queue was last modified, used for timeout detection
    last_modified: Instant,
    /// Maximum time to wait for the event before dropping the queue
    timeout: Duration,
    /// The event type we're waiting for
    event_type: WaitEventType,
}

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

/// What to paint on a single button, resolved from its configuration.
///
/// Every caller previously spelled these seven fields out twice — once for a
/// button with an icon and once for one without — which is the only difference
/// between the two cases.
struct ButtonVisual {
    image: String,
    image_path: Option<String>,
    background: Option<String>,
    draw: Option<Vec<DrawConfig>>,
    text: Option<TextConfig>,
    outline: Option<String>,
    text_color: Option<String>,
}

impl ButtonVisual {
    /// An icon-less button still draws its background, graphics and text; it
    /// simply has no image file to load, so there is no directory to look in.
    fn of(button: &Button, image_dir: &Option<String>) -> Self {
        let (image, image_path) = match &button.icon {
            Some(icon) => (icon.clone(), image_dir.clone()),
            None => (String::new(), None),
        };
        Self {
            image,
            image_path,
            background: button.background.clone(),
            draw: button.draw.clone(),
            text: button.text.clone(),
            outline: button.outline.clone(),
            text_color: button.text_color.clone(),
        }
    }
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
    button_backgrounds: RefCell<Vec<String>>,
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
    pending_actions: RefCell<Option<PendingActionQueue>>,
    time_manager: Arc<TimeManager>,
    background_image: Option<String>,
    event_tx: Sender<DeviceEvent>,
}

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
                match image::open(bg_path) {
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
            button_backgrounds: RefCell::new(vec![String::new(); button_count]),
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
            pending_actions: RefCell::new(None),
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
                if let Err(e) = self.execute_actions(actions.clone()) {
                    error_log!("Error executing tick actions: {}", e);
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
                match image::open(bg_path) {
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
            *self.button_backgrounds.borrow_mut() = vec![String::new(); button_count];
            *self.button_canvases.borrow_mut() = vec![None; button_count];
        }

        // Check if current page still exists in new configuration
        let page_exists = if let Some(ref page_name) = current_page_name {
            self.pages.pages.contains_key(page_name)
        } else {
            false
        };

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

        // Re-render the current page with new configuration
        self.refresh_page();
    }

    /// Check if there are pending actions waiting for a specific event.
    /// If event type matches, resume action execution. Returns true if event was consumed.
    pub fn check_pending_event(&self, event_type: &WaitEventType) -> bool {
        // Take the pending actions if any exist
        let pending = { self.pending_actions.borrow_mut().take() }; // Borrow ends here

        if let Some(pending) = pending {
            // Check timeout
            if pending.last_modified.elapsed() > pending.timeout {
                verbose_log!(
                    "Pending action queue timed out for event '{}'",
                    pending.event_type.as_str()
                );
                return false;
            }

            // Check if event type matches
            if &pending.event_type != event_type {
                // Different event type, put queue back
                *self.pending_actions.borrow_mut() = Some(pending);
                return false;
            }

            // Event type matches, resume actions
            verbose_log!(
                "WaitFor condition met for event '{}', resuming actions",
                event_type.as_str()
            );
            if let Err(e) = self.execute_actions(pending.actions) {
                error_log!("{}", e);
            }
            return true;
        }
        false
    }

    /// Cancels any pending action queue.
    /// This is called when user interacts with the device (button press, encoder twist, etc.)
    /// to clear any actions that were waiting for events. Provides a central location
    /// for future conditional logic if needed.
    fn cancel_pending_actions(&self) {
        if let Some(pending) = self.pending_actions.borrow_mut().take() {
            verbose_log!(
                "Canceling pending actions that were waiting for event '{}'",
                pending.event_type.as_str()
            );
        }
    }

    /// Returns true if the button has actions configured on the current page
    fn button_has_actions(&self, button_id: u8) -> bool {
        let current_page = *self.current_page_ref.borrow();
        self.find_button(current_page, button_id)
            .and_then(|b| b.actions.as_ref())
            .is_some_and(|a| !a.is_empty())
    }

    pub fn button_down(&self, button_id: u8) {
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

    /// Recursively substitutes ${param} placeholders in a YAML Value with provided parameters.
    fn substitute_in_value(value: &mut serde_yaml_ng::Value, params: &HashMap<String, String>) {
        match value {
            serde_yaml_ng::Value::String(s) => {
                // Replace all ${param} patterns in the string
                for (key, val) in params {
                    let pattern = format!("${{{}}}", key);
                    *s = s.replace(&pattern, val);
                }
            }
            serde_yaml_ng::Value::Sequence(seq) => {
                for item in seq {
                    Self::substitute_in_value(item, params);
                }
            }
            serde_yaml_ng::Value::Mapping(map) => {
                for (_, v) in map {
                    Self::substitute_in_value(v, params);
                }
            }
            _ => {}
        }
    }

    /// Expands a single macro call into a sequence of actions.
    /// This performs parameter substitution and parses the macro's actions.
    fn expand_single_macro(&self, macro_call: MacroCall) -> Result<Vec<Action>, String> {
        // Extract macro name and provided parameters
        let macro_name = macro_call.name;
        let provided_params = macro_call.params;

        // Find the macro definition
        let macros = self
            .macros
            .as_ref()
            .as_ref()
            .ok_or_else(|| "No macros defined".to_string())?;
        let macro_def = macros
            .get(&macro_name)
            .ok_or_else(|| format!("Macro '{}' not found", macro_name))?;

        // Merge provided params with default params (provided params override defaults)
        let mut final_params = macro_def.params.clone().unwrap_or_default();
        for (key, value) in provided_params {
            final_params.insert(key, value);
        }

        // Clone the macro's actions Value for substitution
        let mut actions_value = macro_def.actions.clone();

        // Substitute parameters in the YAML value
        Self::substitute_in_value(&mut actions_value, &final_params);

        // Parse the substituted YAML into Vec<Action>
        let actions: Vec<Action> = serde_yaml_ng::from_value(actions_value).map_err(|e| {
            format!(
                "Failed to parse macro '{}' actions after parameter substitution: {}",
                macro_name, e
            )
        })?;

        verbose_log!(
            "Expanded macro '{}' with {} actions",
            macro_name,
            actions.len()
        );
        Ok(actions)
    }

    /// Execute a sequence of actions. Returns when actions are complete, or pauses
    /// when a waitFor action needs to wait for an event to occur.
    /// Returns Ok(()) if all actions succeed, Err(message) on failure.
    fn execute_actions(&self, actions: Vec<Action>) -> Result<(), String> {
        let mut actions_iter = actions.into_iter();

        while let Some(action) = actions_iter.next() {
            match action {
                Action::Exec { exec, wait, into } => {
                    let (shell, flag) = crate::platform::exec_shell();
                    // Capturing stdout (`into`) inherently requires waiting for the command,
                    // so it forces synchronous execution and exit-status checking.
                    if wait.unwrap_or(false) || into.is_some() {
                        // Synchronous: wait for command to complete and check exit status
                        let output = std::process::Command::new(shell)
                            .arg(flag)
                            .arg(&exec)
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
                        // the central dedup + page re-evaluation in server.rs.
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
                        let mut child = std::process::Command::new(shell)
                            .arg(flag)
                            .arg(&exec)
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
                    // it reuses the central dedup + page re-evaluation in server.rs.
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
                Action::WaitFor {
                    wait_for_event,
                    timeout,
                } => {
                    let event_type = WaitEventType::from_str(&wait_for_event)?;
                    let timeout_secs = timeout.unwrap_or(1.0);

                    // Pause and wait for the event to occur
                    let remaining: Vec<Action> = actions_iter.collect();

                    *self.pending_actions.borrow_mut() = Some(PendingActionQueue {
                        actions: remaining,
                        last_modified: Instant::now(),
                        timeout: Duration::from_secs_f64(timeout_secs),
                        event_type: event_type.clone(),
                    });

                    verbose_log!(
                        "WaitFor paused, waiting for event '{}' (timeout: {}s)",
                        event_type.as_str(),
                        timeout_secs
                    );
                    return Ok(()); // Pause execution, will resume when event arrives
                }
                Action::Wait { wait } => {
                    // Schedule an async timer event instead of blocking
                    self.time_manager
                        .schedule_timer(self.serial.clone(), Duration::from_secs_f64(wait as f64));

                    // Pause and wait for the TimerComplete event
                    let remaining: Vec<Action> = actions_iter.collect();

                    *self.pending_actions.borrow_mut() = Some(PendingActionQueue {
                        actions: remaining,
                        last_modified: Instant::now(),
                        timeout: Duration::from_secs_f64((wait as f64) * 2.0), // Generous timeout
                        event_type: WaitEventType::Timer,
                    });

                    verbose_log!("Wait scheduled for {}s (non-blocking)", wait);
                    return Ok(()); // Non-blocking return, will resume when TimerComplete arrives
                }
                Action::Key { key } => {
                    send_key_combination(&key)?;
                }
                Action::Text { text } => {
                    send_string(&text)?;
                }
                Action::Try {
                    try_actions,
                    else_actions,
                } => {
                    // Execute try block
                    let try_result = self.execute_actions(try_actions);

                    if try_result.is_err() {
                        // Try block failed
                        if let Some(error_msg) = try_result.as_ref().err() {
                            verbose_log!("Try block failed: {}", error_msg);
                        }

                        if let Some(else_acts) = else_actions {
                            verbose_log!("Executing else block");
                            // Execute else block - errors propagate
                            self.execute_actions(else_acts)?;
                        } else {
                            // No else block, swallow error and continue
                            verbose_log!("No else block, continuing");
                        }
                    }
                    // If try succeeded, skip else block and continue
                }
                Action::Macro(macro_call) => {
                    // Expand this macro only
                    let expanded_actions = self.expand_single_macro(macro_call.clone())?;

                    // Prepend expanded actions to remaining actions
                    let remaining: Vec<Action> = actions_iter.collect();
                    let mut new_queue = expanded_actions;
                    new_queue.extend(remaining);

                    // Recursively execute the new queue
                    return self.execute_actions(new_queue);
                }
                Action::Return { .. } => {
                    verbose_log!("Return action: stopping execution successfully");
                    return Ok(());
                }
                Action::Fail { .. } => {
                    verbose_log!("Fail action: stopping execution with error");
                    return Err("Fail action executed".to_string());
                }
                Action::And { and_actions } => {
                    // Execute all actions sequentially, short-circuit on first error
                    verbose_log!("AND: executing {} conditions", and_actions.len());
                    for action in and_actions {
                        self.execute_actions(vec![action])?; // Propagate first error
                    }
                    verbose_log!("AND: all conditions succeeded");
                    // All succeeded, continue
                }
                Action::Or { or_actions } => {
                    // Execute actions sequentially until one succeeds
                    verbose_log!("OR: trying {} conditions", or_actions.len());
                    let mut last_error = None;
                    for (idx, action) in or_actions.into_iter().enumerate() {
                        match self.execute_actions(vec![action]) {
                            Ok(_) => {
                                verbose_log!("OR: condition {} succeeded", idx + 1);
                                return Ok(()); // First success, stop and succeed
                            }
                            Err(e) => {
                                verbose_log!("OR: condition {} failed: {}", idx + 1, e);
                                last_error = Some(e); // Store error, try next
                            }
                        }
                    }
                    // All failed, return last error
                    return Err(
                        last_error.unwrap_or_else(|| "All OR conditions failed".to_string())
                    );
                }
                Action::Not { not_action } => {
                    // Invert the result of the action
                    verbose_log!("NOT: inverting action result");
                    match self.execute_actions(vec![*not_action]) {
                        Ok(_) => {
                            verbose_log!("NOT: action succeeded, inverting to failure");
                            return Err(
                                "NOT condition: action succeeded (inverted to failure)".to_string()
                            );
                        }
                        Err(e) => {
                            verbose_log!("NOT: action failed ({}), inverting to success", e);
                            // Action failed, NOT inverts to success, continue
                        }
                    }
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
            }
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

    /// Render a graphic based on DrawConfig
    /// Evaluates dynamic parameters, parses colors, and calls appropriate renderer
    /// Get color for a value using color_map if available, otherwise use base_color
    fn get_color_for_value(
        &self,
        draw_config: &DrawConfig,
        value: f32,
        range: (f32, f32),
        base_color: (u8, u8, u8),
    ) -> (u8, u8, u8) {
        if let Some(ref color_map) = draw_config.color_map {
            let percent = if range.1 > range.0 {
                ((value - range.0) / (range.1 - range.0) * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            };
            self.parse_color_map(color_map, percent)
                .unwrap_or(base_color)
        } else {
            base_color
        }
    }

    /// Parse color_map into format expected by graphics_renderer
    fn parse_color_map(
        &self,
        color_map: &[crate::pages::ColorMapEntry],
        value_percent: f32,
    ) -> Option<(u8, u8, u8)> {
        let mut parsed_map: Vec<(f32, (u8, u8, u8))> = Vec::new();

        for entry in color_map {
            match entry {
                crate::pages::ColorMapEntry::Array(arr) => {
                    // arr[0] is threshold (number), arr[1] is color (string)
                    if let Some(threshold) = arr[0].as_f64() {
                        if let Some(color_str) = arr[1].as_str() {
                            if let Ok(rgb) = graphics_renderer::parse_hex_color(color_str) {
                                parsed_map.push((threshold as f32, rgb));
                            }
                        }
                    }
                }
            }
        }

        if parsed_map.is_empty() {
            return None;
        }

        // Sort by threshold
        parsed_map.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

        Some(graphics_renderer::calculate_color_from_map(
            value_percent,
            &parsed_map,
        ))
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
            let mut button_backgrounds = self.button_backgrounds.borrow_mut();
            button_images[button_id as usize - 1] = String::new();
            button_backgrounds[button_id as usize - 1] = String::new();
        }

        // Re-render button (update_button will evaluate dynamic params internally)
        let mut invalid_indices = Vec::new();
        self.update_button(
            ButtonVisual::of(button, &self.image_dir),
            button_id,
            &mut invalid_indices,
        );

        // Flush to device
        self.device
            .flush()
            .map_err(|e| format!("Failed to flush device: {}", e))?;

        Ok(())
    }

    fn update_button(
        &self,
        visual: ButtonVisual,
        button_index: u8,
        invalid_indices: &mut Vec<u8>,
    ) {
        let ButtonVisual {
            image,
            image_path,
            background,
            draw,
            text,
            outline,
            text_color,
        } = visual;
        let image = image.as_str();
        // Do not render or load icons from disk while the device is unopenable.
        // The tick loop is already gated in handle_tick; this also covers
        // button/focus-driven renders that arrive during a disconnect.
        if !self.device.ensure_connected() {
            return;
        }

        // Get the button size from the device, reduced by press effect canvas requirements
        let (device_w, device_h) = {
            let (w, h) = self.device.button_image_size();
            (w as u32, h as u32)
        };
        let (reduce_w, reduce_h) = if self.device.supports_button_press_feedback() {
            self.pages.press_effect.canvas_reduction()
        } else {
            (0, 0)
        };
        let (width, height) = (device_w - reduce_w, device_h - reduce_h);

        // Determine if we're rendering text or using an icon
        let has_text = text.is_some();
        let mut text_str = if let Some(ref text_cfg) = text {
            match text_cfg {
                TextConfig::Simple(s) => s.clone(),
                TextConfig::Detailed { value, .. } => value.clone(),
            }
        } else {
            String::new()
        };

        // Evaluate dynamic parameters in text (${time:}, ${env:}, ${service:})
        if !text_str.is_empty() && text_str.contains("${") {
            let params = evaluate_dynamic_params(
                &text_str,
                &self.services_config,
                &self.services_state,
                &self.services_active,
                &self.context_vars,
            );
            // Substitute parameters
            for (pattern, value) in params {
                let full_pattern = format!("${{{}}}", pattern);
                text_str = text_str.replace(&full_pattern, &value);
            }
        }

        // Process escape sequences (\n, \t, \r, \\, \e) for display
        if !text_str.is_empty() {
            text_str = process_escape_sequences(&text_str).into_iter().collect();
        }

        // Find the icon path if provided
        let image_exists = if !image.is_empty() {
            find_path(image, image_path.clone())
        } else {
            Some(image.to_string())
        };
        let image_path = if let Some(image) = image_exists {
            image
        } else {
            if !image.is_empty() {
                warn_log!("Image not found: {}", image);
            }
            "".to_string()
        };

        let bg_color_str = if let Some(bg_color) = background.as_ref() {
            bg_color.as_str()
        } else {
            ""
        };

        // Extract font_size from TextConfig if available
        let font_size_str = if let Some(TextConfig::Detailed { font_size, .. }) = &text {
            font_size.map(|fs| fs.to_string()).unwrap_or_default()
        } else {
            String::new()
        };

        let text_color_str = text_color.as_deref().unwrap_or("");
        let outline_str = outline.as_deref().unwrap_or("");

        // Create cache key including all visual properties that affect rendering
        let cache_key = format!(
            "{}:{}:{}:{}:{}:{}",
            image_path, bg_color_str, text_str, text_color_str, outline_str, font_size_str
        );

        {
            // Check if the button state is the same as the current one
            let mut button_images = self.button_images.borrow_mut();
            let mut button_backgrounds = self.button_backgrounds.borrow_mut();
            if button_images[button_index as usize - 1] == cache_key
                && button_backgrounds[button_index as usize - 1] == bg_color_str
            {
                // No need to update the button
                return;
            }
            // Update the cache key
            button_images[button_index as usize - 1] = cache_key;
            button_backgrounds[button_index as usize - 1] = bg_color_str.to_string();
        }

        // If button has no content at all, clear it so background shows through
        let has_content = background.is_some() || !image_path.is_empty() || !text_str.is_empty() || draw.is_some();
        if !has_content {
            self.button_canvases.borrow_mut()[button_index as usize - 1] = None;
            self.device
                .clear_button_image(button_index - 1)
                .unwrap_or_else(|e| error_log!("Error while clearing button image: {}", e));
            return;
        }

        // Simple linear pipeline: Create ONE canvas, then modify it step by step

        // Step 1: Create base canvas with background color
        let bg_color = if let Some(ref bg) = background {
            let (r, g, b) = string_to_color(bg, &self.colors).unwrap_or((0, 0, 0));
            Rgba([r, g, b, 255])
        } else {
            Rgba([0, 0, 0, 0]) // Transparent when no background; flattened to black for JPEG/BMP
        };
        let mut canvas = RgbaImage::from_pixel(width, height, bg_color);

        // Step 2: Overlay icon image if provided (scaled with Lanczos filter)
        if !image_path.is_empty() {
            match open(&image_path) {
                Ok(icon_img) => {
                    let img_width = icon_img.width();
                    let img_height = icon_img.height();

                    // Calculate scaling factor to fit while maintaining aspect ratio
                    let scale_x = width as f32 / img_width as f32;
                    let scale_y = height as f32 / img_height as f32;
                    let scale = scale_x.min(scale_y);

                    let new_width = (img_width as f32 * scale) as u32;
                    let new_height = (img_height as f32 * scale) as u32;

                    // Center the image
                    let x_offset = (width - new_width) / 2;
                    let y_offset = (height - new_height) / 2;

                    // Resize and overlay with Lanczos filter
                    let resized = icon_img.resize_exact(
                        new_width,
                        new_height,
                        image::imageops::FilterType::Lanczos3,
                    );
                    overlay(&mut canvas, &resized, x_offset as i64, y_offset as i64);
                }
                Err(_) => {
                    error_log!("Error while opening image: {}", image_path);
                    invalid_indices.push(button_index);
                    return;
                }
            }
        }

        // Step 3: Render graphics array directly on the canvas
        // Graphics are drawn in order (first item drawn first, last item on top)
        if let Some(ref draw_configs) = draw {
            for draw_config in draw_configs {
                verbose_log!(
                    "Rendering graphic: type={:?}, value={}",
                    draw_config.graphic_type,
                    draw_config.value
                );

                // Evaluate dynamic parameters in value
                let mut value_str = draw_config.value.clone();
                if value_str.contains("${") {
                    let params = evaluate_dynamic_params(
                        &value_str,
                        &self.services_config,
                        &self.services_state,
                        &self.services_active,
                        &self.context_vars,
                    );
                    for (pattern, value) in params {
                        let full_pattern = format!("${{{}}}", pattern);
                        value_str = value_str.replace(&full_pattern, &value);
                    }
                }

                // Calculate position with padding or use explicit position
                let (x, y) = if let Some(pos) = draw_config.position {
                    (pos[0] as i64, pos[1] as i64)
                } else {
                    let padding = draw_config.padding.unwrap_or(5) as i64;
                    (padding, padding)
                };

                // Calculate dimensions
                let padding = draw_config.padding.unwrap_or(5);
                let draw_width = draw_config
                    .width
                    .unwrap_or(width.saturating_sub(2 * padding));
                let draw_height = draw_config
                    .height
                    .unwrap_or(height.saturating_sub(2 * padding));

                // Parse color
                let base_color = if let Some(ref color_str) = draw_config.color {
                    graphics_renderer::parse_hex_color(color_str).unwrap_or_else(|e| {
                        error_log!("Error parsing draw color: {}", e);
                        (255, 255, 255)
                    })
                } else {
                    (255, 255, 255)
                };

                let range = (draw_config.range[0], draw_config.range[1]);

                // Render based on graphic type
                match &draw_config.graphic_type {
                    GraphicType::Bar => {
                        if let Ok(value) = value_str.trim().parse::<f32>() {
                            let color =
                                self.get_color_for_value(draw_config, value, range, base_color);

                            // Determine direction from optional direction field
                            let direction = match draw_config.direction.as_ref() {
                                Some(Direction::LeftToRight) => {
                                    graphics_renderer::BarDirection::LeftToRight
                                }
                                Some(Direction::RightToLeft) => {
                                    graphics_renderer::BarDirection::RightToLeft
                                }
                                Some(Direction::TopToBottom) => {
                                    graphics_renderer::BarDirection::TopToBottom
                                }
                                Some(Direction::BottomToTop) => {
                                    graphics_renderer::BarDirection::BottomToTop
                                }
                                None => graphics_renderer::BarDirection::BottomToTop, // Default: bottom to top
                            };

                            graphics_renderer::render_bar(
                                &mut canvas,
                                graphics_renderer::Area {
                                    x,
                                    y,
                                    width: draw_width,
                                    height: draw_height,
                                },
                                value,
                                range,
                                color,
                                graphics_renderer::BarStyle {
                                    segments: draw_config.segments,
                                    direction,
                                },
                            );
                        }
                    }
                    GraphicType::Gauge => {
                        if let Ok(value) = value_str.trim().parse::<f32>() {
                            let color =
                                self.get_color_for_value(draw_config, value, range, base_color);
                            graphics_renderer::render_gauge(
                                &mut canvas,
                                graphics_renderer::Area {
                                    x,
                                    y,
                                    width: draw_width,
                                    height: draw_height,
                                },
                                value,
                                range,
                                color,
                            );
                        }
                    }
                    GraphicType::MultiBar => {
                        let values: Vec<f32> = value_str
                            .split_whitespace()
                            .filter_map(|s| s.parse::<f32>().ok())
                            .collect();
                        if !values.is_empty() {
                            let bar_spacing = draw_config.bar_spacing.unwrap_or(2);

                            // Calculate color for each bar based on its value
                            let colors: Vec<(u8, u8, u8)> = values
                                .iter()
                                .map(|&value| {
                                    self.get_color_for_value(draw_config, value, range, base_color)
                                })
                                .collect();

                            // Determine direction
                            let direction = match draw_config.direction.as_ref() {
                                Some(Direction::LeftToRight) => {
                                    graphics_renderer::BarDirection::LeftToRight
                                }
                                Some(Direction::RightToLeft) => {
                                    graphics_renderer::BarDirection::RightToLeft
                                }
                                Some(Direction::TopToBottom) => {
                                    graphics_renderer::BarDirection::TopToBottom
                                }
                                Some(Direction::BottomToTop) => {
                                    graphics_renderer::BarDirection::BottomToTop
                                }
                                None => graphics_renderer::BarDirection::BottomToTop, // Default: vertical bars side-by-side
                            };

                            graphics_renderer::render_multi_bar(
                                &mut canvas,
                                graphics_renderer::Area {
                                    x,
                                    y,
                                    width: draw_width,
                                    height: draw_height,
                                },
                                &values,
                                range,
                                &colors,
                                bar_spacing,
                                graphics_renderer::BarStyle {
                                    segments: draw_config.segments,
                                    direction,
                                },
                            );
                        }
                    }
                }
            }
        }

        // Step 4: Render text on the canvas
        if has_text {
            verbose_log!("Rendering text '{}' on canvas", text_str);
            let font_size = if let Some(TextConfig::Detailed { font_size, .. }) = text {
                font_size
            } else {
                None
            };

            // Parse outline color if provided
            let outline_rgb = if let Some(ref outline_str) = outline {
                match string_to_color(outline_str, &self.colors) {
                    Ok((r, g, b)) => Some([r, g, b]),
                    Err(_) => None,
                }
            } else {
                None
            };

            // Parse text color if provided (defaults to white in renderer)
            let text_color_rgba = if let Some(ref color_str) = text_color {
                match string_to_color(color_str, &self.colors) {
                    Ok((r, g, b)) => Some(image::Rgba([r, g, b, 255u8])),
                    Err(_) => None,
                }
            } else {
                None
            };

            // Render text directly onto the canvas
            text_renderer::render_text_on_canvas(
                &mut canvas,
                &text_str,
                font_size,
                text_color_rgba,
                outline_rgb,
            );
        }

        // Cache the unmodified canvas for future re-renders
        self.button_canvases.borrow_mut()[button_index as usize - 1] = Some(canvas.clone());

        // Compose final image with press effect (always, for translate/emboss border)
        let final_canvas = if self.device.supports_button_press_feedback() {
            let pressed = self.button_pressed.borrow()[button_index as usize - 1];
            let border_rgba = self
                .pages
                .press_effect
                .border_color()
                .and_then(|c| string_to_color(c, &self.colors).ok())
                .map(|(r, g, b)| Rgba([r, g, b, 255]));
            compose_button(&canvas, device_w, device_h, &self.pages.press_effect, pressed, border_rgba)
        } else {
            canvas
        };

        let image_data = DynamicImage::ImageRgba8(final_canvas);

        // Set the final button image
        self.device
            .set_button_image(button_index - 1, image_data)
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
        let mut button_backgrounds = self.button_backgrounds.borrow_mut();
        button_images[button_index as usize - 1] = String::new();
        button_backgrounds[button_index as usize - 1] = String::new();
    }

    /// Invalidate the per-button device-state cache so the next render redraws
    /// every button. Used after a reconnect, where the device's on-screen
    /// contents are unknown. Does not clear decoded image data.
    fn invalidate_all_buttons(&self) {
        let button_count = self.device.button_count() as usize;
        *self.button_images.borrow_mut() = vec![String::new(); button_count];
        *self.button_backgrounds.borrow_mut() = vec![String::new(); button_count];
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
                    ButtonVisual::of(button, &self.image_dir),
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

fn string_to_color(
    color: &str,
    named_colors: &Option<IndexMap<String, String>>,
) -> Result<(u8, u8, u8), String> {
    if (color.len() == 8 || color.len() == 10) && color.starts_with("0x") {
        let offset = if color.len() == 10 { 2 } else { 0 };
        let a = if color.len() == 10 {
            u8::from_str_radix(&color[2..4], 16)
                .map_err(|_| format!("Invalid color format: {}", color))?
        } else {
            255
        };
        let r = u8::from_str_radix(&color[offset + 2..offset + 4], 16)
            .map_err(|_| format!("Invalid color format: {}", color))?;
        let g = u8::from_str_radix(&color[offset + 4..offset + 6], 16)
            .map_err(|_| format!("Invalid color format: {}", color))?;
        let b = u8::from_str_radix(&color[offset + 6..offset + 8], 16)
            .map_err(|_| format!("Invalid color format: {}", color))?;

        // Assuming the background color is 0,0,0
        let alpha = a as f32 / 255.0;
        let final_r = (r as f32 * alpha).round() as u8;
        let final_g = (g as f32 * alpha).round() as u8;
        let final_b = (b as f32 * alpha).round() as u8;
        Ok((final_r, final_g, final_b))
    } else {
        if let Some(idx_named_colors) = named_colors {
            if let Some(idx_color) = idx_named_colors.get(color) {
                return string_to_color(idx_color, named_colors);
            }
        }
        Err(format!("Unable to find named color '{}'", color))
    }
}
