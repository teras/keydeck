// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025 Panayotis Katsaloulis

use crate::device_trait::{DeviceError, DeviceReader, DeviceStateUpdate, KeydeckDevice};
use hidapi::HidApi;
use image::DynamicImage;
use mirajazz_json::{
    device::Device,
    registry::{DeviceDefinition, DeviceRegistry},
    state::DeviceStateReader,
};
use std::cell::RefCell;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// Global registry instance (loaded once at startup)
static REGISTRY: OnceLock<Option<DeviceRegistry>> = OnceLock::new();

/// Initialize the device registry with the given search paths.
/// Paths are searched in order, with later paths overriding earlier ones.
/// Should be called once at startup before creating any devices.
pub fn init_registry(paths: &[String]) -> Result<(), String> {
    verbose_log!(
        "Initializing Mirajazz device registry with {} search paths:",
        paths.len()
    );
    for (i, path) in paths.iter().enumerate() {
        verbose_log!("  [{}] {}", i, path);
    }

    REGISTRY.get_or_init(|| DeviceRegistry::load_from_paths(paths).ok());

    if REGISTRY.get().and_then(|r| r.as_ref()).is_none() {
        return Err("Failed to load device registry from any provided path".to_string());
    }

    verbose_log!("Mirajazz device registry loaded successfully");
    Ok(())
}

/// Get the device registry (must be initialized first via init_registry)
/// Returns None if registry fails to load (e.g., JSON files not found)
pub fn get_registry() -> Option<&'static DeviceRegistry> {
    REGISTRY.get().and_then(|r| r.as_ref())
}

/// Initial delay before the first reconnect retry after a failed open.
const BACKOFF_MIN: Duration = Duration::from_millis(250);
/// Upper bound on the delay between reconnect retries.
const BACKOFF_MAX: Duration = Duration::from_secs(20);

/// Reconnect backoff for a device that cannot currently be opened (e.g. missing
/// udev/uaccess permissions after a boot race, or a busy handle). Without it,
/// `get_device()` would retry the HID open on every tick, spinning the render
/// pipeline and flooding the log. The backoff never gives up permanently — it
/// keeps retrying at `BACKOFF_MAX`, so the daemon self-heals once permissions
/// are fixed (login ACL, `udevadm trigger`, replug) with no restart needed.
#[derive(Default)]
pub(crate) struct ConnectBackoff {
    /// Earliest instant at which the next open attempt is allowed.
    retry_after: Option<Instant>,
    /// Current delay; doubles per consecutive failure up to `BACKOFF_MAX`.
    delay: Option<Duration>,
    /// Consecutive failures since the last success (drives state-change logging).
    pub(crate) failures: u32,
}

impl ConnectBackoff {
    /// Whether an open attempt is permitted right now.
    pub(crate) fn may_attempt(&self, now: Instant) -> bool {
        match self.retry_after {
            Some(t) => now >= t,
            None => true,
        }
    }

    /// Record a failed attempt and arm the next retry window.
    pub(crate) fn record_failure(&mut self, now: Instant) {
        let next = match self.delay {
            Some(d) => (d * 2).min(BACKOFF_MAX),
            None => BACKOFF_MIN,
        };
        self.delay = Some(next);
        self.retry_after = Some(now + next);
        self.failures += 1;
    }

    /// Clear all backoff state after a successful open.
    pub(crate) fn reset(&mut self) {
        self.retry_after = None;
        self.delay = None;
        self.failures = 0;
    }
}

/// Wrapper for Mirajazz devices to implement KeydeckDevice trait
pub struct MirajazzDevice {
    hid_api: Arc<HidApi>,
    vid: u16,
    pid: u16,
    pub serial: String,
    /// What the USB says, which opens it; `serial` may be made up, where all of a kind say the same.
    usb_serial: String,
    device_id: String,
    device_def: &'static DeviceDefinition,
    device: RefCell<Option<Arc<Device>>>,
    reader: RefCell<Option<Arc<DeviceStateReader>>>,
    backoff: RefCell<ConnectBackoff>,
    enabled: bool,
}

// SAFETY: MirajazzDevice is safe to Send/Sync because:
// - RefCell is only used for lazy initialization (get_device, get_reader_arc)
// - The actual Device/DeviceStateReader are Arc-wrapped and can be safely shared
// - Access patterns ensure no concurrent mutation (initialized once per access)
unsafe impl Send for MirajazzDevice {}
unsafe impl Sync for MirajazzDevice {}

impl MirajazzDevice {
    /// Create a new MirajazzDevice wrapper
    pub fn new(
        hid_api: Arc<HidApi>,
        vid: u16,
        pid: u16,
        usb_serial: String,
        device_id: String,
    ) -> Result<Self, DeviceError> {
        let registry = get_registry().ok_or_else(|| {
            DeviceError::LibraryError("Mirajazz device registry not loaded".to_string())
        })?;

        let device_def = registry.find_by_vid_pid(vid, pid).ok_or_else(|| {
            DeviceError::UnsupportedOperation(format!(
                "Device {:04X}:{:04X} not found in registry",
                vid, pid
            ))
        })?;

        // Generate unique serial if force_serial is enabled
        let serial = if device_def.quirks.force_serial {
            let generated = format!("{}-{:04X}{:04X}", usb_serial, vid, pid);
            verbose_log!(
                "Generated serial for device (USB serial was '{}'): {}",
                usb_serial,
                generated
            );
            generated
        } else {
            usb_serial.clone()
        };

        Ok(MirajazzDevice {
            hid_api,
            vid,
            pid,
            serial,
            usb_serial,
            device_id,
            device_def,
            device: RefCell::new(None),
            reader: RefCell::new(None),
            backoff: RefCell::new(ConnectBackoff::default()),
            enabled: true,
        })
    }

    /// Check if a device with given VID/PID is supported by mirajazz library
    pub fn is_supported(vid: u16, pid: u16) -> bool {
        get_registry()
            .map(|registry| registry.is_supported(vid, pid))
            .unwrap_or(false)
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    fn get_device(&self) -> Result<Arc<Device>, DeviceError> {
        if let Some(device) = self.device.borrow().clone() {
            return Ok(device);
        }

        // Honor reconnect backoff: while waiting out a failed open, skip the HID
        // call entirely. Otherwise a device that stays unopenable (missing
        // uaccess, busy, etc.) would be retried every tick, spinning the render
        // pipeline (icon reloads from disk) and flooding the log.
        let now = Instant::now();
        if !self.backoff.borrow().may_attempt(now) {
            return Err(DeviceError::ConnectionFailed(format!(
                "device '{}' waiting for reconnect backoff",
                self.serial
            )));
        }

        let mut device = match Device::connect_with_report_id(
            &self.hid_api,
            self.vid,
            self.pid,
            &self.usb_serial,
            self.device_def.protocol.protocol_version,
            self.device_def.protocol.protocol_version > 2, // supports_both_states
            self.device_def.layout.key_count(),
            self.device_def.layout.encoder_count,
            self.device_def.protocol.report_id.unwrap_or(0x00),
        ) {
            Ok(device) => device,
            Err(e) => {
                let mut backoff = self.backoff.borrow_mut();
                let first_failure = backoff.failures == 0;
                backoff.record_failure(now);
                // Log only the transition into failure at ERROR (with an
                // actionable hint); further retries stay verbose so we don't
                // emit thousands of identical lines while backing off.
                if first_failure {
                    let msg = e.to_string();
                    error_log!("Failed to connect to Mirajazz device '{}': {}", self.serial, msg);
                    if msg.contains("Permission denied") {
                        error_log!(
                            "  Permission denied on the HID node — check udev/uaccess rules; \
                             try: sudo udevadm trigger --settle (device {:04X}:{:04X})",
                            self.vid,
                            self.pid
                        );
                    } else {
                        error_log!("  - Device unplugged, busy, or insufficient USB permissions");
                    }
                    error_log!("Will keep retrying with backoff (up to {:?})", BACKOFF_MAX);
                } else {
                    verbose_log!(
                        "Reconnect attempt {} for '{}' failed: {}",
                        backoff.failures,
                        self.serial,
                        e
                    );
                }
                return Err(DeviceError::ConnectionFailed(format!(
                    "could not open Mirajazz device '{}': {}",
                    self.serial, e
                )));
            }
        };

        // Opened successfully: report recovery once and clear the backoff.
        {
            let mut backoff = self.backoff.borrow_mut();
            if backoff.failures > 0 {
                info_log!(
                    "Reconnected to Mirajazz device '{}' after {} failed attempt(s)",
                    self.serial,
                    backoff.failures
                );
            }
            backoff.reset();
        }

        // Apply encoder toggle quirk
        if self.device_def.quirks.force_encoder_toggle {
            device = device.with_supports_both_encoder_states(false);
        }

        // Set device mode for multimodal devices
        if let Some(mode) = self.device_def.protocol.device_mode {
            device.set_mode(mode).unwrap_or_else(|e| {
                error_log!("Failed to set device mode {}: {}", mode, e);
            });
        }

        let device = Arc::new(device);
        *self.device.borrow_mut() = Some(device.clone());
        Ok(device)
    }

    fn get_reader_arc(&self) -> Arc<DeviceStateReader> {
        if self.reader.borrow().is_none() {
            let device = self
                .get_device()
                .expect("device connection required to create input reader");
            *self.reader.borrow_mut() = Some(device.get_reader());
        }

        self.reader
            .borrow()
            .as_ref()
            .expect("Reader should be initialized")
            .clone()
    }

    /// Convert a DynamicImage to device background format (used by both BGPIC and LOG)
    fn convert_background_image(&self, image: DynamicImage) -> Result<(Vec<u8>, &mirajazz_json::registry::BackgroundConfig), DeviceError> {
        let bg_config = self.device_def.background.as_ref().ok_or_else(|| {
            DeviceError::UnsupportedOperation(format!(
                "Device '{}' does not support background images",
                self.device_def.info.human_name
            ))
        })?;
        let image_format: mirajazz_json::types::ImageFormat = bg_config.into();
        let image_data = mirajazz_json::images::convert_image_with_format(image_format, image)
            .map_err(|e| DeviceError::LibraryError(format!("Failed to convert background image: {}", e)))?;
        Ok((image_data, bg_config))
    }

    /// Convert mirajazz ImageFormat from registry definition
    fn get_image_format_for_button(&self, button_idx: u8) -> mirajazz_json::types::ImageFormat {
        self.device_def.image_format_for_button(button_idx).into()
    }

    /// Map keydeck button index to device button index (handles remapping quirk)
    fn map_button_index(&self, button_idx: u8) -> u8 {
        self.device_def.opendeck_to_device_button(button_idx)
    }
}

impl KeydeckDevice for MirajazzDevice {
    fn serial_number(&self) -> Result<String, DeviceError> {
        let device = self.get_device()?;
        device
            .serial_number()
            .map_err(|e| DeviceError::LibraryError(format!("Failed to get serial number: {}", e)))
    }

    fn firmware_version(&self) -> Result<String, DeviceError> {
        let device = self.get_device()?;
        device.firmware_version().map_err(|e| {
            DeviceError::LibraryError(format!("Failed to get firmware version: {}", e))
        })
    }

    fn manufacturer(&self) -> String {
        self.device_def
            .info
            .manufacturer
            .clone()
            .unwrap_or_else(|| "Unknown".to_string())
    }

    fn kind_name(&self) -> String {
        self.device_def.info.human_name.clone()
    }

    fn button_count(&self) -> u8 {
        self.device_def.layout.key_count() as u8
    }

    fn has_screen(&self) -> bool {
        // Mirajazz devices have button screens
        true
    }

    fn button_image_size(&self) -> (u16, u16) {
        let size = self.device_def.image_format.default_size;
        (size[0], size[1])
    }

    fn button_layout(&self) -> (usize, usize) {
        (self.device_def.layout.rows, self.device_def.layout.cols)
    }

    fn encoder_count(&self) -> usize {
        self.device_def.layout.encoder_count
    }

    fn supports_button_press_feedback(&self) -> bool {
        self.device_def.protocol.protocol_version > 2
    }

    fn reset(&self) -> Result<(), DeviceError> {
        let device = self.get_device()?;
        verbose_log!(
            "Resetting device '{}' (set brightness 100% and clear all images)",
            self.serial
        );
        device
            .reset()
            .map_err(|e| DeviceError::LibraryError(format!("Failed to reset: {}", e)))
    }

    fn set_brightness(&self, brightness: u8) -> Result<(), DeviceError> {
        let device = self.get_device()?;
        verbose_log!(
            "Setting brightness {} on device '{}'",
            brightness,
            self.serial
        );
        device
            .set_brightness(brightness)
            .map_err(|e| DeviceError::LibraryError(format!("Failed to set brightness: {}", e)))
    }

    fn set_button_image(&self, button_idx: u8, image: DynamicImage) -> Result<(), DeviceError> {
        let device = self.get_device()?;
        let mapped_idx = self.map_button_index(button_idx);
        let format = self.get_image_format_for_button(mapped_idx);

        verbose_log!(
            "Setting button image on device '{}' to button {}",
            self.serial,
            button_idx
        );
        device
            .set_button_image(mapped_idx, format, image)
            .map_err(|e| DeviceError::LibraryError(format!("Failed to set button image: {}", e)))
    }

    fn clear_button_image(&self, button_idx: u8) -> Result<(), DeviceError> {
        let device = self.get_device()?;
        let mapped_idx = self.map_button_index(button_idx);

        verbose_log!(
            "Clearing button image on device '{}' from button {}",
            self.serial,
            button_idx
        );
        device
            .clear_button_image(mapped_idx)
            .map_err(|e| DeviceError::LibraryError(format!("Failed to clear button image: {}", e)))
    }

    fn clear_all_button_images(&self) -> Result<(), DeviceError> {
        let device = self.get_device()?;
        verbose_log!("Cleared all button images on device '{}'", self.serial);
        device.clear_all_button_images().map_err(|e| {
            DeviceError::LibraryError(format!("Failed to clear all button images: {}", e))
        })
    }

    fn flush(&self) -> Result<(), DeviceError> {
        let device = self.get_device()?;
        verbose_log!("Flushing device '{}'", self.serial);
        device
            .flush()
            .map_err(|e| DeviceError::LibraryError(format!("Failed to flush: {}", e)))
    }

    fn sleep(&self) -> Result<(), DeviceError> {
        let device = self.get_device()?;
        verbose_log!("Putting device '{}' to sleep", self.serial);
        device
            .sleep()
            .map_err(|e| DeviceError::LibraryError(format!("Failed to sleep device: {}", e)))
    }

    fn keep_alive(&self) {
        let Ok(device) = self.get_device() else {
            return; // Ignore connection errors for keep_alive
        };
        verbose_log!("Sending keep-alive to device '{}'", self.serial);
        let _ = device.keep_alive(); // Ignore errors for keep_alive
    }

    /// Try to (re)open the device, honoring the reconnect backoff. Returns true
    /// when the device is ready for I/O this cycle. Callers use this to skip the
    /// whole render/flush pipeline while the device is unopenable.
    fn ensure_connected(&self) -> bool {
        self.get_device().is_ok()
    }

    fn get_reader(&self) -> Arc<dyn DeviceReader> {
        Arc::new(MirajazzDeviceReader {
            reader: self.get_reader_arc(),
            device_def: self.device_def,
        })
    }

    fn background_image_size(&self) -> Option<(u16, u16)> {
        self.device_def
            .background
            .as_ref()
            .map(|bg| (bg.resolution[0], bg.resolution[1]))
    }

    fn set_background_image(&self, image: DynamicImage) -> Result<(), DeviceError> {
        if self.device_def.background.is_none() { return Ok(()); }
        let (image_data, bg_config) = self.convert_background_image(image)?;
        let device = self.get_device()?;
        let w = bg_config.resolution[0];
        let h = bg_config.resolution[1];
        verbose_log!(
            "Setting background image (BGPIC) on device '{}' ({}x{}, {} bytes)",
            self.serial, w, h, image_data.len()
        );
        device.send_background_image(&image_data, 0, 0, w, h, 0x00)
            .map_err(|e| DeviceError::LibraryError(format!("Failed to send BGPIC: {}", e)))
    }

    fn clear_background_image(&self) -> Result<(), DeviceError> {
        if self.device_def.background.is_none() { return Ok(()); }
        let device = self.get_device()?;
        verbose_log!("Clearing background image (BGCLE) on device '{}'", self.serial);
        device.clear_background_image(0x03)
            .map_err(|e| DeviceError::LibraryError(format!("Failed to send BGCLE: {}", e)))
    }

    fn set_boot_logo(&self, image: DynamicImage) -> Result<(), DeviceError> {
        if self.device_def.background.is_none() { return Ok(()); }
        let (image_data, bg_config) = self.convert_background_image(image)?;
        let device = self.get_device()?;
        verbose_log!(
            "Setting boot logo (LOG) on device '{}' ({}x{}, {} bytes)",
            self.serial, bg_config.resolution[0], bg_config.resolution[1], image_data.len()
        );
        device.send_boot_logo(&image_data)
            .map_err(|e| DeviceError::LibraryError(format!("Failed to set boot logo: {}", e)))
    }

    fn shutdown(&self) -> Result<(), DeviceError> {
        let device = self.get_device()?;
        verbose_log!("Shutting down device '{}'", self.serial);
        device
            .shutdown()
            .map_err(|e| DeviceError::LibraryError(format!("Failed to shutdown: {}", e)))
    }

    fn led_count(&self) -> u8 {
        self.device_def.led.as_ref().map(|l| l.count).unwrap_or(0)
    }

    fn set_led_brightness(&self, brightness: u8) -> Result<(), DeviceError> {
        if self.device_def.led.is_none() { return Ok(()); }
        let device = self.get_device()?;
        verbose_log!("Setting LED brightness {} on device '{}'", brightness, self.serial);
        device.set_led_brightness(brightness)
            .map_err(|e| DeviceError::LibraryError(format!("Failed to set LED brightness: {}", e)))
    }

    fn set_led_color(&self, colors: &[(u8, u8, u8)]) -> Result<(), DeviceError> {
        if self.device_def.led.is_none() { return Ok(()); }
        let device = self.get_device()?;
        verbose_log!("Setting LED colors ({} LEDs) on device '{}'", colors.len(), self.serial);
        device.set_led_color(colors)
            .map_err(|e| DeviceError::LibraryError(format!("Failed to set LED color: {}", e)))
    }

    fn reset_led_color(&self) -> Result<(), DeviceError> {
        if self.device_def.led.is_none() { return Ok(()); }
        let device = self.get_device()?;
        verbose_log!("Resetting LED colors on device '{}'", self.serial);
        device.reset_led_color()
            .map_err(|e| DeviceError::LibraryError(format!("Failed to reset LED color: {}", e)))
    }

    fn wakeup(&self) -> Result<(), DeviceError> {
        let device = self.get_device()?;
        verbose_log!("Waking up device '{}'", self.serial);
        device.wakeup()
            .map_err(|e| DeviceError::LibraryError(format!("Failed to wake up device: {}", e)))
    }
}

/// Wrapper for mirajazz DeviceStateReader to implement our DeviceReader trait
struct MirajazzDeviceReader {
    reader: Arc<DeviceStateReader>,
    device_def: &'static DeviceDefinition,
}

// SAFETY: MirajazzDeviceReader is safe to Send/Sync because Arc<DeviceStateReader> is internally thread-safe
unsafe impl Send for MirajazzDeviceReader {}
unsafe impl Sync for MirajazzDeviceReader {}

impl DeviceReader for MirajazzDeviceReader {
    fn read(&self, timeout: Option<Duration>) -> Result<Vec<DeviceStateUpdate>, DeviceError> {
        use mirajazz_json::types::DeviceInput;

        // Create the process_input closure that converts HID data to DeviceInput
        // key = raw input byte from USB report, state = button state (0 or 1)
        let button_count = self.device_def.layout.key_count();
        let encoder_count = self.device_def.layout.encoder_count;
        let encoder_twist_map = &self.device_def.input_mapping.encoder_twist_map;
        let encoder_press_map = &self.device_def.input_mapping.encoder_press_map;
        let updates = self
            .reader
            .read(timeout, move |key, state| {
                // Check if this raw byte maps to an encoder twist event
                if let Some(twist) = encoder_twist_map.get(&key) {
                    let mut twists = vec![0i8; encoder_count];
                    if (twist.encoder as usize) < encoder_count {
                        twists[twist.encoder as usize] = twist.direction;
                    }
                    return Ok(DeviceInput::EncoderTwist(twists));
                }

                // Check if this raw byte maps to an encoder press event
                if let Some(&encoder_idx) = encoder_press_map.get(&key) {
                    let mut encoders = vec![false; encoder_count];
                    if (encoder_idx as usize) < encoder_count {
                        encoders[encoder_idx as usize] = state != 0;
                    }
                    return Ok(DeviceInput::EncoderStateChange(encoders));
                }

                // Otherwise it's a regular button event
                // Device reports button indices starting from 1, so subtract 1 to get 0-indexed
                // This quirk is documented in legacy opendeck-akp153 plugin
                let key_0indexed = if key > 0 { key - 1 } else { 0 };

                // Build button state vector for all buttons using DEVICE NATIVE indices
                // The vector index represents the device button position
                // Mapping to opendeck logical indices happens later when processing events
                let mut buttons = vec![false; button_count];
                if key_0indexed < button_count as u8 {
                    buttons[key_0indexed as usize] = state != 0;
                }
                Ok(DeviceInput::ButtonStateChange(buttons))
            })
            .map_err(|e| {
                DeviceError::LibraryError(format!("Failed to read device state: {}", e))
            })?;

        if !updates.is_empty() {
            verbose_log!("Received {} updates from mirajazz device", updates.len());
        }

        // Convert mirajazz DeviceStateUpdate to keydeck DeviceStateUpdate
        // Map button indices from device native order to opendeck logical order
        let keydeck_updates: Vec<DeviceStateUpdate> = updates
            .iter()
            .map(|update| {
                use mirajazz_json::state::DeviceStateUpdate as MirajazzUpdate;
                match update {
                    MirajazzUpdate::ButtonDown(device_idx) => {
                        let opendeck_idx = self.device_def.device_to_opendeck_button(*device_idx);
                        verbose_log!(
                            "Button down: device idx {} -> opendeck idx {}",
                            device_idx,
                            opendeck_idx
                        );
                        DeviceStateUpdate::ButtonDown(opendeck_idx)
                    }
                    MirajazzUpdate::ButtonUp(device_idx) => {
                        let opendeck_idx = self.device_def.device_to_opendeck_button(*device_idx);
                        verbose_log!(
                            "Button up: device idx {} -> opendeck idx {}",
                            device_idx,
                            opendeck_idx
                        );
                        DeviceStateUpdate::ButtonUp(opendeck_idx)
                    }
                    MirajazzUpdate::EncoderDown(idx) => DeviceStateUpdate::EncoderDown(*idx),
                    MirajazzUpdate::EncoderUp(idx) => DeviceStateUpdate::EncoderUp(*idx),
                    MirajazzUpdate::EncoderTwist(encoder, ticks) => {
                        DeviceStateUpdate::EncoderTwist {
                            encoder: *encoder,
                            ticks: *ticks,
                        }
                    }
                }
            })
            .collect();

        Ok(keydeck_updates)
    }
}
