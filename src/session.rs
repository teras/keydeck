// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025 Panayotis Katsaloulis

use crate::{detail_log, error_log};
use std::env;
use std::fs;
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SessionType {
    X11,
    Wayland,
}

/// Variables the compositor publishes to the systemd user manager (through
/// `systemctl --user import-environment`) once the graphical session is up.
const GRAPHICAL_VARS: [&str; 4] = [
    "XDG_SESSION_TYPE",
    "WAYLAND_DISPLAY",
    "DISPLAY",
    "XAUTHORITY",
];

/// Detects whether we're running under X11 or Wayland
pub fn detect_session_type() -> SessionType {
    match env::var("XDG_SESSION_TYPE")
        .map(|t| t.to_lowercase())
        .as_deref()
    {
        Ok("wayland") => return SessionType::Wayland,
        Ok("x11") => return SessionType::X11,
        // Missing, or something that names no display server ("tty"): fall
        // through and look for the sockets themselves.
        _ => {}
    }
    // Wayland is checked first on purpose: on a Wayland session DISPLAY is
    // usually set as well, but it points at XWayland, which only reaches
    // XWayland clients. Preferring X11 here would silently degrade us.
    if env::var_os("WAYLAND_DISPLAY").is_some() || wayland_socket_exists() {
        SessionType::Wayland
    } else {
        SessionType::X11
    }
}

/// True when the runtime directory holds a `wayland-N` socket, i.e. a
/// compositor is running even though our environment never learned about it.
fn wayland_socket_exists() -> bool {
    let Some(dir) = env::var_os("XDG_RUNTIME_DIR") else {
        return false;
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name().to_string_lossy().into_owned();
        name.starts_with("wayland-") && !name.ends_with(".lock")
    })
}

/// Fills in any graphical variable missing from our own environment by reading
/// it back from the systemd user manager.
///
/// A unit pulled in by `default.target` can start before the compositor runs
/// `import-environment`, inheriting none of these. The daemon then sees no
/// session type at all, falls back to X11, and every keystroke fails with
/// "$DISPLAY variable not set" for the whole lifetime of the process. The unit
/// we install is ordered against `graphical-session.target` so this should not
/// happen, but a unit file written by an older version still can, and the
/// repair costs a single `systemctl` call at startup.
///
/// Must be called from `main` before any thread is spawned: `set_var` must not
/// race a `getenv` in another thread.
pub fn adopt_graphical_env() {
    let missing: Vec<&str> = GRAPHICAL_VARS
        .iter()
        .copied()
        .filter(|var| env::var_os(var).is_none())
        .collect();
    if missing.is_empty() {
        return;
    }

    let output = match Command::new("systemctl")
        .args(["--user", "show-environment"])
        .output()
    {
        Ok(output) if output.status.success() => output.stdout,
        _ => {
            error_log!(
                "Graphical environment incomplete ({} unset) and the systemd user environment could not be read",
                missing.join(", ")
            );
            return;
        }
    };

    for line in String::from_utf8_lossy(&output).lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if !missing.contains(&key) {
            continue;
        }
        // systemd quotes a value only when it contains shell metacharacters;
        // display names and xauth paths never do, so dropping the surrounding
        // quotes is all the unescaping we need.
        let value = value.trim_matches('"');
        env::set_var(key, value);
        detail_log!("Adopted {}={} from the systemd user environment", key, value);
    }
}
