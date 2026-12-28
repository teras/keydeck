// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Panayotis Katsaloulis

//! A deck that is not there, in the builds with the feature `demo` alone: the tests press its buttons and look at what it
//! shows. No real device is looked for in such a build, and nothing of the session is listened to.

use crate::event::DeviceEvent;
use crate::{ButtonImage, ButtonLayout, DeviceInfo};
use crate::device_trait::{DeviceError, DeviceReader, DeviceStateUpdate, KeydeckDevice};
use image::{DynamicImage, RgbaImage};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

pub const SERIAL: &str = "DEMO-000001";
const ROWS: u8 = 3;
const COLUMNS: u8 = 5;
const SIZE: u16 = 72;

static SERVER: Mutex<Option<Sender<DeviceEvent>>> = Mutex::new(None);
static SHOWN: Mutex<Vec<Option<RgbaImage>>> = Mutex::new(Vec::new());
static BRIGHTNESS: Mutex<Option<u8>> = Mutex::new(None);
static PRESSED: Mutex<Vec<DeviceStateUpdate>> = Mutex::new(Vec::new());
static PRESSED_NOW: Condvar = Condvar::new();

pub fn find_device_by_serial(serial: &str) -> Option<VirtualDevice> { (serial == SERIAL).then_some(VirtualDevice) }
pub struct DeviceManager;
impl DeviceManager { pub fn enumerate_connected_devices() -> Vec<(String, String)> { vec![(SERIAL.into(), "demo".into())] } }
/// As `--list` and `--info` tell of a real one.
pub fn info() -> DeviceInfo {
    DeviceInfo {
        device_id: "DEMO".into(), serial: SERIAL.into(), manufacturer: "KeyDeck".into(), model: "Demo".into(), firmware_version: "1.0".into(),
        button_layout: ButtonLayout { rows: ROWS, columns: COLUMNS, total: ROWS * COLUMNS }, button_image: ButtonImage { width: SIZE as usize, height: SIZE as usize, format: "JPEG".into() },
        encoders: 0, touchpoints: 0, lcd_strip: None, is_visual: true,
    }
}
pub(crate) fn listen(tx: &Sender<DeviceEvent>) { *SERVER.lock().unwrap() = Some(tx.clone()); }
/// As one of the listeners would.
pub fn send(e: DeviceEvent) { if let Some(tx) = &*SERVER.lock().unwrap() { let _ = tx.send(e); } }

/// Presses a button, from 1, and lets it go.
pub fn press(button: u8) {
    PRESSED.lock().unwrap().extend([DeviceStateUpdate::ButtonDown(button - 1), DeviceStateUpdate::ButtonUp(button - 1)]);
    PRESSED_NOW.notify_all();
}
/// What a button shows.
pub fn shown(button: u8) -> Option<RgbaImage> { SHOWN.lock().unwrap().get(button as usize - 1)?.clone() }
pub fn brightness() -> Option<u8> { *BRIGHTNESS.lock().unwrap() }

/// A keyboard for which the user is asked, as on Wayland: what waits for the answer, and what was sent.
type Asked = Box<dyn FnOnce(Option<String>) + Send>;
static ASKED: Mutex<(bool, Option<Asked>)> = Mutex::new((false, None));
static SENT: Mutex<Vec<String>> = Mutex::new(Vec::new());
pub fn keyboard_ready(done: impl FnOnce(Option<String>) + Send + 'static) -> bool {
    let mut a = ASKED.lock().unwrap();
    if !a.0 && a.1.is_none() { a.1 = Some(Box::new(done)); }
    a.0
}
pub fn asked() -> bool { ASKED.lock().unwrap().1.is_some() }
/// The user's answer.
pub fn answer(yes: bool) {
    let done = { let mut a = ASKED.lock().unwrap(); a.0 = yes; a.1.take() };
    if let Some(d) = done { d((!yes).then(|| "refused".to_string())); }
}
pub fn send_key_combination(k: &str) -> Result<(), String> { SENT.lock().unwrap().push(k.into()); Ok(()) }
pub fn send_string(t: &str) -> Result<(), String> { SENT.lock().unwrap().push(t.into()); Ok(()) }
pub fn sent() -> Vec<String> { SENT.lock().unwrap().clone() }

pub struct VirtualDevice;

struct Reader;
impl DeviceReader for Reader {
    fn read(&self, timeout: Option<Duration>) -> Result<Vec<DeviceStateUpdate>, DeviceError> {
        let p = PRESSED.lock().unwrap();
        let (mut p, _) = PRESSED_NOW.wait_timeout_while(p, timeout.unwrap_or_default().min(Duration::from_millis(500)), |p| p.is_empty()).unwrap();
        Ok(std::mem::take(&mut *p))
    }
}

impl KeydeckDevice for VirtualDevice {
    fn serial_number(&self) -> Result<String, DeviceError> { Ok(SERIAL.into()) }
    fn firmware_version(&self) -> Result<String, DeviceError> { Ok("1.0".into()) }
    fn manufacturer(&self) -> String { "KeyDeck".into() }
    fn kind_name(&self) -> String { "Demo".into() }
    fn button_count(&self) -> u8 { ROWS * COLUMNS }
    fn has_screen(&self) -> bool { true }
    fn button_image_size(&self) -> (u16, u16) { (SIZE, SIZE) }
    fn button_layout(&self) -> (usize, usize) { (ROWS as usize, COLUMNS as usize) }
    fn reset(&self) -> Result<(), DeviceError> { self.clear_all_button_images() }
    fn set_brightness(&self, b: u8) -> Result<(), DeviceError> { *BRIGHTNESS.lock().unwrap() = Some(b); Ok(()) }
    fn set_button_image(&self, i: u8, image: DynamicImage) -> Result<(), DeviceError> {
        let mut s = SHOWN.lock().unwrap();
        if s.len() < self.button_count() as usize { s.resize(self.button_count() as usize, None); }
        *s.get_mut(i as usize).ok_or_else(|| DeviceError::InvalidParameter(format!("no button {i}")))? = Some(image.to_rgba8());
        Ok(())
    }
    fn clear_button_image(&self, i: u8) -> Result<(), DeviceError> { if let Some(b) = SHOWN.lock().unwrap().get_mut(i as usize) { *b = None; } Ok(()) }
    fn clear_all_button_images(&self) -> Result<(), DeviceError> { SHOWN.lock().unwrap().fill(None); Ok(()) }
    fn flush(&self) -> Result<(), DeviceError> { Ok(()) }
    fn get_reader(&self) -> Arc<dyn DeviceReader> { Arc::new(Reader) }
}
