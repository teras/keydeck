// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025 Panayotis Katsaloulis

use crate::context::{new_context_vars, ContextVars};
use crate::decks::find_device_by_serial;
use crate::event::DeviceEvent;
use crate::konsole::KonsoleResolver;
use crate::listener_device::{
    forget_all_devices, forget_device, listener_device, new_known_devices,
};
use crate::listener_tick::listener_tick;
use crate::platform;
use crate::listener_time::TimeManager;
use crate::lock::{cleanup_lock, ensure_lock};
use crate::paged_device::{DaemonServices, DeviceConf, PagedDevice};
use crate::pages::KeyDeckConfLoader;
use crate::services::new_services_state;
use indexmap::IndexMap;
use crate::get_icon_dir;
use keydeck_types::pages::Pages;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

/// Helper function to dispatch wait events to all devices that might be waiting for them.
/// Checks if the event can be waited for, and if so, notifies all devices.
fn dispatch_wait_event(message: &DeviceEvent, devices: &HashMap<String, PagedDevice>) {
    if let Some(event_type) = message.wait_event_type() {
        for device in devices.values() {
            device.check_pending_event(&event_type);
        }
    }
}

/// Helper function to initialize a device with given configuration.
/// Always creates the device, even if no config exists (device will be inactive until config is provided).
/// The page set a serial is configured with: its own if present, otherwise the
/// `default` group, otherwise an empty one so an unknown device still renders.
fn pages_for(conf_pages: &IndexMap<String, Pages>, sn: &str) -> Arc<Pages> {
    if let Some(page) = conf_pages.get(sn) {
        verbose_log!("Found specific configuration for device {}", sn);
        Arc::new(page.clone())
    } else if let Some(default_page) = conf_pages.get("default") {
        verbose_log!("Using default configuration for device {}", sn);
        Arc::new(default_page.clone())
    } else {
        verbose_log!(
            "No configuration found for device with serial number {}, initializing with empty config",
            sn
        );
        Arc::new(Pages {
            main_page: None,
            restore_mode: keydeck_types::pages::FocusChangeRestorePolicy::Main,
            press_effect: Default::default(),
            pages: IndexMap::new(),
        })
    }
}

fn initialize_device(
    sn: &str,
    conf: DeviceConf,
    icon_dir: Option<String>,
    services: &DaemonServices,
    focus: (&str, &str),
    devices: &mut HashMap<String, PagedDevice>,
    initial_page: Option<String>,
) {
    if let Some(device) = find_device_by_serial(sn) {
        info_log!("Adding device {}", sn);

        let (current_class, current_title) = focus;
        let new_device = PagedDevice::new(
            conf,
            icon_dir,
            services,
            Box::new(device),
            sn.to_string(),
            initial_page,
        );
        new_device.focus_changed(current_class, current_title, false);
        devices.insert(sn.to_string(), new_device);
    }
}

pub fn start_server() {
    ensure_lock();
    info_log!("Starting KeyDeck Server");

    // Keep any installed terminal integration's watcher in sync with this binary.
    #[cfg(not(feature = "demo"))]
    crate::integrations::refresh_installed();

    // Configuration - now reloadable via SIGHUP using Arc
    let conf = Arc::new(KeyDeckConfLoader::load());
    let mut conf_pages = Arc::new(conf.page_groups.clone());
    let mut conf_colors = Arc::new(conf.colors.clone());
    let mut conf_buttons = Arc::new(conf.buttons.clone());
    let mut conf_macros = Arc::new(conf.macros.clone());
    let mut conf_services = Arc::new(conf.services.clone());
    let icon_dir = Some(get_icon_dir());
    let mut conf_brightness = conf.brightness;
    let mut conf_background_image = conf.background_image.clone();
    let conf_tick_time = Arc::new(std::sync::Mutex::new(conf.tick_time));

    // Initialize with empty focus - listener will send current window immediately
    let (mut current_class, mut current_title) = (String::new(), String::new());

    let (tx, rx) = std::sync::mpsc::channel::<DeviceEvent>();
    let still_active = Arc::new(AtomicBool::new(true));
    let known_devices = new_known_devices();

    // Create TimeManager for handling async wait timers
    let time_manager = Arc::new(TimeManager::new(tx.clone(), still_active.clone()));

    // Create shared services state for dynamic buttons - can be replaced on reload
    let mut services_state = new_services_state();
    let mut services_active = Arc::new(AtomicBool::new(true));

    // External context variables (set via `keydeck --set`). Independent of the config
    // file, so it is created once and survives reloads.
    let context_vars: ContextVars = new_context_vars();
    #[cfg(unix)]
    crate::listener_context::values_are_in(&services_state, &context_vars);
    #[cfg(feature = "demo")]
    crate::virtual_device::listen(&tx);

    // Handed to every device and unaffected by reloads.
    let daemon_services = DaemonServices {
        event_tx: tx.clone(),
        time_manager: time_manager.clone(),
        context_vars: context_vars.clone(),
    };

    // Konsole terminal-context resolver. Triggered on konsole focus/caption events;
    // publishes `terminal_app` like the kitty watcher. Idle (and
    // thread-lazy) unless `konsole_context` is on. A no-op stub on non-Linux.
    let konsole = KonsoleResolver::spawn(
        tx.clone(),
        conf.konsole_apps
            .clone()
            .unwrap_or_else(crate::konsole::default_apps),
    );

    // Pull-style context sources: on a matching focus the daemon pokes each so it
    // re-resolves. The registry is data — the core never names an app or "terminal".
    // Push sources (external watchers calling `keydeck --set`) don't register here.
    // Rebuilt on reload from the fresh config, always reusing the one resolver.
    let mut pull_triggers: Vec<crate::context::PullTrigger> = Vec::new();
    if conf.konsole_context {
        pull_triggers.extend(konsole.as_pull_trigger());
    }

    #[cfg(not(feature = "demo"))]
    platform::spawn_sleep_listener(&tx, &still_active.clone(), &known_devices);
    listener_device(&tx, &still_active.clone(), &known_devices);
    #[cfg(not(feature = "demo"))]
    platform::spawn_focus_listener(&tx, &still_active.clone());
    platform::spawn_control_listener(&tx, &still_active.clone());
    platform::spawn_context_listener(&tx, &still_active.clone());
    listener_tick(&tx, &still_active.clone(), conf_tick_time.clone());

    // The event loop is wrapped in a closure so that, on macOS, it can run on a
    // worker thread while the main thread runs the Cocoa run loop — required to
    // receive NSWorkspace focus/sleep notifications, which AppKit only delivers
    // to a thread running a CFRunLoop. On other platforms it runs on the main
    // thread directly.
    #[cfg(target_os = "macos")]
    let active_main = still_active.clone();
    let event_loop = move || {
        let mut devices: HashMap<String, PagedDevice> = HashMap::new();
        // Track saved page states across reload events
        let mut saved_pages: HashMap<String, String> = HashMap::new();
        for message in rx {
            match message {
            DeviceEvent::ButtonDown { sn, button_id } => {
                detail_log!("[{}] Button {} pressed", sn, button_id);
                if let Some(device) = devices.get(&sn) {
                    device.button_down(button_id);
                }
            }
            DeviceEvent::ButtonUp { sn, button_id } => {
                detail_log!("[{}] Button {} released", sn, button_id);
                if let Some(device) = devices.get(&sn) {
                    device.button_up(button_id);
                }
            }
            DeviceEvent::EncoderDown { sn, encoder_id } => {
                detail_log!("[{}] Encoder {} pressed", sn, encoder_id);
                if let Some(device) = devices.get(&sn) {
                    device.encoder_down(encoder_id);
                }
            }
            DeviceEvent::EncoderUp { sn, encoder_id } => {
                detail_log!("[{}] Encoder {} released", sn, encoder_id);
                if let Some(device) = devices.get(&sn) {
                    device.encoder_up(encoder_id);
                }
            }
            DeviceEvent::EncoderTwist {
                sn,
                encoder_id,
                value,
            } => {
                detail_log!("[{}] Encoder {} twisted by {}", sn, encoder_id, value);
                if let Some(device) = devices.get(&sn) {
                    device.encoder_twist(encoder_id, value);
                }
            }
            DeviceEvent::TouchPointDown { sn, point_id } => {
                detail_log!("[{}] Touch point {} down", sn, point_id);
                if let Some(device) = devices.get(&sn) {
                    device.touch_point_down(point_id);
                }
            }
            DeviceEvent::TouchPointUp { sn, point_id } => {
                detail_log!("[{}] Touch point {} up", sn, point_id);
                if let Some(device) = devices.get(&sn) {
                    device.touch_point_up(point_id);
                }
            }
            DeviceEvent::TouchScreenPress { sn, x, y } => {
                detail_log!("[{}] Touch screen press at ({}, {})", sn, x, y);
                if let Some(device) = devices.get(&sn) {
                    device.touch_screen_press(x, y);
                }
            }
            DeviceEvent::TouchScreenLongPress { sn, x, y } => {
                detail_log!("[{}] Touch screen long press at ({}, {})", sn, x, y);
                if let Some(device) = devices.get(&sn) {
                    device.touch_screen_long_press(x, y);
                }
            }
            DeviceEvent::TouchScreenSwipe { sn, start, end } => {
                detail_log!("[{}] Touch screen swipe ({},{}) -> ({},{})", sn, start.0, start.1, end.0, end.1);
                if let Some(device) = devices.get(&sn) {
                    device.touch_screen_swipe(start, end);
                }
            }
            ref message @ DeviceEvent::FocusChanges {
                ref class,
                ref title,
            } => {
                current_class = class.clone();
                current_title = title.clone();
                // Poke any pull-style context source whose pattern matches the focused
                // window, so it re-resolves. The core knows nothing about which apps
                // these are — the patterns come from the integrations' registration.
                let lower_class = class.to_lowercase();
                for trigger in &pull_triggers {
                    if lower_class.contains(&trigger.pattern) {
                        (trigger.on_focus)(title);
                    }
                }
                // Dispatch wait event first
                dispatch_wait_event(message, &devices);
                // Then handle normal focus change
                for device in devices.values() {
                    device.focus_changed(&current_class, &current_title, false);
                }
            }
            DeviceEvent::SetContextVar { key, value } => {
                // The daemon is the single point of dedup: sources (konsole resolver,
                // kitty watcher) re-assert the same value on every focus/caption event,
                // so only re-evaluate pages when the value actually changed.
                let changed = {
                    let mut vars = context_vars.write().unwrap();
                    match value {
                        Some(v) => {
                            let changed = vars.get(&key) != Some(&v);
                            if changed {
                                verbose_log!("Context variable {}={}", key, v);
                                vars.insert(key, v);
                            }
                            changed
                        }
                        None => {
                            let removed = vars.shift_remove(&key).is_some();
                            if removed {
                                verbose_log!("Context variable {} cleared", key);
                            }
                            removed
                        }
                    }
                };
                if changed {
                    #[cfg(unix)]
                    crate::listener_context::value_changed();
                    for device in devices.values() {
                        device.focus_changed(&current_class, &current_title, false);
                    }
                }
            }
            ref message @ DeviceEvent::Tick => {
                // Dispatch wait event first
                dispatch_wait_event(message, &devices);
                // Then handle tick
                for device in devices.values() {
                    device.get_hardware().keep_alive();
                    device.handle_tick();
                }
            }
            ref message @ DeviceEvent::NewDevice { ref sn } => {
                // Dispatch wait event first
                dispatch_wait_event(message, &devices);
                // Then handle new device
                if !devices.contains_key(sn) {
                    // Check if we have a saved page for this device (from reload)
                    let initial_page = saved_pages.remove(sn).clone();
                    if let Some(page) = &initial_page {
                        verbose_log!("Restoring device {} to page '{}'", sn, page);
                    }
                    initialize_device(
                        sn,
                        DeviceConf {
                            pages: pages_for(&conf_pages, sn),
                            colors: conf_colors.clone(),
                            button_templates: conf_buttons.clone(),
                            macros: conf_macros.clone(),
                            services_config: conf_services.clone(),
                            services_state: services_state.clone(),
                            services_active: services_active.clone(),
                            brightness: conf_brightness,
                            background_image: conf_background_image.clone(),
                        },
                        icon_dir.clone(),
                        &daemon_services,
                        (&current_class, &current_title),
                        &mut devices,
                        initial_page,
                    );
                }
            }
            ref message @ DeviceEvent::RemovedDevice { ref sn } => {
                // Dispatch wait event first
                dispatch_wait_event(message, &devices);
                // Then handle device removal
                // Forget it here rather than at each reporting site: removals
                // come from enumeration, from a reader that lost its handle, and
                // from resume, and all of them mean the same thing — whatever we
                // knew about this connection is void, rediscover it.
                forget_device(&known_devices, sn);
                if let Some(device) = devices.remove(sn) {
                    info_log!("Removing device {}", sn);
                    device.disable();
                }
            }
            DeviceEvent::Reload => {
                info_log!("Reloading Configuration (SIGHUP received)");

                // Load the new configuration BEFORE disrupting anything. An invalid
                // config must not kill a running daemon, so on error we log it and
                // keep the current in-memory configuration untouched.
                info_log!("Reloading configuration from file...");
                let new_conf = match KeyDeckConfLoader::try_load() {
                    Ok(conf) => Arc::new(conf),
                    Err(e) => {
                        error_log!("Failed to reload configuration; keeping the running configuration:");
                        error_log!("{}", e);
                        continue;
                    }
                };

                // Stop old services (but keep devices running)
                services_active.store(false, std::sync::atomic::Ordering::Relaxed);
                conf_pages = Arc::new(new_conf.page_groups.clone());
                conf_colors = Arc::new(new_conf.colors.clone());
                conf_buttons = Arc::new(new_conf.buttons.clone());
                conf_macros = Arc::new(new_conf.macros.clone());
                conf_services = Arc::new(new_conf.services.clone());
                // icon_dir remains hard-coded - no need to update
                conf_brightness = new_conf.brightness;
                conf_background_image = new_conf.background_image.clone();
                konsole.set_apps(
                    new_conf
                        .konsole_apps
                        .clone()
                        .unwrap_or_else(crate::konsole::default_apps),
                );
                // Rebuild the pull-trigger registry from the fresh config, reusing the
                // one persistent resolver (as_pull_trigger clones its Sender — the
                // thread is never respawned).
                pull_triggers.clear();
                if new_conf.konsole_context {
                    pull_triggers.extend(konsole.as_pull_trigger());
                }

                // Update tick_time in the mutex (will be used in next tick cycle)
                *conf_tick_time.lock().unwrap() = new_conf.tick_time;

                // Create new services state and active flag
                services_state = new_services_state();
                services_active = Arc::new(AtomicBool::new(true));
                #[cfg(unix)]
                crate::listener_context::values_are_in(&services_state, &context_vars);

                // Update all connected devices with new configuration
                info_log!(
                    "Updating {} device(s) with new configuration...",
                    devices.len()
                );
                for (sn, device) in devices.iter_mut() {
                    verbose_log!("Reloading device {}", sn);

                    device.reload(DeviceConf {
                        pages: pages_for(&conf_pages, sn),
                        colors: conf_colors.clone(),
                        button_templates: conf_buttons.clone(),
                        macros: conf_macros.clone(),
                        services_config: conf_services.clone(),
                        services_state: services_state.clone(),
                        services_active: services_active.clone(),
                        brightness: conf_brightness,
                        background_image: conf_background_image.clone(),
                    });
                }

                info_log!("Configuration reloaded successfully");
            }
            DeviceEvent::Exit => {
                info_log!("Exiting Application");
                for device in devices.values() {
                    device.terminate();
                }
                still_active.store(false, std::sync::atomic::Ordering::Relaxed);

                // Platform-specific cleanup before exiting (e.g. KWin scripts on Wayland).
                #[cfg(not(feature = "demo"))]
                platform::on_exit_cleanup();

                cleanup_lock();
                break; // Exit the event loop gracefully
            }
            ref message @ DeviceEvent::Sleep { sleep } => {
                // Dispatch wait event first
                dispatch_wait_event(message, &devices);
                // Handle sleep event
                if sleep {
                    verbose_log!("Sleeping");
                    for device in devices.values() {
                        device.terminate();
                    }
                    devices.clear();
                } else {
                    verbose_log!("Waking up");
                }
                // found again when it wakes; what was opened while it was falling asleep is dead by then
                for (_, device) in devices.drain() {
                    device.terminate();
                }
                forget_all_devices(&known_devices);
            }
            DeviceEvent::TimerComplete { sn, id, of_wait } => {
                if let Some(device) = devices.get(&sn) {
                    // first who waits for it: what goes on after its own `wait` may ask for the next one
                    if of_wait {
                        device.check_pending_event(&crate::event::WaitEventType::Timer);
                    }
                    device.timer_ended(id);
                }
                verbose_log!("Timer completed for device {}", sn);
            }
            DeviceEvent::KeyboardReady { error } => {
                for device in devices.values() {
                    device.keyboard_ready(&error);
                }
            }
            DeviceEvent::PageShown { sn } => {
                if let Some(device) = devices.get(&sn) {
                    device.check_pending_event(&crate::event::WaitEventType::Page);
                }
            }
            DeviceEvent::SetBrightness { sn, brightness } => {
                if let Some(device) = devices.get(&sn) {
                    verbose_log!("Setting brightness to {} for device {}", brightness, sn);
                    device
                        .get_hardware()
                        .set_brightness(brightness)
                        .unwrap_or_else(|e| {
                            error_log!("Error while setting brightness on device {}: {}", sn, e)
                        });
                }
            }
        }
        }
    };

    // Dispatch the event loop. On macOS the mpsc loop runs on a worker thread
    // and the main thread runs the Cocoa run loop; elsewhere it runs inline.
    #[cfg(target_os = "macos")]
    {
        let handle = std::thread::spawn(event_loop);
        platform::run_main_thread(&active_main);
        let _ = handle.join();
    }
    #[cfg(not(target_os = "macos"))]
    event_loop();
}
