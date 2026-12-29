// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2025-2026 Panayotis Katsaloulis

//! The editor of one button: what it shows and what it does.

use super::fields::{adding, one_of, part, Form};
use super::model::{self, Place, Source};
use super::{actions, suggest, App};
use crate::icons::{self, Program};
use crate::{Button, ButtonConfig, ColorMapEntry, Direction, DrawConfig, GraphicType, TextConfig};
use ialos::{Files, Layout, Ui};
use serde_yaml_ng::Value;
use std::path::PathBuf;

/// The icons' chooser.
#[derive(Default)]
pub struct Icons { names: Option<Vec<String>>, open: bool, search: String, of_programs: bool, programs: Option<Vec<Program>>, looking: bool, definitions: bool, definition: String }
impl Icons { pub fn read(&mut self) { self.names = None; } }

const PICTURES: &str = "png;jpg;jpeg;gif;bmp;svg;webp";

impl App {
    pub(super) fn button_editor(&mut self, ui: &mut Ui, n: u8) {
        let (serial, place) = (self.serial(), self.place.clone());
        let f = model::find(&self.conf, &serial, &place, n);
        let alone = matches!(place, Place::Definition(_));
        let title = if let Place::Definition(d) = &place { d.clone() } else { format!("Button {n}") };
        let off = f.definition.is_some() || matches!(f.source, Source::Template(_));
        ui.row(|ui| {
            ui.heading(&title);
            ui.spacer();
            if f.source == Source::Here && !alone && ui.icon_button("trash", "Empty this button").clicked() {
                self.ask(format!("Empty button {n}?"), "What it shows and does here is deleted. What it inherits comes back.", "Empty it", move |a| {
                    let (serial, place) = (a.serial(), a.place.clone());
                    if let Some(p) = model::page_mut(&mut a.conf, &serial, &place) { p.buttons.remove(&model::key(n)); }
                    a.form.reset();
                });
            }
        });
        // where it comes from, and what may be done with that
        match (&f.source, &f.definition) {
            (_, Some(d)) => { if ui.button(&format!("It is the definition \"{d}\"")).key("source").icon(super::icon("square")).clicked() { self.go(Place::Definition(d.clone())); return; } }
            (Source::Template(t), None) => { if ui.button(&format!("It comes from the template \"{t}\"")).key("source").icon(super::icon("layers")).clicked() { let (t, e) = (t.clone(), self.editing.clone()); self.go(Place::Template(t)); self.edit(e); return; } }
            _ => {}
        }
        if off { ui.row(|ui| if ui.tip("A copy of it here, to be changed").button("Change it here").icon("pencil").clicked() { self.put_button(n, ButtonConfig::Detailed(f.button.clone().unwrap_or_else(model::empty_button))); }); }
        if !alone && (off || f.source == Source::Nowhere) { self.definition_chooser(ui, n); }

        let mut b = f.button.clone().unwrap_or_else(model::empty_button);
        let mut changed = false;
        ui.enabled(!off, |ui| ui.boxed(Layout::column().gap(16.0), |ui| {
            changed |= part(ui, "Text", "$ offers values such as the time or a service, : and a letter an emoji. \\n is a new line.", |ui| self.button_text(ui, &mut b));
            changed |= self.icon(ui, &mut b, off);
            changed |= actions::list(ui, &mut self.form, "do", "When it is pressed", b.actions.get_or_insert_default(), 0, off);
            let form = &mut self.form;
            changed |= part(ui, "Text colour", "", |ui| form.color(ui, "fg", "Pick the text's colour", &mut b.text_color, "White", true));
            changed |= part(ui, "Background", "", |ui| form.color(ui, "bg", "Pick the background", &mut b.background, "None", true));
            changed |= part(ui, "Outline", "Round the letters.", |ui| form.color(ui, "line", "Pick the outline", &mut b.outline, "None", true));
            changed |= part(ui, "Font size", "", |ui| size(ui, form, &mut b));
            changed |= ui.checkbox3("Drawn again at every tick", &mut b.dynamic);
            ui.row(|ui| {
                ui.caption(match b.dynamic { None => "By itself: when it has ${...} in it", Some(true) => "Always", Some(false) => "Never" });
                if b.dynamic.is_some() && ui.button("By itself").ghost().clicked() { b.dynamic = None; changed = true; }
            });
            changed |= graphics(ui, form, &mut b, off);
        }));
        if changed && !off {
            model::tidy(&mut b);
            if alone { self.put_button(n, ButtonConfig::Detailed(b)); } else { model::put(&mut self.conf, &serial, &place, n, b); }
        }
    }

    /// Makes the button one of the definitions.
    fn definition_chooser(&mut self, ui: &mut Ui, n: u8) {
        if ui.button("Use a definition").icon(super::icon("square")).clicked() { self.icons.definitions = !self.icons.definitions; self.icons.definition.clear(); }
        let (mut open, mut take) = (self.icons.definitions, None);
        let names: Vec<String> = self.conf.buttons.iter().flat_map(|b| b.keys()).cloned().collect();
        ui.popover("Use a definition", &mut open, |ui| ui.boxed(Layout::column().width(280.0).gap(4.0), |ui| {
            let r = ui.input("search", &mut self.icons.definition).placeholder("Search, or a new name").icon("search").show();
            let want = self.icons.definition.trim().to_string();
            let low = want.to_lowercase();
            ui.boxed(Layout::column().height(200.0), |ui| ui.scroll("names", |ui| {
                for d in names.iter().filter(|d| d.to_lowercase().contains(&low)) { if ui.name(d).pressable(d, false, |ui| ui.label(d)) { take = Some(d.clone()); } }
                if !want.is_empty() && !names.contains(&want) && (ui.button(&format!("New: {want}")).key("new").icon("plus").clicked() || r.submitted) { take = Some(want.clone()); }
            }));
        }));
        self.icons.definitions = open;
        if let Some(d) = take {
            self.icons.definitions = false;
            self.conf.buttons.get_or_insert_default().entry(d.clone()).or_insert_with(model::empty_button);
            self.put_button(n, ButtonConfig::Template(d));
        }
    }

    fn button_text(&mut self, ui: &mut Ui, b: &mut Button) -> bool {
        let (mut t, size) = match &b.text { None => (String::new(), None), Some(TextConfig::Simple(t)) => (t.clone(), None), Some(TextConfig::Detailed { value, font_size }) => (value.clone(), *font_size) };
        if !suggest::field(ui, &mut self.form, "text", &mut t, "What it says") { return false; }
        // one emoji alone is drawn large, until the size is chosen otherwise
        let one = is_one_emoji(&t);
        let size = match size { None if one => Some(64.0), Some(64.0) if !one => None, s => s };
        b.text = match (t.is_empty(), size) { (true, None) => None, (_, None) => Some(TextConfig::Simple(t)), (_, s) => Some(TextConfig::Detailed { value: t, font_size: s }) };
        true
    }

    fn icon(&mut self, ui: &mut Ui, b: &mut Button, off: bool) -> bool {
        let dir = crate::get_icon_dir_path();
        let mut take: Option<Option<String>> = None;
        let file = b.icon.as_ref().and_then(|i| crate::render::find(i, Some(&dir)));
        let img = file.as_ref().and_then(|p| self.pics.file(p));
        let missing = b.icon.is_some() && img.is_none() && !file.is_some_and(|p| self.pics.coming(&p));
        part(ui, "Icon", &format!("A picture can be dropped here from another program. They are kept in {}", dir.display()), |ui| {
            ui.boxed(Layout::row().gap(8.0).key("icon"), |ui| {
                let pressed = if img.is_some() { ui.tip("Choose an icon").image_button("Choose an icon", img, 52.0, 52.0, false, None) } else { ui.icon_button("image", "Choose an icon").clicked() };
                if pressed { self.icons.open = !self.icons.open; self.icons.search.clear(); }
                ui.boxed(Layout::column().gap(2.0), |ui| {
                    ui.text(b.icon.as_deref().unwrap_or("None"), ialos::TextOptions { max_lines: 1, ..Default::default() });
                    if missing { ui.caption("There is no such picture"); }
                });
                if b.icon.is_some() && !off && ui.icon_button("x", "Without an icon").clicked() { take = Some(None); }
                let mut open = self.icons.open && !off;
                ui.popover("Choose an icon", &mut open, |ui| if let Some(i) = self.icon_chooser(ui) { take = Some(Some(i)); });
                self.icons.open = open && take.is_none();
            });
            if !off { if let Some(f) = ui.drop_files("icon").filter(|f| !f.is_empty()) { take = self.add_icons(f).map(Some); } }
        });
        match take { Some(i) => { b.icon = i; true } None => false }
    }

    fn icon_chooser(&mut self, ui: &mut Ui) -> Option<String> {
        let dir = crate::get_icon_dir_path();
        let names = self.icons.names.get_or_insert_with(|| icons::list(&dir).into_iter().filter(|n| icons::on_a_deck(n)).collect()).clone();
        let mut take = None;
        ui.boxed(Layout::column().width(420.0).gap(8.0), |ui| {
            let mut which = self.icons.of_programs as usize;
            ui.row(|ui| {
                ui.segmented("which", &["Icons", "Programs"], &mut which);
                ui.spacer();
                if ui.button("Add pictures...").icon("plus").clicked() {
                    ui.choose_files(Files::open_many().filter("Pictures", PICTURES), |a: &mut App, f| if !f.is_empty() { if let Some(i) = a.add_icons(f) { a.set_icon(i); } });
                }
            });
            self.icons.of_programs = which == 1;
            ui.input("search", &mut self.icons.search).placeholder("Search").icon("search").show();
            let want = self.icons.search.to_lowercase();
            if which == 1 && self.icons.programs.is_none() {
                if !std::mem::replace(&mut self.icons.looking, true) {
                    std::thread::spawn(|| { let p = icons::programs(); super::post(move |a| { a.icons.looking = false; a.icons.programs = Some(p.unwrap_or_else(|e| { a.fail(e); vec![] })); }); });
                }
                ui.row(|ui| { ui.spinner(); ui.label("Looking for the installed programs..."); });
                return;
            }
            // a picture and its name, five in a row; only the rows in view are described
            let all: Vec<(String, PathBuf, bool)> = if which == 1 { self.icons.programs.iter().flatten().map(|p| (p.name.clone(), p.icon.clone(), true)).collect() }
                else { names.iter().map(|n| (n.clone(), dir.join(n), false)).collect() };
            let shown: Vec<_> = all.into_iter().filter(|(n, ..)| n.to_lowercase().contains(&want)).collect();
            if shown.is_empty() { ui.caption("None"); }
            let rows: Vec<(usize, &[(String, PathBuf, bool)])> = shown.chunks(5).enumerate().collect();
            ui.boxed(Layout::column().height(320.0), |ui| { ui.list("icons", &rows).row_height(84.0).show(|r| r.0 as u64, |ui, r| for (n, p, program) in r.1 {
                let img = self.pics.file(p);
                ui.scope(&p.display().to_string(), |ui| if ui.tip(n).image_button(n, img, 68.0, 68.0, false, None) { take = Some((n.clone(), p.clone(), *program)); });
            }); });
        });
        let (n, p, program) = take?;
        if !program { return Some(n); }
        match icons::add(&dir, &p, Some(&n.to_lowercase())) { Ok(i) => { self.icons.read(); Some(i) } Err(e) => { self.fail(e); None } }
    }

    /// Puts pictures in the icons' folder; the last one is the name to use.
    fn add_icons(&mut self, files: Vec<PathBuf>) -> Option<String> {
        let mut last = None;
        for f in files { match icons::add(&crate::get_icon_dir_path(), &f, None) { Ok(i) => last = Some(i), Err(e) => self.fail(e) } }
        self.icons.read();
        last
    }
    /// A picture let go on a button of the grid: its icon, or a new button with it.
    pub(super) fn drop_icon(&mut self, n: u8, file: PathBuf) {
        if let Some(i) = self.add_icons(vec![file]) { self.set_icon_of(n, i); self.edit(super::Editing::Button(n)); }
    }
    fn set_icon(&mut self, i: String) { self.set_icon_of(if let super::Editing::Button(n) = self.editing { n } else { 1 }, i); }
    fn set_icon_of(&mut self, n: u8, i: String) {
        let f = model::find(&self.conf, &self.serial(), &self.place, n);
        if f.definition.is_some() || matches!(f.source, Source::Template(_)) { return; }
        self.put_button(n, ButtonConfig::Detailed(Button { icon: Some(i), ..f.button.unwrap_or_else(model::empty_button) }));
        self.icons.open = false;
    }
}

/// One sign, however many characters make it, that is not a plain letter.
fn is_one_emoji(t: &str) -> bool {
    let first = match t.chars().next() { Some(c) if c as u32 >= 0x203c => c as u32, _ => return false };
    let (mut joined, mut flags) = (false, (0x1f1e6..=0x1f1ff).contains(&first) as u32);
    t.chars().skip(1).all(|c| match c as u32 {
        0xfe0f | 0x20e3 | 0x1f3fb..=0x1f3ff | 0xe0020..=0xe007f => true,
        0x200d => { joined = true; true }
        0x1f1e6..=0x1f1ff if flags == 1 => { flags = 2; true }
        _ => std::mem::take(&mut joined),
    }) && !joined
}

fn size(ui: &mut Ui, form: &mut Form, b: &mut Button) -> bool {
    let (t, mut s) = match &b.text { None => (String::new(), None), Some(TextConfig::Simple(t)) => (t.clone(), None), Some(TextConfig::Detailed { value, font_size }) => (value.clone(), *font_size) };
    if !form.number(ui, "size", &mut s, "As large as fits", 1.0, 500.0) { return false; }
    b.text = match (t.is_empty(), s) { (true, None) => None, (_, None) => Some(TextConfig::Simple(t)), (_, s) => Some(TextConfig::Detailed { value: t, font_size: s }) };
    true
}

/// Gauges and bars.
fn graphics(ui: &mut Ui, form: &mut Form, b: &mut Button, off: bool) -> bool {
    let v = b.draw.get_or_insert_default();
    let (mut c, mut gone) = (false, None);
    let (added, ()) = adding(ui, "Gauges and bars", (!off).then_some("Add a gauge"), |ui| {
        if v.is_empty() { ui.caption("Nothing yet"); }
        for (i, d) in v.iter_mut().enumerate() {
            let here = format!("draw/{i}");
            let mut open = form.open.contains(&here);
            ui.scope(&here, |ui| { ui.boxed(Layout::column().gap(8.0).pad(6.0).skin("card").key("item"), |ui| {
                let words = format!("{}: {}", match d.graphic_type { GraphicType::Gauge => "Gauge", GraphicType::Bar => "Bar", GraphicType::MultiBar => "Bars" }, if d.value.is_empty() { "(no value)" } else { &d.value });
                ui.row(|ui| {
                    if ui.pressable("head", false, |ui| { ui.icon(if open { "chevron-down" } else { "chevron-right" }); ui.text(&words, ialos::TextOptions { max_lines: 1, ..Default::default() }); }) { open = !open; }
                    if !off && ui.icon_button("x", "Remove").clicked() { gone = Some(i); }
                });
                if open { c |= graphic(ui, form, &here, d, off); }
            });
                if open && !form.open.contains(&here) { form.show = Some(here.clone()); }
                form.seen(ui, &here);
            });
            if open { form.open.insert(here); } else { form.open.remove(&here); }
        }
    });
    if let Some(i) = gone { v.remove(i); form.open.retain(|o| !o.starts_with("draw/")); c = true; }
    if added {
        let here = format!("draw/{}", v.len());
        form.open.insert(here.clone());
        form.show = Some(here);
        v.push(DrawConfig { graphic_type: GraphicType::Gauge, value: String::new(), range: [0.0, 100.0], color: Some("#00ff00".into()), color_map: None, width: None, height: None, position: None, padding: None, direction: None, segments: None, bar_spacing: None });
        c = true;
    }
    c
}

fn graphic(ui: &mut Ui, form: &mut Form, path: &str, d: &mut DrawConfig, off: bool) -> bool {
    let mut c = false;
    c |= part(ui, "Kind", "", |ui| one_of(ui, "kind", &mut d.graphic_type, &[(GraphicType::Gauge, "Gauge"), (GraphicType::Bar, "Bar"), (GraphicType::MultiBar, "Bars, one for each number")]));
    c |= part(ui, "Value", "A number, usually ${service:...} or ${system:...}. Bars take several, with spaces.", |ui| suggest::field(ui, form, "value", &mut d.value, "${system:cpuavg}"));
    let two = |ui: &mut Ui, f: &mut dyn FnMut(&mut Ui, usize)| ui.row(|ui| for i in 0..2 { ui.boxed(Layout::column(), |ui| f(ui, i)); });
    part(ui, "From, to", "", |ui| two(ui, &mut |ui, i| {
        let mut v = Some(d.range[i]);
        if form.number(ui, ["from", "to"][i], &mut v, "0", f32::MIN, f32::MAX) { if let Some(v) = v { d.range[i] = v; c = true; } }
    }));
    let mut many = d.color_map.is_some() as usize;
    if ui.segmented("colours", &["One colour", "By the value"], &mut many) {
        if many == 1 { d.color_map = Some([(0, "#ff0000"), (100, "#00ff00")].map(|(t, c)| ColorMapEntry::Array([Value::from(t), Value::from(c)])).into()); d.color = None; }
        else { d.color_map = None; d.color = Some("#00ff00".into()); }
        c = true;
    }
    match &mut d.color_map {
        None => c |= form.color(ui, "color", "Pick the colour", &mut d.color, "White", false),
        Some(m) => {
            let mut gone = None;
            let (added, ()) = adding(ui, "From this percent on", (!off).then_some("Add a colour"), |ui| for (i, ColorMapEntry::Array([at, colour])) in m.iter_mut().enumerate() {
                ui.scope(&format!("map {i}"), |ui| { ui.boxed(Layout::row().key("item"), |ui| {
                    let mut p = at.as_f64();
                    ui.boxed(Layout::column().width(64.0), |ui| if form.number(ui, "at", &mut p, "0", 0.0, 100.0) { *at = Value::from(p.unwrap_or(0.0)); c = true; });
                    let mut s = colour.as_str().map(str::to_string);
                    if form.color(ui, "of", "Pick the colour", &mut s, "#ffffff", false) { *colour = Value::from(s.unwrap_or_default()); c = true; }
                    if ui.icon_button("x", "Remove").clicked() { gone = Some(i); }
                }); form.seen(ui, &format!("{path}/map {i}")); });
            });
            if added { form.show = Some(format!("{path}/map {}", m.len())); m.push(ColorMapEntry::Array([Value::from(50), Value::from("#ffffff")])); c = true; }
            if let Some(i) = gone { m.remove(i); c = true; }
        }
    }
    part(ui, "Width, height", "Empty: the whole button.", |ui| two(ui, &mut |ui, i| { let v = if i == 0 { &mut d.width } else { &mut d.height }; c |= form.number(ui, ["w", "h"][i], v, "All", 1, 4096); }));
    part(ui, "Place, from the left and the top", "Empty: inside the padding.", |ui| two(ui, &mut |ui, i| {
        let mut v = d.position.map(|p| p[i]);
        if form.number(ui, ["x", "y"][i], &mut v, "-", -4096, 4096) {
            let mut p = d.position.unwrap_or_default();
            p[i] = v.unwrap_or(0);
            d.position = if v.is_none() && p == [0, 0] { None } else { Some(p) };
            c = true;
        }
    }));
    c |= part(ui, "Padding", "", |ui| form.number(ui, "pad", &mut d.padding, "5", 0, 4096));
    if d.graphic_type != GraphicType::Gauge {
        c |= part(ui, "It fills", "", |ui| one_of(ui, "way", &mut d.direction, &[(None, "Upwards"), (Some(Direction::BottomToTop), "Upwards, said so"), (Some(Direction::TopToBottom), "Downwards"), (Some(Direction::LeftToRight), "To the right"), (Some(Direction::RightToLeft), "To the left")]));
        c |= part(ui, "Pieces", "As the lights of a mixer.", |ui| form.number(ui, "pieces", &mut d.segments, "One", 1, 256));
    }
    if d.graphic_type == GraphicType::MultiBar { c |= part(ui, "Between the bars", "", |ui| form.number(ui, "between", &mut d.bar_spacing, "2", 0, 256)); }
    c
}

#[cfg(test)]
mod tests {
    #[test]
    fn one_emoji() {
        for t in ["\u{1f600}", "\u{2764}\u{fe0f}", "\u{1f469}\u{200d}\u{1f467}", "\u{1f1ec}\u{1f1f7}", "\u{1f44d}\u{1f3fd}"] { assert!(super::is_one_emoji(t), "{t}"); }
        for t in ["", "a", "\u{3b1}", "\u{1f600}\u{1f600}", "\u{1f600} ok", "\u{1f1ec}\u{1f1f7}\u{1f1ec}\u{1f1f7}"] { assert!(!super::is_one_emoji(t), "{t}"); }
    }
}
