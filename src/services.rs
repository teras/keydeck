// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2025 Panayotis Katsaloulis

use crate::dynamic_params::ERROR_INDICATOR;
use crate::pages::ServiceConfig;
use indexmap::IndexMap;
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::Duration;

/// Shared state for all services. Maps service name to current cached value.
pub type ServicesState = Arc<RwLock<HashMap<String, String>>>;

/// Creates a new empty services state
pub fn new_services_state() -> ServicesState {
    Arc::new(RwLock::new(HashMap::new()))
}

/// Spawns a background thread for a service.
/// The service will execute its command on an interval and update the shared state.
///
/// # Arguments
/// * `name` - Service name (used as key in state HashMap)
/// * `config` - Service configuration (command, interval, timeout)
/// * `state` - Shared state HashMap for storing results
/// * `still_active` - Flag to stop the service thread gracefully
pub fn spawn_service(
    name: String,
    config: ServiceConfig,
    state: ServicesState,
    still_active: Arc<AtomicBool>,
) {
    verbose_log!("Spawning service thread for '{}'", name);

    thread::spawn(move || {
        let interval = config.interval;
        let timeout = config.timeout;
        let command = config.exec.clone();

        while still_active.load(std::sync::atomic::Ordering::Relaxed) {
            // Execute command with timeout
            let result = execute_with_timeout(&command, timeout);

            // Update shared state
            let same = {
                let mut state_lock = state.write().unwrap();
                match result {
                    Ok(output) => {
                        // Trim left and right whitespace, preserve internal spaces
                        let trimmed = output.trim().to_string();
                        verbose_log!("Service '{}' updated: {}", name, trimmed);
                        let same = state_lock.get(&name) == Some(&trimmed);
                        state_lock.insert(name.clone(), trimmed);
                        same
                    }
                    Err(e) => {
                        error_log!("Service '{}' failed: {}", name, e);
                        state_lock.insert(name.clone(), ERROR_INDICATOR.to_string()).as_deref() == Some(ERROR_INDICATOR)
                    }
                }
            };
            #[cfg(unix)]
            if !same { crate::listener_context::value_changed(); }
            #[cfg(not(unix))]
            let _ = same;

            // Sleep until next interval
            thread::sleep(Duration::from_secs_f64(if interval > 0.1 { interval.min(31_536_000.0) } else { 0.1 })); // never without a pause
        }
        verbose_log!("Service thread '{}' stopping", name);
    });
}

/// A command's process and the ones that it started.
fn end_all(pid: u32) {
    #[cfg(unix)]
    let _ = std::process::Command::new("kill").args(["-KILL", "--", &format!("-{pid}")]).stderr(Stdio::null()).status();
    #[cfg(windows)]
    let _ = {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("taskkill").args(["/F", "/T", "/PID", &pid.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(0x0800_0000).status()
    };
}

/// Executes a command of the shell with an optional timeout.
/// Returns stdout on success, or error message on failure/timeout.
pub(crate) fn execute_with_timeout(command: &str, timeout_secs: Option<f64>) -> Result<String, String> {
    let mut child = crate::platform::service_command(command)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to spawn command: {}", e))?;

    let finish = |status: std::process::ExitStatus, out: Vec<u8>| {
        if status.success() {
            Ok(String::from_utf8_lossy(&out).to_string())
        } else {
            Err(format!("Command failed with exit code: {}", status.code().unwrap_or(-1)))
        }
    };

    let Some(timeout) = timeout_secs else {
        // No timeout - just wait directly (no helper thread!)
        let output = child.wait_with_output().map_err(|e| format!("Failed to wait for command: {}", e))?;
        return finish(output.status, output.stdout);
    };

    // The output is read on a thread, as a full pipe would keep the command from ending. After a timeout nobody waits
    // for it: something that the command started may still hold the pipe.
    let (tx, rx) = std::sync::mpsc::channel();
    let mut pipe = child.stdout.take().ok_or("The command has no output")?;
    thread::spawn(move || {
        let mut out = Vec::new();
        let r = std::io::Read::read_to_end(&mut pipe, &mut out);
        let _ = tx.send(r.map(|_| out));
    });
    let read = rx.recv_timeout(Duration::from_secs_f64(if timeout > 0.0 { timeout.min(31_536_000.0) } else { 0.0 }));
    if read.is_err() {
        end_all(child.id()); // the shell with what it started
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| format!("Failed to wait for command: {}", e))?;
    match read {
        Ok(out) => finish(status, out.map_err(|e| format!("Failed to read the command's output: {}", e))?),
        Err(_) => Err(format!("Command timed out after {:.1}s", timeout)),
    }
}

/// Lazily starts a service if it hasn't been started yet.
/// Called when ${service:name} is first encountered.
///
/// # Arguments
/// * `name` - Service name
/// * `services_config` - IndexMap of all service configurations
/// * `state` - Shared services state
/// * `still_active` - Flag to control service thread lifecycle
///
/// # Returns
/// true if service was started (or already running), false if service not found in config
pub fn ensure_service_started(
    name: &str,
    services_config: &IndexMap<String, ServiceConfig>,
    state: &ServicesState,
    still_active: &Arc<AtomicBool>,
) -> bool {
    // Check if service already started (exists in state)
    {
        let state_lock = state.read().unwrap();
        if state_lock.contains_key(name) {
            // Already running
            return true;
        }
    }

    // Not started yet, check if it exists in config
    if let Some(config) = services_config.get(name) {
        // Initialize with loading indicator
        {
            let mut state_lock = state.write().unwrap();
            state_lock.insert(name.to_string(), "...".to_string());
        }

        // Spawn service thread
        spawn_service(
            name.to_string(),
            config.clone(),
            state.clone(),
            still_active.clone(),
        );
        true
    } else {
        // Service not defined in config
        false
    }
}

/// Gets the current value of a service from the shared state.
/// Returns ERROR_INDICATOR if service not found or not started.
pub fn get_service_value(name: &str, state: &ServicesState) -> String {
    let state_lock = state.read().unwrap();
    state_lock
        .get(name)
        .cloned()
        .unwrap_or_else(|| ERROR_INDICATOR.to_string())
}

#[cfg(test)]
mod command_tests {
    use super::execute_with_timeout as run;

    #[test]
    fn what_a_command_says() {
        assert_eq!(run("echo 42", None).unwrap().trim(), "42");
        assert_eq!(run("echo \"a b\"", Some(10.0)).unwrap().trim().trim_matches('"'), "a b");
        assert!(run("exit 3", Some(10.0)).unwrap_err().contains('3'));
        assert!(run("exit 3", None).is_err());
    }

    #[test]
    fn one_that_takes_too_long() {
        let wait = if cfg!(windows) { "ping -n 6 127.0.0.1" } else { "sleep 6" };
        let from = std::time::Instant::now();
        assert!(run(wait, Some(0.3)).unwrap_err().contains("timed out"));
        assert!(from.elapsed().as_secs() < 4);
        assert!(run("true", Some(-1.0)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn what_it_started_ends_too() {
        let mark = std::env::temp_dir().join(format!("keydeck-test-{}-child", std::process::id()));
        let _ = std::fs::remove_file(&mark);
        assert!(run(&format!("(sleep 1; touch '{}') & sleep 6", mark.display()), Some(0.3)).is_err());
        std::thread::sleep(std::time::Duration::from_millis(1500));
        assert!(!mark.exists());
    }
}
