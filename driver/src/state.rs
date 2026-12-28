use std::{
    cell::Cell,
    sync::{Arc, Mutex},
    time::Duration,
};

use crate::{device::Device, error::MirajazzError, types::DeviceInput};

/// Tells what changed in button states
#[derive(Copy, Clone, Debug, Hash)]
pub enum DeviceStateUpdate {
    /// Button got pressed down
    ButtonDown(u8),

    /// Button got released
    ButtonUp(u8),

    /// Encoder got pressed down
    EncoderDown(u8),

    /// Encoder was released from being pressed down
    EncoderUp(u8),

    /// Encoder was twisted
    EncoderTwist(u8, i8),
}

#[derive(Default)]
pub struct DeviceState {
    /// Buttons include Touch Points state
    pub buttons: Vec<bool>,
    pub encoders: Vec<bool>,
}

/// Button reader that keeps state of the device and returns events instead of full states
pub struct DeviceStateReader {
    pub device: Arc<Device>,
    pub states: Mutex<DeviceState>,
}

impl DeviceStateReader {
    /// Reads states and returns updates
    pub fn read(
        &self,
        timeout: Option<Duration>,
        process_input: impl Fn(u8, u8) -> Result<DeviceInput, MirajazzError>,
    ) -> Result<Vec<DeviceStateUpdate>, MirajazzError> {
        // A report is of one key, but it comes as all of them with that one alone: which one it is, is asked as if it were pressed.
        let at = Cell::new(None);
        let input = self.device.read_input(timeout, |key, state| {
            if key != 0 || state != 0 {
                if let Ok(DeviceInput::ButtonStateChange(v) | DeviceInput::EncoderStateChange(v)) = process_input(key, 1) {
                    at.set(v.iter().position(|b| *b));
                }
            }
            process_input(key, state)
        })?;

        let mut my_states = self.states.lock()?;

        let mut updates = vec![];

        match input {
            DeviceInput::ButtonStateChange(buttons) => {
                if self.device.supports_both_states() {
                    for (i, down) in changes(&mut my_states.buttons, &buttons, at.get()) {
                        updates.push(if down { DeviceStateUpdate::ButtonDown(i) } else { DeviceStateUpdate::ButtonUp(i) });
                    }
                } else {
                    for i in (0..buttons.len()).filter(|i| buttons[*i]) {
                        updates.push(DeviceStateUpdate::ButtonDown(i as u8));
                        updates.push(DeviceStateUpdate::ButtonUp(i as u8));
                    }
                }
            }

            DeviceInput::EncoderStateChange(encoders) => {
                if self.device.supports_both_encoder_states() {
                    for (i, down) in changes(&mut my_states.encoders, &encoders, at.get()) {
                        updates.push(if down { DeviceStateUpdate::EncoderDown(i) } else { DeviceStateUpdate::EncoderUp(i) });
                    }
                } else {
                    for i in (0..encoders.len()).filter(|i| encoders[*i]) {
                        updates.push(DeviceStateUpdate::EncoderDown(i as u8));
                        updates.push(DeviceStateUpdate::EncoderUp(i as u8));
                    }
                }
            }

            DeviceInput::EncoderTwist(twist) => {
                for (index, change) in twist.iter().enumerate() {
                    if *change != 0 {
                        updates.push(DeviceStateUpdate::EncoderTwist(index as u8, *change));
                    }
                }
            }
            _ => {}
        }

        drop(my_states);

        Ok(updates)
    }
}

/// What changed, taken into `mine`: the one that the report is about, the others being held or not as they were; of a report of
/// none, all of them.
fn changes(mine: &mut [bool], their: &[bool], at: Option<usize>) -> Vec<(u8, bool)> {
    let mut out = vec![];
    for i in 0..mine.len().min(their.len()) {
        if at.is_none_or(|a| a == i) && mine[i] != their[i] {
            mine[i] = their[i];
            out.push((i as u8, their[i]));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::changes;

    #[test]
    fn two_held_at_once() {
        let mut mine = [false; 3];
        assert_eq!(changes(&mut mine, &[true, false, false], Some(0)), [(0, true)]);
        assert_eq!(changes(&mut mine, &[false, true, false], Some(1)), [(1, true)], "the first stays down");
        assert_eq!(changes(&mut mine, &[false, false, false], Some(0)), [(0, false)], "and goes alone");
        assert_eq!(changes(&mut mine, &[false, false, false], Some(2)), []);
        assert_eq!(changes(&mut mine, &[false; 3], None), [(1, false)], "a report of none");
    }
}
