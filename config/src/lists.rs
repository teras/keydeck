// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2025-2026 Panayotis Katsaloulis

//! The panel at the left: pages, templates, services, macros, definitions, and the settings of the deck and of all.

use super::model::{self, Place};
use super::{App, Editing, Naming, Tab};
use crate::{Macro, Page, ServiceConfig};
use ialos::{Layout, Ui};
use serde_yaml_ng::Value;

/// What the user did in a list of names.
pub(super) enum Did { Choose(String), Add(String), Rename(String, String), Copy(String), Delete(String), Move(usize, usize) }

type Check<'a> = &'a dyn Fn(&App, &str, Option<&str>) -> Result<String, String>;

impl App {
    /// A list of names that are added, chosen, renamed, copied, deleted and dragged. `more`: what else a row shows.
    pub(super) fn names(&mut self, ui: &mut Ui, list: &'static str, title: &str, names: &[String], chosen: Option<&str>, check: Check, more: &mut dyn FnMut(&mut App, &mut Ui, &str)) -> Option<Did> {
        let mut did = None;
        ui.row(|ui| {
            ui.title(title);
            ui.spacer();
            if ui.icon_button("plus", "Add").clicked() { self.naming = Some(Naming { list, old: None, text: String::new(), fresh: true, wrong: None }); }
        });
        if self.naming.as_ref().is_some_and(|n| n.list == list && n.old.is_none()) { if let Some(n) = self.naming_field(ui, check) { did = Some(Did::Add(n)); } }
        if names.is_empty() && self.naming.is_none() { ui.caption("Nothing yet"); }
        let moved = ui.reorder(list, names, |ui, i| {
            let name = &names[i];
            if self.naming.as_ref().is_some_and(|n| n.list == list && n.old.as_ref() == Some(name)) {
                if let Some(n) = self.naming_field(ui, check) { did = Some(Did::Rename(name.clone(), n)); }
                return;
            }
            let menu = format!("{list} {name}");
            ui.boxed(Layout::row().gap(2.0).key("row"), |ui| {
                if ui.name(name).pressable("name", chosen == Some(name), |ui| ui.text(name, ialos::TextOptions { max_lines: 1, ..Default::default() })) { did.get_or_insert(Did::Choose(name.clone())); }
                let (mut open, mut renamed) = (self.menu.as_ref() == Some(&menu), false);
                ui.icon_menu("ellipsis", "More", &mut open, |ui| {
                    if ui.item("Rename").icon("pencil").clicked() { self.naming = Some(Naming { list, old: Some(name.clone()), text: name.clone(), fresh: true, wrong: None }); renamed = true; }
                    if ui.item("Duplicate").icon("copy").clicked() { did = Some(Did::Copy(name.clone())); }
                    if ui.item("Delete").icon("trash").danger().clicked() { did = Some(Did::Delete(name.clone())); }
                });
                self.set_menu(&menu, open && !renamed); // the field takes its place, and it would be open again after it
            });
            more(self, ui, name);
        });
        if let Some((from, to)) = moved { did = Some(Did::Move(from, to)); }
        did
    }

    /// The field where a name is written: Enter takes it, Escape gives it up, and so does leaving it as it was. A new name of what
    /// is there already is taken too when the user goes elsewhere.
    fn naming_field(&mut self, ui: &mut Ui, check: Check) -> Option<String> {
        let mut n = self.naming.take()?;
        if ui.key("Escape", ialos::Mod::NONE) { return None; }
        if std::mem::take(&mut n.fresh) { ui.select_text("naming", 0..n.text.len()); }
        let (mut take, mut gone) = (false, false);
        ui.row(|ui| {
            let r = ui.name("Name").input("naming", &mut n.text).placeholder("Name").invalid(n.wrong.is_some()).show();
            self.form.note(r.focused);
            if r.changed { n.wrong = None; }
            take = ui.icon_button("check", "Take").clicked() || r.submitted || r.left && n.old.is_some();
            gone = r.left;
        });
        if let Some(w) = &n.wrong { ui.caption(w); }
        if take {
            if n.old.as_deref() == Some(n.text.trim()) || gone && n.text.trim().is_empty() { return None; }
            match check(self, &n.text, n.old.as_deref()) { Ok(name) => return Some(name), Err(e) => n.wrong = Some(e) }
        }
        self.naming = Some(n);
        None
    }

    pub(super) fn list(&mut self, ui: &mut Ui, tab: Tab) {
        match tab {
            Tab::Pages => self.pages(ui),
            Tab::Templates => self.templates(ui),
            Tab::Services => self.services(ui),
            Tab::Macros => self.macros(ui),
            Tab::Buttons => self.definitions(ui),
            Tab::Device => self.device_settings(ui),
            Tab::Global => self.global_settings(ui),
        }
    }

    fn pages(&mut self, ui: &mut Ui) {
        let g = model::group(&self.conf, &self.serial());
        let names: Vec<String> = self.group().map(|g| g.pages.keys().cloned().collect()).unwrap_or_default();
        let chosen = if let Place::Page(p) = &self.place { Some(p.clone()) } else { None };
        let main = self.group().and_then(|g| g.main_page.clone());
        let check: Check = &|a, n, old| model::check_page_name(a.group().ok_or("There are no pages")?, n, old);
        let did = self.names(ui, "pages", "Pages", &names, chosen.as_deref(), check, &mut |_, ui, n| if main.as_deref() == Some(n) { ui.caption("   the main page"); });
        if g == "default" && self.device.is_some() { ui.caption("These pages are for any deck that has none of its own."); }
        match did {
            None => {}
            Some(Did::Choose(n)) => self.go(Place::Page(n)),
            Some(Did::Add(n)) => { self.group_mut().pages.insert(n.clone(), Page::empty()); self.go(Place::Page(n)); }
            Some(Did::Rename(o, n)) => { model::rename_page(&mut self.conf, &g, &o, &n); if chosen.as_deref() == Some(&o) { self.place = Place::Page(n); } }
            Some(Did::Copy(n)) => {
                let pages = &mut self.group_mut().pages;
                let (new, i, p) = (model::copy_name(pages, &n), pages.get_index_of(&n).unwrap_or(0), pages[&n].clone());
                pages.shift_insert(i + 1, new.clone(), p);
                self.go(Place::Page(new));
            }
            Some(Did::Move(a, b)) => model::reorder(&mut self.group_mut().pages, a, b),
            Some(Did::Delete(_)) if names.len() == 1 => self.tell("The last page stays: there must be one"),
            Some(Did::Delete(n)) => self.ask(format!("Delete the page \"{n}\"?"), "", "Delete", move |a| {
                let g = a.group_mut();
                g.pages.shift_remove(&n);
                if g.main_page.as_ref() == Some(&n) { g.main_page = None; }
                a.settle();
            }),
        }
    }

    fn templates(&mut self, ui: &mut Ui) {
        let names: Vec<String> = self.conf.templates.iter().flat_map(|t| t.keys()).cloned().collect();
        let chosen = if let Place::Template(p) = &self.place { Some(p.clone()) } else { None };
        let check: Check = &|a, n, old| model::check_name(a.conf.templates.as_ref().unwrap_or(&Default::default()), n, old);
        match self.names(ui, "templates", "Templates", &names, chosen.as_deref(), check, &mut |_, _, _| {}) {
            None => {}
            Some(Did::Choose(n)) => self.go(Place::Template(n)),
            Some(Did::Add(n)) => { self.conf.templates.get_or_insert_default().insert(n.clone(), Page::empty()); self.go(Place::Template(n)); }
            Some(Did::Rename(o, n)) => { model::rename_template(&mut self.conf, &o, &n); if chosen.as_deref() == Some(&o) { self.place = Place::Template(n); } }
            Some(Did::Copy(n)) => { let new = copy(self.conf.templates.get_or_insert_default(), &n); self.go(Place::Template(new)); }
            Some(Did::Move(a, b)) => model::reorder(self.conf.templates.get_or_insert_default(), a, b),
            Some(Did::Delete(n)) => {
                let by = model::inheritors(&self.conf, &n);
                if !by.is_empty() { self.fail(format!("The template \"{n}\" is inherited by {}. Take it out of there first.", by.join(", "))); return; }
                self.ask(format!("Delete the template \"{n}\"?"), "", "Delete", move |a| { if let Some(t) = &mut a.conf.templates { t.shift_remove(&n); } a.settle(); });
            }
        }
    }

    fn definitions(&mut self, ui: &mut Ui) {
        let names: Vec<String> = self.conf.buttons.iter().flat_map(|t| t.keys()).cloned().collect();
        let chosen = if let Place::Definition(p) = &self.place { Some(p.clone()) } else { None };
        let check: Check = &|a, n, old| model::check_name(a.conf.buttons.as_ref().unwrap_or(&Default::default()), n, old);
        match self.names(ui, "definitions", "Button definitions", &names, chosen.as_deref(), check, &mut |_, _, _| {}) {
            None => {}
            Some(Did::Choose(n)) => self.go(Place::Definition(n)),
            Some(Did::Add(n)) => { self.conf.buttons.get_or_insert_default().insert(n.clone(), model::empty_button()); self.go(Place::Definition(n)); }
            Some(Did::Rename(o, n)) => { model::rename_definition(&mut self.conf, &o, &n); if chosen.as_deref() == Some(&o) { self.place = Place::Definition(n); } }
            Some(Did::Copy(n)) => { let new = copy(self.conf.buttons.get_or_insert_default(), &n); self.go(Place::Definition(new)); }
            Some(Did::Move(a, b)) => model::reorder(self.conf.buttons.get_or_insert_default(), a, b),
            Some(Did::Delete(n)) => self.ask(format!("Delete the definition \"{n}\"?"), "The buttons that refer to it become empty.", "Delete", move |a| {
                if let Some(t) = &mut a.conf.buttons { t.shift_remove(&n); }
                a.settle();
            }),
        }
    }

    fn services(&mut self, ui: &mut Ui) {
        let names: Vec<String> = self.conf.services.iter().flat_map(|t| t.keys()).cloned().collect();
        let chosen = if let Editing::Service(p) = &self.editing { Some(p.clone()) } else { None };
        let check: Check = &|a, n, old| {
            let n = model::check_name(a.conf.services.as_ref().unwrap_or(&Default::default()), n, old)?;
            if n.contains(['{', '}']) { Err("Not with braces: it goes in ${service:...}".into()) } else { Ok(n) }
        };
        let values = self.server.clone();
        let did = self.names(ui, "services", "Services", &names, chosen.as_deref(), check, &mut |_, ui, n| if let Some(v) = values.as_ref().and_then(|v| v.services.get(n)) { ui.caption(format!("   now: {}", v.chars().take(40).collect::<String>())); });
        match did {
            None => {}
            Some(Did::Choose(n)) => self.edit(Editing::Service(n)),
            Some(Did::Add(n)) => { self.conf.services.get_or_insert_default().insert(n.clone(), ServiceConfig { exec: String::new(), interval: 1.0, timeout: None }); self.edit(Editing::Service(n)); }
            Some(Did::Rename(o, n)) => { model::rename_service(&mut self.conf, &o, &n); if chosen.as_deref() == Some(&o) { self.editing = Editing::Service(n); } }
            Some(Did::Copy(n)) => { let new = copy(self.conf.services.get_or_insert_default(), &n); self.edit(Editing::Service(new)); }
            Some(Did::Move(a, b)) => model::reorder(self.conf.services.get_or_insert_default(), a, b),
            Some(Did::Delete(n)) => self.ask(format!("Delete the service \"{n}\"?"), "", "Delete", move |a| { if let Some(t) = &mut a.conf.services { t.shift_remove(&n); } a.settle(); }),
        }
    }

    fn macros(&mut self, ui: &mut Ui) {
        let names: Vec<String> = self.conf.macros.iter().flat_map(|t| t.keys()).cloned().collect();
        let chosen = if let Editing::Macro(p) = &self.editing { Some(p.clone()) } else { None };
        let check: Check = &|a, n, old| model::check_name(a.conf.macros.as_ref().unwrap_or(&Default::default()), n, old);
        match self.names(ui, "macros", "Macros", &names, chosen.as_deref(), check, &mut |_, _, _| {}) {
            None => {}
            Some(Did::Choose(n)) => self.edit(Editing::Macro(n)),
            Some(Did::Add(n)) => { self.conf.macros.get_or_insert_default().insert(n.clone(), Macro { params: None, actions: Value::Sequence(vec![]) }); self.edit(Editing::Macro(n)); }
            Some(Did::Rename(o, n)) => { model::rename_macro(&mut self.conf, &o, &n); if chosen.as_deref() == Some(&o) { self.editing = Editing::Macro(n); } }
            Some(Did::Copy(n)) => { let new = copy(self.conf.macros.get_or_insert_default(), &n); self.edit(Editing::Macro(new)); }
            Some(Did::Move(a, b)) => model::reorder(self.conf.macros.get_or_insert_default(), a, b),
            Some(Did::Delete(n)) => self.ask(format!("Delete the macro \"{n}\"?"), "The actions that call it fail.", "Delete", move |a| { if let Some(t) = &mut a.conf.macros { t.shift_remove(&n); } a.settle(); }),
        }
    }
}

/// A copy after it, under a name of its own.
pub(super) fn copy<V: Clone>(m: &mut indexmap::IndexMap<String, V>, name: &str) -> String {
    let new = model::copy_name(m, name);
    if let Some((i, _, v)) = m.get_full(name) { let v = v.clone(); m.shift_insert(i + 1, new.clone(), v); }
    new
}
