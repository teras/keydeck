// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2025-2026 Panayotis Katsaloulis

//! Lists of actions, one inside another as deep as they go: opened to edit, dragged to change their order.

use super::fields::{self, Form};
use super::model;
use crate::{Action, MacroCall};
use ialos::{Layout, Ui};

const EVENTS: [(&str, &str); 7] = [("focus", "The focus moves to another window"), ("page", "This deck shows another page"), ("tick", "The next tick"), ("sleep", "The computer sleeps or wakes"),
    ("newdevice", "A deck is connected"), ("removeddevice", "A deck is disconnected"), ("timer", "A wait ends, of another press")];

/// The list with its name and a button that adds. True when something changed.
pub fn list(ui: &mut Ui, form: &mut Form, path: &str, name: &str, v: &mut Vec<Action>, first: usize, off: bool) -> bool {
    let mut changed = false;
    let (added, ()) = fields::adding(ui, name, (!off).then_some("Add an action"), |ui| ui.scope(path, |ui| changed = rows(ui, form, path, v, off)));
    if added {
        let here = format!("{path}/{}", v.len());
        form.open.insert(here.clone());
        form.show = Some(here);
        v.push(model::new_action(first));
    }
    changed | added
}

fn rows(ui: &mut Ui, form: &mut Form, path: &str, v: &mut Vec<Action>, off: bool) -> bool {
    if v.is_empty() { ui.caption("Nothing yet"); return false; }
    let (mut changed, mut gone) = (false, None);
    let keys: Vec<String> = (0..v.len()).map(|i| i.to_string()).collect();
    let moved = ui.reorder("rows", &keys, |ui, i| {
        let here = format!("{path}/{i}");
        let mut open = form.open.contains(&here);
        ui.boxed(Layout::column().gap(8.0).pad(6.0).skin("card").key("item"), |ui| {
            ui.boxed(Layout::row().gap(4.0), |ui| {
                if ui.pressable("head", false, |ui| { ui.icon(if open { "chevron-down" } else { "chevron-right" }); ui.text(format!("{}. {}", i + 1, model::summary(&v[i])), ialos::TextOptions { max_lines: 1, ..Default::default() }); }) { open = !open; }
                if !off {
                    if ui.icon_button("x", "Remove").clicked() { gone = Some(i); }
                }
            });
            if open { ui.boxed(Layout::column().gap(8.0).pad(6.0), |ui| changed |= one(ui, form, &here, &mut v[i], off)); }
        });
        if open && !form.open.contains(&here) { form.show = Some(here.clone()); }
        form.seen(ui, &here);
        if open { form.open.insert(here); } else { form.open.remove(&here); }
    });
    if let Some((from, to)) = moved { model::reorder_list(v, from, to); close(form, path); changed = true; }
    if let Some(i) = gone { v.remove(i); close(form, path); changed = true; }
    changed
}
/// The places have moved, so what was open is not known any more.
fn close(form: &mut Form, path: &str) { let p = format!("{path}/"); form.open.retain(|o| !o.starts_with(&p)); }

fn one(ui: &mut Ui, form: &mut Form, path: &str, a: &mut Action, off: bool) -> bool {
    let mut c = false;
    let mut kind = Some(model::kind(a));
    if ui.name("Kind").select("kind", &model::KINDS, &mut kind) { if let Some(k) = kind { *a = model::new_action(k); c = true; } }
    match a {
        Action::Jump { jump } => c |= fields::part(ui, "Page", "", |ui| { let p = form.pages.clone(); ui.name("Page"); fields::one_name(ui, "page", jump, &p, "Choose a page") }),
        Action::AutoJump { .. } => ui.caption("To the page that the focused window asks for."),
        Action::Focus { focus } => c |= fields::part(ui, "Window", "A part of its class or its title. It fails when there is none.", |ui| form.text(ui, "focus", focus, "firefox")),
        Action::Key { key } => c |= fields::part(ui, "Shortcut", "", |ui| shortcut(ui, form, path, key, off)),
        Action::Text { text } => c |= fields::part(ui, "Text", "\\n is Enter, \\t Tab, \\e Escape, \\\\ a backslash.", |ui| form.text(ui, "text", text, "What is typed")),
        Action::Wait { wait } => c |= fields::part(ui, "Seconds", "", |ui| {
            let mut v = Some(*wait);
            let r = form.number(ui, "wait", &mut v, "0.5", 0.0, 86400.0);
            if let (true, Some(v)) = (r, v) { *wait = v; }
            r && v.is_some()
        }),
        Action::WaitFor { wait_for_event, timeout } => {
            let mut at = EVENTS.iter().find(|e| e.0 == wait_for_event.to_lowercase()).map_or("", |e| e.0);
            ui.name("Event");
            if fields::one_of(ui, "event", &mut at, &EVENTS) { *wait_for_event = at.into(); c = true; }
            c |= fields::part(ui, "At most, seconds", "After it, it fails.", |ui| form.number(ui, "timeout", timeout, "1", 0.1, 86400.0));
        }
        Action::Exec { exec, wait, into } => {
            c |= fields::part(ui, "Command", "", |ui| form.lines(ui, "exec", exec, "For the shell", 2));
            let mut w = wait.unwrap_or(false) || into.is_some();
            ui.enabled(into.is_none(), |ui| if ui.checkbox("Wait for it to end", &mut w) { *wait = Some(w).filter(|w| *w); c = true; });
            c |= fields::part(ui, "Its output, into the variable", "", |ui| form.maybe(ui, "into", into, "None"));
        }
        Action::Set { set } => c |= fields::part(ui, "Variable", "Without a value it is cleared.", |ui| form.text(ui, "set", set, "name=value")),
        Action::Macro(m) => c |= call(ui, form, m),
        Action::Try { try_actions, else_actions } => {
            c |= list(ui, form, &format!("{path}t"), "Try", try_actions, 7, off);
            let mut e = else_actions.take().unwrap_or_default();
            c |= list(ui, form, &format!("{path}e"), "Else, when one fails", &mut e, 7, off);
            *else_actions = Some(e).filter(|e| !e.is_empty());
        }
        Action::Return { .. } => ui.caption("Ends here, well."),
        Action::Fail { .. } => ui.caption("Ends here with an error: a try goes on with its else."),
        Action::And { and_actions } => c |= list(ui, form, &format!("{path}a"), "All must succeed", and_actions, 7, off),
        Action::Or { or_actions } => c |= list(ui, form, &format!("{path}o"), "One must succeed", or_actions, 7, off),
        Action::Not { not_action } => { ui.caption("Succeeds when this fails:"); ui.scope("not", |ui| c |= one(ui, form, &format!("{path}n"), not_action, off)); }
        Action::Refresh { refresh } => c |= fields::part(ui, "Buttons", "Their numbers, with commas. Empty: all the dynamic ones.", |ui| {
            let mut t = model::refresh_text(refresh);
            let r = form.text(ui, "refresh", &mut t, "All the dynamic ones");
            match model::refresh_of(&t) { Some(n) if r => { *refresh = n; true } _ => false }
        }),
    }
    c
}

fn call(ui: &mut Ui, form: &mut Form, m: &mut MacroCall) -> bool {
    let names: Vec<String> = form.macros.keys().cloned().collect();
    let mut c = fields::part(ui, "Macro", "", |ui| { ui.name("Macro"); fields::one_name(ui, "macro", &mut m.name, &names, "Choose a macro") });
    if c { m.params.clear(); }
    let first = form.macros.get(&m.name).cloned().unwrap_or_default();
    for (p, v) in &first {
        let mut t = m.params.get(p).cloned().unwrap_or_default();
        // what is not written is the macro's own
        if fields::part(ui, p, "", |ui| form.text(ui, &format!("param {p}"), &mut t, v)) {
            if t.is_empty() { m.params.shift_remove(p); } else { m.params.insert(p.clone(), t); }
            c = true;
        }
    }
    // parameters that the macro does not have (any more)
    let extra: Vec<String> = m.params.keys().filter(|p| !first.contains_key(*p)).cloned().collect();
    for p in extra {
        ui.scope(&p, |ui| ui.row(|ui| { ui.caption(format!("{p}: not a parameter of this macro")); ui.spacer(); if ui.icon_button("x", "Remove").clicked() { m.params.shift_remove(&p); c = true; } }));
    }
    c
}

/// A key as the server names it, from its place on the keyboard.
pub fn key_name(k: &str) -> String {
    let k = match k {
        "Left Ctrl" => "LCtrl", "Right Ctrl" => "RCtrl", "Left Shift" => "LShift", "Right Shift" => "RShift", "Left Alt" => "LAlt", "Right Alt" => "RAlt",
        "Left GUI" => "LSuper", "Right GUI" => "RSuper", "Escape" => "Esc", "Return" | "Keypad Enter" => "Enter", "Application" => "Menu",
        "Left" => "ArrowLeft", "Right" => "ArrowRight", "Up" => "ArrowUp", "Down" => "ArrowDown", "Numlock" => "NumLock",
        "AltGr" | "ModeSwitch" => "AltGr", "Mute" => "VolumeMute", "MediaPlay" | "MediaPlayPause" => "MediaPlayPause", "MediaNextTrack" => "MediaNext", "MediaPreviousTrack" => "MediaPrev",
        k => k,
    };
    if let Some(n) = k.strip_prefix("Keypad ") { return n.to_string(); }
    if k.chars().count() == 1 { k.to_lowercase() } else { k.to_string() }
}

/// Written, or recorded from the keyboard: what is held when the first key goes up.
fn shortcut(ui: &mut Ui, form: &mut Form, path: &str, key: &mut String, off: bool) -> bool {
    let mut c = false;
    let on = form.recording.as_ref().is_some_and(|r| r.0 == path);
    if on {
        let mut up = false;
        for (k, down) in ui.record_keys() {
            let held = &mut form.recording.as_mut().expect("it records").1;
            if !down { up |= !held.is_empty(); continue; }
            let n = key_name(&k);
            if !up && !held.contains(&n) { held.push(n); }
        }
        if up { *key = form.recording.take().expect("it records").1.join("+"); c = true; }
    }
    ui.row(|ui| {
        if let Some((_, held)) = form.recording.as_ref().filter(|r| r.0 == path) {
            ui.label(if held.is_empty() { "Press the keys...".to_string() } else { held.join("+") });
            ui.spacer();
            if ui.button("Cancel").clicked() { form.recording = None; }
        } else {
            c |= form.text(ui, "key", key, "LCtrl+LShift+t");
            if !off && !key.is_empty() && ui.icon_button("x", "Clear").clicked() { key.clear(); c = true; }
            if !off && ui.button("Record").clicked() { form.recording = Some((path.into(), vec![])); }
        }
    });
    c
}

#[cfg(test)]
mod tests {
    #[test]
    fn keys_as_the_engine_names_them() {
        for (k, n) in [("Left Ctrl", "LCtrl"), ("T", "t"), ("F5", "F5"), ("Up", "ArrowUp"), ("Keypad 7", "7"), ("PageDown", "PageDown"), ("`", "`"), ("Space", "Space")] { assert_eq!(super::key_name(k), n); }
    }
}
