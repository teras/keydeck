// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Panayotis Katsaloulis

//! What the window does to a configuration, without the window.

use crate::{Action, Button, ButtonConfig, KeyDeckConf, MacroCall, Page, Pages, RefreshTarget, WhenValue};
use indexmap::IndexMap;
use serde_yaml_ng::Value;

/// What the grid shows and edits.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Place { Page(String), Template(String), /// A button of the `buttons` list, alone.
    Definition(String) }

pub fn key(button: u8) -> String { format!("button{button}") }

/// The group of pages that a device uses: its own, or the one for all.
pub fn group(conf: &KeyDeckConf, serial: &str) -> String { if conf.page_groups.contains_key(serial) { serial } else { "default" }.to_string() }

pub fn page<'a>(conf: &'a KeyDeckConf, serial: &str, place: &Place) -> Option<&'a Page> {
    match place {
        Place::Page(p) => conf.page_groups.get(&group(conf, serial))?.pages.get(p),
        Place::Template(t) => conf.templates.as_ref()?.get(t),
        Place::Definition(_) => None,
    }
}
pub fn page_mut<'a>(conf: &'a mut KeyDeckConf, serial: &str, place: &Place) -> Option<&'a mut Page> {
    match place {
        Place::Page(p) => { let g = group(conf, serial); conf.page_groups.get_mut(&g)?.pages.get_mut(p) }
        Place::Template(t) => conf.templates.as_mut()?.get_mut(t),
        Place::Definition(_) => None,
    }
}

/// Where the content of a button is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source { Nowhere, Here, /// In a template that the place inherits.
    Template(String) }

/// A button as the server will show it: whichever level of the templates has it, by the server's own order.
#[derive(Clone, Debug)]
pub struct Found { pub source: Source, /// The definition that it is, by name.
    pub definition: Option<String>, pub button: Option<Button> }

pub fn find(conf: &KeyDeckConf, serial: &str, place: &Place, n: u8) -> Found {
    if let Place::Definition(d) = place {
        return Found { source: Source::Here, definition: None, button: conf.buttons.as_ref().and_then(|b| b.get(d)).cloned() };
    }
    let k = key(n);
    let got = page(conf, serial, place).and_then(|p| match p.buttons.get(&k) {
        Some(b) => Some((b, Source::Here)),
        None => {
            let from = p.inherits.iter().flatten();
            // a page takes the first of its templates that has it, a template the last: so does the server
            let v: Vec<&String> = if matches!(place, Place::Page(_)) { from.collect() } else { from.rev().collect() };
            v.into_iter().find_map(|t| in_template(conf, t, &k, &mut vec![])).map(|(b, t)| (b, Source::Template(t)))
        }
    });
    match got {
        None => Found { source: Source::Nowhere, definition: None, button: None },
        Some((ButtonConfig::Detailed(b), source)) => Found { source, definition: None, button: Some(b.clone()) },
        Some((ButtonConfig::Template(d), source)) => Found { source, definition: Some(d.clone()), button: conf.buttons.as_ref().and_then(|b| b.get(d)).cloned() },
    }
}

fn in_template<'a>(conf: &'a KeyDeckConf, name: &str, k: &str, seen: &mut Vec<String>) -> Option<(&'a ButtonConfig, String)> {
    if seen.iter().any(|s| s == name) { return None; }
    seen.push(name.into());
    let t = conf.templates.as_ref()?.get(name)?;
    let r = t.buttons.get(k).map(|b| (b, name.to_string())).or_else(|| t.inherits.iter().flatten().rev().find_map(|p| in_template(conf, p, k, seen)));
    seen.pop();
    r
}

/// The templates that may be inherited by one (or by a page): not itself, nor one that inherits it.
pub fn may_inherit(conf: &KeyDeckConf, by: Option<&str>) -> Vec<String> {
    fn reaches(conf: &KeyDeckConf, from: &str, to: &str, seen: &mut Vec<String>) -> bool {
        if from == to { return true; }
        if seen.iter().any(|s| s == from) { return false; }
        seen.push(from.into());
        conf.templates.as_ref().and_then(|t| t.get(from)).is_some_and(|t| t.inherits.iter().flatten().any(|p| reaches(conf, p, to, seen)))
    }
    conf.templates.iter().flat_map(|t| t.keys()).filter(|t| by.is_none_or(|b| !reaches(conf, t, b, &mut vec![]))).cloned().collect()
}

// ---- the named things: pages, templates, services, macros, definitions, colours, parameters

/// `name`, or `name_copy`, `name_copy2`... that is free.
pub fn copy_name<V>(m: &IndexMap<String, V>, name: &str) -> String {
    (1..).map(|i| if i == 1 { format!("{name}_copy") } else { format!("{name}_copy{i}") }).find(|n| !m.contains_key(n)).expect("the numbers do not end")
}
/// A name that may be given to something new or renamed; or why not.
pub fn check_name<V>(m: &IndexMap<String, V>, name: &str, old: Option<&str>) -> Result<String, String> {
    let n = name.trim();
    if n.is_empty() { return Err("It needs a name".into()); }
    if old != Some(n) && m.contains_key(n) { return Err(format!("\"{n}\" already exists")); }
    Ok(n.to_string())
}
/// Another name in the same place of the order.
pub fn rename<V>(m: &mut IndexMap<String, V>, old: &str, new: &str) {
    if let Some((i, _, v)) = m.shift_remove_full(old) { m.shift_insert(i, new.into(), v); }
}
/// Moves one before or after another.
pub fn reorder<V>(m: &mut IndexMap<String, V>, from: usize, to: usize) { if from < m.len() && to < m.len() { m.move_index(from, to); } }
/// The same in a list.
pub fn reorder_list<T>(v: &mut Vec<T>, from: usize, to: usize) { if from < v.len() && to < v.len() { let x = v.remove(from); v.insert(to, x); } }

/// Names that a page may not have: a group keeps its own settings beside its pages.
const GROUP_WORDS: [&str; 3] = ["main_page", "restore_mode", "press_effect"];
/// Names that a device's group or anything beside it may not have.
pub fn check_page_name(g: &Pages, name: &str, old: Option<&str>) -> Result<String, String> {
    let n = check_name(&g.pages, name, old)?;
    if GROUP_WORDS.contains(&n.as_str()) { return Err(format!("\"{n}\" is a word of the configuration")); }
    Ok(n)
}

// ---- what follows a new name

fn each_action(v: &mut [Action], f: &mut dyn FnMut(&mut Action)) {
    for a in v {
        f(a);
        match a {
            Action::Try { try_actions, else_actions } => { each_action(try_actions, f); if let Some(e) = else_actions { each_action(e, f); } }
            Action::And { and_actions } => each_action(and_actions, f),
            Action::Or { or_actions } => each_action(or_actions, f),
            Action::Not { not_action } => each_action(std::slice::from_mut(&mut **not_action), f),
            _ => {}
        }
    }
}
fn page_actions(p: &mut Page, f: &mut dyn FnMut(&mut Action)) {
    if let Some(t) = &mut p.on_tick { each_action(t, f); }
    for b in p.buttons.values_mut() { if let ButtonConfig::Detailed(b) = b { if let Some(a) = &mut b.actions { each_action(a, f); } } }
    for e in p.encoders.iter_mut().flat_map(|e| e.values_mut()) {
        for a in [&mut e.twist_left, &mut e.twist_right, &mut e.press].into_iter().flatten() { each_action(a, f); }
    }
}
fn all_actions(conf: &mut KeyDeckConf, f: &mut dyn FnMut(&mut Action)) {
    for p in conf.templates.iter_mut().flat_map(|t| t.values_mut()) { page_actions(p, f); }
    for p in conf.page_groups.values_mut().flat_map(|g| g.pages.values_mut()) { page_actions(p, f); }
    for b in conf.buttons.iter_mut().flat_map(|b| b.values_mut()) { if let Some(a) = &mut b.actions { each_action(a, f); } }
}
/// A macro's actions are kept as they are written, since a parameter may be anywhere in them.
fn in_macros(v: &mut Value, word: &str, old: &str, new: &str) {
    match v {
        Value::Sequence(s) => s.iter_mut().for_each(|x| in_macros(x, word, old, new)),
        Value::Mapping(m) => for (k, x) in m.iter_mut() {
            if k.as_str() == Some(word) && x.as_str() == Some(old) { *x = Value::String(new.into()); } else { in_macros(x, word, old, new); }
        },
        _ => {}
    }
}
fn word_in_macros(conf: &mut KeyDeckConf, word: &str, old: &str, new: &str) {
    for m in conf.macros.iter_mut().flat_map(|m| m.values_mut()) { in_macros(&mut m.actions, word, old, new); }
}

pub fn rename_page(conf: &mut KeyDeckConf, group: &str, old: &str, new: &str) {
    // templates, definitions and macros serve every group: they follow when no other group has the old name
    let only = !conf.page_groups.iter().any(|(g, p)| g != group && p.pages.contains_key(old));
    let Some(g) = conf.page_groups.get_mut(group) else { return };
    rename(&mut g.pages, old, new);
    if g.main_page.as_deref() == Some(old) { g.main_page = Some(new.into()); }
    let mut f = |a: &mut Action| if let Action::Jump { jump } = a { if jump == old { *jump = new.into(); } };
    for p in g.pages.values_mut() { page_actions(p, &mut f); }
    if only { all_actions(conf, &mut f); word_in_macros(conf, "jump", old, new); }
}
pub fn rename_template(conf: &mut KeyDeckConf, old: &str, new: &str) {
    if let Some(t) = &mut conf.templates { rename(t, old, new); }
    let pages = conf.templates.iter_mut().flat_map(|t| t.values_mut()).chain(conf.page_groups.values_mut().flat_map(|g| g.pages.values_mut()));
    for i in pages.flat_map(|p| p.inherits.iter_mut().flatten()) { if i == old { *i = new.into(); } }
}
pub fn rename_definition(conf: &mut KeyDeckConf, old: &str, new: &str) {
    if let Some(b) = &mut conf.buttons { rename(b, old, new); }
    let pages = conf.templates.iter_mut().flat_map(|t| t.values_mut()).chain(conf.page_groups.values_mut().flat_map(|g| g.pages.values_mut()));
    for b in pages.flat_map(|p| p.buttons.values_mut()) { if let ButtonConfig::Template(d) = b { if d == old { *d = new.into(); } } }
}
pub fn rename_macro(conf: &mut KeyDeckConf, old: &str, new: &str) {
    if let Some(m) = &mut conf.macros { rename(m, old, new); }
    all_actions(conf, &mut |a| if let Action::Macro(m) = a { if m.name == old { m.name = new.into(); } });
    word_in_macros(conf, "macro", old, new);
}
pub fn rename_service(conf: &mut KeyDeckConf, old: &str, new: &str) {
    if let Some(s) = &mut conf.services { rename(s, old, new); }
    let (o, n) = (format!("${{service:{old}}}"), format!("${{service:{new}}}"));
    let f = |b: &mut Button| {
        match &mut b.text { Some(crate::TextConfig::Simple(t)) | Some(crate::TextConfig::Detailed { value: t, .. }) => *t = t.replace(&o, &n), None => {} }
        for d in b.draw.iter_mut().flatten() { d.value = d.value.replace(&o, &n); }
    };
    for b in conf.buttons.iter_mut().flat_map(|b| b.values_mut()) { f(b); }
    let pages = conf.templates.iter_mut().flat_map(|t| t.values_mut()).chain(conf.page_groups.values_mut().flat_map(|g| g.pages.values_mut()));
    for b in pages.flat_map(|p| p.buttons.values_mut()) { if let ButtonConfig::Detailed(b) = b { f(b); } }
}
pub fn rename_color(conf: &mut KeyDeckConf, old: &str, new: &str) {
    if let Some(c) = &mut conf.colors { rename(c, old, new); for v in c.values_mut() { if v == old { *v = new.into(); } } }
    let f = |b: &mut Button| for c in [&mut b.background, &mut b.outline, &mut b.text_color].into_iter().flatten() { if c == old { *c = new.into(); } };
    for b in conf.buttons.iter_mut().flat_map(|b| b.values_mut()) { f(b); }
    let pages = conf.templates.iter_mut().flat_map(|t| t.values_mut()).chain(conf.page_groups.values_mut().flat_map(|g| g.pages.values_mut()));
    for b in pages.flat_map(|p| p.buttons.values_mut()) { if let ButtonConfig::Detailed(b) = b { f(b); } }
}

/// Where a template is inherited, in words; one that is must not be deleted, the server would refuse the rest.
pub fn inheritors(conf: &KeyDeckConf, name: &str) -> Vec<String> {
    let has = |p: &Page| p.inherits.iter().flatten().any(|i| i == name);
    let mut v: Vec<String> = conf.templates.iter().flatten().filter(|(_, p)| has(p)).map(|(n, _)| format!("template \"{n}\"")).collect();
    for (g, pages) in &conf.page_groups {
        let of = if g == "default" { "any device".to_string() } else { format!("device {g}") };
        v.extend(pages.pages.iter().filter(|(_, p)| has(p)).map(|(n, _)| format!("page \"{n}\" of {of}")));
    }
    v
}

// ---- where a button leads, for walking through the pages

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Leads { Page(String), Home }

pub fn leads(conf: &KeyDeckConf, serial: &str, b: &Button) -> Option<Leads> {
    to(conf, serial, b.actions.as_deref()?, &mut vec![])
}
fn to(conf: &KeyDeckConf, serial: &str, v: &[Action], seen: &mut Vec<String>) -> Option<Leads> {
    v.iter().find_map(|a| match a {
        Action::Jump { jump } if !jump.is_empty() => Some(Leads::Page(jump.clone())),
        Action::AutoJump { .. } => Some(Leads::Home),
        Action::Focus { focus } => for_window(conf, serial, focus).map(Leads::Page),
        Action::Macro(m) if !seen.contains(&m.name) => {
            seen.push(m.name.clone());
            to(conf, serial, &macro_actions(conf, m)?, seen)
        }
        Action::Try { try_actions, else_actions } => to(conf, serial, try_actions, seen).or_else(|| to(conf, serial, else_actions.as_deref()?, seen)),
        Action::And { and_actions: v } | Action::Or { or_actions: v } => to(conf, serial, v, seen),
        _ => None,
    })
}
/// A macro's actions with the call's parameters in place.
fn macro_actions(conf: &KeyDeckConf, call: &MacroCall) -> Option<Vec<Action>> {
    let m = conf.macros.as_ref()?.get(&call.name)?;
    let mut params = m.params.clone().unwrap_or_default();
    params.extend(call.params.clone());
    fn put(v: &mut Value, p: &IndexMap<String, String>) {
        match v {
            Value::String(s) => for (k, x) in p { *s = s.replace(&format!("${{{k}}}"), x); },
            Value::Sequence(s) => s.iter_mut().for_each(|x| put(x, p)),
            Value::Mapping(m) => m.iter_mut().for_each(|(_, x)| put(x, p)),
            _ => {}
        }
    }
    let mut v = m.actions.clone();
    put(&mut v, &params);
    serde_yaml_ng::from_value(v).ok()
}
/// The page that shows when a window like this has the focus: the best match of its name; of equal ones the page that
/// asks for the least beside the window, as the server falls through to it.
fn for_window(conf: &KeyDeckConf, serial: &str, window: &str) -> Option<String> {
    let w = window.to_lowercase();
    if w.is_empty() { return None; }
    let mut best: Option<(u8, usize, String)> = None;
    for (name, p) in &conf.page_groups.get(&group(conf, serial))?.pages {
        for g in p.when.iter().flat_map(|w| &w.groups) {
            let is_window = |k: &str| matches!(k, "window" | "class" | "title");
            let more = g.keys().filter(|k| !is_window(k)).count();
            for v in g.iter().filter(|(k, _)| is_window(k)).flat_map(|(_, v)| match v { WhenValue::One(v) => vec![v], WhenValue::Many(v) => v.iter().collect() }) {
                let v = v.to_lowercase();
                let score = if v == w { 2 } else if !v.is_empty() && (v.contains(&w) || w.contains(&v)) { 1 } else { continue };
                if best.as_ref().is_none_or(|(s, m, _)| score > *s || score == *s && more < *m) { best = Some((score, more, name.clone())); }
            }
        }
    }
    best.map(|b| b.2)
}

// ---- actions

/// The kinds of actions, as they are offered.
pub const KINDS: [&str; 17] = ["Jump to page", "Automatic jump", "Focus window", "Send key", "Send text", "Wait", "Wait for event", "Execute command",
    "Set context variable", "Call macro", "Try / else", "Return", "Fail", "And (all must succeed)", "Or (any succeeds)", "Not (invert)", "Refresh buttons"];

pub fn kind(a: &Action) -> usize {
    use Action::*;
    match a {
        Jump { .. } => 0, AutoJump { .. } => 1, Focus { .. } => 2, Key { .. } => 3, Text { .. } => 4, Wait { .. } => 5, WaitFor { .. } => 6, Exec { .. } => 7,
        Set { .. } => 8, Macro(_) => 9, Try { .. } => 10, Return { .. } => 11, Fail { .. } => 12, And { .. } => 13, Or { .. } => 14, Not { .. } => 15, Refresh { .. } => 16,
    }
}
pub fn new_action(kind: usize) -> Action {
    let s = String::new;
    let exec = || Action::Exec { exec: s(), wait: None, into: None };
    match kind {
        0 => Action::Jump { jump: s() },
        1 => Action::AutoJump { auto_jump: () },
        2 => Action::Focus { focus: s() },
        3 => Action::Key { key: s() },
        4 => Action::Text { text: s() },
        5 => Action::Wait { wait: 0.5 },
        6 => Action::WaitFor { wait_for_event: "focus".into(), timeout: None },
        8 => Action::Set { set: s() },
        9 => Action::Macro(MacroCall { name: s(), params: IndexMap::new() }),
        10 => Action::Try { try_actions: vec![], else_actions: None },
        11 => Action::Return { return_unit: () },
        12 => Action::Fail { fail_unit: () },
        13 => Action::And { and_actions: vec![] },
        14 => Action::Or { or_actions: vec![] },
        15 => Action::Not { not_action: Box::new(exec()) },
        16 => Action::Refresh { refresh: RefreshTarget::Dynamic("dynamic".into()) },
        _ => exec(),
    }
}
/// One line about it.
pub fn summary(a: &Action) -> String {
    let or = |s: &str| if s.is_empty() { "(empty)".to_string() } else { s.replace('\n', " ") };
    match a {
        Action::Jump { jump } => format!("Jump to {}", or(jump)),
        Action::AutoJump { .. } => "Automatic jump".into(),
        Action::Focus { focus } => format!("Focus {}", or(focus)),
        Action::Key { key } => format!("Key {}", or(key)),
        Action::Text { text } => format!("Text {}", or(text)),
        Action::Wait { wait } => format!("Wait {wait} s"),
        Action::WaitFor { wait_for_event, .. } => format!("Wait for {}", or(wait_for_event)),
        Action::Exec { exec, into, .. } => format!("Run {}{}", or(exec), into.as_ref().map(|i| format!(" into {i}")).unwrap_or_default()),
        Action::Set { set } => format!("Set {}", or(set)),
        Action::Macro(m) => format!("Macro {}", or(&m.name)),
        Action::Try { try_actions: t, else_actions: e } => format!("Try {} / else {}", t.len(), e.as_ref().map_or(0, Vec::len)),
        Action::Return { .. } => "Return".into(),
        Action::Fail { .. } => "Fail".into(),
        Action::And { and_actions: v } => format!("And, {} actions", v.len()),
        Action::Or { or_actions: v } => format!("Or, {} actions", v.len()),
        Action::Not { not_action } => format!("Not: {}", summary(not_action)),
        Action::Refresh { refresh: RefreshTarget::Dynamic(_) } => "Refresh the dynamic buttons".into(),
        Action::Refresh { refresh } => format!("Refresh {}", refresh_text(refresh)),
    }
}
pub fn refresh_text(r: &RefreshTarget) -> String {
    match r {
        RefreshTarget::Dynamic(_) => String::new(),
        RefreshTarget::Single(n) => n.to_string(),
        RefreshTarget::Multiple(v) => v.iter().map(u8::to_string).collect::<Vec<_>>().join(", "),
    }
}
/// Numbers of buttons with commas; none: the dynamic ones.
pub fn refresh_of(t: &str) -> Option<RefreshTarget> {
    let v: Vec<u8> = t.split(',').map(str::trim).filter(|s| !s.is_empty()).map(|s| s.parse::<u8>().ok().filter(|n| *n > 0)).collect::<Option<_>>()?;
    Some(match v.as_slice() { [] => RefreshTarget::Dynamic("dynamic".into()), [n] => RefreshTarget::Single(*n), _ => RefreshTarget::Multiple(v) })
}

/// What is empty is not written.
pub fn tidy(b: &mut Button) {
    for s in [&mut b.icon, &mut b.background, &mut b.outline, &mut b.text_color] { if s.as_deref() == Some("") { *s = None; } }
    if b.actions.as_ref().is_some_and(Vec::is_empty) { b.actions = None; }
    if b.draw.as_ref().is_some_and(Vec::is_empty) { b.draw = None; }
}
/// Puts a button on a page. One with nothing in it is not there, but where it hides an inherited one.
pub fn put(conf: &mut KeyDeckConf, serial: &str, place: &Place, n: u8, b: Button) {
    let nothing = serde_yaml_ng::to_value(&b).is_ok_and(|v| v.as_mapping().is_some_and(|m| m.is_empty()));
    let Some(p) = page_mut(conf, serial, place) else { return };
    if !nothing { p.buttons.insert(key(n), ButtonConfig::Detailed(b)); return; }
    p.buttons.remove(&key(n));
    if find(conf, serial, place, n).source == Source::Nowhere { return; }
    if let Some(p) = page_mut(conf, serial, place) { p.buttons.insert(key(n), ButtonConfig::Detailed(b)); }
}

pub fn empty_button() -> Button {
    Button { icon: None, background: None, draw: None, text: None, outline: None, text_color: None, dynamic: None, is_dynamic_computed: false, actions: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONF: &str = "
templates:
  Base: {button1: {text: base1}, button9: {text: base9}}
  Other: {button1: {text: other1}}
  Both: {inherits: [Base, Other], button2: def}
  Loop: {inherits: [Loop]}
buttons: {def: {text: defined, background: red}}
colors: {red: '0xff0000', also: red}
services: {cpu: {exec: x}}
macros: {go: {params: {p: Main}, actions: [{try: [{jump: '${p}'}]}]}, fix: {actions: [{jump: Main}, {macro: go}]}}
default:
  Main:
    inherits: [Both, Other]
    when: {window: kitty}
    button3: {text: '${service:cpu}', actions: [{and: [{jump: Second}]}]}
    button4: {actions: [{macro: go, p: Second}]}
    button5: {actions: [{focus: kit}]}
    button6: {actions: [{not: {jump: Second}}]}
  Second: {when: [{window: firefox}, {window: kitty, mode: b}]}
DEV: {main_page: Main, Main: {button1: {actions: [{jump: Main}]}}}
";
    fn conf() -> KeyDeckConf { serde_yaml_ng::from_str(CONF).unwrap() }
    fn text(f: &Found) -> String { match f.button.as_ref().and_then(|b| b.text.clone()) { Some(crate::TextConfig::Simple(t)) => t, _ => String::new() } }
    fn main() -> Place { Place::Page("Main".into()) }

    #[test]
    fn a_button_is_found_where_the_engine_finds_it() {
        let c = conf();
        let ready = { let mut c = c.clone(); c.templates.as_mut().unwrap().shift_remove("Loop"); crate::pages::KeyDeckConfLoader::resolve(c).unwrap() };
        for n in 1..=9 {
            let f = find(&c, "X", &main(), n);
            let engine = ready.page_groups["default"].pages["Main"].buttons.get(&key(n));
            let engine = match engine { None => String::new(), Some(ButtonConfig::Detailed(b)) => match &b.text { Some(crate::TextConfig::Simple(t)) => t.clone(), _ => String::new() }, Some(ButtonConfig::Template(_)) => "defined".into() };
            assert_eq!(text(&f), engine, "button {n}");
        }
        assert_eq!(find(&c, "X", &main(), 1).source, Source::Template("Other".into()));
        assert_eq!(find(&c, "X", &main(), 9).source, Source::Template("Base".into()));
        assert_eq!(find(&c, "X", &main(), 2).definition.as_deref(), Some("def"));
        assert_eq!(find(&c, "X", &Place::Template("Loop".into()), 1).source, Source::Nowhere);
        assert_eq!(may_inherit(&c, Some("Base")), ["Other", "Loop"]);
    }

    #[test]
    fn a_new_name_is_followed() {
        let mut c = conf();
        rename_page(&mut c, "default", "Second", "Two");
        assert_eq!(c.page_groups["default"].pages.get_index(1).unwrap().0, "Two", "in its place");
        let y = serde_yaml_ng::to_string(&c).unwrap();
        assert!(y.matches("jump: Two").count() == 2 && !y.contains("jump: Second"), "{y}");
        rename_page(&mut c, "DEV", "Main", "Start");
        assert_eq!(c.page_groups["DEV"].main_page.as_deref(), Some("Start"));
        assert!(serde_yaml_ng::to_string(&c.macros).unwrap().contains("jump: Main"), "the other group has a Main too");
        rename_template(&mut c, "Both", "B");
        rename_definition(&mut c, "def", "d");
        rename_macro(&mut c, "go", "g");
        rename_service(&mut c, "cpu", "load");
        rename_color(&mut c, "red", "crimson");
        let y = serde_yaml_ng::to_string(&c).unwrap();
        for s in ["Both", "def\n", "macro: go", "service:cpu", "red\n"] { assert!(!y.contains(s), "{s} in\n{y}"); }
        c.templates.as_mut().unwrap().shift_remove("Loop");
        crate::pages::KeyDeckConfLoader::resolve(c).unwrap();
    }

    #[test]
    fn a_button_with_nothing_in_it() {
        let of = |t: &str| serde_yaml_ng::from_str::<KeyDeckConf>(t).unwrap();
        // it is not there, but where it hides one
        let mut c = of("templates: {T: {button1: {text: t}}}\ndefault: {A: {inherits: [T], button2: {text: x}}}");
        for n in [1, 2] { put(&mut c, "S", &Place::Page("A".into()), n, empty_button()); }
        let p = &c.page_groups["default"].pages["A"].buttons;
        assert!(p.contains_key("button1") && !p.contains_key("button2"));
    }
    #[test]
    fn walking() {
        let c = conf();
        let at = |n| leads(&c, "X", find(&c, "X", &main(), n).button.as_ref().unwrap());
        assert_eq!(at(3), Some(Leads::Page("Second".into())));
        assert_eq!(at(4), Some(Leads::Page("Second".into())), "through a macro, with its parameter");
        assert_eq!(at(5), Some(Leads::Page("Main".into())), "the page that asks for the least");
        assert_eq!(at(6), None);
    }

    #[test]
    fn order_and_names() {
        let mut m: IndexMap<String, i32> = [("a", 1), ("b", 2), ("c", 3), ("d", 4)].map(|(k, v)| (k.into(), v)).into();
        let names = |m: &IndexMap<String, i32>| m.keys().cloned().collect::<String>();
        reorder(&mut m, 0, 1); assert_eq!(names(&m), "bacd");
        reorder(&mut m, 0, 3); assert_eq!(names(&m), "acdb");
        reorder(&mut m, 3, 0); assert_eq!(names(&m), "bacd");
        let mut v = vec![1, 2, 3, 4];
        reorder_list(&mut v, 3, 2); assert_eq!(v, [1, 2, 4, 3]);
        assert!(check_name(&m, " ", None).is_err() && check_name(&m, "a", None).is_err() && check_name(&m, "a", Some("a")).is_ok());
        assert_eq!(copy_name(&m, "a"), "a_copy");
    }

    #[test]
    fn every_kind_of_action_is_written_and_read_back() {
        for k in 0..KINDS.len() {
            let a = new_action(k);
            assert_eq!(kind(&a), k);
            let y = serde_yaml_ng::to_string(&a).unwrap();
            assert_eq!(kind(&serde_yaml_ng::from_str(&y).unwrap()), k, "{y}");
            assert!(!summary(&a).is_empty());
        }
        for (t, back) in [("", ""), ("3", "3"), ("1, 2", "1, 2"), (" 4 ,5,", "4, 5")] { assert_eq!(refresh_text(&refresh_of(t).unwrap()), back); }
        assert!(refresh_of("x").is_none() && refresh_of("0").is_none() && refresh_of("300").is_none());
    }
}
