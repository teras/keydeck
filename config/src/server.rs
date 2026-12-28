// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Panayotis Katsaloulis

//! The server, seen from the window: another program, `keydeck`, which the system runs. The window runs it as a command for what is
//! the system's matter and for which decks there are, and listens at its socket for the values that the buttons show.

use crate::{context::Values, DeviceInfo};
use std::sync::Arc;
use std::time::Duration;

/// Beside this program, by this one's name without its `-config` (`keydeck.exe`, `keydeck.linux`), or in the PATH.
#[cfg(not(feature = "demo"))]
fn program() -> std::path::PathBuf {
    std::env::current_exe().ok().and_then(|me| {
        let server = me.with_file_name(me.file_name()?.to_str()?.replacen("-config", "", 1));
        (server != me && server.is_file()).then_some(server)
    }).unwrap_or_else(|| "keydeck".into())
}

/// Whether it did it, what it wrote, and what was wrong.
#[cfg(not(feature = "demo"))]
fn output(args: &[&str]) -> Result<(bool, String, String), String> {
    let mut c = std::process::Command::new(program());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // no console of its own
    let o = c.args(args).stdin(std::process::Stdio::null()).output().map_err(|e| format!("The server, {}, cannot be run: {e}", program().display()))?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
    Ok((o.status.success(), text(&o.stdout), text(&o.stderr)))
}
/// In the tests the server is in the same process, and the system's is not touched.
#[cfg(feature = "demo")]
fn output(args: &[&str]) -> Result<(bool, String, String), String> {
    if args != ["--daemon", "reload"] { return Err("There is no service in a demo".into()); }
    keydeck::virtual_device::send(keydeck::event::DeviceEvent::Reload);
    Ok((true, String::new(), String::new()))
}
/// Runs it for something that works or not.
pub fn run(args: &[&str]) -> Result<(), String> {
    match output(args)? {
        (true, ..) => Ok(()),
        (_, out, err) => Err([err, out].into_iter().find(|t| !t.is_empty()).unwrap_or_else(|| format!("keydeck {} did not work", args.join(" ")))),
    }
}

/// Whether it runs, and whether it starts at login.
pub fn status() -> (bool, bool) {
    let v: serde_json::Value = output(&["--daemon", "status"]).ok().and_then(|o| serde_json::from_str(&o.1).ok()).unwrap_or_default();
    (v["running"] == true, v["enabled"] == true)
}
/// Now and at every login.
pub fn start() -> Result<(), String> { if !status().1 { run(&["--daemon", "install"])?; } run(&["--daemon", "start"]) }
/// Now, and until it is started again: at a login neither.
pub fn stop() -> Result<(), String> { run(&["--daemon", "stop"])?; run(&["--daemon", "uninstall"]) }
/// The service written again for the server that is there now, and started.
pub fn reinstall() -> Result<(), String> { let _ = run(&["--daemon", "uninstall"]); run(&["--daemon", "install"])?; run(&["--daemon", "restart"]) }

/// The decks that are connected, each with what it can do.
pub fn decks() -> Result<Vec<DeviceInfo>, String> {
    #[cfg(feature = "demo")]
    return Ok(vec![keydeck::virtual_device::info()]);
    #[cfg(not(feature = "demo"))]
    {
        let all = output(&["--list"])?.1; // "<id> <serial> <model>", and how many they are
        all.lines().filter(|l| !l.starts_with("Total devices:")).filter_map(|l| l.split_whitespace().nth(1)).map(|serial| {
            let (ok, yaml, err) = output(&["--info", serial])?;
            if !ok { return Err(err); }
            serde_yaml_ng::from_str(&yaml).map_err(|e| format!("What the server says of {serial} cannot be read: {e}"))
        }).collect()
    }
}

/// From now on `f` is told the values at each change, `None` when no server runs; until it says that nobody listens.
#[cfg(unix)]
pub fn follow(f: impl Fn(Option<Arc<Values>>) -> bool + Send + 'static) {
    use std::io::{BufRead, BufReader, Write};
    std::thread::spawn(move || loop {
        if let Ok(mut s) = std::os::unix::net::UnixStream::connect(keydeck::listener_context::control_socket_path()) {
            if s.write_all(b"watch\n").is_ok() {
                // an empty line only asks whether we are here
                for v in BufReader::new(s).lines().map_while(Result::ok).filter_map(|l| serde_json::from_str(&l).ok()) { if !f(Some(Arc::new(v))) { return; } }
            }
        }
        if !f(None) { return; }
        std::thread::sleep(Duration::from_secs(1));
    });
}
/// Without such a socket only whether it runs is known.
#[cfg(not(unix))]
pub fn follow(f: impl Fn(Option<Arc<Values>>) -> bool + Send + 'static) {
    std::thread::spawn(move || while f(status().0.then(Default::default)) { std::thread::sleep(Duration::from_secs(3)); });
}
