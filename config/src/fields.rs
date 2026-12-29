// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2025-2026 Panayotis Katsaloulis

//! The fields that the editors are made of, and what they keep while something is edited.

use super::model;
use crate::render::Colors;
use crate::KeyDeckConf;
use ialos::{Answer, ColorShows, Layout, Ui};
use indexmap::IndexMap;
use std::collections::HashSet;

/// What the editors choose from, and what is open in them. The first part is made again in every frame.
#[derive(Default)]
pub struct Form {
    /// What was written of a colour when its picker opened: a name, or nothing, that Cancel gives back.
    before: Option<String>,
    pub pages: Vec<String>,
    /// Each with its parameters and their first values.
    pub macros: IndexMap<String, IndexMap<String, String>>,
    pub services: Vec<String>,
    pub colors: Colors,

    /// The actions that show their fields.
    pub open: HashSet<String>,
    /// What was just added or opened, by its path: it comes into view.
    pub show: Option<String>,
    /// The shortcut being recorded: its field, the keys so far.
    pub recording: Option<(String, Vec<String>)>,
    pub suggest: Option<super::suggest::Suggest>,
    /// The conditions as they are written, a part of them maybe still empty.
    pub when: Option<Vec<Vec<(String, String)>>>,
    /// The names of the open windows, when they were asked for.
    pub windows: Option<Vec<String>>,
    /// A macro's actions as text.
    pub yaml: Option<String>,
    /// A field has the keyboard.
    pub typing: bool,
    typed: bool,
}

impl Form {
    pub fn begin(&mut self, conf: &KeyDeckConf, serial: &str) {
        self.pages = conf.page_groups.get(&model::group(conf, serial)).map(|g| g.pages.keys().cloned().collect()).unwrap_or_default();
        self.macros = conf.macros.iter().flatten().map(|(n, m)| (n.clone(), m.params.clone().unwrap_or_default())).collect();
        self.services = conf.services.iter().flat_map(|s| s.keys()).cloned().collect();
        self.colors = conf.colors.clone();
        self.typed = false;
    }
    pub fn end(&mut self) { self.typing = self.typed; }
    /// Something else is edited now.
    pub fn reset(&mut self) { self.open.clear(); self.show = None; self.recording = None; self.suggest = None; self.when = None; self.yaml = None; }

    /// After the box with the key "item": it comes into view, if it is what was just added or opened.
    pub fn seen(&mut self, ui: &mut Ui, path: &str) { if self.show.as_deref() == Some(path) { self.show = None; ui.show("item"); } }

    /// A field over a text; true when the user changed it.
    pub fn text(&mut self, ui: &mut Ui, key: &str, t: &mut String, hint: &str) -> bool {
        let r = ui.input(key, t).placeholder(hint).show();
        self.typed |= r.focused;
        r.changed
    }
    pub fn lines(&mut self, ui: &mut Ui, key: &str, t: &mut String, hint: &str, n: u16) -> bool {
        let r = ui.input(key, t).placeholder(hint).lines(n).show();
        self.typed |= r.focused;
        r.changed
    }
    /// Empty is none.
    pub fn maybe(&mut self, ui: &mut Ui, key: &str, t: &mut Option<String>, hint: &str) -> bool {
        let mut s = t.clone().unwrap_or_default();
        let r = self.text(ui, key, &mut s, hint);
        if r { *t = Some(s).filter(|s| !s.is_empty()); }
        r
    }
    /// A number; empty is none, what is not one, or not between these, changes nothing.
    pub fn number<N: Copy + PartialOrd + std::str::FromStr + std::fmt::Display>(&mut self, ui: &mut Ui, key: &str, v: &mut Option<N>, hint: &str, least: N, most: N) -> bool {
        let mut s = v.map(|v| v.to_string()).unwrap_or_default();
        if !self.text(ui, key, &mut s, hint) { return false; }
        let s = s.trim().replace(',', ".");
        if s.is_empty() { *v = None; return true; }
        match s.parse::<N>() { Ok(n) if n >= least && n <= most => { *v = Some(n); true } _ => false }
    }
    /// A colour as it is written, a name of the configuration too, and the same picked; `none`: that there is none may be picked too.
    pub fn color(&mut self, ui: &mut Ui, key: &str, name: &str, c: &mut Option<String>, hint: &str, none: bool) -> bool {
        let mut s = c.clone().unwrap_or_default();
        let known = crate::render::color(&s, &self.colors);
        let mut rgb = known.as_ref().map_or([136, 136, 136], |(r, g, b)| [*r, *g, *b]);
        let mut r = false;
        ui.scope(key, |ui| ui.row(|ui| {
            // what is no colour, or a wrong one, is shown as none
            let button = ui.color(name, &mut rgb).shows(if known.is_err() { ColorShows::None } else { ColorShows::Value });
            let picked = if none { button.clearable() } else { button }.changed();
            if ui.answered(name, Answer::CLICKED) { self.before = c.clone(); } // it opens
            let now = if ui.answered(name, Answer::CANCELLED) { Some(self.before.clone().unwrap_or_default()) }
                else if ui.answered(name, Answer::CLEARED) { Some(String::new()) }
                else { picked.then(|| format!("0x{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])) };
            if let Some(now) = now.filter(|n| *n != s) { s = now; r = true; }
            let t = ui.input("text", &mut s).placeholder(hint).invalid(!s_is_empty(c) && known.is_err()).show();
            self.typed |= t.focused;
            r |= t.changed;
        }));
        if r { *c = Some(s).filter(|s| !s.trim().is_empty()); }
        r
    }
    pub fn note(&mut self, focused: bool) { self.typed |= focused; }
}
fn s_is_empty(c: &Option<String>) -> bool { c.as_ref().is_none_or(|c| c.trim().is_empty()) }

/// A part of an editor: its name above it, and a few words under it.
pub fn part<R>(ui: &mut Ui, name: &str, help: &str, f: impl FnOnce(&mut Ui) -> R) -> R {
    ui.boxed(Layout::column().gap(5.0), |ui| {
        ui.text(name, ialos::TextOptions { style: ialos::TextStyle::Label, ..Default::default() });
        let r = f(ui);
        if !help.is_empty() { ui.caption(help); }
        r
    })
}
/// The same with a button at its end, that adds.
pub fn adding<R>(ui: &mut Ui, name: &str, add: Option<&str>, f: impl FnOnce(&mut Ui) -> R) -> (bool, R) {
    let mut added = false;
    let r = ui.boxed(Layout::column().gap(5.0), |ui| {
        ui.row(|ui| {
            ui.text(name, ialos::TextOptions { style: ialos::TextStyle::Label, ..Default::default() });
            ui.spacer();
            if let Some(a) = add { added = ui.icon_button("plus", a).clicked(); }
        });
        f(ui)
    });
    (added, r)
}
/// One of a few values, by their words.
pub fn one_of<T: PartialEq + Copy>(ui: &mut Ui, key: &str, v: &mut T, of: &[(T, &str)]) -> bool {
    let words: Vec<&str> = of.iter().map(|o| o.1).collect();
    let mut at = of.iter().position(|o| o.0 == *v);
    let r = ui.select(key, &words, &mut at);
    if let (true, Some(i)) = (r, at) { *v = of[i].0; }
    r
}
/// One of these names; one that is not among them is shown too, as it is.
pub fn one_name(ui: &mut Ui, key: &str, v: &mut String, names: &[String], none: &str) -> bool {
    let mut words = vec![none];
    if !v.is_empty() && !names.contains(v) { words.push(v); }
    words.extend(names.iter().map(String::as_str));
    let mut at = Some(if v.is_empty() { 0 } else { words.iter().skip(1).position(|w| w == v).map_or(0, |i| i + 1) });
    if !ui.select(key, &words, &mut at) { return false; }
    let new = at.filter(|i| *i > 0).map(|i| words[i].to_string()).unwrap_or_default();
    *v = new;
    true
}
