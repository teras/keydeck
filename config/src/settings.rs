// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2025-2026 Panayotis Katsaloulis

//! The editors of a page, a template, a service and a macro; the settings of the deck and of all; the icons' clean-up.

use super::fields::{adding, one_name, one_of, part};
use super::lists::Did;
use super::model::{self, Place};
use super::{actions, App};
use crate::icons::Usage;
use crate::{Action, FocusChangeRestorePolicy, PressEffectConfig, When, WhenValue};
use ialos::{Files, Layout, Ui};
use indexmap::IndexMap;

/// What the settings of all keep.
#[derive(Default)]
pub struct Global {
    /// Whether the system was asked how things are.
    asked: bool,
    system: Option<System>,
    /// What of it was asked for and is not done yet, and who does it.
    waiting: u32,
    jobs: Option<std::sync::mpsc::Sender<Job>>,
    cleanup: Option<(Usage, usize)>,
}

/// How the window looks: this one's own setting, not the decks', so in a file of its own beside the configuration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look { #[default] System, Light, Dark }

impl Look {
    const NAMES: [(Look, &'static str); 3] = [(Look::System, "system"), (Look::Light, "light"), (Look::Dark, "dark")];
    fn file() -> std::path::PathBuf { crate::get_config_dir().join(".appearance") }
    pub fn read() -> Look {
        let s = std::fs::read_to_string(Look::file()).unwrap_or_default();
        Look::NAMES.iter().find(|(_, n)| *n == s.trim()).map_or(Look::System, |(l, _)| *l)
    }
    fn write(self) -> Result<(), String> { std::fs::write(Look::file(), Look::NAMES[self as usize].1).map_err(|e| format!("The appearance was not saved: {e}")) }
    /// As the window takes it: `None` follows the system.
    pub fn dark(self) -> Option<bool> { match self { Look::System => None, Look::Light => Some(false), Look::Dark => Some(true) } }
}

fn groups_of(w: &Option<When>) -> Vec<Vec<(String, String)>> {
    w.iter().flat_map(|w| &w.groups).map(|g| g.iter().map(|(k, v)| (k.clone(), match v { WhenValue::One(v) => v.clone(), WhenValue::Many(v) => v.join(", ") })).collect()).collect()
}
/// What is written, without what is still empty.
fn when_of(g: &[Vec<(String, String)>]) -> Option<When> {
    let groups: Vec<IndexMap<String, WhenValue>> = g.iter().map(|rows| rows.iter().filter_map(|(k, v)| {
        let v: Vec<String> = v.split(',').map(str::trim).filter(|v| !v.is_empty()).map(str::to_string).collect();
        let k = k.trim();
        match v.len() { _ if k.is_empty() => None, 0 => None, 1 => Some((k.into(), WhenValue::One(v[0].clone()))), _ => Some((k.into(), WhenValue::Many(v))) }
    }).collect::<IndexMap<_, _>>()).filter(|g| !g.is_empty()).collect();
    (!groups.is_empty()).then_some(When { groups })
}
const KEYS: [&str; 4] = ["window", "class", "title", "context"];

impl App {
    /// A page or a template.
    pub(super) fn place_editor(&mut self, ui: &mut Ui, place: &Place) {
        let serial = self.serial();
        let Some(mut p) = model::page(&self.conf, &serial, place).cloned() else { return ui.caption("Choose something at the left, or a button.") };
        let (name, template) = match place { Place::Page(n) => (n, false), Place::Template(n) | Place::Definition(n) => (n, true) };
        ui.heading(name);
        let mut c = false;
        if !template {
            // its place among the pages may be the main one
            let main = self.group().and_then(|g| g.main_page.clone());
            let mut on = main.as_deref() == Some(name);
            if ui.checkbox("The main page", &mut on) { let n = on.then(|| name.clone()); self.group_mut().main_page = n; }
            c |= self.when(ui, &mut p.when);
        }
        let may = model::may_inherit(&self.conf, template.then_some(name.as_str()));
        part(ui, "Inherits", if template { "Of what several have, the last one's is shown." } else { "Of what several have, the first one's is shown." }, |ui| {
            let v = p.inherits.get_or_insert_default();
            let mut gone = None;
            let moved = ui.reorder("inherits", v, |ui, i| {
                let t = &v[i];
                ui.boxed(Layout::row().gap(4.0), |ui| {
                    if ui.pressable("name", false, |ui| { ui.icon(super::icon("layers")); ui.label(t); }) { self.go(Place::Template(t.clone())); }
                    if ui.icon_button("x", "Do not inherit").clicked() { gone = Some(i); }
                });
            });
            if let Some(i) = gone { v.remove(i); c = true; }
            if let Some((a, b)) = moved { model::reorder_list(v, a, b); c = true; }
            let rest: Vec<String> = may.into_iter().filter(|t| !v.contains(t)).collect();
            let mut add = String::new();
            ui.enabled(!rest.is_empty(), |ui| { ui.name("Inherit a template"); if one_name(ui, "add", &mut add, &rest, if rest.is_empty() { "No other template" } else { "Inherit a template..." }) && !add.is_empty() { v.push(add.clone()); c = true; } });
        });
        if p.inherits.as_ref().is_some_and(Vec::is_empty) { p.inherits = None; }
        c |= ui.checkbox3("Locked", &mut p.lock);
        ui.row(|ui| {
            ui.caption(match p.lock { None => "As what it inherits", Some(true) => "It stays when the focus moves to another window", Some(false) => "It may leave when the focus moves" });
            if p.lock.is_some() && ui.button("Inherit").ghost().clicked() { p.lock = None; c = true; }
        });
        let mut tick = p.on_tick.take().unwrap_or_default();
        c |= actions::list(ui, &mut self.form, "tick", "At every tick", &mut tick, 16, false);
        p.on_tick = Some(tick).filter(|t| !t.is_empty());
        // it may have gone elsewhere meanwhile
        if c { if let Some(to) = model::page_mut(&mut self.conf, &serial, place) { *to = p; } }
    }

    /// When a page comes by itself: one of the groups, all of a group's lines.
    fn when(&mut self, ui: &mut Ui, w: &mut Option<When>) -> bool {
        let mut g = self.form.when.take().unwrap_or_else(|| groups_of(w));
        let (mut c, mut gone, mut more) = (false, None, None);
        let (added, ()) = adding(ui, "It comes by itself", Some("Add a condition"), |ui| {
            if g.is_empty() { ui.caption("Never"); }
            let n = g.len();
            for (i, rows) in g.iter_mut().enumerate() {
                ui.scope(&format!("or {i}"), |ui| { ui.boxed(Layout::column().gap(6.0).pad(8.0).skin("card").key("item"), |ui| {
                    ui.caption(match (n, rows.len()) { (_, 1) => "When".to_string(), _ => "When all of".to_string() });
                    for (j, (k, v)) in rows.iter_mut().enumerate() {
                        ui.scope(&format!("and {j}"), |ui| ui.row(|ui| {
                            ui.boxed(Layout::column().width(100.0), |ui| c |= self.key_field(ui, k));
                            ui.boxed(Layout::column(), |ui| c |= self.value_field(ui, k, v));
                            if ui.icon_button("x", "Remove").clicked() { gone = Some((i, j)); }
                        }));
                    }
                    if ui.button("And...").icon("plus").ghost().clicked() { more = Some(i); }
                }); self.form.seen(ui, &format!("or {i}")); });
                if i + 1 < n { ui.caption("or"); }
            }
        });
        if !g.is_empty() { ui.caption("window looks in the class and the title of the focused one. Any other name is a variable. Several values, with commas: any of them."); }
        if added { self.form.show = Some(format!("or {}", g.len())); g.push(vec![("window".into(), String::new())]); }
        if let Some(i) = more { self.form.show = Some(format!("or {i}")); g[i].push((String::new(), String::new())); }
        if let Some((i, j)) = gone { g[i].remove(j); if g[i].is_empty() { g.remove(i); } c = true; }
        if c { *w = when_of(&g); }
        self.form.when = Some(g);
        c
    }
    fn key_field(&mut self, ui: &mut Ui, k: &mut String) -> bool {
        let mut c = self.form.text(ui, "key", k, "window");
        let low = k.to_lowercase();
        let offers: Vec<&str> = KEYS.into_iter().filter(|o| o.contains(&low) && *o != low).collect();
        let mut open = c && !offers.is_empty() || self.menu.as_deref() == Some(&ui_key("key", k)) && !offers.is_empty();
        let mut take = None;
        ui.popover("key", &mut open, |ui| for o in &offers { if ui.pressable(o, false, |ui| ui.label(o)) { take = Some(o.to_string()); } });
        if let Some(t) = take { *k = t; c = true; self.menu = None; } else if open { self.menu = Some(ui_key("key", k)); } else if self.menu.as_deref().is_some_and(|m| m.starts_with("offer key")) { self.menu = None; }
        c
    }
    /// The value, with a list of the open windows for what is about windows.
    fn value_field(&mut self, ui: &mut Ui, k: &str, v: &mut String) -> bool {
        let of_window = KEYS[..3].contains(&k.trim().to_lowercase().as_str());
        let mut c = false;
        ui.row(|ui| {
            c |= self.form.text(ui, "value", v, if of_window { "kitty, konsole" } else { "value" });
            if !of_window { return; }
            let mut open = self.menu.as_deref() == Some("windows") && ui.area("Open windows").0 > 0.0 && self.menu_at == Some(v.clone());
            let was = open;
            ui.icon_menu("chevron-down", "Open windows", &mut open, |ui| match &self.form.windows {
                None => ui.caption("Looking..."),
                Some(w) if w.is_empty() => ui.caption("No window is known"),
                Some(w) => ui.boxed(Layout::column().width(220.0).height((w.len() as f32 * 34.0).min(260.0)).gap(0.0), |ui| ui.scroll("windows", |ui| for n in w {
                    if ui.item(n).clicked() { let s = v.trim().trim_end_matches(','); *v = if s.is_empty() { n.clone() } else { format!("{s}, {n}") }; c = true; }
                })),
            });
            if open && !was && self.form.windows.is_none() {
                std::thread::spawn(|| { let w = crate::window_classes::list_window_classes().unwrap_or_default(); super::post(|a| a.form.windows = Some(w)); });
            }
            if open { self.menu = Some("windows".into()); self.menu_at = Some(v.clone()); } else if was { self.menu = None; }
        });
        c
    }

    pub(super) fn service_editor(&mut self, ui: &mut Ui, name: &str) {
        let now = self.server.as_ref().and_then(|s| s.services.get(name).cloned());
        let Some(s) = self.conf.services.as_mut().and_then(|s| s.get_mut(name)) else { return };
        let form = &mut self.form;
        ui.heading(name);
        ui.caption("A command that runs again and again. Buttons show what it says with:");
        ui.boxed(Layout::row(), |ui| { let t = format!("${{service:{name}}}"); ui.text(&t, ialos::raw::ial_text_opts { style: ialos::raw::IAL_TEXT_MONO as u8, ..Default::default() }); if ui.icon_button("copy", "Copy").clicked() { ui.copy(&t); } });
        part(ui, "Command", "", |ui| form.lines(ui, "exec", &mut s.exec, "For the shell", 4));
        part(ui, "Every, seconds", "", |ui| { let mut v = Some(s.interval); if form.number(ui, "every", &mut v, "1", 0.1, 86400.0) { s.interval = v.unwrap_or(1.0); } });
        part(ui, "At most, seconds", "One that takes longer is stopped. Empty: as long as it takes.", |ui| form.number(ui, "most", &mut s.timeout, "No limit", 0.1, 86400.0));
        if let Some(v) = now { part(ui, "Now, on the decks", "", |ui| ui.label(&v)); }
    }

    pub(super) fn macro_editor(&mut self, ui: &mut Ui, name: &str) {
        let Some(m) = self.conf.macros.as_ref().and_then(|m| m.get(name)).cloned() else { return };
        let mut m = m;
        let params: Vec<String> = m.params.iter().flat_map(|p| p.keys()).cloned().collect();
        ui.heading(name);
        ui.caption("Actions that several buttons run. A parameter goes anywhere in them as ${name}.");
        let values = std::cell::RefCell::new(m.params.clone().unwrap_or_default());
        let owner = name.to_string();
        let did = self.names(ui, "parameters", "Parameters", &params, None, &|a, n, old| model::check_name(a.conf.macros.as_ref().and_then(|m| m.get(&owner)).and_then(|m| m.params.as_ref()).unwrap_or(&Default::default()), n, old), &mut |a, ui, p| {
            let mut v = values.borrow().get(p).cloned().unwrap_or_default();
            if a.form.text(ui, "first", &mut v, "Its value, when the call has none") { values.borrow_mut().insert(p.into(), v); }
        });
        let mut v = values.into_inner();
        let mut c = m.params.clone().unwrap_or_default() != v;
        match did {
            Some(Did::Add(n)) => { v.insert(n, String::new()); c = true; }
            Some(Did::Rename(o, n)) => { model::rename(&mut v, &o, &n); rename_parameter(&mut m.actions, &o, &n); c = true; }
            Some(Did::Copy(n)) => { super::lists::copy(&mut v, &n); c = true; }
            Some(Did::Delete(n)) => { v.shift_remove(&n); c = true; }
            Some(Did::Move(a, b)) => { model::reorder(&mut v, a, b); c = true; }
            Some(Did::Choose(_)) | None => {}
        }
        m.params = Some(v).filter(|v| !v.is_empty());
        ui.separator();
        match serde_yaml_ng::from_value::<Vec<Action>>(m.actions.clone()) {
            Ok(mut a) if self.form.yaml.is_none() => {
                if actions::list(ui, &mut self.form, "macro", "Actions", &mut a, 0, false) {
                    match serde_yaml_ng::to_value(&a) { Ok(v) => { m.actions = v; c = true; } Err(e) => self.fail(e.to_string()) }
                }
            }
            r => {
                // a parameter in the place of a number: only as text
                let mut t = self.form.yaml.take().unwrap_or_else(|| serde_yaml_ng::to_string(&m.actions).unwrap_or_default());
                part(ui, "Actions, as text", "A parameter is where a number would be, so they are written as in the configuration's file.", |ui| {
                    if self.form.lines(ui, "yaml", &mut t, "", 14) { if let Ok(v @ serde_yaml_ng::Value::Sequence(_)) = serde_yaml_ng::from_str(&t) { m.actions = v; c = true; } }
                });
                match serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&t) { Ok(serde_yaml_ng::Value::Sequence(_)) => {} Ok(_) => ui.caption("Not a list of actions: not taken"), Err(e) => ui.caption(format!("Not taken: {e}")) }
                if r.is_ok() && ui.button("As a list again").clicked() {} else { self.form.yaml = Some(t); }
            }
        }
        if c { if let Some(to) = self.conf.macros.as_mut().and_then(|x| x.get_mut(name)) { *to = m; } }
    }

    pub(super) fn device_settings(&mut self, ui: &mut Ui) {
        let own = self.device.as_ref().is_some_and(|d| self.conf.page_groups.contains_key(d));
        match self.info().cloned() {
            None => { ui.title("Any deck"); ui.caption("No deck is connected. What is here is for any that has no pages of its own."); }
            Some(d) => {
                ui.title(&d.model);
                ui.caption(format!("{}\n{} buttons{}\nFirmware {}\nSerial {}", d.manufacturer, d.button_layout.total, if d.encoders > 0 { format!(", {} knobs", d.encoders) } else { String::new() }, d.firmware_version, d.serial));
                if own {
                    if ui.button("Use the pages for any deck").clicked() {
                        self.ask("Delete this deck's own pages?", "It uses the ones for any deck from then on.", "Delete", |a| { let s = a.serial(); a.conf.page_groups.shift_remove(&s); a.home(); });
                    }
                } else if ui.tip("A copy of the pages for any deck, to be changed apart").button("Pages of its own").clicked() {
                    let g = self.group().cloned().unwrap_or_else(crate::Pages::with_main_page);
                    self.conf.page_groups.insert(d.serial.clone(), g);
                }
            }
        }
        ui.separator();
        let colors = &mut self.form;
        let g = { let g = model::group(&self.conf, &self.device.clone().unwrap_or_default()); self.conf.page_groups.entry(g).or_insert_with(crate::Pages::with_main_page) };
        let names: Vec<String> = g.pages.keys().cloned().collect();
        part(ui, "Main page", "The one it starts with.", |ui| { let mut m = g.main_page.clone().unwrap_or_default(); ui.name("Main page"); if one_name(ui, "main", &mut m, &names, "The first one") { g.main_page = Some(m).filter(|m| !m.is_empty()); } });
        use FocusChangeRestorePolicy::*;
        part(ui, "When no page is for the focused window", "", |ui| { ui.name("Restore"); one_of(ui, "restore", &mut g.restore_mode, &[(Keep, "Stay where it is"), (Last, "Go back to the last page"), (Main, "Go to the main page")]) });
        let kind = match g.press_effect { PressEffectConfig::Shift { .. } => 0, PressEffectConfig::Shrink { .. } => 1, PressEffectConfig::Emboss { .. } => 2 };
        let (mut k, mut line) = (kind, g.press_effect.border_color().map(str::to_string));
        let (PressEffectConfig::Shift { pixels, .. } | PressEffectConfig::Shrink { pixels, .. } | PressEffectConfig::Emboss { pixels, .. }) = g.press_effect;
        let mut px = pixels as f32;
        let mut c = part(ui, "A pressed button", "On the decks that say when a button goes down.", |ui| { ui.name("Effect"); one_of(ui, "effect", &mut k, &[(0, "Moves"), (1, "Shrinks"), (2, "Sinks in")]) });
        if c { px = [4.0, 4.0, 2.0][k]; }
        c |= part(ui, &format!("By {px} pixels"), "", |ui| ui.name("Pixels").slider("pixels", &mut px, 1.0..=10.0, 1.0));
        c |= part(ui, "Its edge", "", |ui| colors.color(ui, "edge", "Pick the edge's colour", &mut line, "By itself"));
        if c {
            let (pixels, border_color) = (px as u32, line);
            g.press_effect = match k { 0 => PressEffectConfig::Shift { pixels, border_color }, 1 => PressEffectConfig::Shrink { pixels, border_color }, _ => PressEffectConfig::Emboss { pixels, border_color } };
        }
    }

    pub(super) fn global_settings(&mut self, ui: &mut Ui) {
        ui.title("Global");
        if !std::mem::replace(&mut self.global.asked, true) { self.system(|| Ok(())); }
        let mut look = self.look_as as usize;
        if part(ui, "Appearance", "Of this window. It needs no Apply.", |ui| ui.name("Appearance").segmented("look", &["System", "Light", "Dark"], &mut look)) {
            self.look_as = Look::NAMES[look].0;
            if let Err(e) = self.look_as.write() { self.fail(e); }
        }
        let mut b = self.conf.brightness as f32;
        if part(ui, &format!("Brightness {b}%"), "Of every deck.", |ui| ui.name("Brightness").slider("brightness", &mut b, 0.0..=100.0, 1.0)) { self.conf.brightness = b as u8; }
        let form = &mut self.form;
        part(ui, "A tick every, seconds", "From 1 to 60.", |ui| { let mut v = Some(self.conf.tick_time); if form.number(ui, "tick", &mut v, "2", 1.0, 60.0) { self.conf.tick_time = v.unwrap_or(2.0); } });
        part(ui, "Picture behind the buttons", "On the decks that can show one.", |ui| {
            form.maybe(ui, "behind", &mut self.conf.background_image, "None");
            ui.row(|ui| {
                if ui.button("Browse...").clicked() { ui.choose_files(Files::open().filter("Pictures", "png;jpg;jpeg"), |a: &mut App, f| if let Some(p) = f.first() { a.conf.background_image = Some(p.to_string_lossy().into_owned()); }); }
                if self.conf.background_image.is_some() && ui.button("None").clicked() { self.conf.background_image = None; }
            });
        });
        ui.separator();
        if let Some(mut now) = self.global.system {
            if ui.switch("Start at login", &mut now.at_login) { self.global.system = Some(now); self.system(move || crate::server::run(&["--daemon", if now.at_login { "install" } else { "uninstall" }])); }
        }
        #[cfg(target_os = "linux")]
        {
            if let Some((mut now, mut on)) = self.global.system.and_then(|s| Some((s, s.kitty?))) {
                if ui.switch("Know what runs in kitty", &mut on) { now.kitty = Some(on); self.global.system = Some(now); self.system(move || crate::server::run(&["--integration", "kitty", if on { "install" } else { "uninstall" }])); }
                ui.caption("In the kitty windows opened from then on.");
            }
            ui.switch("Know what runs in Konsole", &mut self.conf.konsole_context);
        }
        ui.separator();
        part(ui, "Backup", "The configuration, the icons and the devices, in one ZIP file.", |ui| ui.row(|ui| {
            if ui.button("Save...").key("save backup").clicked() {
                ui.choose_files(Files::save().filter("ZIP archive", "zip").at("keydeck-backup.zip"), |a: &mut App, f| if let Some(p) = f.into_iter().next() { a.export(p); });
            }
            if ui.button("Restore...").key("restore backup").clicked() {
                ui.choose_files(Files::open().filter("ZIP archive", "zip"), |a: &mut App, f| if let Some(p) = f.into_iter().next() { a.import(p); });
            }
        }));
        ui.separator();
        self.colours(ui);
        ui.separator();
        ui.title("Icons");
        if ui.button("Clean up...").icon("trash").clicked() {
            if self.changed() { self.ask("Apply first?", "What is not used is found from the configuration, so it is applied before.", "Apply", |a| if a.apply() { a.look_for_unused(); }); } else { self.look_for_unused(); }
        }
        let v = self.conf.protected_icons.get_or_insert_default();
        let form = &mut self.form;
        let mut gone = None;
        let (added, ()) = adding(ui, "Never cleaned up", Some("Add a pattern"), |ui| for (i, p) in v.iter_mut().enumerate() {
            ui.scope(&format!("keep {i}"), |ui| { ui.boxed(Layout::row().key("item"), |ui| { form.text(ui, "pattern", p, "weather-*.png"); if ui.icon_button("x", "Remove").clicked() { gone = Some(i); } }); form.seen(ui, &format!("keep {i}")); });
        });
        if added { form.show = Some(format!("keep {}", v.len())); v.push(String::new()); }
        if let Some(i) = gone { v.remove(i); }
        if v.is_empty() { self.conf.protected_icons = None; }
    }

    fn colours(&mut self, ui: &mut Ui) {
        let names: Vec<String> = self.conf.colors.iter().flat_map(|c| c.keys()).cloned().collect();
        let did = self.names(ui, "colours", "Colours", &names, None, &|a, n, old| model::check_name(a.conf.colors.as_ref().unwrap_or(&Default::default()), n, old), &mut |a, ui, n| {
            let mut c = a.conf.colors.as_ref().and_then(|c| c.get(n)).cloned();
            if a.form.color(ui, "value", "Pick the colour", &mut c, "0xRRGGBB") { if let Some(m) = &mut a.conf.colors { m.insert(n.into(), c.unwrap_or_default()); } }
        });
        let c = self.conf.colors.get_or_insert_default();
        match did {
            Some(Did::Add(n)) => { c.insert(n, "0x888888".into()); }
            Some(Did::Rename(o, n)) => model::rename_color(&mut self.conf, &o, &n),
            Some(Did::Copy(n)) => { super::lists::copy(c, &n); }
            Some(Did::Move(a, b)) => model::reorder(c, a, b),
            Some(Did::Delete(n)) => self.ask(format!("Delete the colour \"{n}\"?"), "What uses it loses its colour.", "Delete", move |a| { if let Some(c) = &mut a.conf.colors { c.shift_remove(&n); } }),
            Some(Did::Choose(_)) | None => {}
        }
        if self.conf.colors.as_ref().is_some_and(|c| c.is_empty()) { self.conf.colors = None; }
    }

    /// Something that the system does, on a thread, one after the other in the order that they were asked. The window shows meanwhile
    /// what was asked for; how things are is asked again at the end, and is another only when it did not work.
    pub(super) fn system(&mut self, f: impl FnOnce() -> Result<(), String> + Send + 'static) {
        self.global.waiting += 1;
        let jobs = self.global.jobs.get_or_insert_with(|| {
            let (jobs, asked) = std::sync::mpsc::channel::<Job>();
            std::thread::spawn(move || for job in asked {
                let r = job();
                let now = System::now();
                super::post(move |a| { a.global.came(now); if let Err(e) = r { a.fail(e); } });
            });
            jobs
        });
        let _ = jobs.send(Box::new(f));
    }

    fn look_for_unused(&mut self) { self.global.cleanup = Some((crate::icons::usage(&crate::get_icon_dir_path(), &self.conf), 0)); }
    pub(super) fn cleaning(&mut self, ui: &mut Ui) {
        let Some((u, mut at)) = self.global.cleanup.take() else { return };
        let (mut open, mut delete) = (true, false);
        ui.dialog("Clean up the icons", &mut open, |ui| ui.boxed(Layout::column().width(520.0).gap(10.0), |ui| {
            ui.tabs("which", &[&format!("Unused ({})", u.unused.len()), &format!("In use ({})", u.in_use.len()), &format!("Never cleaned up ({})", u.protected.len())], &mut at);
            let v = [&u.unused, &u.in_use, &u.protected][at];
            ui.boxed(Layout::column().height(300.0), |ui| {
                if v.is_empty() { ui.caption("None"); }
                let v: Vec<(usize, &String)> = v.iter().enumerate().collect();
                ui.list("names", &v).row_height(44.0).show(|n| n.0 as u64, |ui, (_, n)| { if let Some(i) = self.pics.file(&crate::get_icon_dir_path().join(n)) { ui.picture(i, 32.0, 32.0); } ui.label(n); });
            });
            ui.row(|ui| { ui.caption("Those that a program shows by a value it computes are not seen as used."); ui.spacer(); delete = ui.button(&format!("Delete {}", u.unused.len())).key("delete").danger().enabled(!u.unused.is_empty()).clicked(); });
        }));
        if delete {
            let n = u.unused.clone();
            self.ask(format!("Delete {} icons?", n.len()), "Their files are deleted for good.", "Delete", move |a| {
                let (gone, kept) = crate::icons::delete_unused(&crate::get_icon_dir_path(), &a.conf, &n);
                a.icons.read();
                a.tell(format!("{gone} icons deleted"));
                if !kept.is_empty() { a.fail(format!("Not deleted: {}", kept.join(", "))); }
            });
        } else if open { self.global.cleanup = Some((u, at)); }
    }
}

fn ui_key(what: &str, k: &str) -> String { format!("offer {what} {k}") }

fn rename_parameter(v: &mut serde_yaml_ng::Value, old: &str, new: &str) {
    use serde_yaml_ng::Value::*;
    match v {
        String(s) => *s = s.replace(&format!("${{{old}}}"), &format!("${{{new}}}")),
        Sequence(s) => s.iter_mut().for_each(|x| rename_parameter(x, old, new)),
        Mapping(m) => m.iter_mut().for_each(|(_, x)| rename_parameter(x, old, new)),
        _ => {}
    }
}

/// The first times that the window opens and the server does not run, whether it should.
pub(super) fn first_starts() {
    std::thread::spawn(|| {
        let count = crate::get_config_dir().join(".service_prompt_count");
        let n: u32 = std::fs::read_to_string(&count).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
        if n >= 3 { return; }
        let (running, at_login) = crate::server::status();
        if running || at_login { let _ = std::fs::write(count, "999"); return; }
        let _ = std::fs::write(count, (n + 1).to_string());
        super::post(|a| a.ask("Start KeyDeck's service?", "It is what draws on the decks and does what their buttons say. It then starts at every login too; Global, at the left, changes that.", "Start",
            |a| a.system(crate::server::start)));
    });
}

type Job = Box<dyn FnOnce() -> Result<(), String> + Send>;
/// Whether it starts at login, and has kitty's watcher (`None`: not on this system): files and other programs, so asked on a thread.
#[derive(Clone, Copy, Debug, PartialEq)]
struct System { at_login: bool, kitty: Option<bool> }
impl System {
    fn now() -> System {
        #[cfg(target_os = "linux")]
        let kitty = Some(crate::integrations::kitty::is_installed());
        #[cfg(not(target_os = "linux"))]
        let kitty = None;
        System { at_login: crate::server::status().1, kitty }
    }
}
impl Global {
    /// How things were after something was done; while more is asked for, what the window shows stands.
    fn came(&mut self, now: System) {
        self.waiting = self.waiting.saturating_sub(1);
        if self.waiting == 0 { self.system = Some(now); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_switch_stays_where_it_was_put() {
        let (off, on) = (System { at_login: false, kitty: Some(true) }, System { at_login: true, kitty: Some(true) });
        // switched off and on again before the first was done: its answer does not move the switch
        let mut g = Global { system: Some(on), waiting: 2, ..Default::default() };
        g.came(off);
        assert_eq!(g.system, Some(on));
        g.came(on);
        assert_eq!((g.system, g.waiting), (Some(on), 0));
        // it did not work: back to how things are
        let mut g = Global { system: Some(off), waiting: 1, ..Default::default() };
        g.came(on);
        assert_eq!(g.system, Some(on));
    }
    #[test]
    fn conditions_there_and_back() {
        let w: When = serde_yaml_ng::from_str("[{window: [a, b], mode: x}, {class: c}]").unwrap();
        let mut g = groups_of(&Some(w.clone()));
        assert_eq!(g[0], [("window".to_string(), "a, b".to_string()), ("mode".into(), "x".into())]);
        assert_eq!(serde_yaml_ng::to_string(&when_of(&g).unwrap()).unwrap(), serde_yaml_ng::to_string(&w).unwrap());
        g.push(vec![("".into(), "x".into()), ("title".into(), " , ".into())]);
        assert_eq!(when_of(&g).unwrap().groups.len(), 2, "what is still empty is not written");
        assert!(when_of(&[]).is_none());
    }
}
