//! The window used as a user does, over a configuration of its own, with the server and the deck that is not there.
use ialos::{testing::*, Role};
use keydeck_config::{App, Editing, TITLE, dress, model::Place, server, store};
use keydeck::{virtual_device as deck, Action, ButtonConfig, KeyDeckConf};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const CONF: &str = "
templates:
  Base:
    button5: {text: 'from base', background: '0x334455'}
  More: {inherits: [Base]}
buttons:
  mute: {text: \"\u{1f507}\", background: red, actions: [{key: VolumeMute}]}
colors: {red: '0xaa2222', blue: '0x2255cc'}
services: {cpu: {exec: 'echo 42', interval: 5.0}}
macros:
  open: {params: {what: firefox}, actions: [{exec: '${what}'}]}
default:
  Main:
    inherits: [Base]
    button1: {text: 'Web', background: blue, icon: web.png, actions: [{jump: Web}]}
    button2: mute
    button3: {text: '${service:cpu}%', draw: [{type: gauge, value: '42', range: [0, 100], color: '#33cc66'}]}
    button7: {actions: [{try: [{exec: 'true'}, {key: LCtrl+c}], else: [{fail: null}]}]}
  Web:
    when: {window: firefox}
    button1: {text: Back, actions: [{auto_jump: null}]}
";

struct User { t: TestApp<App>, dir: PathBuf }
impl User {
    fn w(&mut self) -> TestWindow<'_, App> { self.t.window(TITLE) }
    /// The window for C.
    fn raw(&self) -> *mut ialos::raw::ial_ctx { self.t.app.windows()[0].raw() }
    fn step(&mut self, n: usize) { for _ in 0..n { self.t.step(); self.t.data.between(&self.t.app); } }
    /// Until the pictures are drawn.
    fn settle(&mut self) { for _ in 0..60 { self.step(2); std::thread::sleep(Duration::from_millis(15)); } }
    fn click(&mut self, role: Role, name: &str) { self.w().click(role, name); self.step(1); }
    fn conf(&self) -> &KeyDeckConf { &self.t.data.conf }
    fn file(&self) -> String { std::fs::read_to_string(self.dir.join("config.yaml")).unwrap() }
    fn button(&self, page: &str, n: u8) -> Option<&ButtonConfig> { self.conf().page_groups["default"].pages[page].buttons.get(&format!("button{n}")) }
    fn detailed(&self, page: &str, n: u8) -> &keydeck::Button { match self.button(page, n) { Some(ButtonConfig::Detailed(b)) => b, b => panic!("{b:?}") } }
    fn png(&mut self, name: &str) { if let Ok(d) = std::env::var("KEYDECK_SHOTS") { self.settle(); self.w().png(&format!("{d}/{name}.png")); } }
}

fn until(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(8);
    while !f() { assert!(Instant::now() < end, "not in time: {what}"); std::thread::sleep(Duration::from_millis(20)); }
}

/// The test's folder, which goes with it, whether it passed or not.
struct Goes(std::path::PathBuf);
impl Drop for Goes { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

/// One test: the configuration's folder and the deck are the process's.
#[test]
fn the_window() {
    let dir = std::env::temp_dir().join(format!("keydeck-test-{}-window", std::process::id()));
    let _goes = Goes(dir.clone());
    // SAFETY: before any thread; the folders are this test's alone
    unsafe { std::env::set_var("XDG_CONFIG_HOME", &dir); std::env::set_var("XDG_RUNTIME_DIR", &dir); std::env::set_var("HOME", &dir); }
    // Windows finds its folder for settings by this; the lock is in the folder for temporary files, which is as it was
    #[cfg(windows)]
    unsafe { std::env::set_var("USERPROFILE", &dir); std::env::set_var("APPDATA", dir.join("AppData/Roaming")); std::fs::create_dir_all(dir.join("AppData/Roaming")).unwrap(); }
    let dir = keydeck::get_config_dir();
    assert!(dir.starts_with(std::env::temp_dir()), "not the user's own: {}", dir.display());
    std::fs::create_dir_all(dir.join("icons")).unwrap();
    std::fs::write(dir.join("config.yaml"), CONF).unwrap();
    image::RgbaImage::from_fn(48, 48, |x, y| image::Rgba([x as u8 * 5, 200, y as u8 * 5, 255])).save(dir.join("icons/web.png")).unwrap();
    std::fs::write(dir.join("icons/unused.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="red"/></svg>"#).unwrap();

    std::thread::spawn(keydeck::server::start_server);
    until("the deck", || deck::shown(1).is_some());
    let (tell, told) = std::sync::mpsc::channel();
    server::follow(move |v| tell.send(v).is_ok());
    let mut app = App::new();
    app.found(server::decks().unwrap());
    app.server = told.recv_timeout(Duration::from_secs(5)).unwrap();
    #[cfg(windows)] // the server tells its values over a socket that Windows has not
    { app.server = Some(Default::default()); }
    assert!(app.server.is_some());
    let t = TestApp::new(app, App::window);
    dress(&t.app);
    let mut u = User { t, dir: dir.clone() };
    u.w().resize(1200, 800);
    u.step(3);
    assert_eq!(u.t.data.place, Place::Page("Main".into()));
    assert!(!u.t.data.changed(), "nothing is changed by looking");
    u.png("1-page");
    // the edge of the window is dragged fast: the first frame that is shown of a size is laid out for it, not for the one before it
    let shown = |u: &User| -> (i32, Vec<u8>) {
        let (mut w, mut h) = (0, 0);
        // SAFETY: the pixels of the last frame that was shown, RGBA8
        unsafe { let p = ialos::raw::ial_test_pixels(u.raw(), &mut w, &mut h); (w, std::slice::from_raw_parts(p.cast(), (w * h * 4) as usize).to_vec()) }
    };
    u.settle();
    for w in [1500, 1250, 1600, 1130] {
        // as from the system: it comes between two frames
        let c = u.raw();
        u.t.app.frame(&mut u.t.data, |a, all| { unsafe { ialos::raw::ial_test_resize(c, w, 800) }; a.window(all); });
        let mut first = shown(&u);
        for _ in 0..5 { if first.0 == w { break; } u.step(1); first = shown(&u); }
        assert_eq!(first.0, w);
        u.settle();
        assert!(first == shown(&u), "the first frame at {w} is not as it stays");
    }
    u.w().resize(1200, 800);
    // a value changes: until its new picture is drawn the button shows the one before it, not an empty place
    let pixel = |u: &mut User, n: &str| {
        let at = u.w().find(BUTTON, n)[0];
        let (mut w, mut h) = (0, 0);
        // SAFETY: the pixels of the last frame, RGBA8
        unsafe { let p = ialos::raw::ial_test_pixels(u.raw(), &mut w, &mut h).cast::<u8>(); let p = p.add(((at.1 - 25.0) as usize * w as usize + (at.0 - 20.0) as usize) * 4); [*p, *p.add(1), *p.add(2)] }
    };
    u.settle();
    let (drawn, was) = (pixel(&mut u, "3"), u.detailed("Main", 3).clone());
    if let Some(ButtonConfig::Detailed(b)) = u.t.data.conf.page_groups["default"].pages["Main"].buttons.get_mut("button3") { b.text = Some(serde_yaml_ng::from_str("'77%'").unwrap()); }
    u.t.step();
    let next = pixel(&mut u, "3");
    if let Some(ButtonConfig::Detailed(b)) = u.t.data.conf.page_groups["default"].pages["Main"].buttons.get_mut("button3") { *b = was; }
    assert_eq!(next, drawn, "no flicker");
    assert_ne!(drawn, pixel(&mut u, "4"), "an empty place looks different");
    if std::env::var("KEYDECK_SHOTS").is_ok() { u.t.app.set_dark(Some(true)); u.click(BUTTON, "1"); u.png("2-button"); u.t.app.set_dark(Some(false)); u.click(BUTTON, "Main"); }

    u.w().resize(992, 560);
    u.png("1-narrow");
    u.w().resize(1200, 800);

    // a button's text, with what is offered for it
    u.click(BUTTON, "8");
    assert_eq!(u.t.data.editing, Editing::Button(8));
    u.w().click(FIELD, "What it says");
    u.w().type_text("$ser");
    u.w().key("Return");
    u.w().key("Return");
    assert_eq!(serde_yaml_ng::to_string(u.detailed("Main", 8)).unwrap(), "text: ${service:cpu}\n");
    u.w().type_text(" ok");
    assert!(serde_yaml_ng::to_string(u.detailed("Main", 8)).unwrap().contains("${service:cpu} ok"), "the caret is after it");

    // what it does: an action of another kind, its order, its fields
    u.w().resize(1200, 1000); // the folder for temporary files has a long name on some systems, and is written above them
    u.click(BUTTON, "Add an action");
    u.w().choose("Page", "Web");
    u.click(BUTTON, "Add an action");
    assert_eq!(u.detailed("Main", 8).actions.as_ref().unwrap().len(), 2);
    u.w().choose_nth("Kind", 1, "Call macro");
    u.w().choose("Macro", "open");
    let macros = |u: &User| u.detailed("Main", 8).actions.as_ref().unwrap().iter().find_map(|a| if let Action::Macro(m) = a { Some(m.clone()) } else { None }).unwrap();
    assert_eq!(macros(&u).name, "open");
    u.png("3-actions");
    u.w().click(FIELD, "firefox");
    u.w().type_text("kate");
    assert_eq!(macros(&u).params["what"], "kate");
    u.w().resize(1200, 800);

    // applied: on the deck, and in the file as the server reads it
    assert!(u.t.data.changed());
    u.w().key_with("s", ialos::Mod::SHORTCUT);
    assert!(!u.t.data.changed() && u.t.data.error.is_none(), "{:?}", u.t.data.error);
    u.step(1);
    let when = format!("Applied {}", u.t.data.applied.clone().unwrap());
    assert!(!u.w().find_any(&when).is_empty(), "when it was");
    assert!(u.file().contains("what: kate"), "{}", u.file());
    until("the deck shows it", || deck::shown(8).is_some());

    // the panel put away; it comes back with what is to be edited
    u.click(BUTTON, "Hide the properties");
    assert!(u.t.data.hidden && !u.w().has(FIELD, "What it says"));
    u.png("19-hidden");
    u.click(BUTTON, "9");
    assert!(!u.t.data.hidden && u.w().has(FIELD, "What it says"));

    // an inherited button, changed here; emptied again
    u.click(BUTTON, "5");
    assert!(u.button("Main", 5).is_none());
    u.click(BUTTON, "Change it here");
    assert_eq!(u.detailed("Main", 5).background.as_deref(), Some("0x334455"));
    u.click(BUTTON, "Empty this button");
    u.click(BUTTON, "Empty it");
    assert!(u.button("Main", 5).is_none());

    // a page dragged under the other, and back
    let order = |u: &User| u.conf().page_groups["default"].pages.keys().cloned().collect::<Vec<_>>().join(" ");
    assert_eq!(order(&u), "Main Web");
    let (a, b) = (u.w().find(ROW, "Main")[0], u.w().find(ROW, "Web")[0]);
    u.w().drag(a, (b.0, b.1 + 12.0));
    assert_eq!(order(&u), "Web Main");
    u.settle();
    u.w().drag(a, (b.0, b.1 + 12.0));
    assert_eq!(order(&u), "Main Web");
    u.settle();

    // dragged onto an empty one, and onto one that has something
    let (a, b, c) = (u.w().find(BUTTON, "1")[0], u.w().find(BUTTON, "9")[0], u.w().find(BUTTON, "3")[0]);
    u.w().drag(a, b);
    assert_eq!(u.detailed("Main", 9).icon.as_deref(), Some("web.png"));
    u.w().drag(a, c);
    assert!(u.w().has(DIALOG, "Replace this button?"));
    u.click(BUTTON, "Cancel");
    assert!(u.detailed("Main", 3).draw.is_some());

    // a page renamed: what leads to it follows
    u.click(TAB, "Edit");
    let more = u.w().find(ROW, "Web")[0];
    u.w().press((more.0 + 118.0, more.1));
    u.w().release();
    u.click(ITEM, "Rename");
    u.w().type_text("Browser");
    u.w().key("Return");
    assert!(u.conf().page_groups["default"].pages.contains_key("Browser"));
    assert!(matches!(&u.detailed("Main", 1).actions.as_ref().unwrap()[0], Action::Jump { jump } if jump == "Browser"));

    // another name is taken by going elsewhere too; not one that is there already, nor after Escape
    let rename = |u: &mut User, old: &str, new: &str| {
        let more = u.w().find(ROW, old)[0];
        u.w().press((more.0 + 118.0, more.1));
        u.w().release();
        u.click(ITEM, "Rename");
        u.w().type_text(new);
    };
    rename(&mut u, "Browser", "Net");
    u.click(ROW, "Main");
    assert_eq!(order(&u), "Main Net");
    rename(&mut u, "Net", "Browser");
    u.click(ROW, "Templates");
    assert_eq!(order(&u), "Main Browser", "to another list");
    u.click(ROW, "Pages");
    rename(&mut u, "Browser", "Main");
    u.click(BUTTON, "13");
    assert!(order(&u) == "Main Browser" && u.w().has(FIELD, "Name"), "it is asked again");
    u.w().click(FIELD, "Name");
    u.w().key("Escape");
    rename(&mut u, "Browser", "Other");
    u.w().key("Escape");
    assert_eq!(order(&u), "Main Browser");
    u.click(ROW, "Main");
    u.step(1);

    // walked through
    u.click(TAB, "Navigate");
    u.click(BUTTON, "1");
    assert_eq!(u.t.data.place, Place::Page("Browser".into()));
    u.click(BUTTON, "1");
    assert_eq!(u.t.data.place, Place::Page("Main".into()), "home");
    u.click(TAB, "Edit");
    u.w().hold(ialos::Mod::ALT); assert!(u.t.data.walk, "while Alt is held");
    u.w().hold(ialos::Mod::NONE); assert!(!u.t.data.walk);

    // a shortcut from the keyboard
    u.click(BUTTON, "10");
    u.click(BUTTON, "Add an action");
    u.w().choose("Kind", "Send key");
    u.click(BUTTON, "Record");
    for (k, down) in [("Left Ctrl", true), ("Left Shift", true), ("T", true), ("T", false), ("Left Shift", false)] { u.w().record(k, down); }
    assert!(matches!(&u.detailed("Main", 10).actions.as_ref().unwrap()[0], Action::Key { key } if key == "LCtrl+LShift+t"), "{:?}", u.detailed("Main", 10).actions);

    // a template that is inherited stays; a new service; the conditions of a page
    u.click(ROW, "Templates");
    u.click(ROW, "More");
    assert_eq!(u.t.data.place, Place::Template("More".into()));
    u.png("4-template");
    u.click(ROW, "Services");
    u.click(BUTTON, "Add");
    u.w().type_text("net");
    u.w().key("Return");
    assert_eq!(u.t.data.editing, Editing::Service("net".into()));
    u.w().click(FIELD, "For the shell");
    u.w().type_text("echo 7");
    assert_eq!(u.conf().services.as_ref().unwrap()["net"].exec, "echo 7");
    u.png("5-service");
    u.click(ROW, "Pages");
    u.click(ROW, "Browser");
    u.click(BUTTON, "And...");
    u.png("6-page");
    let when = u.w().find(FIELD, "window");
    u.w().press(*when.last().unwrap()); u.w().release();
    u.w().type_text("mode");
    let v = u.w().find(FIELD, "value"); u.w().press(v[0]); u.w().release();
    u.w().type_text("a, b");
    let y = serde_yaml_ng::to_string(&u.conf().page_groups["default"].pages["Browser"]).unwrap();
    assert!(y.contains("window: firefox") && y.contains("mode:\n  - a\n  - b"), "{y}");

    // the macro whose parameter is the command; a gauge
    u.click(ROW, "Macros");
    u.click(ROW, "open");
    u.png("7-macro");
    let more = u.w().find(ROW, "what")[0];
    let dots = u.w().find(BUTTON, "More").into_iter().min_by(|a, b| ((a.0 - more.0).abs() + (a.1 - more.1).abs()).total_cmp(&((b.0 - more.0).abs() + (b.1 - more.1).abs()))).unwrap();
    u.w().press(dots); u.w().release(); u.step(1);
    u.click(ITEM, "Delete");
    assert!(u.w().has(DIALOG, "Delete the parameter \"what\"?"));
    u.click(BUTTON, "Cancel");
    assert!(u.conf().macros.as_ref().unwrap()["open"].params.as_ref().unwrap().contains_key("what"));
    u.click(ROW, "Global");
    let conf = store::text(u.conf()).unwrap();
    u.click(TAB, "Dark");
    assert_eq!(std::fs::read_to_string(dir.join(".appearance")).unwrap(), "dark");
    assert_eq!(App::new().look_as.dark(), Some(true), "it is kept");
    assert_eq!(store::text(u.conf()).unwrap(), conf, "it is not the configuration's");
    u.step(2);
    assert!(unsafe { ialos::raw::ial_theme_is_dark(u.t.app.raw()) });
    u.png("11-dark");
    u.click(TAB, "System");
    u.png("8-global");
    u.click(ROW, "Device");
    u.png("9-device");
    u.click(ROW, "Buttons");
    u.click(ROW, "mute");
    assert_eq!(u.t.data.place, Place::Definition("mute".into()));
    u.png("10-definition");

    // what the server cannot run is not applied, and is said
    u.t.data.conf.tick_time = 0.0;
    let before = u.file();
    u.click(BUTTON, "Apply");
    assert!(u.t.data.error.as_ref().unwrap().contains("tick_time"), "{:?}", u.t.data.error);
    assert_eq!(u.file(), before);
    u.click(BUTTON, "Dismiss");
    u.t.data.conf.tick_time = 2.0;
    u.click(BUTTON, "Apply");
    assert!(u.t.data.error.is_none() && u.file().contains("Browser"));

    // the log, the clean-up, the pictures' chooser
    u.click(ROW, "Global");
    u.png("15-global");
    std::fs::write(keydeck::get_log_path(), "[03:58:10.797] Starting KeyDeck\n[03:58:10.800] WARNING: a warning\n[03:58:11.000] ERROR: an error\n  with more of it\n[03:59:12.000] a long line: {}\n".replace("{}", &format!("{}{}", "word ".repeat(60), "THE-END-".repeat(8)))).unwrap();
    u.click(BUTTON, "Running");
    assert!(u.w().has(ITEM, "Stop") && u.w().has(ITEM, "Reinstall service"));
    u.png("18-service");
    u.w().key("Escape");
    u.t.data.stopping = true;
    u.step(1);
    u.click(BUTTON, "Stopping...");
    assert!(!u.w().has(ITEM, "Stop") && !u.w().has(ITEM, "Reinstall service") && u.w().has(ITEM, "View log"));
    u.w().key("Escape");
    u.t.data.stopping = false;
    u.step(1);
    u.click(BUTTON, "Running");
    u.click(ITEM, "View log");
    std::thread::sleep(Duration::from_millis(300));
    u.step(2);
    u.png("11-log");
    assert!(!u.w().find_any("5 of 5").is_empty());
    assert!(!u.w().find_any(&"THE-END-".repeat(8)).is_empty(), "the whole of a long line");
    u.w().click(FIELD, "Search");
    u.w().type_text("03:59");
    assert!(!u.w().find_any("1 of 5").is_empty(), "by its time too");
    u.w().type_text("nothing");
    assert!(!u.w().find_any("No line is like this").is_empty());
    u.w().key_with("a", ialos::Mod::SHORTCUT);
    u.w().key("Backspace");
    u.click(TAB, "Errors");
    assert!(!u.w().find_any("2 of 5").is_empty(), "an error, with all of its lines");
    assert!(u.w().has(DIALOG, "Log"));
    u.w().key("Escape");
    u.t.data.edit(Editing::Place);
    u.w().resize(1200, 1400); // it is far down
    u.step(3);
    u.click(BUTTON, "Clean up...");
    u.w().resize(1200, 800);
    u.step(3);
    u.png("12-clean");
    assert!(u.w().has(TAB, "Unused (1)") && u.w().has(TAB, "In use (1)"));
    u.click(BUTTON, "Delete 1");
    u.click(BUTTON, "Delete");
    assert!(!dir.join("icons/unused.svg").exists() && dir.join("icons/web.png").exists());

    u.click(ROW, "Pages");
    u.click(ROW, "Main");
    u.click(BUTTON, "11");
    u.click(BUTTON, "Choose an icon");
    u.png("13-icons");
    let from = dir.join("drop.svg");
    std::fs::write(&from, r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><circle cx="4" cy="4" r="4"/></svg>"#).unwrap();
    u.w().key("Escape");
    let at = u.w().find(BUTTON, "Choose an icon")[0];
    u.w().drop_files(at, &[from.to_str().unwrap()]);
    let name = u.detailed("Main", 11).icon.clone().unwrap();
    assert!(name.ends_with(".png") && dir.join("icons").join(&name).exists(), "{name}");

    // straight onto the grid: a new button, another's icon; not onto one that is a definition's
    let grid = |u: &mut User, n: &str| { let at = u.w().find(BUTTON, n)[0]; u.w().drop_files(at, &[from.to_str().unwrap()]); u.step(1); };
    assert!(u.button("Main", 14).is_none());
    grid(&mut u, "14");
    assert!(u.detailed("Main", 14).icon.is_some() && u.t.data.editing == Editing::Button(14));
    let text = u.detailed("Main", 3).text.clone();
    grid(&mut u, "3");
    assert!(u.detailed("Main", 3).icon.is_some() && format!("{:?}", u.detailed("Main", 3).text) == format!("{text:?}"), "all else of it stays");
    let was = store::text(u.conf()).unwrap();
    grid(&mut u, "2");
    assert_eq!(store::text(u.conf()).unwrap(), was, "a shared definition is not changed from here");

    // what is not applied outlives the program; Reload goes back to what is, once it is said
    let draft = dir.join(".draft.yaml");
    let now = |u: &User| store::text(u.conf()).unwrap();
    u.settle();
    let full = now(&u);
    assert!(u.t.data.changed() && draft.exists());
    assert_eq!(store::text(&App::new().conf).unwrap(), full);
    std::fs::OpenOptions::new().append(true).open(dir.join("config.yaml")).and_then(|mut f| std::io::Write::write_all(&mut f, b"\n# by hand\n")).unwrap();
    let again = App::new();
    assert!(again.changed() && again.error.unwrap().contains("changed since"));
    u.png("14-bar");
    u.click(BUTTON, "Reload");
    u.click(BUTTON, "Cancel");
    assert_eq!(now(&u), full, "nothing is lost before a yes");
    u.click(BUTTON, "Reload");
    u.w().click_nth(BUTTON, "Reload", 1);
    u.settle();
    assert!(!u.t.data.changed() && !draft.exists());

    // what is added where it cannot be seen comes into view, and so does what is opened
    u.click(BUTTON, "10");
    u.w().resize(1200, 2000);
    u.step(3);
    let low = u.w().find(BUTTON, "Add a gauge")[0].1;
    u.w().resize(1200, low as i32 + 60);
    u.step(3);
    u.click(BUTTON, "Add a gauge");
    u.step(3);
    u.png("16-added");
    // the centre of its first line, and that of its last title, which has a field of 38 and its edge under it
    let head = |u: &mut User| u.w().find_any("Gauge: (no value)")[0].1;
    let end = |u: &mut User| u.w().find(Role::Text, "Padding")[0].1 + 60.0;
    let high = low + 60.0;
    let (a, b) = (head(&mut u), end(&mut u));
    assert!(a > 44.0 && b < high, "the whole of it: {a} to {b}, of {high}");
    // shut, and opened again where there is no room for the whole of it: from its top
    let at = u.w().find_any("Gauge: (no value)")[0];
    u.w().press(at); u.w().release();
    u.w().resize(1200, 560);
    u.step(3);
    let at = u.w().find_any("Gauge: (no value)")[0];
    assert!(at.1 < 560.0 && !u.w().has(Role::Text, "Padding"), "{at:?}");
    u.w().press(at); u.w().release();
    u.step(3);
    u.png("17-opened");
    let (a, b) = (head(&mut u), end(&mut u));
    assert!(a > 44.0 && a < 100.0 && b > 560.0, "its top: {a} to {b}");
    u.w().resize(1200, 800);
    u.step(3);

    // a colour that was none: picked and given up it is none again, and the button is not there
    assert!(u.button("Main", 12).is_none());
    u.click(BUTTON, "12");
    u.click(BUTTON, "Pick the background");
    let at = u.w().find(Role::Slider, "Saturation and brightness")[0];
    u.w().press(at); u.w().release();
    assert!(u.detailed("Main", 12).background.is_some());
    u.click(BUTTON, "Cancel");
    assert!(u.button("Main", 12).is_none(), "{:?}", u.button("Main", 12));
    // a name comes back as it was written; what was taken before is what the next Cancel gives; and none is picked
    let red = |u: &User| u.conf().buttons.as_ref().unwrap()["mute"].background.clone();
    let pick = |u: &mut User, x: f32| { u.click(BUTTON, "Pick the background"); let at = u.w().find(Role::Slider, "Saturation and brightness")[0]; u.w().press((at.0 + x, at.1)); u.w().release(); };
    u.click(ROW, "Buttons");
    u.click(ROW, "mute");
    assert_eq!(red(&u).as_deref(), Some("red"));
    pick(&mut u, 0.0);
    assert!(red(&u).unwrap().starts_with("0x"), "while it is picked");
    u.w().key("Escape");
    assert_eq!(red(&u).as_deref(), Some("red"));
    pick(&mut u, 10.0);
    u.click(BUTTON, "OK");
    let taken = red(&u);
    pick(&mut u, 40.0);
    assert_ne!(red(&u), taken);
    u.png("20-colour");
    u.click(BUTTON, "Cancel");
    assert_eq!(red(&u), taken, "not the name of before");
    u.click(BUTTON, "Pick the background");
    u.click(BUTTON, "No color");
    assert_eq!(red(&u), None);
    u.step(2);
    u.png("21-no-colour");
    u.click(BUTTON, "Cancel");
    assert_eq!(red(&u), taken);
    if let Some(b) = u.t.data.conf.buttons.as_mut().and_then(|b| b.get_mut("mute")) { b.background = Some("red".into()); }
    u.click(ROW, "Global");
    u.w().resize(1200, 1400);
    u.step(3);
    u.click(BUTTON, "Pick the colour");
    assert!(!u.w().has(BUTTON, "No color"), "a named one is a colour");
    u.w().key("Escape");
    u.w().resize(1200, 800);
    u.w().key_with("s", ialos::Mod::SHORTCUT);
    assert!(!draft.exists() && !u.t.data.changed());

    let p = u.t.app.problems();
    assert!(p.is_empty(), "the window made mistakes: {p:?}");
}
