//! The whole server with the deck that is not there: what a configuration draws, what a press does, what a reload leaves. It reads
//! the configuration's file, reloads at its signal and tells its values over its socket, as when the system runs it.
#![cfg(unix)] // the server tells its values over a socket that Windows has not
use keydeck::event::DeviceEvent;
use keydeck::context::Values;
use keydeck::listener_context::{control_socket_path, send_context_var};
use keydeck::virtual_device as deck;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn until(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(8);
    while !f() { assert!(Instant::now() < end, "not in time: {what}"); std::thread::sleep(Duration::from_millis(20)); }
}
fn colour(button: u8) -> Option<[u8; 3]> { deck::shown(button).map(|i| { let p = i.get_pixel(60, 12).0; [p[0], p[1], p[2]] }) }
fn configure(yaml: &str) { std::fs::write(keydeck::get_config_path(), yaml).unwrap(); }
fn reload(yaml: &str) {
    configure(yaml);
    if cfg!(not(target_os = "linux")) { return; } // it watches the file itself there
    assert!(std::process::Command::new("kill").args(["-HUP", &std::process::id().to_string()]).status().unwrap().success());
}
fn focus() { deck::send(DeviceEvent::FocusChanges { class: "kitty".into(), title: "sh".into() }); }

/// What the server says of its values.
#[derive(Clone)]
struct Told(Arc<Mutex<Values>>);
impl Told {
    fn new() -> Told {
        until("the socket", || UnixStream::connect(control_socket_path()).is_ok());
        let (t, mut s) = (Told(Default::default()), UnixStream::connect(control_socket_path()).unwrap());
        s.write_all(b"watch\n").unwrap();
        let to = t.clone();
        std::thread::spawn(move || for l in BufReader::new(s).lines().map_while(Result::ok) { if let Ok(v) = serde_json::from_str(&l) { *to.0.lock().unwrap() = v; } });
        t
    }
    fn variable(&self, n: &str) -> Option<String> { self.0.lock().unwrap().variables.get(n).cloned() }
    fn service(&self, n: &str) -> Option<String> { self.0.lock().unwrap().services.get(n).cloned() }
}

const FIRST: &str = "
brightness: 55
tick_time: 1.0
colors: {red: '0xff0000'}
macros:
  loop: {actions: [{macro: loop}]}
  go: {params: {to: Main}, actions: [{jump: '${to}'}]}
services: {n: {exec: 'echo 42'}}
default:
  Main:
    button1: {background: red, actions: [{jump: Second}]}
    button2: {background: '0x00ff00', actions: [{macro: loop}]}
    button4: {background: '0x0000ff', text: '${time:%Q}', actions: [{set: mode=b}]}
    button5: {text: '${service:n}'}
    button6: {background: '0x445566', icon: gone.png}
    button7: {icon: gone.png}
  Second:
    button1: {background: '0x0000ff', actions: [{macro: go, to: Main}]}
  ByMode:
    when: {mode: b}
    button1: {background: '0x112233'}
";

const ACTIONS: &str = "
macros:
  quiet: {actions: [{try: [{jump: Nowhere}], else: [{return: }]}, {set: after_return=1}]}
buttons:
  mark: {background: '0x010203'}
templates:
  a: {button12: {background: '0x0000ff'}, button13: {background: '0x00ff00'}}
  b: {button12: {background: '0xff0000'}}
default:
  Second:
    inherits: [a, b]
    button1: {actions: [{or: [{jump: Nowhere}, {set: x=1}, {set: x=2}]}, {set: after_or=1}]}
    button2: {actions: [{wait: 0.01}, {set: short=1}]}
    button3: {actions: [{try: [{wait: 0.2}, {fail: }], else: [{set: inside=1}]}, {set: outside=1}]}
    button4: {actions: [{try: [{wait_for: sleep, timeout: 0.1}, {set: came=1}], else: [{set: late=1}]}]}
    button5: {actions: [{wait: 0.6}, {set: slow=1}]}
    button6: {actions: [{macro: quiet}, {set: after_macro=1}]}
    button7: {actions: [{not: {fail: }}, {and: [{set: and=1}, {wait: 0.05}, {set: and=2}]}, {not: {set: y=1}}, {set: never=1}]}
    button8: {actions: [{wait: -3}, {set: less=1}]}
    button9: {actions: [{wait_for: page}, {set: page=1}]}
    button10: {actions: [{jump: Other}]}
    button14: {actions: [{try: [{key: LCtrl+a}, {text: b}], else: [{set: refused=1}]}, {set: typed=1}]}
    button15: {actions: [{set: free=1}]}
  Other:
    when: {away: y}
    button10: {actions: [{set: wrong=1}]}
    button11: {background: '0x010203', actions: [{jump: Second}]}
  Shown:
    when: {shown: y}
    button1: {text: '${var:bar}', background: '0x101010', actions: [{set: bar=MMM}, {refresh: 1}]}
    button2: {actions: [{set: bar=}, {refresh: 1}]}
    button3: {actions: [{exec: 'echo MMM', into: bar}, {refresh: 1}]}
";

fn actions(e: &Told) {
    reload(ACTIONS);
    until("the last template's button", || colour(12) == Some([255, 0, 0]) && colour(13) == Some([0, 255, 0]));
    let is = |n: &str| e.variable(n).is_some();
    let mark = |n: &str| e.variable(n);
    deck::press(1); until("what is after an `or`", || is("after_or"));
    assert_eq!(mark("x").as_deref(), Some("1"), "its first that succeeds, alone");
    for _ in 0..20 {
        send_context_var("short=");
        until("cleared", || !is("short"));
        deck::press(2);
        until("what is after a short wait", || is("short"));
    }
    deck::press(3);
    std::thread::sleep(Duration::from_millis(60));
    assert!(!is("outside") && !is("inside"), "a wait inside a try holds what is after it");
    until("then what fails after it is taken", || is("outside") && is("inside"));
    deck::press(4); until("an event that does not come is an error", || is("late")); assert!(!is("came"));
    // pressed again half way: from the beginning
    let from = Instant::now();
    deck::press(5); std::thread::sleep(Duration::from_millis(350)); deck::press(5);
    until("the second one's end", || is("slow"));
    assert!(from.elapsed() >= Duration::from_millis(930), "{:?}", from.elapsed());
    deck::press(6); until("what is after the macro", || is("after_macro")); assert!(!is("after_return"), "`return` ends the macro, from inside `else` too");
    deck::press(7); until("and, not", || mark("and").as_deref() == Some("2")); std::thread::sleep(Duration::from_millis(50)); assert!(!is("never"));
    deck::press(8); until("a wait of less than nothing", || is("less"));
    deck::press(9); std::thread::sleep(Duration::from_millis(100)); assert!(!is("page"));
    // the page goes elsewhere while a button is held: the one there now is not pressed
    let sn = || deck::SERIAL.to_string();
    focus();
    deck::send(DeviceEvent::ButtonDown { sn: sn(), button_id: 10 });
    send_context_var("away=y");
    until("the other page", || colour(11) == Some([1, 2, 3]));
    until("who waited for a page", || is("page"));
    deck::send(DeviceEvent::ButtonUp { sn: sn(), button_id: 10 });
    std::thread::sleep(Duration::from_millis(100));
    assert!(!is("wrong"), "it was pressed on another page");
    deck::press(11); until("back", || colour(11).is_none());
    // a variable counts at once: what is after it in the same list draws the new one
    send_context_var("away="); until("cleared", || !is("away"));
    send_context_var("shown=y"); until("the page that shows it", || colour(1) == Some([16, 16, 16]));
    let written = || deck::shown(1).is_some_and(|i| i.pixels().any(|p| p.0[0] > 200));
    assert!(!written());
    deck::press(1); until("the variable that was just set", written);
    deck::press(2); until("and cleared", || !written());
    deck::press(3); until("and what a command said", written);
    send_context_var("shown="); until("back again", || colour(12) == Some([255, 0, 0]));
    // the user is asked before the first key: the deck works meanwhile, and the press goes on by itself after the answer
    deck::press(14); until("the question", deck::asked);
    deck::press(1); until("another button meanwhile", || is("after_or"));
    deck::press(14); std::thread::sleep(Duration::from_millis(100));
    assert!(!is("typed") && deck::sent().is_empty());
    deck::answer(false); until("a no is an error", || is("refused") && is("typed"));
    send_context_var("typed="); until("cleared", || !is("typed"));
    deck::press(14); until("the question again", deck::asked);
    deck::answer(true); until("the rest of the press", || is("typed"));
    assert_eq!(deck::sent(), ["LCtrl+a", "b"], "once, in order");
    deck::press(14); until("at once from then on", || deck::sent().len() == 4);
    // a colour that is another one under the same name
    let named = |c: &str| reload(&format!("colors: {{mine: '{c}'}}\ndefault:\n  Second: {{button1: {{background: mine}}}}\n"));
    named("0xff0000"); until("red", || colour(1) == Some([255, 0, 0]));
    named("0x0000ff"); until("blue", || colour(1) == Some([0, 0, 255]));
}

/// The test's folder, which goes with it, whether it passed or not.
struct Goes(std::path::PathBuf);
impl Drop for Goes { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

#[test]
fn the_server() {
    let dir = std::env::temp_dir().join(format!("keydeck-test-{}-server", std::process::id()));
    let _goes = Goes(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap(); // macOS tells of a file by its real path
    // SAFETY: before any thread; the folders are this test's alone
    unsafe { std::env::set_var("XDG_CONFIG_HOME", &dir); std::env::set_var("XDG_RUNTIME_DIR", &dir); std::env::set_var("HOME", &dir); }
    std::fs::create_dir_all(keydeck::get_config_dir()).unwrap();
    configure(FIRST);
    let server = std::thread::spawn(keydeck::server::start_server);
    let e = Told::new();
    until("the first page", || colour(1) == Some([255, 0, 0]) && colour(2) == Some([0, 255, 0]));
    assert!(deck::shown(3).is_none(), "nothing where nothing is");
    until("a button without its icon, which is not there", || colour(6) == Some([0x44, 0x55, 0x66]));
    assert!(deck::shown(7).is_none());
    until("the brightness", || deck::brightness() == Some(55));
    until("a service's value", || e.service("n").as_deref() == Some("42"));

    deck::press(1);
    until("a jump", || colour(1) == Some([0, 0, 255]) && colour(2).is_none());
    deck::press(1);
    until("back, by a macro with a parameter", || colour(1) == Some([255, 0, 0]));
    focus();
    deck::press(2); // a macro that calls itself: an error, not the end
    deck::press(4);
    until("a page by a variable, set by a button", || colour(1) == Some([0x11, 0x22, 0x33]));
    assert_eq!(e.variable("mode").as_deref(), Some("b"));
    send_context_var("mode=");
    until("and back when it is cleared", || colour(1) == Some([255, 0, 0]));

    // another configuration, the page that is shown now being another one in order
    deck::press(1);
    until("the second page", || colour(1) == Some([0, 0, 255]));
    reload("default:\n  Second: {button1: {background: '0xffffff'}}\n  Main: {button1: {background: '0x000001'}}\n");
    until("the same page, as it is now", || colour(1) == Some([255, 255, 255]));

    // a change only in what is drawn on a button
    let bar = |v: u32| reload(&format!("default:\n  Second: {{button1: {{background: '0x000000', draw: [{{type: bar, value: '{v}', range: [0, 100], color: '#00ff00', padding: 0}}]}}}}\n"));
    bar(0);
    until("an empty bar", || colour(1) == Some([0, 0, 0]));
    bar(100);
    until("a full bar", || colour(1) == Some([0, 255, 0]));

    actions(&e);

    // the end of a `wait` of another press; not its own, nor the end of what a `wait_for` waits
    reload("default:\n  Second:\n    button4: {background: '0x040506'}\n    button1: {actions: [{wait: 0.4}, {set: own=1}]}\n    button2: {actions: [{wait_for: timer, timeout: 5}, {set: timed=1}]}\n    button3: {actions: [{wait: 0.05}, {try: [{wait_for: timer, timeout: 0.2}, {set: wrongly=1}], else: [{set: alone=1}]}]}\n");
    until("the timers' configuration", || colour(4) == Some([4, 5, 6]));
    let is = |n: &str| e.variable(n).is_some();
    deck::press(3); until("no timer but its own", || is("alone")); assert!(!is("wrongly"));
    let from = Instant::now();
    deck::press(1); std::thread::sleep(Duration::from_millis(100)); deck::press(2);
    until("the other's timer", || is("timed"));
    assert!(from.elapsed() >= Duration::from_millis(390) && from.elapsed() < Duration::from_secs(3), "{:?}", from.elapsed());
    // it ends while the user is asked too
    deck::answer(false);
    reload("default:\n  Second: {button1: {background: '0x070809', actions: [{key: a}]}}\n");
    until("the last configuration", || colour(1) == Some([7, 8, 9]));
    deck::press(1); until("the question at the end", deck::asked);
    let from = Instant::now();
    deck::send(DeviceEvent::Exit);
    server.join().unwrap();
    assert!(from.elapsed() < Duration::from_secs(3));
    assert!(!dir.join(".keydeck.lock").exists(), "its lock goes with it");
}
