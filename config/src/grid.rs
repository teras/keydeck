// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2025-2026 Panayotis Katsaloulis

//! The deck in the middle: its buttons as they will look, pressed to edit them or to walk, dragged to copy them.

use super::model::{self, Leads, Place, Source};
use super::{pictures::Wanted, App, Editing, Tab};
use crate::render::Visual;
use crate::{ButtonConfig, KeyDeckConf};
use ialos::{Dropped, Layout, Ui};
use std::collections::HashMap;

/// The time by a format, `None` when it is a wrong one.
pub(super) fn time_now(f: &str) -> Option<String> { let mut s = String::new(); std::fmt::Write::write_fmt(&mut s, format_args!("{}", chrono::Local::now().format(f))).ok().map(|()| s) }

/// The `${...}` as they are now, as far as it is known without starting anything; a clock for the rest.
fn value_now(what: &str, values: Option<&crate::context::Values>) -> String {
    let unknown = || "\u{23f1}".to_string();
    match what.split_once(':') {
        Some(("env", n)) => std::env::var(n).unwrap_or_else(|_| unknown()),
        Some(("time", f)) => {
            let Some(t) = time_now(f) else { return unknown() };
            super::CLOCKS.lock().unwrap_or_else(|e| e.into_inner()).push((f.into(), t.clone()));
            t
        }
        Some(("service", n)) => values.and_then(|v| v.services.get(n).cloned()).unwrap_or_else(unknown),
        Some(("var", n)) => values.and_then(|v| v.variables.get(n).cloned()).unwrap_or_default(),
        _ => unknown(),
    }
}
/// Every `${...}` of a text with its value.
fn values_in(t: &str, values: Option<&crate::context::Values>) -> HashMap<String, String> {
    t.split("${").skip(1).filter_map(|p| p.split_once('}')).map(|(k, _)| (k.to_string(), value_now(k, values))).collect()
}

impl App {
    /// How a button of the place looks, `None` while it is drawn or when it is empty.
    fn look_of(&mut self, conf: &KeyDeckConf, b: &crate::Button, n: u8) -> Option<ialos::Image> {
        let size = self.info().map_or((72, 72), |d| (d.button_image.width.max(16) as u32, d.button_image.height.max(16) as u32));
        let values = self.server.clone();
        let visual = Visual::new(b, &|t| values_in(t, values.as_deref()));
        if visual.is_empty() { return None; }
        let effect = self.group().map(|g| g.press_effect.clone());
        // a named colour may change while its name stays
        let named: Vec<_> = [&visual.background, &visual.outline, &visual.text_color].into_iter().flatten().map(|c| crate::render::color(c, &conf.colors)).collect();
        let key = format!("{}{size:?}{named:?}", visual.key(effect.as_ref()));
        self.pics.at(format!("{} {:?} {n}", self.serial(), self.place), &key, || Wanted::Button { visual: Box::new(visual), size, effect, colors: conf.colors.clone() })
    }

    pub(super) fn grid(&mut self, ui: &mut Ui) {
        let place = self.place.clone();
        let (rows, columns, total) = match (&place, self.info()) {
            (Place::Definition(_), _) => (1, 1, 1),
            (_, Some(d)) if d.button_layout.columns > 0 => (d.button_layout.rows as usize, d.button_layout.columns as usize, d.button_layout.total as usize),
            // without a deck, one of the usual size
            _ => (3, 5, 15),
        };
        let at = ui.area("grid");
        let side = ((at.0 - 60.0) / columns as f32 - 14.0).min((at.1 - 150.0) / rows as f32 - 14.0).clamp(44.0, 80.0); // about as large as on a deck
        ui.boxed(Layout::column().key("grid").fill().pad(20.0).gap(18.0).cross(ialos::Align::Center).align(ialos::Align::Center), |ui| {
            let (word, name, tab) = match &place { Place::Page(n) => ("Page", n, Tab::Pages), Place::Template(n) => ("Template", n, Tab::Templates), Place::Definition(n) => ("Button definition", n, Tab::Buttons) };
            if ui.name(name).button(name).key("title").ghost().icon(super::icon(super::TABS[tab as usize].1)).clicked() { self.tab = Some(tab); self.edit(Editing::Place); }
            ui.boxed(Layout::column().fit().gap(14.0), |ui| for r in 0..rows {
                ui.boxed(Layout::row().fit().gap(14.0), |ui| for c in 0..columns {
                    let n = r * columns + c + 1;
                    if n <= total { self.cell(ui, &place, n as u8, side); }
                });
            });
            ui.caption(if self.walk { format!("{word}: a button goes where it leads") } else { match place { Place::Definition(_) => word.into(), _ => format!("{word}: press a button to edit it, drag it to copy it") } });
        });
    }

    fn cell(&mut self, ui: &mut Ui, place: &Place, n: u8, side: f32) {
        // the configuration is taken out while its parts are lent
        let conf = std::mem::take(&mut self.conf);
        let f = model::find(&conf, &self.serial(), place, n);
        // a definition that is not there: its name
        let name = f.definition.as_ref().filter(|_| f.button.is_none()).map(|d| crate::Button { text: Some(crate::TextConfig::Simple(d.clone())), ..model::empty_button() });
        let img = f.button.as_ref().or(name.as_ref()).and_then(|b| self.look_of(&conf, b, n));
        let leads = if self.walk { f.button.as_ref().and_then(|b| model::leads(&conf, &self.serial(), b)) } else { None };
        self.conf = conf;
        let edge = match (&f.source, &f.definition) {
            _ if self.walk => leads.as_ref().map(|_| [34, 160, 90]),
            (Source::Nowhere, _) => None,
            (Source::Template(_), _) => Some([150, 110, 220]),
            (Source::Here, Some(_)) => Some([220, 140, 40]),
            (Source::Here, None) => Some([110, 125, 145]),
        };
        let key = n.to_string();
        let on = self.editing == Editing::Button(n);
        ui.tip(&match (&f.source, &f.definition) {
            (Source::Nowhere, _) => format!("Button {n}: empty"),
            (Source::Template(t), _) => format!("Button {n}: from the template {t}"),
            (Source::Here, Some(d)) => format!("Button {n}: the definition {d}{}", if f.button.is_none() { ", which is not there" } else { "" }),
            (Source::Here, None) => format!("Button {n}"),
        });
        if ui.image_button(&key, img, side, side, on, edge) {
            match (self.walk, leads) {
                (false, _) => self.edit(Editing::Button(n)),
                (true, Some(Leads::Home)) => self.home(),
                (true, Some(Leads::Page(p))) => if self.group().is_some_and(|g| g.pages.contains_key(&p)) { self.go(Place::Page(p)); } else { self.tell(format!("There is no page \"{p}\"")); },
                (true, None) => {}
            }
        }
        if self.walk || matches!(place, Place::Definition(_)) { return; }
        // one that comes from elsewhere is changed there, or made this page's own first
        if f.definition.is_none() && !matches!(f.source, Source::Template(_)) {
            if let Some(file) = ui.drop_files(&key).and_then(|f| f.into_iter().next()) { self.drop_icon(n, file); }
        }
        if f.source == Source::Here { ui.drag(&key, "button", n as u64); }
        if let Dropped::Done { arg, .. } = ui.drop_place(&key, "button") {
            let from = arg as u8;
            if from == n { return; }
            if f.source == Source::Here { self.ask("Replace this button?", format!("Button {n} already has something. It becomes a copy of button {from}."), "Replace", move |a| a.copy_button(from, n)); }
            else { self.copy_button(from, n); }
        }
    }

    fn copy_button(&mut self, from: u8, to: u8) {
        let (serial, place) = (self.serial(), self.place.clone());
        let Some(p) = model::page_mut(&mut self.conf, &serial, &place) else { return };
        let Some(b) = p.buttons.get(&model::key(from)).cloned() else { return };
        p.buttons.insert(model::key(to), b);
        self.edit(Editing::Button(to));
    }

    pub(super) fn put_button(&mut self, n: u8, b: ButtonConfig) {
        let (serial, place) = (self.serial(), self.place.clone());
        match (&place, b) {
            (Place::Definition(d), ButtonConfig::Detailed(b)) => { self.conf.buttons.get_or_insert_default().insert(d.clone(), b); }
            (_, b) => if let Some(p) = model::page_mut(&mut self.conf, &serial, &place) { p.buttons.insert(model::key(n), b); },
        }
    }
}
