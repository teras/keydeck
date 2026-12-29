// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2025-2026 Panayotis Katsaloulis

//! The window: the decks' pages, templates, services, macros and buttons, edited and tried on the grid. What it shows is a
//! draft of the configuration; Apply saves it and tells the server, which is another program (`server`).

#[macro_use]
extern crate keydeck;

mod actions;
mod backup_restore;
mod button;
mod fields;
#[cfg(test)]
mod folder;
mod grid;
mod icons;
mod lists;
mod logs;
pub mod model;
mod pictures;
pub mod server;
pub mod settings;
pub mod store;
mod suggest;
mod window_classes;
#[cfg(target_os = "linux")]
mod linux_icon_finder;
#[cfg(target_os = "macos")]
mod macos_icon_finder;
#[cfg(target_os = "windows")]
mod windows_icon_finder;

// the configuration's types, its file, and how a button looks are the server's too
pub(crate) use keydeck::*;
use keydeck::context::Values;
use std::sync::Arc;
use ialos::{Config, Layout, Poster, Running, Ui, WindowLook};
use model::Place;
use std::sync::Mutex;

static WINDOW: Mutex<Option<Poster>> = Mutex::new(None);
fn post(f: impl FnOnce(&mut App) + Send + 'static) { if let Some(p) = &*WINDOW.lock().unwrap_or_else(|e| e.into_inner()) { p.post(f); } }
/// From any thread: something that the window shows has changed.
pub fn wake() { if let Some(p) = &*WINDOW.lock().unwrap_or_else(|e| e.into_inner()) { p.wake(); } }
/// The times on the buttons that the window shows, by their format, as they were drawn.
static CLOCKS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
/// Every second: a button with the time is drawn again once it says another one.
fn tick() {
    if CLOCKS.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|(f, t)| grid::time_now(f).as_ref() != Some(t)) { wake(); }
}
/// Closes it, for the tests.
#[doc(hidden)]
pub fn close() { post(|a| a.close = true); }
/// How many times the window was described, for the tests.
#[doc(hidden)]
pub static FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// A colour of the theme's.
fn token(ui: &Ui, name: &str) -> [u8; 3] { let c = unsafe { ialos::raw::ial_token_color(ui.raw(), name.as_ptr().cast(), name.len()) }; [c.r, c.g, c.b] }

pub const TABS: [(&str, &str); 7] = [("Device", "deck"), ("Pages", "file"), ("Templates", "layers"), ("Services", "refresh-cw"), ("Macros", "play"), ("Buttons", "square"), ("Global", "settings")];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Tab { Device, Pages, Templates, Services, Macros, Buttons, Global }

/// The narrowest place for the grid, beside the panels.
const NARROW: i32 = 400;

/// Round what is in a panel, more where its scrollbar is.
const ROOM: [f32; 4] = [12.0, 18.0, 16.0, 12.0];

/// What the panel at the right edits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Editing { Place, Button(u8), Service(String), Macro(String) }

/// A name being written in a list: of something new, or in the place of an old one.
struct Naming { list: &'static str, old: Option<String>, text: String, fresh: bool, wrong: Option<String> }

/// A question over the window, and what a yes does.
struct Question { title: String, text: String, yes: String, then: Box<dyn FnOnce(&mut App)> }

pub struct App {
    /// What the server says of the values on the buttons; `None`: it does not run.
    pub server: Option<Arc<Values>>,
    /// Its process, once it was asked for.
    pub process: Option<u32>,
    pub conf: KeyDeckConf,
    /// The configuration as the file has it, to know whether the draft is another one.
    saved: String,
    pub devices: Vec<DeviceInfo>,
    pub device: Option<String>,
    looking: bool,
    /// Stop was asked for, and the server has not ended yet.
    pub stopping: bool,
    tab: Option<Tab>,
    pub place: Place,
    pub editing: Editing,
    pub walk: bool,
    alt: bool,
    panel: f32,
    /// The panel at the right is put away.
    pub hidden: bool,
    /// When it was last applied, since the window opened.
    pub applied: Option<String>,
    naming: Option<Naming>,
    menu: Option<String>,
    menu_at: Option<String>,
    question: Option<Question>,
    /// The draft as it was last seen and since when, and as it was last kept on the disk.
    seen: (String, std::time::Instant),
    kept: String,
    pub error: Option<String>,
    told: Vec<String>,
    close: bool,
    pics: pictures::Pictures,
    form: fields::Form,
    icons: button::Icons,
    logs: Option<logs::Logs>,
    global: settings::Global,
    pub look_as: settings::Look,
    /// How the window looks now, once it was told.
    looks: Option<settings::Look>,
}

impl App {
    pub fn new() -> App {
        let (conf, mut error) = match store::read() { Ok(c) => (c, None), Err(e) => (KeyDeckConf { page_groups: [("default".to_string(), Pages::with_main_page())].into(), ..Default::default() }, Some(e)) };
        if let Some(e) = &mut error { e.push_str("\n\nWhat is shown is a new configuration. Apply would put it in the place of the file, which is kept beside it."); }
        let saved = store::text(&conf).unwrap_or_default();
        let mut error = error.or_else(|| pages::KeyDeckConfLoader::try_load().err());
        // what was not applied when the window was closed, or the program ended, is still there
        let conf = match store::draft() {
            Some((d, same)) if store::text(&d).is_ok_and(|t| t != saved) => {
                if !same && error.is_none() { error = Some("The configuration's file has changed since. Apply puts what is shown in its place, Reload shows the file.".into()); }
                d
            }
            _ => conf,
        };
        let (seen, kept) = ((saved.clone(), std::time::Instant::now()), saved.clone());
        let mut a = App {
            server: None, process: None, conf, saved, devices: vec![], device: None, looking: false, stopping: false, tab: Some(Tab::Pages), place: Place::Page(String::new()), editing: Editing::Place, walk: false, alt: false,
            panel: 340.0, hidden: false, applied: None, naming: None, menu: None, menu_at: None, question: None, seen, kept, error, told: vec![], close: false, pics: Default::default(),
            form: Default::default(), icons: Default::default(), logs: None, global: Default::default(), look_as: settings::Look::read(), looks: None,
        };
        a.home();
        a
    }

    pub fn serial(&self) -> String { self.device.clone().unwrap_or_default() }
    pub fn info(&self) -> Option<&DeviceInfo> { self.devices.iter().find(|d| Some(&d.serial) == self.device.as_ref()) }
    fn group(&self) -> Option<&Pages> { self.conf.page_groups.get(&model::group(&self.conf, &self.serial())) }
    fn group_mut(&mut self) -> &mut Pages {
        let g = model::group(&self.conf, &self.serial());
        self.conf.page_groups.entry(g).or_insert_with(Pages::with_main_page)
    }
    pub fn changed(&self) -> bool { store::text(&self.conf).map_or(true, |t| t != self.saved) }

    /// To the page that the device starts from.
    pub fn home(&mut self) {
        let first = self.group().and_then(|g| g.main_page.clone().filter(|m| g.pages.contains_key(m)).or_else(|| g.pages.keys().next().cloned()));
        self.go(Place::Page(first.unwrap_or_default()));
    }
    pub fn go(&mut self, p: Place) { if matches!(p, Place::Definition(_)) { self.hidden = false; } self.place = p; self.editing = Editing::Place; self.form.reset(); }
    pub fn edit(&mut self, e: Editing) { if e != Editing::Place { self.hidden = false; } if self.editing != e { self.editing = e; self.form.reset(); } }
    /// What is shown may be gone, after a file was read or something was deleted.
    fn settle(&mut self) {
        let here = match &self.place {
            Place::Definition(d) => self.conf.buttons.as_ref().is_some_and(|b| b.contains_key(d)),
            p => model::page(&self.conf, &self.serial(), p).is_some(),
        };
        if !here { self.home(); }
        let there = match &self.editing {
            Editing::Service(s) => self.conf.services.as_ref().is_some_and(|m| m.contains_key(s)),
            Editing::Macro(s) => self.conf.macros.as_ref().is_some_and(|m| m.contains_key(s)),
            _ => true,
        };
        if !there { self.edit(Editing::Place); }
    }

    fn ask(&mut self, title: impl Into<String>, text: impl Into<String>, yes: &str, then: impl FnOnce(&mut App) + 'static) {
        self.question = Some(Question { title: title.into(), text: text.into(), yes: yes.into(), then: Box::new(then) });
    }
    fn tell(&mut self, t: impl Into<String>) { self.told.push(t.into()); }
    fn fail(&mut self, e: impl Into<String>) { self.error = Some(e.into()); }

    // ---- with the file and the server

    /// What the server says now; its process is asked for once each time that it starts, on a thread.
    fn heard(&mut self, s: Option<Arc<Values>>) {
        if s.is_none() { self.process = None; }
        else if self.server.is_none() { std::thread::spawn(|| { let p = lock::running_pid(); post(move |a| a.process = p); }); }
        self.server = s;
    }

    /// Saves the draft and tells the server. False when it cannot be run or written; then nothing has changed.
    pub fn apply(&mut self) -> bool {
        match store::save(&self.conf) {
            Err(e) => { self.fail(format!("Not applied. {e}")); false }
            Ok(_) => {
                self.tell_server();
                self.saved = store::text(&self.conf).unwrap_or_default();
                self.error = None;
                self.applied = Some(chrono::Local::now().format("%H:%M:%S").to_string());
                store::keep_draft(None);
                true
            }
        }
    }
    /// That the file is another one. One that does not run reads it when it starts.
    fn tell_server(&self) {
        if self.server.is_none() { return; }
        std::thread::spawn(|| if let Err(e) = server::run(&["--daemon", "reload"]) { post(move |a| a.fail(format!("It is saved, but the server did not take it: {e}"))); });
    }
    fn read_again(&mut self) {
        match store::read() {
            Err(e) => self.fail(e),
            Ok(c) => { self.saved = store::text(&c).unwrap_or_default(); self.conf = c; self.error = None; self.form.reset(); self.pics.forget(); self.icons.read(); self.settle(); }
        }
    }
    fn reload(&mut self) {
        self.look();
        if self.changed() { self.ask("Reload the configuration?", "What was not applied is lost.", "Reload", App::read_again); } else { self.read_again(); }
    }
    fn import(&mut self, path: std::path::PathBuf) {
        let more = if self.changed() { "\n\nWhat was not applied is lost." } else { "" };
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        self.ask("Restore this backup?", format!("The configuration, the icons and the devices of \"{name}\" replace the ones here.{more}"), "Restore", move |a| {
            match crate::backup_restore::restore_config_directory(&path.to_string_lossy()) {
                Err(e) => a.fail(e),
                Ok(()) => {
                    a.read_again();
                    a.tell_server();
                    a.tell("The backup is restored");
                }
            }
        });
    }
    fn export(&mut self, mut path: std::path::PathBuf) {
        if path.extension().is_none() { path.set_extension("zip"); }
        match crate::backup_restore::backup_config_directory(&path.to_string_lossy()) { Ok(()) => self.tell("The backup is saved"), Err(e) => self.fail(e) }
    }
    /// Looks for the decks, on a thread.
    fn look(&mut self) {
        if std::mem::replace(&mut self.looking, true) { return; }
        std::thread::spawn(|| { let d = server::decks(); post(move |a| match d { Ok(d) => a.found(d), Err(e) => { a.looking = false; a.fail(e); } }); });
    }
    pub fn found(&mut self, d: Vec<DeviceInfo>) {
        self.looking = false;
        self.devices = d;
        if self.info().is_none() {
            self.device = self.devices.first().map(|d| d.serial.clone());
            self.home();
        }
    }
    /// What is not applied is on the disk too: the program may end at any moment.
    fn keep(&self) {
        let t = store::text(&self.conf).unwrap_or_default();
        store::keep_draft((t != self.saved).then_some(&t));
    }

    /// Once it stays as it is for a moment: not at every letter.
    fn keep_at_rest(&mut self, ui: &mut Ui) {
        let Ok(t) = store::text(&self.conf) else { return };
        if t != self.seen.0 { self.seen = (t, std::time::Instant::now()); }
        if self.seen.0 == self.kept { return; }
        let left = std::time::Duration::from_millis(400).saturating_sub(self.seen.1.elapsed());
        if !left.is_zero() { return ui.redraw_in(left); }
        self.kept = self.seen.0.clone();
        self.keep();
    }

    // ---- the window

    pub fn view(&mut self, ui: &mut Ui) {
        FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        CLOCKS.lock().unwrap_or_else(|e| e.into_inner()).clear();
        // Alt held shows where the buttons lead, not while a field has the keyboard to itself
        let alt = ui.mods() == ialos::Mod::ALT && !self.form.typing;
        if alt != self.alt { self.alt = alt; self.walk = !self.walk; }
        if ui.key("s", ialos::Mod::SHORTCUT) { self.apply(); }
        self.form.begin(&self.conf, &self.serial());
        let room = ui.area("all").0;
        ui.boxed(Layout::column().gap(0.0).fill().key("all"), |ui| {
            self.bar(ui);
            if let Some(e) = self.error.clone() {
                ui.boxed(Layout::row().pad(12.0).gap(12.0).skin("toast.error"), |ui| {
                    ui.icon("triangle-alert");
                    ui.column(|ui| ui.label(&e));
                    if ui.icon_button("x", "Dismiss").clicked() { self.error = None; }
                });
            }
            ui.boxed(Layout::row().gap(0.0).cross(ialos::Align::Stretch).fill(), |ui| {
                let small = room > 0.0 && room < 1100.0;
                self.tabs(ui, small);
                if let Some(t) = self.tab {
                    ui.boxed(Layout::column().width(268.0).fill(), |ui| ui.scope(TABS[t as usize].0, |ui| ui.boxed(Layout::column().scroll("list").pads(ROOM), |ui| self.list(ui, t))));
                    ui.separator();
                }
                ui.boxed(Layout::column().fill().gap(0.0).clip(), |ui| { self.grid(ui); self.foot(ui); });
                // what is left beside the grid, when the window is narrow
                let most = (if room > 0.0 { room - if small { 56.0 } else { 132.0 } - if self.tab.is_some() { 276.0 } else { 0.0 } - NARROW as f32 } else { 620.0 }).clamp(260.0, 620.0);
                if self.hidden { return; }
                let mut w = self.panel.min(most);
                let was = w;
                ui.splitter("bar", &mut w, 260.0..=most, true);
                if w != was { self.panel = w; }
                ui.boxed(Layout::column().width(w).fill(), |ui| ui.scope(&format!("{:?}{:?}", self.place, self.editing), |ui| ui.boxed(Layout::column().scroll("properties").pads(ROOM), |ui| self.properties(ui))));
            });
        });
        if self.logs.is_some() { self.show_logs(ui); }
        self.cleaning(ui);
        if let Some(q) = self.question.take() {
            match ui.confirm(&q.title, &q.text, &q.yes) { None => self.question = Some(q), Some(true) => (q.then)(self), Some(false) => {} }
        }
        for t in self.told.drain(..) { ui.toast(&t); }
        self.form.end();
        self.keep_at_rest(ui);
    }

    /// The window's own bar, in the place of the system's.
    fn bar(&mut self, ui: &mut Ui) {
        ui.title_bar(|ui| {
            let names: Vec<String> = self.devices.iter().map(|d| format!("{} ({})", d.model, d.serial.chars().rev().take(6).collect::<Vec<_>>().into_iter().rev().collect::<String>())).collect();
            ui.boxed(Layout::column().width(260.0), |ui| {
                if names.is_empty() { ui.caption(if self.looking { "Looking for decks..." } else { "No deck is connected" }); return; }
                let mut at = self.devices.iter().position(|d| Some(&d.serial) == self.device.as_ref());
                if ui.name("Device").select("device", &names.iter().map(String::as_str).collect::<Vec<_>>(), &mut at) {
                    self.device = at.map(|i| self.devices[i].serial.clone());
                    self.home();
                }
            });
            if ui.tip("Look for decks, and go back to the configuration that is applied").button("Reload").icon("refresh-cw").ghost().clicked() { self.reload(); }
            let changed = self.changed();
            if ui.tip(if cfg!(target_os = "macos") { "Save the configuration and use it on the decks (Cmd+S)" } else { "Save the configuration and use it on the decks (Ctrl+S)" }).button("Apply").primary().enabled(changed).clicked() { self.apply(); }
            if let Some(t) = &self.applied { ui.caption(format!("Applied {t}")); }
        });
    }
    /// One menu is open at a time, by its name.
    fn set_menu(&mut self, name: &str, open: bool) {
        if open { self.menu = Some(name.into()); } else if self.menu.as_deref() == Some(name) { self.menu = None; }
    }

    fn tabs(&mut self, ui: &mut Ui, small: bool) {
        ui.boxed(Layout::column().width(if small { 56.0 } else { 132.0 }).fill().pad(8.0).gap(2.0).skin("sidebar"), |ui| {
            for (i, (name, icon)) in TABS.iter().enumerate() {
                let t = [Tab::Device, Tab::Pages, Tab::Templates, Tab::Services, Tab::Macros, Tab::Buttons, Tab::Global][i];
                let on = self.tab == Some(t);
                if small { ui.tip(name); }
                if ui.name(name).pressable(name, on, |ui| { ui.icon(self::icon(icon)); if !small { ui.label(name); } }) { self.tab = if on { None } else { Some(t) }; self.naming = None; }
            }
        });
    }

    /// Under the grid: home, whether it edits or walks, the server.
    fn foot(&mut self, ui: &mut Ui) {
        ui.separator();
        // the words of the others need the room of this one's
        let small = (1.0..430.0).contains(&ui.area("foot").0);
        ui.boxed(Layout::row().key("foot").pad(if small { 6.0 } else { 10.0 }).gap(if small { 6.0 } else { 10.0 }), |ui| {
            if if small { ui.icon_button("house", "Home").clicked() } else { ui.tip("To the main page").button("Home").icon("house").clicked() } { self.home(); }
            let mut w = self.walk as usize;
            if ui.tip("Alt switches while it is held").segmented("mode", &["Edit", "Navigate"], &mut w) { self.walk = w == 1; if self.walk { self.editing = Editing::Place; } }
            ui.spacer();
            self.service(ui);
            if ui.icon_button(if self.hidden { "chevrons-left" } else { "chevrons-right" }, if self.hidden { "Show the properties" } else { "Hide the properties" }).clicked() { self.hidden = !self.hidden; }
        });
    }
    /// The server: whether it runs, and what may be done with it. The window goes on whatever becomes of it.
    fn service(&mut self, ui: &mut Ui) {
        let on = self.server.is_some();
        ui.boxed(Layout::row().width(8.0).height(8.0).skin(if on { "lamp.on" } else { "lamp" }), |_| {});
        let mut open = self.menu.as_deref() == Some("service");
        if let Some(p) = self.process.filter(|_| on) { ui.tip(&format!("Process {p}")); }
        ui.menu(if self.stopping { "Stopping..." } else if on { "Running" } else { "Stopped" }, &mut open, |ui| {
            if self.stopping {}
            else if on { if ui.item("Stop").icon(self::icon("square")).clicked() {
                self.stopping = true;
                self.system(|| { let r = server::stop(); post(|a| a.stopping = false); r });
            } }
            else if ui.item("Start").icon("play").clicked() { self.system(server::start); }
            if !self.stopping && ui.item("Reinstall service").icon("refresh-cw").clicked() { self.system(server::reinstall); }
            if ui.item("View log").icon("file").clicked() { self.logs = Some(Default::default()); }
        });
        self.set_menu("service", open);
    }

    fn properties(&mut self, ui: &mut Ui) {
        match self.editing.clone() {
            Editing::Button(n) => self.button_editor(ui, n),
            Editing::Service(s) => self.service_editor(ui, &s),
            Editing::Macro(m) => self.macro_editor(ui, &m),
            Editing::Place => match self.place.clone() {
                Place::Definition(_) => self.button_editor(ui, 1),
                p => self.place_editor(ui, &p),
            },
        }
    }

    /// The program's one window; it closes by its own button, and then the program is over.
    pub fn window(&mut self, all: &ialos::App) {
        all.window(TITLE).size(1200, 800).least(NARROW + 332 + 260, 560).look(WindowLook::OWN_BAR).show(|ui| self.view(ui));
    }

    /// Between two frames: what is asked of the application itself.
    pub fn between(&mut self, all: &ialos::App) {
        if self.looks != Some(self.look_as) { all.set_dark(self.look_as.dark()); self.looks = Some(self.look_as); }
        self.pics.arrived(all);
        if self.close { all.quit(); }
    }
}

/// Icons that Ialos does not have, by names of this program.
const ICONS: [(&str, &str); 3] = [
    ("deck", r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="5" width="20" height="14" rx="2"/><path d="M7 9.5h.01M12 9.5h.01M17 9.5h.01M7 14.5h.01M12 14.5h.01M17 14.5h.01"/></svg>"#),
    ("layers", r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3 3 8l9 5 9-5z"/><path d="m3 13 9 5 9-5"/></svg>"#),
    ("square", r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="4" y="4" width="16" height="16" rx="3"/></svg>"#),
];
/// An icon's name: of one of those, or of Ialos's own.
pub fn icon(name: &'static str) -> &'static str {
    static OWN: std::sync::LazyLock<Vec<(&str, ialos::Svg)>> = std::sync::LazyLock::new(|| ICONS.iter().map(|(n, s)| (*n, ialos::Svg::new(s).expect("an icon"))).collect());
    OWN.iter().find(|(n, _)| *n == name).map_or(name, |(_, s)| s)
}
/// The light beside the service's state.
const LAMPS: &str = "skin lamp { radius 4; layer { fill danger; radius 4; } }\nskin lamp.on { layer { fill success; radius 4; } }";
pub fn dress(all: &ialos::App) {
    all.load_theme(&format!("{}{LAMPS}", logs::SKINS)).expect("the skins");
}

/// What the window is called.
pub const TITLE: &str = "KeyDeck";

/// Opens the window and stays with it until it is closed.
pub fn run() -> Result<(), String> {
    const ID: &str = "com.teras.keydeck";
    // one that is open comes in front: two would write over each other's changes
    if !cfg!(feature = "demo") && !ialos::only_one(ID, &[]) { return Ok(()); }
    let all = Running::new(Config { id: ID, name: TITLE, ..Default::default() }).map_err(|e| e.to_string())?;
    all.on_open(|_: &mut App, _| {}); // a later start brings this one in front
    dress(&all);
    if let Ok(i) = icons::decode(include_bytes!("../../assets/icon.png")) { let i = i.to_rgba8(); all.set_icon_rgba(&i, i.width(), i.height()); }
    *WINDOW.lock().unwrap_or_else(|e| e.into_inner()) = Some(all.poster());
    let mut app = App::new();
    app.between(&all); // before the first frame: it would be seen in the other colours
    // whether there is still a window to tell
    let there = || WINDOW.lock().unwrap_or_else(|e| e.into_inner()).is_some();
    server::follow(move |s| { post(move |a| a.heard(s)); there() });
    std::thread::spawn(move || while there() { std::thread::sleep(std::time::Duration::from_millis(1000 - chrono::Local::now().timestamp_subsec_millis().min(999) as u64)); tick(); });
    settings::first_starts();
    app.look();
    // an error of the window's leaves what was not applied: the last whole draft is on the disk, the one in memory may be half of one
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| while all.frame(&mut app, App::window) { app.between(&all); }));
    *WINDOW.lock().unwrap_or_else(|e| e.into_inner()) = None;
    CLOCKS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    drop(all);
    if ran.is_err() { return Err("Internal error in the window; what was not applied is kept".into()); }
    app.keep();
    Ok(())
}
