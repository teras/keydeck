// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025 Panayotis Katsaloulis

use crate::device_manager::DeviceManager;
use crate::event::{send, DeviceEvent};
use crate::verbose_log;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;

/// What the daemon believes is connected: serial -> connection id.
///
/// Shared rather than private to the listener because the listener is not the
/// only one who learns a device is gone. A dead handle surfaces as an I/O error
/// in the button reader long before — or without ever — changing what
/// enumeration reports, and resume-from-sleep invalidates every handle at once.
/// Keeping one map means every such discovery is expressed the same way: drop
/// the entry, and the next enumeration rediscovers the device from scratch.
pub type KnownDevices = Arc<Mutex<HashMap<String, String>>>;

pub fn new_known_devices() -> KnownDevices {
    Arc::new(Mutex::new(HashMap::new()))
}

/// Drops one device, so the next enumeration reopens it. Used when a device is
/// found unusable while it still enumerates normally.
pub fn forget_device(known: &KnownDevices, serial: &str) {
    if let Ok(mut known) = known.lock() {
        known.remove(serial);
    }
}

/// Drops every device. Used on resume, where all handles are invalid at once.
pub fn forget_all_devices(known: &KnownDevices) {
    if let Ok(mut known) = known.lock() {
        known.clear();
    }
}

/// Folds what is connected into what is known, reporting what changed.
///
/// A serial whose connection id changed counts as both gone and appeared: the
/// device is physically there, but every handle held against the old connection
/// is dead, so the old one must be torn down before the new one is opened.
/// Devices whose id is unchanged are left alone — a failure on one device never
/// disturbs the others.
fn reconcile(
    known: &mut HashMap<String, String>,
    connected: &HashMap<String, String>,
) -> (Vec<String>, Vec<String>) {
    let gone: Vec<String> = known
        .iter()
        .filter(|(serial, id)| connected.get(*serial).map(|c| c != *id).unwrap_or(true))
        .map(|(serial, _)| serial.clone())
        .collect();
    for serial in &gone {
        known.remove(serial);
    }
    let mut appeared: Vec<String> = Vec::new();
    for (serial, id) in connected {
        if !known.contains_key(serial) {
            known.insert(serial.clone(), id.clone());
            appeared.push(serial.clone());
        }
    }
    (gone, appeared)
}

pub fn listener_device(tx: &Sender<DeviceEvent>, active: &Arc<AtomicBool>, known: &KnownDevices) {
    let active = active.clone();
    let known = known.clone();
    let tx = tx.clone();
    thread::spawn(move || {
        verbose_log!("Starting device listener");
        while active.load(std::sync::atomic::Ordering::Relaxed) {
            let connected: HashMap<String, String> =
                DeviceManager::enumerate_connected_devices().into_iter().collect();

            // Decide everything under one lock, then act, so a device dropped
            // concurrently (button reader, resume) is not re-added by a stale read.
            let (gone, appeared) = {
                let Ok(mut known) = known.lock() else { break };
                reconcile(&mut known, &connected)
            };

            // Removals first: a replug reports both, and the old device must be
            // torn down before the new connection is opened.
            for serial in gone {
                verbose_log!("Device removed: {}", serial);
                send(&tx, DeviceEvent::RemovedDevice { sn: serial });
            }
            for serial in appeared {
                verbose_log!("Found new device: {}", serial);
                send(&tx, DeviceEvent::NewDevice { sn: serial });
            }

            thread::sleep(std::time::Duration::from_secs_f64(2.0));
        }
        verbose_log!("Exiting device listener");
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(s, p)| (s.to_string(), p.to_string()))
            .collect()
    }

    #[test]
    fn steady_state_reports_nothing() {
        let mut known = map(&[("A", "/dev/hidraw7")]);
        let (gone, appeared) = reconcile(&mut known, &map(&[("A", "/dev/hidraw7")]));
        assert!(gone.is_empty());
        assert!(appeared.is_empty());
    }

    #[test]
    fn unplug_reports_gone() {
        let mut known = map(&[("A", "/dev/hidraw7")]);
        let (gone, appeared) = reconcile(&mut known, &map(&[]));
        assert_eq!(gone, vec!["A"]);
        assert!(appeared.is_empty());
        assert!(known.is_empty());
    }

    /// The regression this module was rewritten for: a replug keeps the serial
    /// but moves the HID node, so serial-only tracking saw no change at all and
    /// the daemon kept rendering into a dead handle forever.
    #[test]
    fn replug_under_same_serial_is_a_new_connection() {
        let mut known = map(&[("A", "/dev/hidraw7")]);
        let (gone, appeared) = reconcile(&mut known, &map(&[("A", "/dev/hidraw8")]));
        assert_eq!(gone, vec!["A"]);
        assert_eq!(appeared, vec!["A"]);
        assert_eq!(known.get("A").map(String::as_str), Some("/dev/hidraw8"));
    }

    /// Forgetting an unusable device must reopen only that one.
    #[test]
    fn rediscovery_after_forget_leaves_healthy_devices_alone() {
        let mut known = map(&[("A", "/dev/hidraw7"), ("B", "/dev/hidraw9")]);
        known.remove("A");
        let connected = map(&[("A", "/dev/hidraw7"), ("B", "/dev/hidraw9")]);
        let (gone, appeared) = reconcile(&mut known, &connected);
        assert!(gone.is_empty(), "the healthy device must not be torn down");
        assert_eq!(appeared, vec!["A"]);
    }

    #[test]
    fn one_device_failing_does_not_disturb_another() {
        let mut known = map(&[("A", "/dev/hidraw7"), ("B", "/dev/hidraw9")]);
        let (gone, appeared) = reconcile(
            &mut known,
            &map(&[("A", "/dev/hidraw10"), ("B", "/dev/hidraw9")]),
        );
        assert_eq!(gone, vec!["A"]);
        assert_eq!(appeared, vec!["A"]);
        assert_eq!(known.get("B").map(String::as_str), Some("/dev/hidraw9"));
    }
}
