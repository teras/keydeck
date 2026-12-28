// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025 Panayotis Katsaloulis

use crate::event::{send, DeviceEvent};
use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// A scheduled event that will fire at a specific time
struct ScheduledEvent {
    fire_at: Instant,
    event: DeviceEvent,
}

impl PartialEq for ScheduledEvent {
    fn eq(&self, other: &Self) -> bool {
        self.fire_at == other.fire_at
    }
}
impl Eq for ScheduledEvent {}

impl Ord for ScheduledEvent {
    fn cmp(&self, other: &Self) -> Ordering {
        // Reverse order for min-heap (earliest event first)
        other.fire_at.cmp(&self.fire_at)
    }
}

impl PartialOrd for ScheduledEvent {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Manages all time-based events in a single thread with a priority queue
pub struct TimeManager {
    events: Arc<(Mutex<BinaryHeap<ScheduledEvent>>, Condvar)>,
    timers: AtomicU64,
}

impl TimeManager {
    /// Creates a new TimeManager and spawns the background thread
    pub fn new(tx: Sender<DeviceEvent>, still_active: Arc<AtomicBool>) -> Self {
        let events = Arc::new((Mutex::new(BinaryHeap::<ScheduledEvent>::new()), Condvar::new()));
        let all = events.clone();
        thread::spawn(move || {
            let (heap, more) = &*all;
            let mut heap = heap.lock().unwrap_or_else(|e| e.into_inner());
            while still_active.load(std::sync::atomic::Ordering::Relaxed) {
                let now = Instant::now();
                while heap.peek().is_some_and(|e| e.fire_at <= now) {
                    if let Some(e) = heap.pop() { send(&tx, e.event); }
                }
                // until the next one, or one that is put before it; now and then whether it is the end
                let until = heap.peek().map_or(Duration::from_millis(200), |e| e.fire_at.saturating_duration_since(now).min(Duration::from_millis(200)));
                heap = more.wait_timeout(heap, until).unwrap_or_else(|e| e.into_inner()).0;
            }
        });
        TimeManager { events, timers: AtomicU64::new(0) }
    }

    fn put(&self, duration: Duration, event: DeviceEvent) {
        self.events.0.lock().unwrap_or_else(|e| e.into_inner()).push(ScheduledEvent { fire_at: Instant::now() + duration, event });
        self.events.1.notify_one();
    }

    /// A timer for a device, of a `wait` or of the most that a `wait_for` waits; its number, which its end has too.
    pub fn schedule_timer(&self, sn: String, duration: Duration, of_wait: bool) -> u64 {
        let id = self.timers.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        self.put(duration, DeviceEvent::TimerComplete { sn, id, of_wait });
        id
    }

    /// Schedule a brightness change to fire after the specified duration
    pub fn schedule_brightness(&self, sn: String, brightness: u8, duration: Duration) { self.put(duration, DeviceEvent::SetBrightness { sn, brightness }); }
}
