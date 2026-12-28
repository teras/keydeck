//! The window that nobody touches, in its real loop on a screen that is not there: it is drawn again when a value that it shows
//! changes, and rests when none does.
#![cfg(unix)] // the server tells its values over a socket that Windows has not
use keydeck::{event::DeviceEvent, virtual_device as deck};
use keydeck_config as ui;
use std::sync::atomic::Ordering;
use std::time::Duration;

const CONF: &str = "
tick_time: 1.0
services: {n: {exec: 'SAYS', interval: 0.4}}
default:
  Main:
    button1: {text: 'TEXT'}
";

/// The frames of two seconds, once the start is over.
fn frames() -> u64 {
    std::thread::sleep(Duration::from_secs(2));
    let n = ui::FRAMES.load(Ordering::Relaxed);
    std::thread::sleep(Duration::from_secs(2));
    ui::FRAMES.load(Ordering::Relaxed) - n
}

/// The test's folder, which goes with it, whether it passed or not.
struct Goes(std::path::PathBuf);
impl Drop for Goes { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

#[test]
fn values_come_by_themselves() {
    // SAFETY: before any thread
    unsafe { std::env::set_var("SDL_VIDEODRIVER", "offscreen"); }
    let dir = std::env::temp_dir().join(format!("keydeck-test-{}-live", std::process::id()));
    let _goes = Goes(dir.clone());
    // SAFETY: as above; the folders are this test's alone
    unsafe { std::env::set_var("XDG_CONFIG_HOME", &dir); std::env::set_var("XDG_RUNTIME_DIR", &dir); std::env::set_var("HOME", &dir); }
    std::fs::create_dir_all(keydeck::get_config_dir()).unwrap();
    let mut seen = vec![];
    for (says, text) in [("date +%N", "${service:n}"), ("echo 1", "${time:%S}"), ("echo 1", "${service:n} ${time:%Y}")] {
        std::fs::write(keydeck::get_config_path(), CONF.replace("SAYS", says).replace("TEXT", text)).unwrap();
        let server = std::thread::spawn(keydeck::server::start_server);
        let count = std::thread::spawn(|| { let n = frames(); ui::close(); n });
        ui::run().unwrap();
        seen.push(count.join().unwrap());
        deck::send(DeviceEvent::Exit);
        server.join().unwrap();
    }
    assert!(seen[0] >= 3, "a service's value: {seen:?}");
    assert!((1..=16).contains(&seen[1]), "the seconds: {seen:?}");
    assert_eq!(seen[2], 0, "nothing changes: {seen:?}");
}
